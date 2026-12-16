//! `railmodifier_15` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-15`): `DeferMan_BuildBuckets`, the deferred-draw queue flush.
//!
//! The defer manager keeps its original guest layout (`count` at `+0`, the 0x80-byte queue
//! records at `+0x80`, the state-node pool at `+0x57498`, the 256 bucket heads at `+0x678a0`,
//! the `mImmState` link at `+0x67ca0`, `nSort` at `+0x67ca4` and the 8-byte sort-list entries at
//! `+0x67ca8`). The ring pointer comes from `gp + 0x1384` and its `size` word at `+0x10`; the
//! chunk size is `(size << 4) >> 7` and the signed quotient by that chunk is the old MIPS
//! `div` result (including the divide-by-zero case: `1` for a negative count, `-1` otherwise).
//! The record hash, texture-key hash and the queue/bucket/sort-list updates are reproduced with
//! the old 32-bit operations. Each queued record is processed by the same private helper in the
//! full-chunk loop and the tail loop; the helper builds the texture key in a Rust local (the old
//! two-short stack scratch never leaves the frame).
//!
//! Calls into code that is still register-level (all callees here are in other units/shards) stay
//! `call_full` calls by address through the function table with whole 64-bit argument lanes, so
//! the call logs match the generated body. The incoming `this` lane is forwarded whole to
//! `DeferMan_InternState`/`DeferMan_FindBucket`; `DeferMan_InternState`'s whole `v0` is carried
//! to `DeferMan_FindBucket`/`DeferMan_ComputeSortKey`, `DeferMan_BeginBlockUpload`'s whole `v0`
//! reaches the first record's `DeferMan_InternState` call, and the next-buffer result is
//! truncated through the old stack spill/reload (`sw`/`lw`) between chunk iterations, as before.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (the old
//! `0xd0`-byte frame and its two-short texture-key scratch), stale argument registers for
//! callees that ignore them, the old divide/multiply LO/HI leftovers, and event back-edge
//! delivery timing (native code charges no cycles; the 60 Hz fixtures never make an event due).
//! Kernel services: none (`SyncDCache` is still called by address).

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// The guarded `SyncDCache(begin, end)` wrapper (0x424698).
const SYNC_DCACHE: u32 = 0x0042_4698;
/// `SprStream_BeginBlockUpload(ring, src, bytes, flags)` (0x38f4f8).
const SPR_STREAM_BEGIN_BLOCK_UPLOAD: u32 = 0x0038_f4f8;
/// `SprStream_NextIndex(ring)` (0x38f6a8).
const SPR_STREAM_NEXT_INDEX: u32 = 0x0038_f6a8;
/// `Dma_WaitToScratchpad()` (0x38f7b0).
const DMA_WAIT_TO_SCRATCHPAD: u32 = 0x0038_f7b0;
/// `DeferMan_InternState(self, state, hash)` (0x394ed0).
const DEFER_MAN_INTERN_STATE: u32 = 0x0039_4ed0;
/// `DeferMan_FindBucket(self, state, key, hash, arg)` (0x395000).
const DEFER_MAN_FIND_BUCKET: u32 = 0x0039_5000;
/// `DeferMan_ComputeSortKey(state, key)` (0x364240).
const DEFER_MAN_COMPUTE_SORT_KEY: u32 = 0x0036_4240;
/// `DeferMan_AppendPacket(node, packet, tail)` (0x362978).
const DEFER_MAN_APPEND_PACKET: u32 = 0x0036_2978;

// --- Guest data and object field offsets. ------------------------------------------------------

/// `gp + 0x1384`: the scratchpad stream ring pointer.
const GP_SPR_STREAM: u32 = 0x1384;
/// `sRmRing_2DE8::size`.
const RING_SIZE: u32 = 0x10;

/// `sRmDeferMan_2DE8` fields.
const DEFER_COUNT: u32 = 0x00;
const DEFER_QUEUE: u32 = 0x80;
const DEFER_USED_STATES: u32 = 0x5_7494;
const DEFER_STATES: u32 = 0x5_7498;
const DEFER_BUCKETS: u32 = 0x6_78a0;
const DEFER_IMM_STATE: u32 = 0x6_7ca0;
const DEFER_NSORT: u32 = 0x6_7ca4;
const DEFER_SORT_LIST: u32 = 0x6_7ca8;

