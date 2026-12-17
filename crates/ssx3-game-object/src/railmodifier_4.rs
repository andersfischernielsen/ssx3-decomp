//! `railmodifier_4` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-4`): the deferred matrix/scissor interners, the VRAM heap
//! free walks, the texture-manager table/reset/constructor helpers and the UV-scroll matrix
//! builder.
//!
//! Guest state stays in RAM at its original layout and is reached through named offsets:
//! `DeferMan`'s matrix record table (`+0x68000` base, found/count at `+0x1cc0`/`+0x1cc8`, records
//! at `+0x69cd0`) and scissor key table (`+0x6aed0` count, `+0x6aed4` keys), `VramHeap`'s link
//! array pointer (`+0x1ff0`), head index (`+0x23c0`) and `0x1c`-byte rail links, and `TexMan`'s
//! table header/free list (`+0x1f48`, `+0x1778`..`+0x1f48`) and VRAM heap bases (`+0x1f60`,
//! `+0x4350`). Calls into code that is still register-level stay `call_full` calls by address
//! with whole 64-bit argument lanes, so the call logs match the generated bodies' (same-unit
//! calls included).
//!
//! Floats: `DeferMan_InternMatrixRecord` compares record key words on [`FpuF32`] (the PS2
//! `c.eq.s` total order); `UVScrollModifier_GetMatrix` runs every scalar `mul.s`/`add.s`/`sub.s`
//! on [`FpuF32`] in the old operation order, re-reading the modifier's axis fields between the
//! matrix stores as the original does (so an aliasing `m` matches), and folds `Math_SinCos` into
//! the same pure PS2 sin/cos core as `crates/ssx3-game-object/src/floatingnode.rs` (the crate does
//! not depend on `ssx3-game-util`). The identity matrix at `0x004ff1a0` is still read from guest
//! RAM; the other functions do no float arithmetic.
//!
//! Not reproduced on purpose: cycle charges, guest frames and saved registers, FPU/VU0
//! register leftovers and the condition bit, event delivery at old loop back edges (native code
//! charges no cycles, so the 60 Hz fixtures never make an event due), and the stale argument
//! registers left for callees that ignore them. Kernel services: none.
//!
//! `vramheap_free_all` writes the old `flags &= ~2` compatibility word before calling the
//! (still register-level) `VramHeap_FreeBlock`; `tex_man_ctor`/`texman_reset_vram`/
//! `tex_man_init_table` keep the same guest-visible object stores around their calls. The
//! `VramHeap_FreeBlock`, `VramHeap_FreeAll`, `TexMan_InitTable`, `VramHeap_Init` and `EA_MemSet`
//! calls are left by address because those callees are still register-level.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `VramHeap_FreeBlock(heap, index)` (0x3663d8).
const VRAM_HEAP_FREE_BLOCK: u32 = 0x0036_63d8;
/// `VramHeap_FreeAll(heap)` (0x366618).
const VRAM_HEAP_FREE_ALL: u32 = 0x0036_6618;
/// `TexMan_InitTable(self)` (0x3670e0).
const TEX_MAN_INIT_TABLE: u32 = 0x0036_70e0;
/// `VramHeap_Init(heap, base, size, owner)` (0x365e40).
const VRAM_HEAP_INIT: u32 = 0x0036_5e40;
/// `EA_MemSet(dst, value, bytes)` (0x3e6448).
const EA_MEMSET: u32 = 0x003e_6448;

// --- Guest data and layouts. -------------------------------------------------------------------

/// `DeferMan` matrix-record offsets from the manager pointer.
const MATRIX_BASE: u32 = 0x06_8000;
const MATRIX_RECORD_FOUND: u32 = 0x1cc0;
const MATRIX_COUNT: u32 = 0x1cc8;
const MATRIX_RECORDS: u32 = 0x06_9cd0;
const MATRIX_SIZE: u32 = 0x180;

/// The compared part of a matrix record: `(offset, floats)`, the original's unrolled chains.
const MATRIX_KEY_GROUPS: [(u32, u32); 4] = [(0xe0, 16), (0x120, 16), (0x160, 4), (0x170, 4)];

/// How a new matrix record is copied: `(offset, quadwords)`, the count re-read for each piece.
const MATRIX_PIECES: [(u32, u32); 9] = [
    (0x00, 4),
    (0x40, 4),
    (0x80, 4),
    (0xc0, 1),
    (0xd0, 1),
    (0xe0, 4),
    (0x120, 4),
    (0x160, 1),
    (0x170, 1),
];

/// `DeferMan` scissor-key offsets from the manager pointer.
const SCISSOR_FOUND: u32 = 0x1cc4;
const SCISSOR_COUNT: u32 = 0x2ed0;
const SCISSOR_KEYS: u32 = 0x2ed4;

/// `VramHeap` fields and `sRailLink`/node layout.
const HEAP_NODES: u32 = 0x1ff0;
const HEAP_HEAD: u32 = 0x23c0;
const LINK_STRIDE: u32 = 0x1c;
const LINK_FLAGS: u32 = 0x00;
const LINK_NEXT: u32 = 0x10;

/// `TexMan` fields.
const TEX_MAN_HEAD: u32 = 0x00;
const TEX_MAN_COUNT: u32 = 0x04;
const TEX_MAN_CLEAR_BASE: u32 = 0x08;
const TEX_MAN_CLEAR_BYTES: u32 = 0x1f40;
const TEX_MAN_FREE_LIST: u32 = 0x1778;
const TEX_MAN_LIST_HEAD: u32 = 0x1f48;
const TEX_MAN_ENTRY_C: u32 = 0x1f4c;
const TEX_MAN_ENTRY_D: u32 = 0x1f50;
const TEX_MAN_RESET_E: u32 = 0x1f54;
const TEX_MAN_ACTIVE: u32 = 0x1f58;
const TEX_MAN_HEAP_SMALL: u32 = 0x1f60;
const TEX_MAN_HEAP_LARGE: u32 = 0x4350;
const TEX_MAN_HEAP_OWNER: u32 = 0x08;
const TEX_MAN_FREE_LIST_ENTRIES: u32 = 499;

