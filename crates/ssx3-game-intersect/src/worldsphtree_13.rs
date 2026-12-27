//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-13`): `Cell_GatherType2Recursive(flag, ctx, ctx2, box, node,
//! cell)`, the box walk that gathers the type-2 item lists of a cell tree (the C++
//! `nash_privy_QueryHelper_helpX2` with its inlined `collect_331450`).
//!
//! The walk appends the node's type-2 list to the collector `ctx`, then looks at the eight child
//! slots of the node in the Gray-code order of the old body: a child whose half-cells all overlap
//! the box is gathered whole when the box contains all three half-cells (its list goes to
//! `ctx2`, then each of its eight grandchildren goes to `Cell_GatherType2Subtree` with `ctx2`),
//! and is walked with this function otherwise (the sub-cell `{ level - 1, 2x + hx, 2y + hy,
//! 2z + hz }` in a four-word frame buffer, `t0` the child, `t1` the buffer).
//!
//! The nodes, the item lists, the collectors (`{ list, &count }`), the cell and the box stay in
//! guest RAM where the register-level code still reads them, through the named offsets below.
//! The two callees are register level and are called by address with the whole registers the old
//! body set (`call_raw`); the buffer the recursion reads its cell from is a real frame of the old
//! body's size, so the address handed out is the old body's (`sp - 0xe0`).
//!
//! What the old body observes and this body keeps, in the same order: the node's list head is
//! read first and the collector's list and count pointers are read again for every item (`[ctx +
//! 4]`, `[ctx]`, the count, the two stores, then the item's `next`), so a list that appends over
//! the cell, the box, the collector or a child slot shows in what is read after it; the cell and
//! the box are read after that loop; each child pointer is read right before the child is
//! handled (after the previous child's calls), the child's list head after them, and each
//! grandchild pointer after the previous grandchild's call. The half-cell bounds are `FpuF32`
//! (`cvt.s.w`, `sub.s`/`add.s` with the `0.2` margin, `mul.s` with `2^(level - 1 + ...)` made
//! from the level's bits, `c.lt.s` by the FPU's total order). The four registers `a0..a3` and
//! the whole `a1`/`a2` handed to the callees are kept 64-bit (they are forwarded unchanged;
//! memory is addressed by their low words); `t0` and `t1` are addresses.
//!
//! What the callees consume (so what is not set): `Cell_GatherType2Subtree` (`0x340b18`, typed in
//! `worldsphtree_23`) reads `a0` and `a1` only (it writes `a2` before it reads it, uses no `t`
//! register and no float; its `a2` is 0 and `a3` the box, as the old body leaves them); the
//! recursion reads `a0..a3`, `t0` and `t1` (its `f12`/`f13` are set before they are read), so no
//! `t2`/`t3` is set for them. The old body leaves the x axis's `lo1` bound and the box's x
//! minimum in `f12`/`f13` at every call (nothing after the x arithmetic writes them), the call
//! journal compares them, and they are set once before the children, so what a callee leaves
//! there stays as in the old body; no other float is set. The `.lit4` margin words
//! (`gp - 0x2d40 ..= gp - 0x2d2c`, six copies) are all `0.2f` in the image: the constant is
//! embedded.
//!
//! Not reproduced on purpose: cycle charges, the old 0xe0-byte frame's saved registers and flag
//! slots (the flags are Rust values), the FPU registers `f0..f16` other than `f12`/`f13` and the
//! condition flag left behind, `HI`/`LO`, the argument registers the callees
//! do not read, the loops' event checks and the `v0` the old body leaves (the function is
//! void). No kernel service is used.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::read_cell;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `Cell_GatherType2Recursive(flag, ctx, ctx2, box, t0 = node, t1 = cell)`: this function, for
/// each partly covered child.
const GATHER_RECURSIVE: u32 = 0x0033_9598;
/// `Cell_GatherType2Subtree(grandchild, ctx2)`.
const GATHER_SUBTREE: u32 = 0x0034_0b18;

// --- Guest layouts. ---------------------------------------------------------------------------

/// A node: eight child pointers from `+0` (the slots are visited in the order of `CHILDREN`),
/// and the head of the type-2 item list (a linked list, `next` is the first word of an item).
#[cfg(test)]
const NODE_TYPE2: u32 = 0x28;
/// A child node has eight grandchild pointers, from `+0`.
const GRANDCHILDREN: u32 = 8;
/// A collector: the list pointer and the pointer to its count.
const COLLECTOR_LIST: u32 = 0x00;
const COLLECTOR_COUNT: u32 = 0x04;
/// A cell: the level and the three grid coordinates.
const CELL_LEVEL: u32 = 0x00;
const CELL_X: u32 = 0x04;
const CELL_Y: u32 = 0x08;
const CELL_Z: u32 = 0x0c;
/// The box: the minimum and the maximum corner (three floats each, 16 bytes apart).
const BOX_MIN: u32 = 0x00;
const BOX_MAX: u32 = 0x10;
/// A cell of this level is not walked (only its node's list is gathered).
const LEAF_LEVEL: u32 = 0x0b;
/// The margin the half-cells are widened by (`0.2f`, the six `.lit4` words at `gp - 0x2d40`).
const MARGIN: FpuF32 = FpuF32(0x3e4c_cccd);
/// The old body's frame; its first four words hold the sub-cell of a recursion.
const FRAME: u32 = 0xe0;