/// `sRmNode_2DE8` fields and stride.
const DEFER_NODE_STRIDE: u32 = 0x20;
const NODE_STATE: u32 = 0x00;
const NODE_KEY: u32 = 0x04;
const NODE_ARG: u32 = 0x08;
const NODE_PACKET: u32 = 0x0c;
const NODE_CHAINED: u32 = 0x14;
const NODE_NEXT: u32 = 0x18;
const NODE_HASH_NEXT: u32 = 0x1c;

/// `sRmQueued_2DE8` stride and fields.
const QUEUE_RECORD_STRIDE: u32 = 0x80;
const QUEUE_W0: u32 = 0x00;
const QUEUE_W1: u32 = 0x04;
const QUEUE_W2: u32 = 0x08;
const QUEUE_W3: u32 = 0x0c;
const QUEUE_TEX0: u32 = 0x10;
const QUEUE_TEX1: u32 = 0x12;
const QUEUE_PACKET: u32 = 0x14;
const QUEUE_TAIL: u32 = 0x18;
const QUEUE_ARG: u32 = 0x1c;
const QUEUE_IMM: u32 = 0x1e;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The MIPS `div` quotient used by the old body (including divide by zero).
fn div_quotient(n: i32, d: i32) -> i32 {
    if d == 0 {
        if n < 0 {
            1
        } else {
            -1
        }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    }
}

/// `hash_2DE8(h) & 0xFF` as the old body inlines it.
fn hash_2de8(h: u32) -> u32 {
    let x = h as i32;
    let term = |shift: u32| -> i32 { (x >> shift).wrapping_shl(5).wrapping_add(x) >> shift };
    let a2 = x.wrapping_shl(5).wrapping_add(x);
    ((a2 ^ term(8) ^ term(16) ^ term(24)) & 0xff) as u32
}

/// `hashKey_2DE8(state, key)`: the texture key's signed 16-bit fields over the state pointer.
fn hash_key(state: u32, key: u32) -> u32 {
    let k = key as i32;
    let tex = ((k << 16) >> 16) as u32;
    let pal = (k >> 16).wrapping_add(2);
    let mixed = tex | ((pal as u32) << 16);
    hash_2de8(state ^ mixed)
}

// --- DeferMan_BuildBuckets (0x0036_2de8). ------------------------------------------------------