/// `UVScrollModifier` fields and the identity matrix copied for a zero angle.
const UV_ANGLE: u32 = 0x10;
const UV_AXIS_X: u32 = 0x20;
const UV_AXIS_Y: u32 = 0x24;
const UV_AXIS_Z: u32 = 0x28;
const UV_TRANS_U: u32 = 0x30;
const UV_TRANS_V: u32 = 0x34;
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;

/// The pure `Math_SinCos` core constants (the same as `ssx3_game_util::math_sincos`).
const TWO_OVER_PI: FpuF32 = FpuF32(0x3f22_f983);
const HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
const SIN_POLY: [FpuF32; 4] = [
    FpuF32(0x3638_ef1f),
    FpuF32(0xb950_0d03),
    FpuF32(0x3c08_8889),
    FpuF32(0xbe2a_aaab),
];
const HALF: FpuF32 = FpuF32(0x3f00_0000);

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The pure `Math_SinCos` core (the same operation order as `Math_SinCos`'s typed owner).
fn quarter_turns(x: FpuF32) -> (i32, FpuF32) {
    let scaled = x * TWO_OVER_PI;
    let biased = if x.lt(FpuF32::ZERO) {
        scaled - HALF
    } else {
        scaled + HALF
    };
    let n = biased.to_i32();
    (n, x - FpuF32::from_i32(n) * HALF_PI)
}

fn horner3(s: FpuF32, k: &[FpuF32]) -> FpuF32 {
    (s * k[0] + k[1]) * s + k[2]
}

fn sin_cos(rad: FpuF32) -> (FpuF32, FpuF32) {
    let (n, p) = quarter_turns(rad);
    let s = p * p;
    let factor = (horner3(s, &SIN_POLY) * s + SIN_POLY[3]) * s + FpuF32::ONE;
    let sin_p = factor * p;
    let cos_p = (FpuF32::ONE - sin_p * sin_p).sqrt();
    match n & 3 {
        0 => (sin_p, cos_p),
        1 => (cos_p, -sin_p),
        2 => (-sin_p, -cos_p),
        _ => (-cos_p, sin_p),
    }
}

// --- DeferMan_InternMatrixRecord (0x3645b8). ---------------------------------------------------

/// `void DeferMan_InternMatrixRecord(DeferMan* man, const Record* rec)` (0x3645b8): find the
/// matrix record whose 40-float key part (`+0xe0`..`+0x180`, four compared groups) equals
/// `rec`'s and leave its index in the manager's found word; if there is none, copy all `0x180`
/// bytes of `rec` into `records[count]` piece by piece (re-reading `count` before each piece)
/// and store the old count as found and `count + 1` as count.
pub fn defer_man_intern_matrix_record(c: &mut Cpu, this: u32, record: u32) {
    let base = this.wrapping_add(MATRIX_BASE);
    let count_word = c.lw(base.wrapping_add(MATRIX_COUNT));
    c.sw(base.wrapping_add(MATRIX_RECORD_FOUND), u64::MAX);
    if (count_word as i64) > 0 {
        let mut index: u32 = 0;
        loop {
            let rec = this
                .wrapping_add(index.wrapping_mul(MATRIX_SIZE))
                .wrapping_add(MATRIX_RECORDS);
            let mut same = true;
            'groups: for &(off, n) in MATRIX_KEY_GROUPS.iter() {
                for k in 0..n {
                    let stored = FpuF32(c.lw(rec.wrapping_add(off).wrapping_add(4 * k)) as u32);
                    let new = FpuF32(c.lw(record.wrapping_add(off).wrapping_add(4 * k)) as u32);
                    if !stored.eq_s(new) {
                        same = false;
                        break 'groups;
                    }
                }
            }
            if same {
                c.sw(base.wrapping_add(MATRIX_RECORD_FOUND), index as u64);
                return;
            }
            let count_now = c.lw(base.wrapping_add(MATRIX_COUNT));
            let next = index.wrapping_add(1);
            let more = (sx(next) as i64) < (count_now as i64);
            if !more {
                break;
            }
            index = next;
        }
    }
    let found = c.lw(base.wrapping_add(MATRIX_RECORD_FOUND));
    if (found as i64) < 0 {
        for &(off, n) in MATRIX_PIECES.iter() {
            let count = rd32(c, base.wrapping_add(MATRIX_COUNT));
            let dst = this
                .wrapping_add(count.wrapping_mul(MATRIX_SIZE))
                .wrapping_add(MATRIX_RECORDS)
                .wrapping_add(off);
            let src = record.wrapping_add(off);
            let mut q = [0u128; 4];
            for i in 0..n as usize {
                q[i] = c.bus.read128(src.wrapping_add(0x10 * i as u32));
            }
            for i in 0..n as usize {
                c.bus.write128(dst.wrapping_add(0x10 * i as u32), q[i]);
            }
        }
        let count = c.lw(base.wrapping_add(MATRIX_COUNT));
        let next = sx((count as u32).wrapping_add(1));
        c.sw(base.wrapping_add(MATRIX_RECORD_FOUND), count);
        c.sw(base.wrapping_add(MATRIX_COUNT), next);
    }
}

// --- DeferMan_SetScissor (0x364b88). -----------------------------------------------------------