/// The child slots in the order the old body visits them, each with the half (0 or 1) of the
/// cell along x, y and z it covers: one coordinate flips per step.
const CHILDREN: [(u32, [u32; 3]); 8] = [
    (0x00, [0, 0, 0]),
    (0x04, [0, 0, 1]),
    (0x0c, [0, 1, 1]),
    (0x08, [0, 1, 0]),
    (0x18, [1, 1, 0]),
    (0x1c, [1, 1, 1]),
    (0x14, [1, 0, 1]),
    (0x10, [1, 0, 0]),
];

// --- Helpers. -------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn plus(a: u32, o: u32) -> u32 {
    a.wrapping_add(o)
}

/// Call the guest function at `f` with the argument registers as given (doublewords the old body
/// hands on unchanged).
fn call_raw(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<()> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame); `sp` is put
/// back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- Gathering. -------------------------------------------------------------------------------

/// Append the list from `head` to the collector `ctx`: the collector's list and count pointers
/// and the count are read again for every item (the stores can change them), then the item's
/// `next`. All 32-bit.
fn append_list(c: &mut Cpu, head: u32, ctx: u32) {
    let mut item = head;
    while item != 0 {
        let count_at = rd32(c, plus(ctx, COLLECTOR_COUNT));
        let list = rd32(c, plus(ctx, COLLECTOR_LIST));
        let n = rd32(c, count_at);
        wr32(c, plus(list, n << 2), item);
        wr32(c, count_at, n.wrapping_add(1));
        item = rd32(c, item);
    }
}

/// A child the box contains: its list to `ctx2`, then each grandchild (read after the list and
/// after the previous grandchild's call) to `Cell_GatherType2Subtree` with `ctx2` whole. The
/// callee takes two arguments; `a2` is 0 (the end of the list loop) and `a3` stays the box, as
/// in the old body.
fn gather_whole(c: &mut Cpu, child: u32, ctx2: u64, bx: u64) -> R<()> {
    let head = read_cell(c, child, |n| n.lists[2]);
    append_list(c, head, ctx2 as u32);
    for k in 0..GRANDCHILDREN {
        let grand = read_cell(c, child, |n| n.children[k as usize]);
        if grand != 0 {
            call_raw(c, GATHER_SUBTREE, [sx(grand), ctx2, 0, bx])?;
        }
    }
    Ok(())
}

/// The bounds of the two halves of one axis of a cell (`s` is twice the coordinate): the low and
/// the high bound of half 0, then of half 1, each widened by the margin and scaled by `size`.
fn bounds(size: FpuF32, s: u32) -> [FpuF32; 4] {
    let at = |d: u32| FpuF32::from_i32(s.wrapping_add(d) as i32);
    [
        (at(0) - MARGIN) * size,
        (at(1) + MARGIN) * size,
        (at(1) - MARGIN) * size,
        (at(2) + MARGIN) * size,
    ]
}

/// What the box does along one axis of the cell: for each half, whether they overlap and whether
/// the box contains the half (its minimum below the half's low bound, its maximum above the high
/// one). `lo1` and `min` are what the old body's FPU leaves in `f12` and `f13` after the x axis.
#[derive(Clone, Copy)]
struct Axis {
    s: u32,
    lo1: FpuF32,
    min: FpuF32,
    overlap: [bool; 2],
    contained: [bool; 2],
}

impl Axis {
    fn new(c: &mut Cpu, size: FpuF32, coord: u32, box_at: u32, axis: u32) -> Axis {
        let s = coord << 1;
        let [lo0, hi0, lo1, hi1] = bounds(size, s);
        let min = FpuF32(rd32(c, plus(box_at, BOX_MIN + axis)));
        let max = FpuF32(rd32(c, plus(box_at, BOX_MAX + axis)));
        Axis {
            s,
            lo1,
            min,
            overlap: [min.lt(hi0) && lo0.lt(max), min.lt(hi1) && lo1.lt(max)],
            contained: [min.lt(lo0) && hi0.lt(max), min.lt(lo1) && hi1.lt(max)],
        }
    }