/// Process one 0x80-byte queued draw: intern the render state, reuse or allocate a draw node,
/// append its packet, insert a new node into its bucket and sort list (unless chained to the
/// immediate-state list), and update `mImmState`.
fn process_record(c: &mut Cpu, this_full: u64, e_full: u64) -> R<()> {
    let this = this_full as u32;
    let e = e_full as u32;

    let w1 = c.lw(e.wrapping_add(QUEUE_W1)) as u32;
    let w0 = c.lw(e.wrapping_add(QUEUE_W0)) as u32;
    let w2 = c.lw(e.wrapping_add(QUEUE_W2)) as u32;
    let w3 = c.lw(e.wrapping_add(QUEUE_W3)) as u32;
    let state_hash = hash_2de8(w0 ^ w1 ^ w2 ^ w3);
    let state_full = call_full(
        c,
        DEFER_MAN_INTERN_STATE,
        [this_full, e_full, sx(state_hash), 0, 0, 0, 0, 0],
    )?;
    let state = state_full as u32;

    let tex0 = c.lh(e.wrapping_add(QUEUE_TEX0));
    let tex1 = c.lh(e.wrapping_add(QUEUE_TEX1));
    let key32 = (tex0 as u16 as u32) | ((tex1 as u16 as u32) << 16);
    let key_full = sx(key32);
    let imm = c.lh(e.wrapping_add(QUEUE_IMM));

    let found_full = if imm != 0 {
        0
    } else {
        let arg = c.lh(e.wrapping_add(QUEUE_ARG));
        let hkey = hash_key(state, key32);
        call_full(
            c,
            DEFER_MAN_FIND_BUCKET,
            [this_full, state_full, key_full, sx(hkey), arg, 0, 0, 0],
        )?
    };

    let node_full;
    if found_full != 0 {
        node_full = found_full;
    } else {
        let used = c.lw(this.wrapping_add(DEFER_USED_STATES)) as u32;
        let arg = c.lh(e.wrapping_add(QUEUE_ARG));
        let addr = this
            .wrapping_add(DEFER_STATES)
            .wrapping_add(used.wrapping_mul(DEFER_NODE_STRIDE));
        node_full = sx(addr);
        c.sw(
            this.wrapping_add(DEFER_USED_STATES),
            used.wrapping_add(1) as u64,
        );
        c.sw(addr.wrapping_add(NODE_ARG), arg);
        c.sw(addr.wrapping_add(NODE_STATE), state_full);
        c.sw(addr.wrapping_add(NODE_KEY), key_full);
        c.sw(addr.wrapping_add(NODE_PACKET), 0);
        c.sw(addr.wrapping_add(NODE_CHAINED), 0);
        c.sw(addr.wrapping_add(NODE_NEXT), 0);

        let imm_alloc = c.lh(e.wrapping_add(QUEUE_IMM));
        let mut sort_insert = true;
        if imm_alloc != 0 {
            let prev = c.lw(this.wrapping_add(DEFER_IMM_STATE)) as u32;
            if prev != 0 {
                c.sw(addr.wrapping_add(NODE_CHAINED), 1);
                sort_insert = false;
            }
        }
        if sort_insert {
            let sort_key = call_full(
                c,
                DEFER_MAN_COMPUTE_SORT_KEY,
                [state_full, key_full, 0, 0, 0, 0, 0, 0],
            )?;
            let hkey = hash_key(state, key32);
            let slot = this
                .wrapping_add(DEFER_BUCKETS)
                .wrapping_add(hkey.wrapping_shl(2));
            let old_head = c.lw(slot);
            c.sw(addr.wrapping_add(NODE_HASH_NEXT), old_head);
            c.sw(slot, node_full);
            let nsort = c.lw(this.wrapping_add(DEFER_NSORT)) as u32;
            let entry = this
                .wrapping_add(DEFER_SORT_LIST)
                .wrapping_add(nsort.wrapping_shl(3));
            c.sw(entry, sort_key);
            let nsort2 = c.lw(this.wrapping_add(DEFER_NSORT)) as u32;
            let entry2 = this
                .wrapping_add(DEFER_SORT_LIST)
                .wrapping_add(nsort2.wrapping_shl(3));
            c.sw(entry2.wrapping_add(4), node_full);
            c.sw(
                this.wrapping_add(DEFER_NSORT),
                nsort2.wrapping_add(1) as u64,
            );
        }
    }

    let packet = c.lw(e.wrapping_add(QUEUE_PACKET));
    let tail = c.lw(e.wrapping_add(QUEUE_TAIL));
    call_full(
        c,
        DEFER_MAN_APPEND_PACKET,
        [node_full, packet, tail, 0, 0, 0, 0, 0],
    )?;

    let imm_after = c.lh(e.wrapping_add(QUEUE_IMM));
    if imm_after == 0 {
        c.sw(this.wrapping_add(DEFER_IMM_STATE), node_full);
    } else {
        let prev = c.lw(this.wrapping_add(DEFER_IMM_STATE));
        if prev != 0 {
            let prev = prev as u32;
            c.sw(prev.wrapping_add(NODE_NEXT), node_full);
            c.sw(prev.wrapping_add(NODE_CHAINED), 1);
        }
        c.sw(this.wrapping_add(DEFER_IMM_STATE), node_full);
    }
    Ok(())
}