/// `void DeferMan_SetScissor(DeferMan* self, const ScissorKey* key)` (0x364b88): find `key`'s
/// four halfwords among the `count` 8-byte keys at `self+0x6aed4`; store the index in found
/// (`+0x69cc4`) or append the key at `count` (re-reading `count` before each halfword) and set
/// found to the old count and count to `count + 1`.
pub fn defer_man_set_scissor(c: &mut Cpu, this: u32, key: u32) {
    let base = this.wrapping_add(MATRIX_BASE);
    let count = c.lw(base.wrapping_add(SCISSOR_COUNT)) as i64;
    c.sw(base.wrapping_add(SCISSOR_FOUND), u64::MAX);
    if count > 0 {
        let mut index: u32 = 0;
        let mut entry = this.wrapping_add(0x06_aed4);
        loop {
            let mut matched = true;
            for i in 0..4u32 {
                let a = c.lhu(entry.wrapping_add(2 * i));
                let b = c.lhu(key.wrapping_add(2 * i));
                if a != b {
                    matched = false;
                    break;
                }
            }
            if matched {
                c.sw(base.wrapping_add(SCISSOR_FOUND), sx(index));
                break;
            }
            index = index.wrapping_add(1);
            entry = entry.wrapping_add(8);
            if !((sx(index) as i64) < count) {
                break;
            }
        }
    }
    let found = c.lw(base.wrapping_add(SCISSOR_FOUND));
    if (found as i64) < 0 {
        for i in 0..4u32 {
            let count_now = rd32(c, base.wrapping_add(SCISSOR_COUNT));
            let dst = this
                .wrapping_add(MATRIX_BASE)
                .wrapping_add(SCISSOR_KEYS)
                .wrapping_add(count_now.wrapping_mul(8))
                .wrapping_add(2 * i);
            let v = c.lhu(key.wrapping_add(2 * i));
            c.sh(dst, v);
        }
        let count = c.lw(base.wrapping_add(SCISSOR_COUNT));
        let next = sx((count as u32).wrapping_add(1));
        c.sw(base.wrapping_add(SCISSOR_FOUND), count);
        c.sw(base.wrapping_add(SCISSOR_COUNT), next);
    }
}

// --- VramHeap_FreeUnlocked (0x366548). ---------------------------------------------------------

/// `void VramHeap_FreeUnlocked(VramHeap* self)` (0x366548): walk the block index from
/// `+0x23c0`, skipping runs of free links (`flags & 1 == 0`), and call `VramHeap_FreeBlock` for
/// each link whose flags have bit 0 set and bit 1 clear.
pub fn vram_heap_free_unlocked(c: &mut Cpu, this_full: u64) -> R<()> {
    let heap = this_full as u32;
    let head = c.lw(heap.wrapping_add(HEAP_HEAD));
    if (head as i64) < 0 {
        return Ok(());
    }
    let mut index = head as u32;
    loop {
        let nodes = rd32(c, heap.wrapping_add(HEAP_NODES));
        let cur = nodes.wrapping_add(index.wrapping_mul(LINK_STRIDE));
        let mut next_word = c.lw(cur.wrapping_add(LINK_NEXT));
        if (next_word as i64) >= 0 {
            let next_node = nodes.wrapping_add((next_word as u32).wrapping_mul(LINK_STRIDE));
            if (rd32(c, next_node.wrapping_add(LINK_FLAGS)) & 1) == 0 {
                let mut v1 = (next_word as u32).wrapping_mul(LINK_STRIDE);
                loop {
                    let probe = nodes.wrapping_add(v1);
                    next_word = c.lw(probe.wrapping_add(LINK_NEXT));
                    let next_off = (next_word as u32).wrapping_mul(LINK_STRIDE);
                    if (next_word as i64) < 0 {
                        break;
                    }
                    let node = nodes.wrapping_add(next_off);
                    let free = (rd32(c, node.wrapping_add(LINK_FLAGS)) & 1) == 0;
                    v1 = (next_word as u32).wrapping_mul(LINK_STRIDE);
                    if !free {
                        break;
                    }
                }
            }
        }
        let header = rd32(c, cur.wrapping_add(LINK_FLAGS));
        if (header & 1) != 0 && ((header >> 1) & 1) == 0 {
            let _ = call_full(
                c,
                VRAM_HEAP_FREE_BLOCK,
                [this_full, sx(index), 0, 0, 0, 0, 0, 0],
            )?;
        }
        if (next_word as i64) < 0 {
            break;
        }
        index = next_word as u32;
    }
    Ok(())
}

// --- VramHeap_FreeAll (0x366618). --------------------------------------------------------------

/// `void VramHeap_FreeAll(VramHeap* self)` (0x366618): walk the block index from `+0x23c0`
/// through every link whose flags have bit 0 set; clear bit 1 of its flags in RAM first, then
/// call `VramHeap_FreeBlock`.
pub fn vramheap_free_all(c: &mut Cpu, this_full: u64) -> R<()> {
    let heap = this_full as u32;
    let head = c.lw(heap.wrapping_add(HEAP_HEAD));
    if (head as i64) < 0 {
        return Ok(());
    }
    let mut index = head as u32;
    loop {
        let nodes = rd32(c, heap.wrapping_add(HEAP_NODES));
        let cur = nodes.wrapping_add(index.wrapping_mul(LINK_STRIDE));
        let mut next_word = c.lw(cur.wrapping_add(LINK_NEXT));
        if (next_word as i64) >= 0 {
            let next_node = nodes.wrapping_add((next_word as u32).wrapping_mul(LINK_STRIDE));
            if (rd32(c, next_node.wrapping_add(LINK_FLAGS)) & 1) == 0 {
                let mut v1 = (next_word as u32).wrapping_mul(LINK_STRIDE);
                loop {
                    let probe = nodes.wrapping_add(v1);
                    next_word = c.lw(probe.wrapping_add(LINK_NEXT));
                    let next_off = (next_word as u32).wrapping_mul(LINK_STRIDE);
                    if (next_word as i64) < 0 {
                        break;
                    }
                    let node = nodes.wrapping_add(next_off);
                    let free = (rd32(c, node.wrapping_add(LINK_FLAGS)) & 1) == 0;
                    v1 = (next_word as u32).wrapping_mul(LINK_STRIDE);
                    if !free {
                        break;
                    }
                }
            }
        }
        let header = rd32(c, cur.wrapping_add(LINK_FLAGS));
        if (header & 1) != 0 {
            if ((header >> 1) & 1) != 0 {
                c.sw(cur.wrapping_add(LINK_FLAGS), (header & !2) as u64);
            }
            let _ = call_full(
                c,
                VRAM_HEAP_FREE_BLOCK,
                [this_full, sx(index), 0, 0, 0, 0, 0, 0],
            )?;
        }
        if (next_word as i64) < 0 {
            break;
        }
        index = next_word as u32;
    }
    Ok(())
}