    fn overlaps(&self) -> bool {
        self.overlap[0] || self.overlap[1]
    }
}

/// `Cell_GatherType2Recursive`.
pub fn cell_gather_type2_recursive(
    c: &mut Cpu,
    flag: u64,
    ctx: u64,
    ctx2: u64,
    bx: u64,
    node: u32,
    cell: u32,
) -> R<()> {
    let head = read_cell(c, node, |n| n.lists[2]);
    append_list(c, head, ctx as u32);
    let level = rd32(c, plus(cell, CELL_LEVEL));
    if level == LEAF_LEVEL {
        return Ok(());
    }
    let size = FpuF32(level.wrapping_add(0x7e) << 23);
    let box_at = bx as u32;
    let axis = |c: &mut Cpu, field: u32, box_off: u32| {
        let coord = rd32(c, plus(cell, field));
        Axis::new(c, size, coord, box_at, box_off)
    };
    let x = axis(c, CELL_X, 0);
    if !x.overlaps() {
        return Ok(());
    }
    let y = axis(c, CELL_Y, 4);
    if !y.overlaps() {
        return Ok(());
    }
    let z = axis(c, CELL_Z, 8);
    if !z.overlaps() {
        return Ok(());
    }
    // The callees see what the x arithmetic leaves in `f12`/`f13` (the journal of the calls
    // compares them); they are not set again, so what a callee leaves stays.
    c.f[12] = x.lo1.0;
    c.f[13] = x.min.0;
    framed(c, FRAME, |c, buf| {
        for (slot, [hx, hy, hz]) in CHILDREN {
            let child = read_cell(c, node, |n| n.children[(slot / 4) as usize]);
            let (hx, hy, hz) = (hx as usize, hy as usize, hz as usize);
            if child == 0 || !(x.overlap[hx] && y.overlap[hy] && z.overlap[hz]) {
                continue;
            }
            if x.contained[hx] && y.contained[hy] && z.contained[hz] {
                gather_whole(c, child, ctx2, bx)?;
            } else {
                wr32(c, buf, level.wrapping_sub(1));
                wr32(c, plus(buf, 4), x.s.wrapping_add(hx as u32));
                wr32(c, plus(buf, 8), y.s.wrapping_add(hy as u32));
                wr32(c, plus(buf, 12), z.s.wrapping_add(hz as u32));
                c.g[T0][0] = sx(child);
                c.g[T1][0] = sx(buf);
                call_raw(c, GATHER_RECURSIVE, [flag, ctx, ctx2, bx])?;
            }
        }
        Ok(())
    })
}

// --- The override-table adapter. ---------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_cell_gather_type2_recursive(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_gather_type2_recursive(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    GATHER_RECURSIVE,
    a_cell_gather_type2_recursive,
    "Cell_GatherType2Recursive",
)];