/// `void DeferMan_BuildBuckets(DeferMan* self)` (0x362de8): clear the immediate-state link,
/// sync the queue to the cache, then stream the queued records through the scratchpad ring in
/// full chunks and a tail, filing each draw into its bucket and sort list.
pub fn deferman_build_buckets(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;

    c.sw(this.wrapping_add(DEFER_IMM_STATE), 0);
    let count0 = c.lw(this.wrapping_add(DEFER_COUNT)) as u32;
    let queue = this.wrapping_add(DEFER_QUEUE);
    let end = this.wrapping_add(count0.wrapping_shl(7)).wrapping_add(0x7f);
    call_full(c, SYNC_DCACHE, [sx(queue), sx(end), 0, 0, 0, 0, 0, 0])?;

    let gp = c.g[GP][0] as u32;
    let ring = c.lw(gp.wrapping_add(GP_SPR_STREAM)) as u32;
    let size = c.lw(ring.wrapping_add(RING_SIZE)) as u32;
    let count = c.lw(this.wrapping_add(DEFER_COUNT)) as u32;
    let chunk = size.wrapping_shl(4) >> 7;
    let n = div_quotient(count as i32, chunk as i32);
    let bytes = chunk.wrapping_shl(7);
    let cur0 = call_full(
        c,
        SPR_STREAM_BEGIN_BLOCK_UPLOAD,
        [sx(ring), sx(queue), sx(bytes), 4, 0, 0, 0, 0],
    )?;
    let mut cur_full = cur0;

    if n > 0 {
        let mut idx: u32 = 1;
        loop {
            let offset = idx.wrapping_mul(chunk);
            let src = this
                .wrapping_add(offset.wrapping_shl(7))
                .wrapping_add(DEFER_QUEUE);
            let next_full = call_full(
                c,
                SPR_STREAM_BEGIN_BLOCK_UPLOAD,
                [sx(ring), sx(src), sx(bytes), 4, 0, 0, 0, 0],
            )?;
            let next_low = next_full as u32;
            if chunk != 0 {
                let mut remaining = chunk;
                let mut e_full = cur_full;
                loop {
                    process_record(c, this_full, e_full)?;
                    remaining = remaining.wrapping_sub(1);
                    let more = remaining != 0;
                    e_full = sx((e_full as u32).wrapping_add(QUEUE_RECORD_STRIDE));
                    if !more {
                        break;
                    }
                }
            }
            cur_full = sx(next_low);
            call_full(c, SPR_STREAM_NEXT_INDEX, [sx(ring), 0, 0, 0, 0, 0, 0, 0])?;
            call_full(c, DMA_WAIT_TO_SCRATCHPAD, [0; 8])?;
            let cont = (idx as i32 as i64) < (n as i64);
            idx = idx.wrapping_add(1);
            if !cont {
                break;
            }
        }
    }

    call_full(c, DMA_WAIT_TO_SCRATCHPAD, [0; 8])?;
    let chunk_n = chunk.wrapping_mul(n as u32);
    let count_tail = c.lw(this.wrapping_add(DEFER_COUNT)) as u32;
    let tail_count = count_tail.wrapping_sub(chunk_n) as i32;
    if tail_count > 0 {
        let mut j: u32 = 0;
        let mut e_full = cur_full;
        loop {
            process_record(c, this_full, e_full)?;
            j = j.wrapping_add(1);
            let count_j = c.lw(this.wrapping_add(DEFER_COUNT)) as u32;
            let tail_now = count_j.wrapping_sub(chunk_n) as i32;
            let cont = (j as i32 as i64) < (tail_now as i64);
            e_full = sx((e_full as u32).wrapping_add(QUEUE_RECORD_STRIDE));
            if !cont {
                break;
            }
        }
    }

    call_full(c, SPR_STREAM_NEXT_INDEX, [sx(ring), 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Adapter. ----------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_deferman_build_buckets(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = deferman_build_buckets(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0036_2de8,
    a_deferman_build_buckets,
    "DeferMan_BuildBuckets",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_15`).
    const GATE: u32 = DATA + 0x2e10;
    const MAGIC: u32 = 0x5e22_0032;

    /// This module's fixture range: `DATA + 0x60_0000 .. DATA + 0x67_0000`.
    const BASE: u32 = DATA + 0x60_0000;
    const SELF: u32 = BASE + 0x1000;
    const RING: u32 = BASE + 0x6b000;
    const BUF: u32 = BASE + 0x6c000;
    const CFG: u32 = BASE + 0x6d000;
    const RESULT: u32 = CFG;
    const CFG_BEGIN_HI: u32 = CFG + 0x08;
    const CFG_APPEND_JOURNAL: u32 = CFG + 0x40;
    const EXTRA_NODES: u32 = CFG + 0x100;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn hi_word(r: &mut Rng, seed: u32) -> u32 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef,
            2 => 0xffff_ffff,
            _ => r.next_u32(),
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_sync(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_sync), ssx3_ee::s15::f_00424698__generated);
        }
        c.g[V0][0] = 0x1234_5678_9abc_def0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SprStream_BeginBlockUpload`: returns a deterministic buffer derived from its source
    /// pointer, with a high word chosen by the fixture (the caller's stack spill/reload drops
    /// it between chunk iterations).
    fn fake_begin_upload(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_begin_upload),
                ssx3_ee::s12::f_0038f4f8__generated,
            );
        }
        let src = c.g[A1][0] as u32;
        let idx = src
            .wrapping_sub(SELF.wrapping_add(DEFER_QUEUE))
            .wrapping_shr(7);
        let ptr = BUF.wrapping_add(0x80u32.wrapping_mul(idx & 31));
        let hi = c.bus.read64(CFG_BEGIN_HI);
        c.g[V0][0] = hi | ptr as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_next_index(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_next_index),
                ssx3_ee::s12::f_0038f6a8__generated,
            );
        }
        c.g[V0][0] = 0x1111_2222_3333_4444;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_wait(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_wait), ssx3_ee::s12::f_0038f7b0__generated);
        }
        c.g[V0][0] = 0x5555_6666_7777_8888;
        c.pc = c.g[RA][0] as u32;
    }

    /// `DeferMan_InternState`: a deterministic full-64-bit pointer mixed from its whole
    /// arguments (`self`, record pointer, hash).
    fn fake_intern_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_intern_state),
                ssx3_ee::s13::f_00394ed0__generated,
            );
        }
        let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(17) ^ c.g[A2][0]);
        c.g[V0][0] = h;
        c.pc = c.g[RA][0] as u32;
    }

    /// `DeferMan_FindBucket`: zero for an even `arg` (T0), otherwise a fixture node pointer
    /// (full lane) selected by the whole argument hash.
    fn fake_find_bucket(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_find_bucket),
                ssx3_ee::s13::f_00395000__generated,
            );
        }
        let h = fakes::mix(
            c.g[A0][0] ^ c.g[A1][0].rotate_left(13) ^ c.g[A2][0] ^ c.g[A3][0] ^ c.g[T0][0],
        );
        let arg = c.g[T0][0] as u32;
        let result = if (arg & 1) == 0 {
            0
        } else {
            let idx = ((h as u32) ^ ((h >> 32) as u32)) & 7;
            let ptr = EXTRA_NODES + 0x20 * idx;
            (0xdead_beefu64 << 32) | ptr as u64
        };
        c.g[V0][0] = result;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_compute_sort_key(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_compute_sort_key),
                ssx3_ee::s12::f_00364240__generated,
            );
        }
        let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(7) ^ 0x1234_5678_9abc_def0);
        c.g[V0][0] = h;
        c.pc = c.g[RA][0] as u32;
    }

    /// `DeferMan_AppendPacket`: journals the whole argument lanes into fixture RAM.
    fn fake_append_packet(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_append_packet),
                ssx3_ee::s12::f_00362978__generated,
            );
        }
        let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(7) ^ c.g[A2][0].rotate_left(29));
        let prev = c.bus.read64(CFG_APPEND_JOURNAL);
        c.bus.write64(CFG_APPEND_JOURNAL, fakes::mix(prev ^ h));
        c.g[V0][0] = h;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424698),
                fake_sync,
                prev_cell(fake_sync),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F4F8),
                fake_begin_upload,
                prev_cell(fake_begin_upload),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F6A8),
                fake_next_index,
                prev_cell(fake_next_index),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F7B0),
                fake_wait,
                prev_cell(fake_wait),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00394ED0),
                fake_intern_state,
                prev_cell(fake_intern_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395000),
                fake_find_bucket,
                prev_cell(fake_find_bucket),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00364240),
                fake_compute_sort_key,
                prev_cell(fake_compute_sort_key),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00362978),
                fake_append_packet,
                prev_cell(fake_append_packet),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ 0x00362de8, 0);
        c.pc = 0x0036_2de8;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put64(c, CFG_APPEND_JOURNAL, 0);
        arm(c);
        r
    }

    fn old_build(c: &mut Cpu) {
        ssx3_ee::s12::f_00362de8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_build(c: &mut Cpu) {
        a_deferman_build_buckets(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // --- DeferMan_BuildBuckets. ---------------------------------------------------------------
    // Branches reached across the 160 seeds: count 0, small positive, large positive and
    // negative; chunk 0 (both divide-by-zero quotients: -1 skips the chunk loop, +1 enters it
    // and takes the chunk==0 skip); chunk 1..6; n <= 0 vs n > 0; the outer loop continuing and
    // ending; chunk==0 inside it; the tail loop skipped (tail <= 0) and run (tail > 0, with
    // multiple records); per record: imm == 0 / != 0, FindBucket's zero and non-zero answers,
    // new node with imm == 0 (sort insertion), new node with imm != 0 and mImmState == 0 (sort
    // insertion), new node with imm != 0 and mImmState != 0 (chained, no sort), existing node
    // reuse, and after AppendPacket imm == 0, imm != 0 with no previous mImmState, and imm != 0
    // with a previous mImmState (link + chained). The fixture also varies noncanonical high
    // words on the incoming self, the InternState result and the FindBucket result, so wide
    // forwarded lanes and the old spill/reload truncation of the next-buffer pointer are
    // compared. The only unreached arm is the MIPS `div` `i32::MIN / -1` guard, which cannot be
    // reached because the chunk divisor `(size << 4) >> 7` is always nonnegative.

    #[test]
    fn deferman_build_buckets_boundary() {
        fakes::boundary(old_build, new_build, 160, &|c, seed| {
            let mut r = prepare(c, seed);

            let chunk = match seed % 11 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => 1 + r.next_u32() % 5,
            };
            let ring_size = chunk.wrapping_mul(8).wrapping_add(r.next_u32() % 8);
            put32(c, GAME_GP.wrapping_add(GP_SPR_STREAM), RING);
            put32(c, RING.wrapping_add(RING_SIZE), ring_size);

            let count: i32 = match seed % 9 {
                0 => 0,
                1 => -(1 + (r.next_u32() % 3) as i32),
                2 => 1 + (r.next_u32() % 4) as i32,
                _ => (r.next_u32() % 24) as i32,
            };
            put32(c, SELF.wrapping_add(DEFER_COUNT), count as u32);

            let used0 = match seed % 4 {
                0 => 0,
                1 => r.next_u32() % 4,
                2 => 1 + r.next_u32() % 3,
                _ => r.next_u32() % 8,
            };
            put32(c, SELF.wrapping_add(DEFER_USED_STATES), used0);
            let nsort0 = match seed % 3 {
                0 => 0,
                _ => r.next_u32() % 8,
            };
            put32(c, SELF.wrapping_add(DEFER_NSORT), nsort0);
            let initial_imm = if seed % 5 == 0 {
                EXTRA_NODES + 0x20 * (r.next_u32() % 8)
            } else {
                0
            };
            put32(c, SELF.wrapping_add(DEFER_IMM_STATE), initial_imm);

            fill(c, &mut r, SELF.wrapping_add(DEFER_STATES), 0x1000 / 4);
            fill(c, &mut r, SELF.wrapping_add(DEFER_BUCKETS), 256);
            fill(c, &mut r, SELF.wrapping_add(DEFER_SORT_LIST), 0x800 / 4);
            fill(c, &mut r, BUF, 0x1000 / 4);
            for k in 0..32u32 {
                let base = BUF.wrapping_add(QUEUE_RECORD_STRIDE.wrapping_mul(k));
                let imm: u16 = match k % 4 {
                    0 | 3 => 1,
                    _ => 0,
                };
                put16(c, base.wrapping_add(QUEUE_IMM), imm);
                let arg: u16 = match k % 4 {
                    1 => (r.next_u32() & 0xfffe) as u16,
                    2 => ((r.next_u32() & 0xfffe) | 1) as u16,
                    _ => r.next_u32() as u16,
                };
                put16(c, base.wrapping_add(QUEUE_ARG), arg);
            }

            put64(c, CFG_BEGIN_HI, (hi_word(&mut r, seed) as u64) << 32);
            c.g[A0][0] = ((hi_word(&mut r, seed / 5) as u64) << 32) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