// --- TexMan_ctor (0x366fe8). -------------------------------------------------------------------

/// `void TexMan_ctor(TexMan* self)` (0x366fe8): clear the active flag, initialise the free
/// list/table, reset the two heap heads and initialise the small (`0x1f60`, `0x1000` bytes) and
/// large (`0x4350`, `0x400000` bytes) VRAM heaps.
pub fn tex_man_ctor(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(TEX_MAN_ACTIVE), 0);
    let _ = call_full(c, TEX_MAN_INIT_TABLE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(TEX_MAN_ENTRY_D), u64::MAX);
    c.sw(this.wrapping_add(TEX_MAN_ENTRY_C), u64::MAX);
    c.sw(this.wrapping_add(TEX_MAN_RESET_E), u64::MAX);
    let owner = sx(this.wrapping_add(TEX_MAN_HEAP_OWNER));
    let _ = call_full(
        c,
        VRAM_HEAP_INIT,
        [
            sx(this.wrapping_add(TEX_MAN_HEAP_SMALL)),
            0,
            0x0040_0000,
            owner,
            0,
            0,
            0,
            0,
        ],
    )?;
    let _ = call_full(
        c,
        VRAM_HEAP_INIT,
        [
            sx(this.wrapping_add(TEX_MAN_HEAP_LARGE)),
            0,
            0x1000,
            owner,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- TexMan_ResetVram (0x367078). --------------------------------------------------------------

/// `void TexMan_ResetVram(TexMan* self)` (0x367078): free both VRAM heaps and reset the two
/// page-table words and the owner word to -1.
pub fn texman_reset_vram(c: &mut Cpu, this: u32) -> R<()> {
    let _ = call_full(
        c,
        VRAM_HEAP_FREE_ALL,
        [
            sx(this.wrapping_add(TEX_MAN_HEAP_LARGE)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let _ = call_full(
        c,
        VRAM_HEAP_FREE_ALL,
        [
            sx(this.wrapping_add(TEX_MAN_HEAP_SMALL)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this.wrapping_add(TEX_MAN_ENTRY_D), u64::MAX);
    c.sw(this.wrapping_add(TEX_MAN_ENTRY_C), u64::MAX);
    c.sw(this.wrapping_add(TEX_MAN_RESET_E), u64::MAX);
    Ok(())
}

// --- TexMan_InitTable (0x3670e0). --------------------------------------------------------------

/// `void TexMan_InitTable(TexMan* self)` (0x3670e0): zero the table header, clear the
/// `0x1f40`-byte table at `self+8`, then link the 499 free-list entries starting at
/// `self+0x1778` (the list pointer is re-read from `self+0x1f48` each iteration).
pub fn tex_man_init_table(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(TEX_MAN_HEAD), 0);
    c.sw(this.wrapping_add(TEX_MAN_COUNT), 0);
    let _ = call_full(
        c,
        EA_MEMSET,
        [
            sx(this.wrapping_add(TEX_MAN_CLEAR_BASE)),
            0,
            TEX_MAN_CLEAR_BYTES as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let list = sx(this.wrapping_add(TEX_MAN_FREE_LIST));
    c.sw(this.wrapping_add(TEX_MAN_LIST_HEAD), list);
    let mut i: u32 = 0;
    let mut off: u32 = 4;
    loop {
        let base = rd32(c, this.wrapping_add(TEX_MAN_LIST_HEAD));
        let addr = base.wrapping_add(i.wrapping_mul(4));
        let value = base.wrapping_add(off);
        c.sw(addr, value as u64);
        i = i.wrapping_add(1);
        let more = (sx(i) as i64) < TEX_MAN_FREE_LIST_ENTRIES as i64;
        off = off.wrapping_add(4);
        if !more {
            break;
        }
    }
    Ok(())
}

// --- UVScrollModifier_GetMatrix (0x35fc20). ----------------------------------------------------

/// `float* UVScrollModifier_GetMatrix(UVScrollModifier* self, float m[4][4])` (0x35fc20):
/// with a zero angle copy the identity matrix at `0x004ff1a0` into `m`; otherwise build the
/// Rodrigues rotation `t*a*a^T + c*I + s*[a]x` from the modifier's axis (re-reading the axis
/// fields between matrix stores, as the original does) and the sine/cosine of its angle; then
/// write the UV translation into the last row and return the whole incoming `m` pointer.
pub fn uv_scroll_modifier_get_matrix(c: &mut Cpu, this: u32, m_full: u64) -> u64 {
    let m = m_full as u32;
    let zero = FpuF32::ZERO;
    let angle = rdf(c, this.wrapping_add(UV_ANGLE));
    if angle.eq_s(zero) {
        let mut q = [0u128; 4];
        for (i, v) in q.iter_mut().enumerate() {
            *v = c.bus.read128(IDENTITY_MATRIX.wrapping_add(0x10 * i as u32));
        }
        for (i, v) in q.iter().enumerate() {
            c.bus.write128(m.wrapping_add(0x10 * i as u32), *v);
        }
    } else {
        let (sin, cos) = sin_cos(angle);
        let one = FpuF32::ONE;
        let ax = rdf(c, this.wrapping_add(UV_AXIS_X));
        let ay = rdf(c, this.wrapping_add(UV_AXIS_Y));
        let az = rdf(c, this.wrapping_add(UV_AXIS_Z));
        let t = one - cos;
        let tx = t * ax;
        let sy = sin * ay;
        let sz = sin * az;
        let m00 = tx * ax + cos;
        let sx_ = sin * ax;
        let ty = t * ay;
        let tz = t * az;
        wrf(c, m, m00);
        let m10 = tx * rdf(c, this.wrapping_add(UV_AXIS_Y)) + sz;
        wrf(c, m.wrapping_add(0x10), m10);
        let az1 = rdf(c, this.wrapping_add(UV_AXIS_Z));
        wrf(c, m.wrapping_add(0x30), zero);
        let m20 = tx * az1 - sy;
        wrf(c, m.wrapping_add(0x20), m20);
        let m01 = ty * rdf(c, this.wrapping_add(UV_AXIS_X)) - sz;
        wrf(c, m.wrapping_add(0x04), m01);
        let m11 = ty * rdf(c, this.wrapping_add(UV_AXIS_Y)) + cos;
        wrf(c, m.wrapping_add(0x14), m11);
        let az2 = rdf(c, this.wrapping_add(UV_AXIS_Z));
        wrf(c, m.wrapping_add(0x34), zero);
        let m21 = ty * az2 + sx_;
        wrf(c, m.wrapping_add(0x24), m21);
        let m02 = tz * rdf(c, this.wrapping_add(UV_AXIS_X)) + sy;
        wrf(c, m.wrapping_add(0x08), m02);
        let m12 = tz * rdf(c, this.wrapping_add(UV_AXIS_Y)) - sx_;
        wrf(c, m.wrapping_add(0x18), m12);
        let az3 = rdf(c, this.wrapping_add(UV_AXIS_Z));
        wrf(c, m.wrapping_add(0x2c), zero);
        let tz_az = tz * az3;
        wrf(c, m.wrapping_add(0x3c), one);
        wrf(c, m.wrapping_add(0x38), zero);
        wrf(c, m.wrapping_add(0x0c), zero);
        let m22 = tz_az + cos;
        wrf(c, m.wrapping_add(0x1c), zero);
        wrf(c, m.wrapping_add(0x28), m22);
    }
    let u = rdf(c, this.wrapping_add(UV_TRANS_U));
    wrf(c, m.wrapping_add(0x30), u);
    let v = rdf(c, this.wrapping_add(UV_TRANS_V));
    wrf(c, m.wrapping_add(0x34), v);
    m_full
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_defer_man_intern_matrix_record(c: &mut Cpu) {
    let ra = c.g[RA][0];
    defer_man_intern_matrix_record(c, arg(c, 0), arg(c, 1));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_defer_man_set_scissor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    defer_man_set_scissor(c, arg(c, 0), arg(c, 1));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_vram_heap_free_unlocked(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vram_heap_free_unlocked(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_vramheap_free_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vramheap_free_all(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_tex_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_man_ctor(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_texman_reset_vram(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = texman_reset_vram(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_tex_man_init_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_man_init_table(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_uv_scroll_modifier_get_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = uv_scroll_modifier_get_matrix(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, v);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0036_45b8,
        a_defer_man_intern_matrix_record,
        "DeferMan_InternMatrixRecord",
    ),
    (0x0036_4b88, a_defer_man_set_scissor, "DeferMan_SetScissor"),
    (
        0x0036_6548,
        a_vram_heap_free_unlocked,
        "VramHeap_FreeUnlocked",
    ),
    (0x0036_6618, a_vramheap_free_all, "VramHeap_FreeAll"),
    (0x0036_6fe8, a_tex_man_ctor, "TexMan_ctor"),
    (0x0036_7078, a_texman_reset_vram, "TexMan_ResetVram"),
    (0x0036_70e0, a_tex_man_init_table, "TexMan_InitTable"),
    (
        0x0035_fc20,
        a_uv_scroll_modifier_get_matrix,
        "UVScrollModifier_GetMatrix",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, V0};

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_4`).
    const GATE: u32 = DATA + 0x2d60;
    const MAGIC: u32 = 0x5e22_0027;

    // Fixture range: DATA + 0x1e0000 .. DATA + 0x270000.
    const BASE: u32 = DATA + 0x1e_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x20;
    const KEY: u32 = BASE + 0x100;
    const MAN: u32 = BASE + 0x1000;
    const NEW_RECORD: u32 = BASE + 0x8000;
    const HEAP: u32 = BASE + 0x4000;
    const NODES: u32 = BASE + 0x9000;
    const TEX: u32 = BASE + 0xa000;
    const UV_SELF: u32 = BASE + 0xc000;
    const UV_MATRIX: u32 = BASE + 0xc200;

    const ENTRY_INTERN: u32 = 0x0036_45b8;
    const ENTRY_SCISSOR: u32 = 0x0036_4b88;
    const ENTRY_FREE_UNLOCKED: u32 = 0x0036_6548;
    const ENTRY_FREE_ALL: u32 = 0x0036_6618;
    const ENTRY_TEX_CTOR: u32 = 0x0036_6fe8;
    const ENTRY_RESET_VRAM: u32 = 0x0036_7078;
    const ENTRY_INIT_TABLE: u32 = 0x0036_70e0;
    const ENTRY_GET_MATRIX: u32 = 0x0035_fc20;

    const CFG_UNWIND_FREE_BLOCK: u32 = 0x00;
    const CFG_UNWIND_INIT_TABLE: u32 = 0x04;
    const CFG_UNWIND_HEAP_FIRST: u32 = 0x08;
    const CFG_UNWIND_HEAP_SECOND: u32 = 0x0c;
    const CFG_UNWIND_FREE_ALL: u32 = 0x10;
    const CFG_UNWIND_MEMSET: u32 = 0x14;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    /// A float whose PS2 `c.eq.s` key differs from `v`'s.
    fn different_float(v: u32) -> u32 {
        let k = FpuF32(v).key();
        for cand in [
            0u32,
            0x3f80_0000,
            0x4000_0000,
            0xbf80_0000,
            0xc000_0000,
            0x7f7f_ffff,
            0xff7f_ffff,
        ] {
            if FpuF32(cand).key() != k {
                return cand;
            }
        }
        0x3f80_0000
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_free_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_free_block),
                ssx3_ee::s12::f_003663d8__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UNWIND_FREE_BLOCK) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_free_all(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_free_all),
                ssx3_ee::s12::f_00366618__generated,
            );
        }
        let mode = c.bus.read32(CFG + CFG_UNWIND_FREE_ALL);
        let a0 = c.g[A0][0] as u32;
        let second = a0 == TEX.wrapping_add(TEX_MAN_HEAP_SMALL);
        let unwind = match mode {
            1 => !second,
            2 => second,
            _ => false,
        };
        c.pc = if unwind {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_init_table(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_init_table),
                ssx3_ee::s12::f_003670e0__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UNWIND_INIT_TABLE) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_heap_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_heap_init),
                ssx3_ee::s12::f_00365e40__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        let second = a0 == TEX.wrapping_add(TEX_MAN_HEAP_LARGE);
        let flag = if second {
            CFG_UNWIND_HEAP_SECOND
        } else {
            CFG_UNWIND_HEAP_FIRST
        };
        if c.bus.read32(CFG + flag) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UNWIND_MEMSET) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_003663D8),
            fake_free_block,
            prev_cell(fake_free_block),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_00366618),
            fake_free_all,
            prev_cell(fake_free_all),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_003670E0),
            fake_init_table,
            prev_cell(fake_init_table),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_00365E40),
            fake_heap_init,
            prev_cell(fake_heap_init),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
            fake_memset,
            prev_cell(fake_memset),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write64(RESULT, 0);
        for i in 0..8u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- DeferMan_InternMatrixRecord. ---------------------------------------------------------
    // Branches: count <= 0 (0, -1, 0x80000000; no search, tail still appends and updates the
    // table header); count > 0 with a full-key match at every index (including the first and
    // last and the middle), matches in each of the four compared groups, early mismatches at
    // each comparison position/group, and no-match append at records[count] with piecewise copy
    // of all 0x180 bytes; +0/-0 key equality and random edge float patterns.

    fn old_intern(c: &mut Cpu) {
        ssx3_ee::s12::f_003645b8__generated(c);
    }

    fn new_intern(c: &mut Cpu) {
        a_defer_man_intern_matrix_record(c);
    }

    #[test]
    fn defer_man_intern_matrix_record_boundary() {
        fakes::boundary_mapped(
            old_intern,
            new_intern,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_INTERN);
                let base = MAN.wrapping_add(MATRIX_BASE);
                let count: i32 = match seed % 7 {
                    0 => 0,
                    1 => -1,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => i32::MIN,
                    _ => 2,
                };
                put32(c, base.wrapping_add(MATRIX_COUNT), count as u32);
                put32(c, base.wrapping_add(MATRIX_RECORD_FOUND), r.next_u32());
                fill(c, &mut r, NEW_RECORD, MATRIX_SIZE / 4);
                // Seed the compared key with edge-case floats (including +-0 and denormals).
                for off in (0xe0..MATRIX_SIZE).step_by(4) {
                    put32(c, NEW_RECORD.wrapping_add(off), r.edge_f32());
                }
                if seed % 5 == 0 {
                    put32(c, NEW_RECORD.wrapping_add(0xe0), 0x8000_0000);
                }
                let recs = count.max(0).min(4) as u32;
                let hit = if count > 0 && seed % 3 != 0 {
                    match seed % 4 {
                        0 => Some(0u32),
                        1 => Some((count as u32) - 1),
                        _ => Some((r.next_u32() % count as u32) as u32),
                    }
                } else {
                    None
                };
                for i in 0..recs {
                    let rec = MAN
                        .wrapping_add(MATRIX_RECORDS)
                        .wrapping_add(i.wrapping_mul(MATRIX_SIZE));
                    fill(c, &mut r, rec, MATRIX_SIZE / 4);
                    if hit == Some(i) || (seed % 5 == 1 && i == 0) {
                        for off in (0xe0..MATRIX_SIZE).step_by(4) {
                            let mut v = rd32(c, NEW_RECORD.wrapping_add(off));
                            if hit == Some(i) && seed % 5 == 0 && off == 0xe0 {
                                v = 0; // +0 compares equal to the new -0 above
                            }
                            put32(c, rec.wrapping_add(off), v);
                        }
                        if hit != Some(i) {
                            let off = 0xe0 + 4 * ((seed / 5 + i) % 40);
                            let v = rd32(c, rec.wrapping_add(off));
                            put32(c, rec.wrapping_add(off), different_float(v));
                        }
                    } else if seed % 4 != 0 {
                        for off in (0xe0..MATRIX_SIZE).step_by(4) {
                            let v = rd32(c, NEW_RECORD.wrapping_add(off));
                            put32(c, rec.wrapping_add(off), v);
                        }
                        let off = 0xe0 + 4 * ((r.next_u32() + i * 7) % 40);
                        let v = rd32(c, rec.wrapping_add(off));
                        put32(c, rec.wrapping_add(off), different_float(v));
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | NEW_RECORD as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DeferMan_SetScissor. ----------------------------------------------------------------
    // Branches: count <= 0 (0 and -1, no search, append at count including the wrapped -1 slot);
    // count > 0 with a match at the first/middle/last key, all four halfword mismatch positions
    // with early compare exit, a full search miss that appends at count, and a key pointer that
    // aliases the table/count while the halfwords are re-read and appended in order.

    fn old_scissor(c: &mut Cpu) {
        ssx3_ee::s12::f_00364b88__generated(c);
    }

    fn new_scissor(c: &mut Cpu) {
        a_defer_man_set_scissor(c);
    }

    #[test]
    fn defer_man_set_scissor_boundary() {
        fakes::boundary_mapped(
            old_scissor,
            new_scissor,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SCISSOR);
                let base = MAN.wrapping_add(MATRIX_BASE);
                let count_addr = base.wrapping_add(SCISSOR_COUNT);
                let keys = base.wrapping_add(SCISSOR_KEYS);
                fill(c, &mut r, base.wrapping_add(0x2e00), 0x100 / 4);
                let k = [
                    (r.next_u32() % 4) as u16,
                    (r.next_u32() % 4) as u16,
                    (r.next_u32() % 4) as u16,
                    (r.next_u32() % 4) as u16,
                ];
                let mismatch = |v: [u16; 4], f: usize| {
                    let mut w = v;
                    w[f] ^= 1;
                    w
                };
                let mode = seed % 8;
                let (count, entries, key): (i32, Vec<[u16; 4]>, u32) = match mode {
                    0 => (0, Vec::new(), KEY),
                    1 => (1, vec![k], KEY),
                    2 => (3, vec![mismatch(k, 0), k, mismatch(k, 3)], KEY),
                    3 => (2, vec![mismatch(k, 1), mismatch(k, 2)], KEY),
                    4 => (1, vec![mismatch(k, 3)], KEY),
                    5 => (-1, Vec::new(), KEY),
                    6 => (2, vec![mismatch(k, 0), k], KEY),
                    _ => (2, vec![mismatch(k, 2), mismatch(k, 0)], count_addr),
                };
                if key == KEY {
                    for (i, x) in k.iter().enumerate() {
                        c.bus.write16(KEY + 2 * i as u32, *x);
                    }
                } else {
                    // Set the count field and the bytes it is read with as the aliased key.
                    put32(c, count_addr, 0);
                }
                for (i, e) in entries.iter().enumerate() {
                    for (j, x) in e.iter().enumerate() {
                        c.bus.write16(keys + 8 * i as u32 + 2 * j as u32, *x);
                    }
                }
                if mode != 7 {
                    put32(c, count_addr, count as u32);
                }
                put32(c, base.wrapping_add(SCISSOR_FOUND), r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | key as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VramHeap_FreeUnlocked / VramHeap_FreeAll. -------------------------------------------
    // Branches: negative head (no walk, -1 and 0x80000000); positive head with a leaf link;
    // non-leaf next whose flags bit 0 is set (stop immediately) or clear (inner walk over a run
    // of free links to another link or the end); header bit patterns 0..3 including high bits
    // and all three call/skip cases (FreeUnlocked: call only on bit0=1/bit1=0; FreeAll: call on
    // bit0=1, clearing bit1 in RAM when set); incoming a0 high garbage forwarded whole and the
    // sign-extended index in a1; some seeds unwind in the gated FreeBlock fake.

    fn build_links(c: &mut Cpu, r: &mut Rng, seed: u32, heap: u32, nodes: u32) {
        let n = 2 + (seed % 5) as u32;
        fill(c, r, nodes, (6 * LINK_STRIDE) / 4 + 4);
        for i in 0..n {
            let node = nodes.wrapping_add(i * LINK_STRIDE);
            let flags = match seed % 5 {
                0 => (r.next_u32() & !3) | 0,
                1 => (r.next_u32() & !3) | 3,
                2 => (r.next_u32() & !3) | [1u32, 0, 0, 2, 1, 3][(i % 6) as usize],
                3 => (r.next_u32() & !3) | [1u32, 0, 3, 0, 1, 2][(i % 6) as usize],
                _ => (r.next_u32() & !3) | ((i + seed) % 4),
            };
            put32(c, node, flags);
            let skip_last = seed % 4 == 3 && n >= 2 && i + 1 == n - 1;
            let next = if i + 1 < n && !skip_last {
                i + 1
            } else {
                0xffff_ffff
            };
            put32(c, node.wrapping_add(LINK_NEXT), next);
        }
        let head: i32 = match seed % 7 {
            0 => -1,
            1 => i32::MIN,
            _ => ((seed / 2) % n) as i32,
        };
        put32(c, heap.wrapping_add(HEAP_HEAD), head as u32);
        put32(c, heap.wrapping_add(HEAP_NODES), nodes);
    }

    fn old_free_unlocked(c: &mut Cpu) {
        ssx3_ee::s12::f_00366548__generated(c);
    }

    fn new_free_unlocked(c: &mut Cpu) {
        a_vram_heap_free_unlocked(c);
    }

    #[test]
    fn vram_heap_free_unlocked_boundary() {
        fakes::boundary(old_free_unlocked, new_free_unlocked, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FREE_UNLOCKED);
            put32(c, CFG + CFG_UNWIND_FREE_BLOCK, (seed % 11 == 0) as u32);
            build_links(c, &mut r, seed, HEAP, NODES);
            c.g[A0][0] = high_bits(&mut r, seed) | HEAP as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    fn old_free_all(c: &mut Cpu) {
        ssx3_ee::s12::f_00366618__generated(c);
    }

    fn new_free_all(c: &mut Cpu) {
        a_vramheap_free_all(c);
    }

    #[test]
    fn vramheap_free_all_boundary() {
        fakes::boundary(old_free_all, new_free_all, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FREE_ALL);
            put32(c, CFG + CFG_UNWIND_FREE_BLOCK, (seed % 13 == 0) as u32);
            build_links(c, &mut r, seed, HEAP, NODES);
            c.g[A0][0] = high_bits(&mut r, seed) | HEAP as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- TexMan_ctor. ------------------------------------------------------------------------
    // Branches/straight-line: InitTable (a0 forwarded whole, unwinds on some seeds), the two
    // -1 entry stores, the ResetVram E store, both VramHeap_Init calls with their exact whole
    // lanes (a0 sign-extended low word, a1=0, a2 size, a3=owner) and unwind at the first or
    // second heap init. High garbage in the incoming self is forwarded whole to InitTable and
    // discarded by the sign-extended address lanes after it.

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s12::f_00366fe8__generated(c);
    }

    fn new_ctor(c: &mut Cpu) {
        a_tex_man_ctor(c);
    }

    #[test]
    fn tex_man_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_TEX_CTOR);
            put32(c, CFG + CFG_UNWIND_INIT_TABLE, (seed % 13 == 0) as u32);
            put32(c, CFG + CFG_UNWIND_HEAP_FIRST, (seed % 11 == 1) as u32);
            put32(c, CFG + CFG_UNWIND_HEAP_SECOND, (seed % 17 == 2) as u32);
            fill(c, &mut r, TEX + 0x1f00, 0x60 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | TEX as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- TexMan_ResetVram. -------------------------------------------------------------------
    // Branches: straight-line; both VramHeap_FreeAll calls (large heap at +0x4350 first, small
    // at +0x1f60 second) with sign-extended a0 lanes, the three -1 stores, and unwind at the
    // first or second call in the gated FreeAll fake.

    fn old_reset_vram(c: &mut Cpu) {
        ssx3_ee::s12::f_00367078__generated(c);
    }

    fn new_reset_vram(c: &mut Cpu) {
        a_texman_reset_vram(c);
    }

    #[test]
    fn texman_reset_vram_boundary() {
        fakes::boundary(old_reset_vram, new_reset_vram, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_RESET_VRAM);
            let mode = match seed % 11 {
                0 => 1,
                1 => 2,
                _ => 0,
            };
            put32(c, CFG + CFG_UNWIND_FREE_ALL, mode);
            fill(c, &mut r, TEX + 0x1f00, 0x60 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | TEX as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- TexMan_InitTable. -------------------------------------------------------------------
    // Branches: straight-line except the 499-entry loop (always runs with its full count);
    // header and count zero stores, the EA_MemSet call with exact lanes (self+8, 0, 0x1f40)
    // including unwind on some seeds, the free-list head store and every linked entry with the
    // list pointer re-read each iteration. High garbage in incoming a0 is ignored.

    fn old_init_table(c: &mut Cpu) {
        ssx3_ee::s12::f_003670e0__generated(c);
    }

    fn new_init_table(c: &mut Cpu) {
        a_tex_man_init_table(c);
    }

    #[test]
    fn tex_man_init_table_boundary() {
        fakes::boundary(old_init_table, new_init_table, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_INIT_TABLE);
            put32(c, CFG + CFG_UNWIND_MEMSET, (seed % 9 == 0) as u32);
            fill(c, &mut r, TEX, 0x1f60 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | TEX as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- UVScrollModifier_GetMatrix. ---------------------------------------------------------
    // Branches: angle zero and -0 (identity quadword copy from 0x4ff1a0); nonzero angles through
    // the folded Math_SinCos core (the old Math_SinCos call is dropped from the call log) with
    // edge-case axis, translation and matrix values; the original's axis re-reads between the
    // stores; `m` overlapping the modifier (axis/first words/self) and whole-pointer return
    // including high garbage. The old generated Math_SinCos reads its `.lit4` constants from
    // GP-relative RAM, written here to the real values.

    fn old_get_matrix(c: &mut Cpu) {
        ssx3_ee::s12::f_0035fc20__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_get_matrix(c: &mut Cpu) {
        a_uv_scroll_modifier_get_matrix(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == 0x0031_be50 {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn uv_scroll_modifier_get_matrix_boundary() {
        fakes::boundary_mapped(
            old_get_matrix,
            new_get_matrix,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_MATRIX);
                c.g[GP][0] = sx(GAME_GP);
                put32(c, GAME_GP - 0x2ec0, 0x3f22_f983);
                put32(c, GAME_GP - 0x2ebc, 0x3fc9_0fdb);
                put32(c, GAME_GP - 0x2eb8, 0x3638_ef1f);
                put32(c, GAME_GP - 0x2eb4, 0xb950_0d03);
                put32(c, GAME_GP - 0x2eb0, 0x3c08_8889);
                put32(c, GAME_GP - 0x2eac, 0xbe2a_aaab);
                let ident = [
                    0x3f80_0000,
                    0,
                    0,
                    0,
                    0,
                    0x3f80_0000,
                    0,
                    0,
                    0,
                    0,
                    0x3f80_0000,
                    0,
                    0,
                    0,
                    0,
                    0x3f80_0000,
                ];
                for (i, w) in ident.iter().enumerate() {
                    put32(c, IDENTITY_MATRIX + 4 * i as u32, *w);
                }
                fill(c, &mut r, UV_SELF, 0x40 / 4);
                let angle = match seed % 5 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => r.f32(6.3),
                    3 => r.f32(1.0),
                    _ => r.edge_f32(),
                };
                put32(c, UV_SELF + UV_ANGLE, angle);
                for off in [UV_AXIS_X, UV_AXIS_Y, UV_AXIS_Z, UV_TRANS_U, UV_TRANS_V] {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(2.0)
                    };
                    put32(c, UV_SELF + off, v);
                }
                fill(c, &mut r, UV_MATRIX, 0x40 / 4);
                let m = match seed % 7 {
                    0 => UV_SELF + UV_ANGLE,
                    1 => UV_SELF + UV_TRANS_U,
                    2 => UV_SELF,
                    _ => UV_MATRIX,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | UV_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | m as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            drop_sin_cos,
            &[],
        );
    }
}
