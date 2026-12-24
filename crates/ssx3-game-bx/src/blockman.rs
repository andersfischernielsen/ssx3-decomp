//! `blockman` (BX library), native (cluster n29, list
//! `list-n29-bx-blockman-1`): the block manager initializer.
//!
//! The `cBlockMan` fields stay in guest RAM at their real layout:
//! `Memory @ +0x00`, `MemorySize @ +0x04`, `Groups @ +0x08`, `NumGroups @ +0x0c`,
//! `Allignment @ +0x10`. Each `tBlockGroup` is `0x10` bytes:
//! `MemBlock @ +0x00`, `MemBlockSize @ +0x04`, `Size @ +0x08`,
//! `FreeBlocks @ +0x0c`. Each descriptor in the initialization list at `a2` is
//! eight bytes `{ int BlockCount @ +0x00; int Size @ +0x04 }`. Calls into code
//! that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (same-unit callees included), so the call logs match
//! the generated bodies'. The callee `BlockMan_AlignSize` (0x316a20) and
//! `operator_new_named` (0x317e30) answers are used at their low word where the
//! old body does, while the incoming `this`/`count`/`list`/`alignment` lanes are
//! forwarded whole. The loop back-edge event checks are kept at their original
//! heads (0x316a98, 0x316b70, 0x316af8); native code charges no cycles, so the
//! 60 Hz boundary fixture never makes an event due.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and saved
//! registers, and stale argument registers for callees that ignore them
//! (the outer `BlockMan_AlignSize` calls leave `a2`/`a3` zero as the old body
//! does after the allocation call). Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `int BlockMan_AlignSize(BlockMan* self, int size)` (0x316a20, same unit).
const BLOCK_MAN_ALIGN_SIZE: u32 = 0x0031_6a20;
/// `void* operator_new_named(size, name, flags, extra)` (0x317e30).
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;

// --- Guest data, fields and constants. ---------------------------------------------------------

/// `cBlockMan` fields (`blockman.h`).
const BLOCKMAN_MEMORY: u32 = 0x00;
const BLOCKMAN_MEMORY_SIZE: u32 = 0x04;
const BLOCKMAN_GROUPS: u32 = 0x08;
const BLOCKMAN_NUM_GROUPS: u32 = 0x0c;
const BLOCKMAN_ALIGNMENT: u32 = 0x10;

/// `tBlockGroup` fields (`blockman.h`); the group stride is `0x10`.
const GROUP_MEM_BLOCK: u32 = 0x00;
const GROUP_MEM_BLOCK_SIZE: u32 = 0x04;
const GROUP_SIZE: u32 = 0x08;
const GROUP_FREE_BLOCKS: u32 = 0x0c;
const GROUP_STRIDE_SHIFT: u32 = 4;

/// Initialization-list descriptor `{ BlockCount, Size }`, stride `0x8`.
const DESC_BLOCK_COUNT: u32 = 0x00;
const DESC_SIZE: u32 = 0x04;
const DESC_SHIFT: u32 = 3;

/// The allocation name string passed to `operator_new_named` (`0x490000 - 0x27c0`).
const BLOCK_MAN_NAME: u32 = 0x0048_d840;