// --- Tests. ----------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};

    const SEEDS: u32 = 300;
    const ENTRY: u32 = GATHER_RECURSIVE;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8140;
    const MAGIC: u32 = 0x5e0a_0014;

    /// The call counter, the call index at which a fake unwinds (`u32::MAX`: none), the callback
    /// bits and the "a fake unwound" flag; then the fakes' log: one 0x80-byte slot per call (a
    /// tag at +0x00, the registers the callee takes, whole, from +0x08 (`a0..a3`, `t0`, `t1`),
    /// the four words at `t1` at +0x38 (recursion only), and the words of the two collectors at
    /// +0x48 and +0x54: list, count pointer, the count when the pointer is a fixture count).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const MASK: u32 = DATA + 0x10008;
    const UNWOUND: u32 = DATA + 0x1000c;
    const LOG: u32 = DATA + 0x10100;
    const SLOT: u32 = 0x80;
    const SLOTS: u32 = 128;
    const REGS: u32 = 0x08;
    const CELL_COPY: u32 = 0x38;
    const CTX_COPY: u32 = 0x48;
    const CTX2_COPY: u32 = 0x54;
    const TAG_SUBTREE: u64 = 1;
    const TAG_RECURSIVE: u64 = 2;

    /// The callback bits: the callees change the child slot, or the list head of the next child
    /// (read after the previous child's calls); the subtree callee changes the grandchild
    /// pointer after its own (read after its call).
    const M_CHILD: u32 = 0x1;
    const M_LIST: u32 = 0x2;
    const M_GRAND: u32 = 0x4;
    const M_ALL: u32 = 0x7;

    /// The child slots in the old body's order (the fixture puts child `j` at `ORDER[j]`).
    const ORDER: [u32; 8] = [0x00, 0x04, 0x0c, 0x08, 0x18, 0x1c, 0x14, 0x10];

    /// Fixture data (all 4-aligned, in `DATA + 0x20000 ..`): the node, its eight children (0x40
    /// bytes each), the node the callbacks swap in, the grandchildren (values only: the fakes
    /// never read through them), the item lists (0x40 bytes per item), the collectors and their
    /// counts, the box, the cell and the two arrays the collectors fill.
    const ROOT: u32 = DATA + 0x20000;
    const NODE: u32 = 0x40;
    const CHILD: u32 = DATA + 0x20100;
    const ALT_CHILD: u32 = DATA + 0x20400;
    const GRAND: u32 = DATA + 0x20800;
    const ALT_GRAND: u32 = DATA + 0x21800;
    const ROOT_ITEMS: u32 = DATA + 0x22000;
    const CHILD_ITEMS: u32 = DATA + 0x22100;
    const ALT_ITEMS: u32 = DATA + 0x22a00;
    const ALT_CHILD_ITEMS: u32 = DATA + 0x22b00;
    const CTX: u32 = DATA + 0x23100;
    const CTX2: u32 = DATA + 0x23200;
    const COUNT1: u32 = DATA + 0x23300;
    const COUNT2: u32 = DATA + 0x23304;
    const BOX: u32 = DATA + 0x23420;
    const CELL: u32 = DATA + 0x23520;
    const ARR1: u32 = DATA + 0x24000;
    const ARR2: u32 = DATA + 0x24400;

    /// Levels (the realistic ones twice, then the strange: the exponent of `2^(level - 1 + ...)`
    /// overflowing, zero or negative), coordinates, and the kinds of box along an axis.
    const LEVELS: [u32; 15] = [
        0xa,
        9,
        5,
        0,
        1,
        0xa,
        9,
        5,
        0,
        1,
        0x81,
        0x82,
        0x100,
        0xffff_ff82,
        0xffff_ffff,
    ];
    const COORDS: [u32; 9] = [
        0,
        1,
        0xffff_ffff,
        2,
        3,
        0x7fff_ffff,
        0x8000_0000,
        0x4000_0000,
        0xffff_fff0,
    ];
    const KINDS: [u32; 6] = [0, 3, 3, 1, 3, 2];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn get32(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    /// A 64-bit word in guest RAM (little endian).
    fn put64(c: &mut Cpu, at: u32, v: u64) {
        put32(c, at, v as u32);
        put32(c, at + 4, (v >> 32) as u32);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn slot_of(n: u32) -> u32 {
        LOG + SLOT * (n % SLOTS)
    }

    /// The words of a collector, for the log.
    fn snapshot(c: &mut Cpu, at: u32, ctx: u32) {
        let list = get32(c, ctx);
        let counter = get32(c, ctx + 4);
        let count = if counter == COUNT1 || counter == COUNT2 {
            get32(c, counter)
        } else {
            0
        };
        put32(c, at, list);
        put32(c, at + 4, counter);
        put32(c, at + 8, count);
    }

    /// Count the call and log the tag, the registers the callee takes (whole) and both
    /// collectors; the slot's address, or `None` when this call is the scripted unwind (`pc` is
    /// set to the unwind address and the flag is raised).
    fn enter(c: &mut Cpu, tag: u64, regs: &[usize]) -> Option<u32> {
        let n = get32(c, COUNTER);
        put32(c, COUNTER, n + 1);
        let at = slot_of(n);
        put64(c, at, tag);
        for (i, &reg) in regs.iter().enumerate() {
            let v = c.g[reg][0];
            put64(c, at + REGS + 8 * i as u32, v);
        }
        snapshot(c, at + CTX_COPY, CTX);
        snapshot(c, at + CTX2_COPY, CTX2);
        if n == get32(c, UNWIND_AT) {
            put32(c, UNWOUND, 1);
            c.pc = 0xdead_0000 | (n << 4);
            return None;
        }
        Some(at)
    }

    /// Return to the caller with a junk `v0` (both functions are void).
    fn leave(c: &mut Cpu) {
        c.g[V0][0] = 0x5eed_0000_dead_beef;
        c.pc = c.g[RA][0] as u32;
    }

    /// What a gather callee does to its collector: append the item, through the collector's own
    /// words, while the list is inside the fixture arrays and the count is a fixture count (an
    /// aliased collector is left to the bodies' own appends).
    fn hit(c: &mut Cpu, collector: u32, item: u32) {
        let list = get32(c, collector);
        let counter = get32(c, collector + 4);
        if counter != COUNT1 && counter != COUNT2 {
            return;
        }
        let n = get32(c, counter);
        let at = list.wrapping_add(n.wrapping_mul(4));
        if n < 0x200 && (ARR1..ARR1 + 0x800).contains(&at) {
            put32(c, at, item);
            put32(c, counter, n + 1);
        }
    }

    /// Toggle the word at `at` between none and `alt`.
    fn toggle(c: &mut Cpu, at: u32, alt: u32) {
        let cur = get32(c, at);
        put32(c, at, if cur == 0 { alt } else { 0 });
    }

    /// The index of the root child `node` is (the first slot that holds it).
    fn root_index(c: &mut Cpu, node: u32) -> Option<usize> {
        (0..8).find(|&j| get32(c, ROOT + ORDER[j]) == node)
    }

    /// The root child and the grandchild slot that hold `grand`.
    fn locate_grand(c: &mut Cpu, grand: u32) -> Option<(usize, u32)> {
        for (j, slot) in ORDER.into_iter().enumerate() {
            let child = get32(c, ROOT + slot);
            if child == 0 {
                continue;
            }
            for k in 0..8 {
                if get32(c, child.wrapping_add(4 * k)) == grand {
                    return Some((j, k));
                }
            }
        }
        None
    }

    /// What a callee does to the child after root child `j` (the old body reads its slot and its
    /// list head after the calls on `j`): its slot, its list head.
    fn next_child(c: &mut Cpu, j: usize, mask: u32) {
        if j + 1 >= 8 {
            return;
        }
        let slot = ROOT + ORDER[j + 1];
        if mask & M_LIST != 0 {
            let next = get32(c, slot);
            if next != 0 {
                toggle(c, next.wrapping_add(NODE_TYPE2), ALT_ITEMS);
            }
        }
        if mask & M_CHILD != 0 {
            toggle(c, slot, ALT_CHILD);
        }
    }

    /// `Cell_GatherType2Subtree(grandchild, ctx2)`: adds the grandchild as a hit; by the bits it
    /// changes the grandchild pointer after its own and what follows the current root child.
    fn do_subtree(c: &mut Cpu) {
        if enter(c, TAG_SUBTREE, &[A0, A1]).is_none() {
            return;
        }
        let (grand, ctx2) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        hit(c, ctx2, grand);
        let mask = get32(c, MASK);
        if let Some((j, k)) = locate_grand(c, grand) {
            if mask & M_GRAND != 0 && k + 1 < 8 {
                let child = get32(c, ROOT + ORDER[j]);
                toggle(c, child.wrapping_add(4 * (k + 1)), ALT_GRAND);
            }
            next_child(c, j, mask);
        }
        leave(c);
    }

    /// `Cell_GatherType2Recursive(flag, ctx, ctx2, box, node, cell)`: all six registers whole and
    /// the four words of the cell buffer; adds the node as a hit.
    fn do_recursive(c: &mut Cpu) {
        let Some(at) = enter(c, TAG_RECURSIVE, &[A0, A1, A2, A3, T0, T1]) else {
            return;
        };
        let (ctx, node, cell) = (c.g[A1][0] as u32, c.g[T0][0] as u32, c.g[T1][0] as u32);
        for i in 0..4 {
            let w = get32(c, cell.wrapping_add(4 * i));
            put32(c, at + CELL_COPY + 4 * i, w);
        }
        hit(c, ctx, node);
        let mask = get32(c, MASK);
        if let Some(j) = root_index(c, node) {
            next_child(c, j, mask);
        }
        leave(c);
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body(c)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        gate_recursive do_recursive s11 OVERRIDE_00339598 f_00339598__generated;
        gate_subtree do_subtree s11 OVERRIDE_00340B18 f_00340b18__generated;
    }

    // --- The fixture. --------------------------------------------------------------------------

    /// What a test varies: the registers with random upper halves, the callbacks that may run
    /// (bits), the collectors, the cell and the box aliased with what the walk reads, and the
    /// callee unwinding at a call.
    #[derive(Clone, Copy)]
    struct Opts {
        wide: bool,
        mask: u32,
        alias: bool,
        unwind: bool,
    }

    const BASIC: Opts = Opts {
        wide: false,
        mask: 0,
        alias: false,
        unwind: false,
    };

    /// A register for the value `v` whose upper half is not the sign extension (the old body
    /// addresses memory by the low word; the callees get the whole registers).
    fn reg(wide: bool, r: &mut Rng, v: u32) -> u64 {
        if wide {
            (((r.next_u32() | 1) as u64) << 32) | v as u64
        } else {
            sx(v)
        }
    }

    /// A linked list of `n` items (`next` first, 0x40 bytes each, the word at `+0x28` zero) from
    /// `base`; its head.
    fn list(c: &mut Cpu, r: &mut Rng, base: u32, n: u32) -> u32 {
        for m in 0..n {
            let at = base + NODE * m;
            fill(c, r, at, 0x10);
            put32(c, at, if m + 1 < n { at + NODE } else { 0 });
            put32(c, at + NODE_TYPE2, 0);
        }
        if n == 0 { 0 } else { base }
    }

    /// The minimum and maximum of the box along an axis of the cell (bits): 0 independent values
    /// around the half-cell bounds, 1 the box contains everything, 2 it misses the cell, 3 a
    /// minimum near a low bound and a maximum near a high one (one ulp either way).
    fn axis_box(r: &mut Rng, size: FpuF32, coord: u32, kind: u32) -> (u32, u32) {
        let b = bounds(size, coord << 1);
        let near = |r: &mut Rng, v: FpuF32| v.0.wrapping_add(pick(r, &[0, 1, u32::MAX]));
        let huge = 1e30f32.to_bits();
        match kind {
            1 => (huge | 0x8000_0000, huge),
            2 => {
                let v = if r.next_u32() % 2 == 0 {
                    huge
                } else {
                    huge | 0x8000_0000
                };
                (v, v)
            }
            3 => {
                let half = 2 * (r.next_u32() as usize % 2);
                let (lo, hi) = (b[half], b[half + 1]);
                (near(r, lo), near(r, hi))
            }
            _ => {
                if r.next_u32() % 4 == 0 {
                    (r.edge_f32(), r.edge_f32())
                } else {
                    let (i, j) = (r.next_u32() as usize % 4, r.next_u32() as usize % 4);
                    (near(r, b[i]), near(r, b[j]))
                }
            }
        }
    }

    /// The aliased collector of an alias seed: the word the first appended item lands on (the
    /// list pointer is placed so), the length of the list (so it stops where the appends cannot
    /// reach a list link or a pointer the walk follows), and whether it is the collector of the
    /// children (`ctx2`) rather than the node's (`ctx`). Targets: the collector's own words, the
    /// cell, the box and the child slots (`ctx`); the collector's own words, the grandchild
    /// pointers of the first child and the later child slots (`ctx2`).
    fn alias_case(r: &mut Rng, case: u32) -> (u32, u32, bool) {
        const CELL_WORDS: [u32; 4] = [0, 4, 8, 0xc];
        const BOX_WORDS: [u32; 6] = [0, 4, 8, 0x10, 0x14, 0x18];
        let len = 1 + r.next_u32() % 3;
        match case {
            0 => (CTX, 2 + len % 2, false),
            1 => (CTX + 4, 1, false),
            2..=5 => (CELL + CELL_WORDS[case as usize - 2], len, false),
            6..=11 => (BOX + BOX_WORDS[case as usize - 6], len, false),
            12..=19 => (ROOT + 4 * (case - 12), len, false),
            20 => (CTX2, 2 + len % 2, true),
            21 => (CTX2 + 4, 1, true),
            22..=29 => (CHILD + 4 * (case - 22), len, true),
            _ => (ROOT + 4 * (case - 29), len, true),
        }
    }

    const ALIAS_CASES: u32 = 37;

    /// The machine of the fixture: the cell (level, coordinates), the box around its half-cell
    /// bounds, the node with its eight children (some null, some with null grandchildren, lists
    /// of none to three items), both collectors with a start count, the callbacks, the margin
    /// constants and the registers.
    fn setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = ENTRY;
        arm(c);
        put_words(c, GAME_GP - 0x2d40, &[0x3e4c_cccd; 6]);
        put32(c, COUNTER, 0);
        put32(c, UNWOUND, 0);
        let unwind_at = if o.unwind {
            r.next_u32() % 12
        } else {
            u32::MAX
        };
        put32(c, UNWIND_AT, unwind_at);
        let mask = if o.mask == 0 {
            0
        } else {
            r.next_u32() & o.mask
        };
        put32(c, MASK, mask);

        let alias = o.alias.then(|| alias_case(&mut r, seed % ALIAS_CASES));
        let ctx2_alias = matches!(alias, Some((_, _, true)));

        let level = if ctx2_alias {
            0xa
        } else if r.next_u32() % 8 == 0 {
            LEAF_LEVEL
        } else {
            pick(&mut r, &LEVELS)
        };
        let mut coords = [0u32; 3];
        for v in &mut coords {
            *v = if r.next_u32() % 4 == 0 {
                r.next_u32()
            } else {
                pick(&mut r, &COORDS)
            };
        }
        put32(c, CELL, level);
        for (i, v) in coords.into_iter().enumerate() {
            put32(c, CELL + 4 + 4 * i as u32, v);
        }
        put32(c, CELL + 0x10, r.next_u32());

        let size = FpuF32(level.wrapping_add(0x7e) << 23);
        let mode = if ctx2_alias { 0 } else { r.next_u32() % 8 };
        let kinds: [u32; 3] = match mode {
            0 => [1, 1, 1],
            1 => [2, 3, 3],
            2 => [3, 2, 3],
            3 => [3, 3, 2],
            4 => [1, 1, 3],
            _ => [
                pick(&mut r, &KINDS),
                pick(&mut r, &KINDS),
                pick(&mut r, &KINDS),
            ],
        };
        for (i, kind) in kinds.into_iter().enumerate() {
            let (min, max) = axis_box(&mut r, size, coords[i], kind);
            put32(c, BOX + 4 * i as u32, min);
            put32(c, BOX + 0x10 + 4 * i as u32, max);
        }
        put32(c, BOX + 0xc, r.next_u32());
        put32(c, BOX + 0x1c, r.next_u32());

        let full = ctx2_alias || r.next_u32() % 3 == 0;
        fill(c, &mut r, ROOT, 0x10);
        for j in 0..8u32 {
            let child = CHILD + NODE * j;
            let present = full || r.next_u32() % 4 != 0;
            put32(c, ROOT + ORDER[j as usize], if present { child } else { 0 });
            fill(c, &mut r, child, 0x10);
            for k in 0..8 {
                let grand = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    GRAND + NODE * (8 * j + k)
                };
                put32(c, child + 4 * k, grand);
            }
            let n = match alias {
                Some((_, len, true)) => {
                    if j == 0 {
                        len
                    } else {
                        0
                    }
                }
                _ => pick(&mut r, &[0, 0, 1, 2, 3]),
            };
            let head = list(c, &mut r, CHILD_ITEMS + 0x100 * j, n);
            put32(c, child + NODE_TYPE2, head);
        }
        let n = match alias {
            Some((_, len, false)) => len,
            _ => pick(&mut r, &[0, 0, 1, 2, 3]),
        };
        let head = list(c, &mut r, ROOT_ITEMS, n);
        put32(c, ROOT + NODE_TYPE2, head);

        fill(c, &mut r, ALT_CHILD, 0x10);
        for k in 0..8 {
            put32(c, ALT_CHILD + 4 * k, ALT_GRAND + NODE * k);
        }
        let n = 1 + r.next_u32() % 2;
        let head = list(c, &mut r, ALT_CHILD_ITEMS, n);
        put32(c, ALT_CHILD + NODE_TYPE2, head);
        let n = 1 + r.next_u32() % 2;
        list(c, &mut r, ALT_ITEMS, n);

        let n1 = pick(&mut r, &[0, 1, 2, 3, 5]);
        let n2 = pick(&mut r, &[0, 1, 2, 3, 5]);
        put32(c, COUNT1, n1);
        put32(c, COUNT2, n2);
        let mut list1 = ARR1 + pick(&mut r, &[0, 4, 0x10]);
        let mut list2 = ARR2 + pick(&mut r, &[0, 4, 0x10]);
        match alias {
            Some((target, _, false)) => list1 = target.wrapping_sub(4 * n1),
            Some((target, _, true)) => list2 = target.wrapping_sub(4 * n2),
            None => {}
        }
        put32(c, CTX + COLLECTOR_LIST, list1);
        put32(c, CTX + COLLECTOR_COUNT, COUNT1);
        put32(c, CTX2 + COLLECTOR_LIST, list2);
        put32(c, CTX2 + COLLECTOR_COUNT, COUNT2);

        let shared = alias.is_none() && r.next_u32() % 6 == 0;
        c.g[A0][0] = if o.wide {
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64
        } else {
            sx(r.next_u32())
        };
        c.g[A1][0] = reg(o.wide, &mut r, CTX);
        c.g[A2][0] = reg(o.wide, &mut r, if shared { CTX } else { CTX2 });
        c.g[A3][0] = reg(o.wide, &mut r, BOX);
        c.g[T0][0] = reg(o.wide, &mut r, ROOT);
        c.g[T1][0] = reg(o.wide, &mut r, CELL);
    }

    fn run(o: Opts) {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_00339598__generated,
            a_cell_gather_type2_recursive,
            SEEDS,
            &|c, seed| setup(c, seed, o),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: a leaf cell (level 11: only the node's list is gathered, the cell and the box
    // never read), and the axis exits (x, y or z with both halves missed: no child is looked at);
    // the node's list of none to three items appended to a collector that starts at a count of 0
    // to 5 (the list, the count word and the items compare through the RAM), the collector the
    // same as the children's one on some seeds; a box that is, per axis, around the exact bounds
    // of the halves (one ulp below, on, above), enormous, or past the cell; all eight children
    // (null or not, in the Gray-code order) for each half combination: skipped when a half does
    // not overlap, gathered whole when all three halves are contained (the child's list, then
    // each non-null grandchild with `ctx2` whole) and walked otherwise (the sub-cell words, the
    // frame buffer address and the four registers, whole, through the log); strange levels (the
    // scale from the level's bits overflowing, negative, zero) and coordinates (the doubling and
    // the `+1`/`+2` wrapping, big integers rounding in `cvt.s.w`); at every call the journal
    // compares `a0..a3` (`a2` 0 and `a3` the box on the subtree calls) and `f12`/`f13`, which
    // the machine scrambles and only the x arithmetic sets (its `lo1` bound, the box's x minimum).
    #[test]
    fn cell_gather_type2_recursive_boundary() {
        run(BASIC);
    }

    // Branches: `a0..a3`, `t0` and `t1` with random upper halves (the collectors, the box, the
    // node and the cell addressed by their low words; the four forwarded registers and the
    // whole `ctx2` handed to the subtree callee compare through the log).
    #[test]
    fn cell_gather_type2_recursive_wide_boundary() {
        run(Opts {
            wide: true,
            ..BASIC
        });
    }

    // Branches: the callees changing what the old body reads again: a child slot (read right
    // before the child is handled), the list head of the next child (read when it is gathered
    // whole), the grandchild pointer after the one just called (read after each call), each in
    // random combinations after a recursion and after a subtree call.
    #[test]
    fn cell_gather_type2_recursive_callbacks_boundary() {
        run(Opts {
            mask: M_ALL,
            ..BASIC
        });
    }

    // Branches: the appends changing what the walk reads after them (37 cases by seed): the
    // collector's own list pointer and count pointer, the cell's level and coordinates, the
    // box's corners, the child slots (all after the node's list), and for `ctx2` its own words,
    // the grandchild pointers of the first child and the later child slots (after the child's
    // list, read by the later loops): the typed body reads them in the same order as the old
    // one, so the cell, the box and the slots it sees are the appended ones.
    #[test]
    fn cell_gather_type2_recursive_alias_boundary() {
        run(Opts {
            alias: true,
            ..BASIC
        });
    }

    // Branches: the callee that unwinds at call 0 to 11 (a subtree call or a recursion): nothing
    // after it runs, the RAM written before stays and the frame is given back.
    #[test]
    fn cell_gather_type2_recursive_unwind_boundary() {
        run(Opts {
            mask: M_ALL,
            unwind: true,
            ..BASIC
        });
    }

    // Everything at once.
    #[test]
    fn cell_gather_type2_recursive_mixed_boundary() {
        run(Opts {
            wide: true,
            mask: M_ALL,
            alias: true,
            unwind: true,
        });
    }

    // The fixture reaches what the tests above claim: over the seeds of the basic fixture all
    // eight octants are walked (the sub-cell is the doubled cell plus 0 or 1 per axis, the level
    // one lower), subtree calls happen, leaf cells and axis exits make no call, and both
    // collectors grow.
    #[test]
    fn cell_gather_type2_recursive_fixture_reaches_branches() {
        let mut octants = [false; 8];
        let (mut subtree, mut recursive, mut leaves, mut exits) = (0u32, 0u32, 0u32, 0u32);
        let (mut grew1, mut grew2) = (0u32, 0u32);
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, BASIC);
            let level = get32(&mut c, CELL);
            let cell = [
                get32(&mut c, CELL + 4),
                get32(&mut c, CELL + 8),
                get32(&mut c, CELL + 12),
            ];
            let (n1, n2) = (get32(&mut c, COUNT1), get32(&mut c, COUNT2));
            a_cell_gather_type2_recursive(&mut c);
            let calls = get32(&mut c, COUNTER);
            assert!(calls < SLOTS, "{calls} calls");
            if level == LEAF_LEVEL {
                leaves += 1;
                assert_eq!(calls, 0);
            } else if calls == 0 {
                exits += 1;
            }
            for k in 0..calls {
                let at = slot_of(k);
                if get32(&mut c, at) as u64 == TAG_SUBTREE {
                    subtree += 1;
                    continue;
                }
                recursive += 1;
                assert_eq!(get32(&mut c, at + CELL_COPY), level.wrapping_sub(1));
                let mut octant = 0;
                for (i, v) in cell.into_iter().enumerate() {
                    let word = get32(&mut c, at + CELL_COPY + 4 + 4 * i as u32);
                    let half = word.wrapping_sub(v << 1);
                    assert!(half < 2, "half {half}");
                    octant = octant * 2 + half;
                }
                octants[octant as usize] = true;
            }
            grew1 += (get32(&mut c, COUNT1) > n1) as u32;
            grew2 += (get32(&mut c, COUNT2) > n2) as u32;
        }
        assert!(octants.iter().all(|&o| o), "octants {octants:?}");
        assert!(subtree > 0 && recursive > 0, "{subtree} {recursive}");
        assert!(leaves > 0 && exits > 0, "{leaves} {exits}");
        assert!(grew1 > 0 && grew2 > 0, "{grew1} {grew2}");
    }
}