/// Loop back-edge heads for event delivery.
const LOOP_HEAD_FIRST_ENTRIES: u32 = 0x0031_6a98;
const LOOP_HEAD_FILL_BLOCKS: u32 = 0x0031_6b70;
const LOOP_HEAD_GROUPS: u32 = 0x0031_6af8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with eight whole 64-bit register arguments (`a0`..`a3`,
/// `t0`..`t3`) and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- BlockMan_Init (0x316a48). -----------------------------------------------------------------

/// `void BlockMan_Init(BlockMan* self, int numGroups, const Desc* sizes, int alignment)`
/// (0x316a48): store the alignment at `+0x10`, align the `numGroups * 16`-byte
/// group array and each descriptor's block size through `BlockMan_AlignSize`,
/// size the whole allocation as the aligned group array plus each
/// `BlockCount * alignedSize`, allocate it with `operator_new_named`, then
/// fill every `tBlockGroup` and link each group's blocks through their first
/// word with a terminating null link. Returns no value.
pub fn block_man_init(
    c: &mut Cpu,
    this_full: u64,
    count_full: u64,
    list_full: u64,
    align_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let list = list_full as u32;
    wr32(c, this.wrapping_add(BLOCKMAN_ALIGNMENT), align_full as u32);

    let header_size = call_full(
        c,
        BLOCK_MAN_ALIGN_SIZE,
        [
            this_full,
            sx((count_full as u32) << GROUP_STRIDE_SHIFT),
            list_full,
            align_full,
            0,
            0,
            0,
            0,
        ],
    )?;
    let mut cursor = header_size as u32;
    wr32(c, this.wrapping_add(BLOCKMAN_MEMORY_SIZE), cursor);

    if (count_full as i64) > 0 {
        let mut entry = list;
        let mut remaining = count_full;
        loop {
            let size = c.lw(entry.wrapping_add(DESC_SIZE));
            remaining = sx((remaining as u32).wrapping_sub(1));
            let aligned = call_full(
                c,
                BLOCK_MAN_ALIGN_SIZE,
                [this_full, size, list_full, align_full, 0, 0, 0, 0],
            )?;
            let block_count = c.lw(entry.wrapping_add(DESC_BLOCK_COUNT)) as i32;
            let current_total = rd32(c, this.wrapping_add(BLOCKMAN_MEMORY_SIZE));
            entry = entry.wrapping_add(1 << DESC_SHIFT);
            let bytes = block_count.wrapping_mul(aligned as i32) as u32;
            let total = current_total.wrapping_add(bytes);
            let more = remaining != 0;
            wr32(c, this.wrapping_add(BLOCKMAN_MEMORY_SIZE), total);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, LOOP_HEAD_FIRST_ENTRIES);
            }
        }
    }

    let alloc_size = c.lw(this.wrapping_add(BLOCKMAN_MEMORY_SIZE));
    let base_full = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [alloc_size, BLOCK_MAN_NAME as u64, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(BLOCKMAN_NUM_GROUPS), count_full as u32);
    let base = base_full as u32;
    cursor = base.wrapping_add(cursor);
    wr32(c, this.wrapping_add(BLOCKMAN_MEMORY), base);
    let has_groups = (count_full as i64) > 0;
    wr32(c, this.wrapping_add(BLOCKMAN_GROUPS), base);

    if has_groups {
        let mut index: u64 = 0;
        loop {
            let desc_off = sx((index as u32) << DESC_SHIFT);
            let desc = list.wrapping_add(desc_off as u32);
            let size = c.lw(desc.wrapping_add(DESC_SIZE));
            let aligned = call_full(c, BLOCK_MAN_ALIGN_SIZE, [this_full, size, 0, 0, 0, 0, 0, 0])?;
            let groups_base = rd32(c, this.wrapping_add(BLOCKMAN_GROUPS));
            let group_off = (index as u32) << GROUP_STRIDE_SHIFT;
            let block_count = c.lw(desc.wrapping_add(DESC_BLOCK_COUNT)) as i32;
            let next_index = sx((index as u32).wrapping_add(1));
            let group = groups_base.wrapping_add(group_off);
            wr32(c, group.wrapping_add(GROUP_SIZE), aligned as u32);
            let group_bytes = block_count.wrapping_mul(aligned as i32) as u32;
            let group = rd32(c, this.wrapping_add(BLOCKMAN_GROUPS)).wrapping_add(group_off);
            wr32(c, group.wrapping_add(GROUP_FREE_BLOCKS), cursor);
            let group = rd32(c, this.wrapping_add(BLOCKMAN_GROUPS)).wrapping_add(group_off);
            wr32(c, group.wrapping_add(GROUP_MEM_BLOCK), cursor);
            let group = rd32(c, this.wrapping_add(BLOCKMAN_GROUPS)).wrapping_add(group_off);
            wr32(c, group.wrapping_add(GROUP_MEM_BLOCK_SIZE), group_bytes);

            let count_minus_one = sx((block_count as u32).wrapping_sub(1));
            if (count_minus_one as i64) > 0 {
                let block_size = aligned as u32;
                let mut fill = cursor;
                let mut next_block = cursor.wrapping_add(block_size);
                let mut n: u64 = 0;
                loop {
                    wr32(c, fill, next_block);
                    n = sx((n as u32).wrapping_add(1));
                    fill = fill.wrapping_add(block_size);
                    let more = (n as i64) < (count_minus_one as i64);
                    next_block = next_block.wrapping_add(block_size);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, LOOP_HEAD_FILL_BLOCKS);
                    }
                }
            }

            let count_again = c.lw(desc.wrapping_add(DESC_BLOCK_COUNT)) as i32;
            index = next_index;
            let more_groups = (index as i64) < (count_full as i64);
            let tail_count = sx((count_again as u32).wrapping_sub(1));
            let tail_offset = (aligned as i32).wrapping_mul(tail_count as i32) as u32;
            let last = cursor.wrapping_add(tail_offset);
            cursor = cursor.wrapping_add(group_bytes);
            wr32(c, last, 0);
            if !more_groups {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, LOOP_HEAD_GROUPS);
            }
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_block_man_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = block_man_init(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0031_6a48, a_block_man_init, "BlockMan_Init")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `blockman`).
    const GATE: u32 = DATA + 0x4170;
    const MAGIC: u32 = 0x5e29_0003;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const CFG_RET: u32 = F + 0x100;
    const MANAGER: u32 = F + 0x1000;
    const LIST: u32 = F + 0x2000;
    const ALLOC_BASE: u32 = F + 0x10000;

    const ENTRY: u32 = 0x0031_6a48;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_align_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_align_size),
                ssx3_ee::s10::f_00316a20__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        let align = c.bus.read32(this.wrapping_add(BLOCKMAN_ALIGNMENT)).max(1);
        let size = c.g[A1][0] as u32;
        let q = size.wrapping_add(align.wrapping_sub(1)) / align;
        let ans = align.wrapping_mul(q);
        c.g[V0][0] = sx(ans);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new_named),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.pc = c.g[RA][0] as u32;
    }

    /// Hook the fakes into the override slots (once per process) and open the gate.
    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00316A20),
                fake_align_size,
                prev_cell(fake_align_size),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new_named,
                prev_cell(fake_operator_new_named),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn old_block_man_init(c: &mut Cpu) {
        ssx3_ee::s10::f_00316a48__generated(c);
    }

    fn new_block_man_init(c: &mut Cpu) {
        a_block_man_init(c);
    }

    #[test]
    fn block_man_init_boundary() {
        // Branches reached: group count 0 / negative (both loops skipped), 1, 2, 3
        // and 4 (first-entry loop back edge, group loop back edge); descriptor block
        // count 1 (fill loop skipped), 2 (one link, no repeat) and 3/4 (fill loop
        // back edge); alignments 8/16/32; noncanonical high bits on `this`, `list`,
        // `alignment` and the allocation answer, plus a negative high-word count.
        // Not reached: the three `event_due` branches (native code charges no cycles,
        // so the 60 Hz fixture never makes an event due), and the `Unwound` path
        // (the fakes return normally).
        fakes::boundary(old_block_man_init, new_block_man_init, 96, &|c, seed| {
            let mut r = fakes::machine(c, seed, ENTRY as u64, 0);
            arm(c);
            put64(c, CFG_RET, high_bits(&mut r, seed) | ALLOC_BASE as u64);
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.pc = ENTRY;

            fill(c, &mut r, MANAGER, 0x20 / 4);
            fill(c, &mut r, LIST, 0x40 / 4);
            fill(c, &mut r, ALLOC_BASE, 0x1000 / 4);

            let counts: [u64; 8] = [0, 1, 2, 3, 4, u64::MAX, 2, 0xdead_beef_0000_0002];
            let count = counts[(seed % 8) as usize];
            let align = [8u32, 16, 32][((seed / 8) % 3) as usize];
            let align_full = high_bits(&mut r, seed + 1) | align as u64;
            let list_full = high_bits(&mut r, seed + 2) | LIST as u64;
            let this_full = high_bits(&mut r, seed + 3) | MANAGER as u64;

            let n = if count > 0 && count < 8 {
                count as u32
            } else {
                0
            };
            for i in 0..n {
                let block_count = match (seed / 8 + i) % 4 {
                    0 => 1,
                    1 => 2,
                    2 => 3,
                    _ => 4,
                };
                let size = [1u32, 0x10, 0x23, 0x40][((seed / 8 + 2 * i) % 4) as usize];
                put32(c, LIST + 8 * i + DESC_BLOCK_COUNT, block_count);
                put32(c, LIST + 8 * i + DESC_SIZE, size);
            }

            c.g[A0][0] = this_full;
            c.g[A1][0] = count;
            c.g[A2][0] = list_full;
            c.g[A3][0] = align_full;
        });
    }
}
