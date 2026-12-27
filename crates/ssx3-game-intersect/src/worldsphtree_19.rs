//! `worldsphtree` (the world's sphere tree and its Nash grid), native (`docs/plans/single-loop.md`,
//! cluster n10, list `list-n10-intersect-worldsphtree-19`): the recursive collector of the grid
//! walk, `Cell_GatherObjectsRecursive` (`nash_privy_QueryHelper_helpX1`, 0x338920).
//!
//! A cell of the Nash grid is a key (level, x, y, z) and a tree node with eight children, one per
//! octant of the cell. The collector hands the node to the callback, then tests the eight
//! sub-cells (level - 1, coordinates doubled, plus one on the axes of the high half) against the
//! query box: per axis the box is tested against the spans of the two halves (the sub-cell
//! grown by a margin of 0.2 cells and scaled by the cell size 2^(level - 1)) for overlap and for
//! containment. A child whose octant the box overlaps on all three axes is walked: inside the
//! box on all three axes its whole subtree goes to the callback (`Cell_GatherObjects` for the
//! child, `Cell_GatherObjectsSubtree` for each of its children); otherwise the collector
//! recurses on it with the sub-cell's key.
//!
//! All the structures are guest-RAM ones that register-level code still reads and writes (the cell
//! key, the tree nodes, the query box, the callback contexts), kept at their layout and reached
//! through the named offsets below. What was PS2-shaped is gone: the register-allocated
//! overlap/containment flags and span edges become `Halves` per axis (the same `FpuF32` compares),
//! the three coordinates and the level are Rust values, and the eight copies of the goto-style
//! child walk (one per octant, the collect arm written out in each) become one loop over `OCTANTS`
//! and one `gather_inside`. The only guest memory it still writes is the sub-cell key it hands
//! to the recursion (`t1` is a pointer to it, as for every caller; it sits at the bottom of the
//! old 0xe0-byte frame, where the register-level callee finds it) until the recursion is direct.
//!
//! The callee ABI, read from the primary disassembly (the registers each callee reads before it
//! writes them; the `worldsphtree_21` unit documents the same table for the overlap list):
//!
//! | callee | reads |
//! |---|---|
//! | 0x3309d8 `Cell_GatherObjects(context, node)` | `a0`, `a1`; `a2`..`t3` reach only the slot 44/45 virtuals, which read `a0` only |
//! | 0x340a40 `Cell_GatherObjectsSubtree(child, context)` | `a0`, `a1` (forwarded to 0x3309d8; its own recursion passes both on) |
//! | 0x338920 `Cell_GatherObjectsRecursive` (itself) | `a0`..`a3`, `t0`, `t1`; `t2`/`t3` reach only 0x3309d8 |
//!
//! So the calls below pass whole `a0`, `a1` (and for the recursion `a2`, `a3`, `t0`, `t1`) and
//! zero the rest. The 64-bit audit: the old body keeps its `a0`..`a3` and `t0` whole in saved
//! registers and hands them on as they came (the flag pointer, both contexts, the box and the
//! node: `Walk` and `node_reg`); the box, the node and the cell are addressed by their low
//! words only, and every other value it tests or hands on came out of a `lw` (the child
//! pointers and the sub-children, sign-extended when passed, tested whole against zero: the
//! same as their 32-bit value) or a `lw` of the cell key (compared against 11, then used as
//! 32-bit counters).
//!
//! Order of accesses kept from the old body: the node callback runs first, and only then is
//! the cell key read (the callback may change it); the three axes are evaluated in x, y, z
//! order with an early return after each when neither half overlaps (nothing observable lies
//! between them); each child pointer is read just before that child is walked, after the
//! calls of the children before it (the callbacks may change the tree), in the order 0x00,
//! 0x04, 0x0c, 0x08, 0x18, 0x1c, 0x14, 0x10 (the octants as a Gray code: one axis flips
//! between neighbours); the sub-children of a collected child are read one by one, each after
//! the call before it. The cell's key words are read once and the box's words once per axis,
//! both before the first child; nothing reads them again.
//!
//! Calls into register-level code are made by address (`call_args`, whole 64-bit registers). The
//! recursion goes through the override table too (`recurse`), as the register-level callers of
//! 0x338920 do, until the register-level body is deleted; then it becomes a direct call over a
//! `[u32; 4]` key and the key buffer goes away.
//!
//! Float leftovers: after its setup the old body holds `f12` = the low edge of the high x half
//! and `f13` = the box's minimum x (register allocation of its compares), and the oracle
//! compares both at each call; they are set once, after the early returns, before the walk. The
//! first call, before them, sees the caller's `f12`/`f13`.
//!
//! Not reproduced on purpose: cycle charges, the 0xe0-byte frame as storage of the old body's
//! locals (it stays only as the key buffer's place and the stack pointer the callees see), the
//! saved registers, the FPU condition bit, the other float leftovers, the register garbage after
//! the function (`v0` is not a result: it is `void`), the old body's frame words above the key,
//! and the stale `a2`/`a3`/`t0`..`t3` it leaves for callees that do not read them.
//!
//! Uncertain: that the slot 44/45 virtuals read no `f12`/`f13` (they are set as the old body had
//! them anyway); the `.lit4` pool's six margin words (`gp - 0x2d58`..`gp - 0x2d44`) are all
//! 0.2f in the ELF and nothing writes them, so the margin is a constant here (a tick-rate pass
//! would have to list them first: they are not in the inventory).

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::read_cell;

type R<T> = Result<T, Unwound>;

// --- Layouts (named offsets). ------------------------------------------------------------------

/// The cell key (`nash_CellKey`): the level, then the cell's coordinates. A cell at `LEAF_LEVEL`
/// has no sub-cells to walk.
const KEY_LEVEL: u32 = 0x0;
const KEY_X: u32 = 0x4;
const KEY_Y: u32 = 0x8;
const KEY_Z: u32 = 0xc;
const LEAF_LEVEL: u32 = 11;

/// The query box (`tBoundBox`): the minimum corner (x, y, z, four bytes apart), then the
/// maximum corner.
const BOX_MIN: u32 = 0x00;
const BOX_MAX: u32 = 0x10;

/// A tree node holds `NODE_CHILDREN` child pointers; a child it hands to the callback as a whole
/// is held by its own `NODE_CHILDREN` pointers.
const NODE_CHILDREN: u32 = 8;

/// The octants in the order the walk visits them: the child's offset in the node and the half
/// (0 low, 1 high) of the cell along x, y and z. One axis flips between neighbours.
const OCTANTS: [(u32, [usize; 3]); 8] = [
    (0x00, [0, 0, 0]),
    (0x04, [0, 0, 1]),
    (0x0c, [0, 1, 1]),
    (0x08, [0, 1, 0]),
    (0x18, [1, 1, 0]),
    (0x1c, [1, 1, 1]),
    (0x14, [1, 0, 1]),
    (0x10, [1, 0, 0]),
];

/// The margin (in cells) by which each half's span is grown (the `.lit4` words at `gp - 0x2d58`
/// ..`gp - 0x2d44`, all 0.2f).
const MARGIN: FpuF32 = FpuF32(0x3e4c_cccd);

/// The frame of the old body: the sub-cell key lives at its bottom.
const FRAME: u32 = 0xe0;

// --- Guest functions called by address. --------------------------------------------------------

/// `Cell_GatherObjects(context, node)`.
const GATHER_OBJECTS: u32 = 0x0033_09d8;
/// `Cell_GatherObjectsSubtree(child, context)`.
const GATHER_SUBTREE: u32 = 0x0034_0a40;
/// `Cell_GatherObjectsRecursive(flag, context, context, box, node, key)` (this function).
const GATHER_RECURSIVE: u32 = 0x0033_8920;

// --- Helpers. ----------------------------------------------------------------------------------

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `lwc1`.
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame: the callees see
/// the stack pointer it had, and the key buffer is at its bottom); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Call the guest function at `f` with whole 64-bit registers `a0`..`a3`, `t0`..`t3` (the ones
/// the callee does not take are zero).
fn call_args(c: &mut Cpu, f: u32, args: [u64; 8]) -> R<()> {
    for (reg, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(args) {
        c.g[reg][0] = v;
    }
    call_ptr(c, f, JOB_RA)
}

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- The query. --------------------------------------------------------------------------------

/// The argument registers the collector hands on whole: the flag pointer (`a0`, not read here),
/// the context of the node callback (`a1`), the context of a collected child (`a2`) and the
/// query box (`a3`).
#[derive(Clone, Copy)]
struct Walk {
    flag: u64,
    node_ctx: u64,
    child_ctx: u64,
    bounds: u64,
}

/// One axis of the cell: where the two halves of the cell's span lie against the query box.
#[derive(Clone, Copy)]
struct Halves {
    /// The box's minimum along the axis.
    min: FpuF32,
    /// The low edge of each half's span.
    lo: [FpuF32; 2],
    /// The box overlaps the half's span.
    overlaps: [bool; 2],
    /// The box contains the half's span.
    inside: [bool; 2],
}

impl Halves {
    fn touches(&self) -> bool {
        self.overlaps[0] || self.overlaps[1]
    }
}

/// The spans of the two halves of the sub-cells starting at the (doubled) coordinate `coord`:
/// half `k` runs from `coord + k - 0.2` to `coord + k + 1 + 0.2` cells, times the cell size.
/// Returns the low and the high edges.
fn half_bounds(coord: u32, size: FpuF32) -> ([FpuF32; 2], [FpuF32; 2]) {
    let edge = |i: u32| FpuF32::from_i32(coord.wrapping_add(i) as i32);
    (
        [(edge(0) - MARGIN) * size, (edge(1) - MARGIN) * size],
        [(edge(1) + MARGIN) * size, (edge(2) + MARGIN) * size],
    )
}

/// The box `min`..`max` against the halves of one axis.
fn halves(coord: u32, size: FpuF32, min: FpuF32, max: FpuF32) -> Halves {
    let (lo, hi) = half_bounds(coord, size);
    Halves {
        min,
        lo,
        overlaps: [
            min.lt(hi[0]) && lo[0].lt(max),
            min.lt(hi[1]) && lo[1].lt(max),
        ],
        inside: [
            min.lt(lo[0]) && hi[0].lt(max),
            min.lt(lo[1]) && hi[1].lt(max),
        ],
    }
}

/// Axis `axis` (0 x, 1 y, 2 z) of the box at `bounds` against the halves at `coord`.
fn axis_halves(c: &mut Cpu, bounds: u32, axis: u32, coord: u32, size: FpuF32) -> Halves {
    let min = rdf(c, at(bounds, BOX_MIN + 4 * axis));
    let max = rdf(c, at(bounds, BOX_MAX + 4 * axis));
    halves(coord, size, min, max)
}

// --- Cell_GatherObjectsRecursive. --------------------------------------------------------------

/// A child the box contains on all three axes: the child goes to the callback
/// (`Cell_GatherObjects`), then each of its children, read after the previous call, to the
/// subtree walker.
fn gather_inside(c: &mut Cpu, ctx: u64, child: u32) -> R<()> {
    call_args(c, GATHER_OBJECTS, [ctx, sx(child), 0, 0, 0, 0, 0, 0])?;
    for j in 0..NODE_CHILDREN {
        let sub = read_cell(c, child, |n| n.children[j as usize]);
        if sub != 0 {
            call_args(c, GATHER_SUBTREE, [sx(sub), ctx, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

/// Walk `child` as a cell of its own: the recursion, called by address with the key at `key` (a
/// buffer the register-level callee reads).
fn recurse(c: &mut Cpu, w: Walk, child: u32, key: u32) -> R<()> {
    call_args(
        c,
        GATHER_RECURSIVE,
        [
            w.flag,
            w.node_ctx,
            w.child_ctx,
            w.bounds,
            sx(child),
            sx(key),
            0,
            0,
        ],
    )
}

/// `void Cell_GatherObjectsRecursive(flag, ctx, ctx2, box, node, key)` (0x338920): hands `node`
/// to the callback, and unless the cell is at the leaf level walks its eight children whose
/// octant the box overlaps, in the order of `OCTANTS`.
fn cell_gather_objects_recursive(c: &mut Cpu, w: Walk, node_reg: u64, cell: u32) -> R<()> {
    framed(c, FRAME, |c, buf| {
        call_args(c, GATHER_OBJECTS, [w.node_ctx, node_reg, 0, 0, 0, 0, 0, 0])?;

        // The key is read after the callback.
        let level = rd32(c, at(cell, KEY_LEVEL));
        if level == LEAF_LEVEL {
            return Ok(());
        }
        let coord = [
            rd32(c, at(cell, KEY_X)) << 1,
            rd32(c, at(cell, KEY_Y)) << 1,
            rd32(c, at(cell, KEY_Z)) << 1,
        ];
        // 2^(level - 1), built in the float's exponent field.
        let size = FpuF32(level.wrapping_add(0x7e) << 23);
        let bounds = w.bounds as u32;

        let x = axis_halves(c, bounds, 0, coord[0], size);
        if !x.touches() {
            return Ok(());
        }
        let y = axis_halves(c, bounds, 1, coord[1], size);
        if !y.touches() {
            return Ok(());
        }
        let z = axis_halves(c, bounds, 2, coord[2], size);
        if !z.touches() {
            return Ok(());
        }
        let axes = [x, y, z];

        c.f[12] = x.lo[1].0;
        c.f[13] = x.min.0;

        let node = node_reg as u32;
        for (off, half) in OCTANTS {
            let child = read_cell(c, node, |n| n.children[(off / 4) as usize]);
            if child == 0 || !axes.iter().zip(half).all(|(a, h)| a.overlaps[h]) {
                continue;
            }
            if axes.iter().zip(half).all(|(a, h)| a.inside[h]) {
                gather_inside(c, w.child_ctx, child)?;
            } else {
                wr32(c, at(buf, KEY_LEVEL), level.wrapping_sub(1));
                for ((&k, h), key) in coord.iter().zip(half).zip([KEY_X, KEY_Y, KEY_Z]) {
                    wr32(c, at(buf, key), k.wrapping_add(h as u32));
                }
                recurse(c, w, child, buf)?;
            }
        }
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_cell_gather_objects_recursive(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let w = Walk {
        flag: arg64(c, 0),
        node_ctx: arg64(c, 1),
        child_ctx: arg64(c, 2),
        bounds: arg64(c, 3),
    };
    let r = cell_gather_objects_recursive(c, w, arg64(c, 4), arg(c, 5));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0033_8920,
    a_cell_gather_objects_recursive,
    "Cell_GatherObjectsRecursive",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, SP as STACK, elf_image, fill};
    use std::cell::Cell;

    const SEEDS: u32 = 400;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic (also the
    /// machine salt of this list).
    const GATE: u32 = DATA + 0x81a0;
    const MAGIC: u32 = 0x5e0a_001a;
    const ENTRY: u32 = 0x0033_8920;

    /// The control words (all in `DATA + 0x10000..0x20000`): the call counter, the call number at
    /// which the fakes unwind (`u32::MAX`: none), the outcome the wrappers store (the `pc` at
    /// +8), the scheduled mutations (call number, address, value; 12 bytes each) and the journal:
    /// one 0x80-byte slot per call (tag and call number, the registers the callee reads, whole,
    /// from +0x08, `f12` and `f13` at +0x38, the sub-cell key `t1` points to at +0x40).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const RESULT: u32 = DATA + 0x10010;
    const MUTS: u32 = DATA + 0x10100;
    const MUT_SLOTS: u32 = 6;
    const JOURNAL: u32 = DATA + 0x12000;
    const SLOT: u32 = 0x80;
    const SLOTS: u32 = 128;

    /// The fixture area (random words, 16-aligned) and what sits in it: the root node, the eight
    /// child blocks (octant `i`'s child is block `i`; each block holds the eight sub-children of a
    /// child that is collected whole), the cell key and the query box.
    const FIXTURE: u32 = DATA + 0x1c000;
    const FIXTURE_WORDS: u32 = 0x180;
    const ROOT: u32 = FIXTURE;
    const BLOCKS: u32 = FIXTURE + 0x100;
    const BLOCK_STRIDE: u32 = 0x40;
    const CELL: u32 = FIXTURE + 0x400;
    const BOX: u32 = FIXTURE + 0x440;

    thread_local! {
        /// The paths this test thread's fakes and fixtures saw (the bits below).
        static SEEN: Cell<u64> = const { Cell::new(0) };
    }

    /// Octant `i`'s block was recursed on (bit `i`) / collected whole (bit `8 + i`).
    const SEEN_RECURSE: u64 = 0xff;
    const SEEN_COLLECT: u64 = 0xff << 8;
    const SEEN_FIRST: u64 = 1 << 16;
    const SEEN_SUBTREE: u64 = 1 << 17;
    const SEEN_UNWIND: u64 = 1 << 18;
    const SEEN_MUTATION: u64 = 1 << 19;
    const SEEN_NEG_CHILD: u64 = 1 << 20;
    const SEEN_NEG_COLLECT: u64 = 1 << 21;
    const SEEN_LEAF: u64 = 1 << 22;
    const SEEN_EARLY_X: u64 = 1 << 23;
    const SEEN_EARLY_Y: u64 = 1 << 24;
    const SEEN_EARLY_Z: u64 = 1 << 25;
    const SEEN_NULL_CHILD: u64 = 1 << 26;
    const SEEN_FAR_CHILD: u64 = 1 << 27;
    const SEEN_NULL_SUB: u64 = 1 << 28;
    const SEEN_EDGE_BOX: u64 = 1 << 29;
    const SEEN_WRAP_KEY: u64 = 1 << 30;
    const SEEN_LOW_LEVEL: u64 = 1 << 31;

    fn note(bit: u64) {
        SEEN.with(|s| s.set(s.get() | bit));
    }

    fn seen() -> u64 {
        SEEN.with(|s| s.get())
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A 64-bit word in guest RAM (little endian).
    fn put64(c: &mut Cpu, a: u32, v: u64) {
        put32(c, a, v as u32);
        put32(c, a + 4, (v >> 32) as u32);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A full random 64-bit register (the walk only hands it on).
    fn wide(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// A pointer register for the address `a`: the address or (one time in three) its uncached
    /// alias, sign-extended, one time in four with a random upper half (the old body addresses
    /// with the low word and hands the register on whole).
    fn ptr(r: &mut Rng, a: u32) -> u64 {
        let v = if r.next_u32() % 3 == 0 {
            a | 0x8000_0000
        } else {
            a
        };
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // --- The journal and the fake callees. ------------------------------------------------------

    /// A whole register for the journal: a low word inside the caller's frame is logged as its
    /// offset (the buffers the bodies pass sit at the same place in both, so a wrong buffer shows),
    /// the upper half is kept.
    fn reg64(c: &Cpu, reg: usize) -> u64 {
        let (v, sp) = (c.g[reg][0], c.g[SP][0] as u32);
        let low = v as u32;
        if (sp..sp + 0x80).contains(&low) {
            (v & !0xffff_ffff) | 0xfeed_0000 | (low - sp) as u64
        } else {
            v
        }
    }

    /// The scheduled mutations: at call number `n` the word at `address` becomes `value`.
    fn mutate(c: &mut Cpu, n: u32) {
        for i in 0..MUT_SLOTS {
            let m = MUTS + 12 * i;
            if c.bus.read32(m) == n {
                let (a, v) = (c.bus.read32(m + 4), c.bus.read32(m + 8));
                c.bus.write32(a, v);
                note(SEEN_MUTATION);
            }
        }
    }

    /// Schedule a mutation in slot `i`.
    fn schedule(c: &mut Cpu, i: u32, n: u32, addr: u32, v: u32) {
        put32(c, MUTS + 12 * i, n);
        put32(c, MUTS + 12 * i + 4, addr);
        put32(c, MUTS + 12 * i + 8, v);
    }

    /// Open the journal slot of this call: its tag and number, the whole registers `regs` (the
    /// ones the callee reads) from +0x08, `f12` and `f13` at +0x38 and, with `key`, the four words
    /// of the sub-cell key it points to at +0x40. Then apply the scheduled mutations; `None` when
    /// this call is the scripted unwind (`pc` is set to the unwind address). The call number
    /// otherwise.
    fn enter(c: &mut Cpu, tag: u32, regs: &[usize], key: Option<u32>) -> Option<u32> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + SLOT * (n % SLOTS);
        put32(c, slot, tag);
        put32(c, slot + 4, n);
        for (i, &reg) in regs.iter().enumerate() {
            let v = reg64(c, reg);
            put64(c, slot + 8 + 8 * i as u32, v);
        }
        let (f12, f13) = (c.f[12], c.f[13]);
        put32(c, slot + 0x38, f12);
        put32(c, slot + 0x3c, f13);
        if let Some(key) = key {
            for i in 0..4 {
                let w = c.bus.read32(key.wrapping_add(4 * i));
                put32(c, slot + 0x40 + 4 * i, w);
            }
        }
        mutate(c, n);
        if n == c.bus.read32(UNWIND_AT) {
            note(SEEN_UNWIND);
            c.pc = 0xdead_0000 | n << 4;
            return None;
        }
        Some(n)
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    /// The block (octant index) a child pointer is, if it is one.
    fn block_of(p: u32) -> Option<u32> {
        let p = p & 0x7fff_ffff;
        let i = p.wrapping_sub(BLOCKS) / BLOCK_STRIDE;
        (p >= BLOCKS && i < 8).then_some(i)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) -> Option<u64> = $ans;
                    if let Some(v) = f(c) {
                        answer(c, v)
                    }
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
        // `Cell_GatherObjects(context, node)` (reads `a0`, `a1`): both logged whole, with the
        // floats. The first call of a walk has the root as its node; a collected child is one of
        // the blocks.
        fake_gather s11 OVERRIDE_003309D8 f_003309d8__generated |c| {
            let node = c.g[A1][0] as u32;
            let n = enter(c, 1, &[A0, A1], None)?;
            match block_of(node) {
                Some(i) => {
                    note(1 << (8 + i));
                    if node >> 31 != 0 {
                        note(SEEN_NEG_COLLECT);
                    }
                }
                None => note(SEEN_FIRST),
            }
            Some(fakes::mix(n as u64))
        };
        // `Cell_GatherObjectsSubtree(child, context)` (reads `a0`, `a1`).
        fake_subtree s11 OVERRIDE_00340A40 f_00340a40__generated |c| {
            let n = enter(c, 2, &[A0, A1], None)?;
            note(SEEN_SUBTREE);
            Some(fakes::mix(n as u64 ^ 1 << 40))
        };
        // `Cell_GatherObjectsRecursive(flag, context, context, box, node, key)` (reads `a0`..`a3`,
        // `t0`, `t1`): all six logged whole, with the floats and the key `t1` points to.
        fake_recursive s11 OVERRIDE_00338920 f_00338920__generated |c| {
            let (node, key) = (c.g[T0][0] as u32, c.g[T1][0] as u32);
            let n = enter(c, 3, &[A0, A1, A2, A3, T0, T1], Some(key))?;
            if let Some(i) = block_of(node) {
                note(1 << i);
            }
            if node >> 31 != 0 {
                note(SEEN_NEG_CHILD);
            }
            Some(fakes::mix(n as u64 ^ 2 << 40))
        };
    }

    /// The outcome the oracle compares: the `pc` (the unwind address when a callee unwound; the
    /// function is `void`).
    fn outcome(c: &mut Cpu) {
        let pc = c.pc;
        put32(c, RESULT + 8, pc);
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s11::f_00338920__generated(c);
        outcome(c);
    }

    fn typed(c: &mut Cpu) {
        a_cell_gather_objects_recursive(c);
        outcome(c);
    }

    // --- The fixture. ---------------------------------------------------------------------------

    /// A level: the leaf level one seed in thirteen, otherwise mostly the ones a grid has (12 and
    /// up), some below it, and edge cases whose exponent field wraps (131, 132) or whose sub-level
    /// wraps (0, 0x80000000).
    fn pick_level(r: &mut Rng, seed: u32) -> u32 {
        if seed % 13 == 0 {
            return LEAF_LEVEL;
        }
        match r.next_u32() % 12 {
            0..=6 => 12 + r.next_u32() % 12,
            7 => 1 + r.next_u32() % 10,
            8 => 0,
            9 => pick(r, &[0xffff_ffff, 0x8000_0000, 0x7fff_ffff, 130, 131, 132]),
            _ => 12 + r.next_u32() % 4,
        }
    }

    /// A cell coordinate: small, signed, or an edge case (the doubling and the float conversion
    /// of the sub-cell lose bits or wrap).
    fn pick_coord(r: &mut Rng) -> u32 {
        match r.next_u32() % 8 {
            0..=4 => (r.next_u32() % 9).wrapping_sub(4),
            5 => pick(
                r,
                &[
                    0x3fff_ffff,
                    0x4000_0000,
                    0x7fff_ffff,
                    0x8000_0000,
                    0xffff_ffff,
                ],
            ),
            6 => (r.next_u32() % 0x2000).wrapping_sub(0x1000),
            _ => r.next_u32(),
        }
    }

    /// A value one ulp up, one down, or unchanged (on the bit pattern).
    fn nudge(r: &mut Rng, v: f32) -> f32 {
        let d = [0i32, 1, -1][r.next_u32() as usize % 3];
        f32::from_bits((v.to_bits() as i32).wrapping_add(d) as u32)
    }

    /// A box's minimum and maximum bits along an axis whose halves have the spans `lo`/`hi`.
    /// `kind`: 0 below both halves, 1 above both, 2 overlaps the low half only, 3 the high half
    /// only, 4 both (contains neither), 5 contains the low half (and overlaps the high), 6
    /// contains the high half (and overlaps the low), 7 contains both, 8 an edge of the spans
    /// (equal or one ulp off), 9 random floats.
    fn axis_box(r: &mut Rng, kind: u32, lo: [FpuF32; 2], hi: [FpuF32; 2]) -> (u32, u32) {
        let (lo0, lo1) = (lo[0].to_f32(), lo[1].to_f32());
        let (hi0, hi1) = (hi[0].to_f32(), hi[1].to_f32());
        let w = (hi1 - lo0).abs().max(1.0);
        let mid = |a: f32, b: f32| a + (b - a) * 0.5;
        let (min, max) = match kind {
            0 => (lo0 - 3.0 * w, lo0 - w),
            1 => (hi1 + w, hi1 + 3.0 * w),
            2 => (lo0 - w, mid(lo0, lo1)),
            3 => (mid(hi0, hi1), hi1 + w),
            4 => (mid(lo0, lo1), mid(hi0, hi1)),
            5 => (lo0 - w, mid(hi0, hi1)),
            6 => (mid(lo0, lo1), hi1 + w),
            7 => (lo0 - w, hi1 + w),
            8 => {
                let edges = [lo0, lo1, hi0, hi1];
                let a = edges[r.next_u32() as usize % 4];
                let b = edges[r.next_u32() as usize % 4];
                (nudge(r, a), nudge(r, b))
            }
            _ => return (r.edge_f32(), r.edge_f32()),
        };
        (min.to_bits(), max.to_bits())
    }

    /// A child pointer for octant `i`'s block: the address or (one time in three) its alias with
    /// bit 31 set (the walk hands the sign-extended word on).
    fn child_word(r: &mut Rng, i: u32) -> u32 {
        let p = BLOCKS + BLOCK_STRIDE * i;
        if r.next_u32() % 3 == 0 {
            p | 0x8000_0000
        } else {
            p
        }
    }

    /// One call of the collector. The cell is a level, mostly 12 and up (the leaf level one seed in
    /// thirteen: nothing but the first call), the coordinates mostly small or signed; the box is
    /// built per axis from the spans the halves have, by seed class: a mostly-containing box (the
    /// collect arms), a mixed one, a partial one (the recursions) and a random one; one axis in ten
    /// gets a box that misses both halves (the early return of that axis, in order) and one in ten
    /// a box at the edge of a span (equal or one ulp off: the compares are strict) or random floats
    /// (denormals, exponent 255). The root's children are null one time in four (octant `i`'s
    /// child is block `i`, the pointer sometimes with bit 31 set) and a block's sub-children null
    /// one time in three. Whole upper halves on every register. Mutations (up to six, at calls
    /// 0..11: the cell's key and the box's words, which are read once, after the first call; the
    /// root's child words and a block's sub-children, each read after the call before it) and an
    /// unwind at one of the first 20 calls.
    fn world(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let level = pick_level(r, seed);
        let coord = [pick_coord(r), pick_coord(r), pick_coord(r)];
        put32(c, CELL + KEY_LEVEL, level);
        put32(c, CELL + KEY_X, coord[0]);
        put32(c, CELL + KEY_Y, coord[1]);
        put32(c, CELL + KEY_Z, coord[2]);
        let size = FpuF32(level.wrapping_add(0x7e) << 23);

        // Whether the cell, the box or the walk of this seed can differ from what the fixture
        // below says (a mutation at call 0 lands before the key and the box are read, the first
        // call may unwind): the coverage bits taken from the fixture are not noted then.
        let mut perturbed = false;
        if r.next_u32() % 4 == 0 {
            let n = r.next_u32() % 20;
            put32(c, UNWIND_AT, n);
            perturbed |= n == 0;
        }
        for slot in 0..MUT_SLOTS {
            if r.next_u32() % 2 == 0 {
                continue;
            }
            let (n, addr, v) = match r.next_u32() % 6 {
                0 => {
                    let at_root = ROOT + 4 * (r.next_u32() % 8);
                    let block = r.next_u32() % 8;
                    let v = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        child_word(r, block)
                    };
                    (r.next_u32() % 12, at_root, v)
                }
                1 => {
                    let (b, j) = (r.next_u32() % 8, r.next_u32() % NODE_CHILDREN);
                    let v = if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    };
                    (r.next_u32() % 12, BLOCKS + BLOCK_STRIDE * b + 4 * j, v)
                }
                2 => {
                    let v = match r.next_u32() % 3 {
                        0 => LEAF_LEVEL,
                        1 => 12 + r.next_u32() % 8,
                        _ => r.next_u32() % 24,
                    };
                    (r.next_u32() % 3, CELL + KEY_LEVEL, v)
                }
                3 => (
                    r.next_u32() % 3,
                    CELL + 4 * (1 + r.next_u32() % 3),
                    pick_coord(r),
                ),
                4 => {
                    let axis = r.next_u32() % 3;
                    let kind = r.next_u32() % 8;
                    let (lo, hi) = half_bounds(coord[axis as usize] << 1, size);
                    let (min, max) = axis_box(r, kind, lo, hi);
                    let (a, v) = if r.next_u32() % 2 == 0 {
                        (BOX + BOX_MIN + 4 * axis, min)
                    } else {
                        (BOX + BOX_MAX + 4 * axis, max)
                    };
                    (r.next_u32() % 3, a, v)
                }
                _ => {
                    let at_root = ROOT + 4 * (r.next_u32() % 8);
                    (r.next_u32() % 12, at_root, 0)
                }
            };
            if (CELL..BOX + 0x20).contains(&addr) {
                perturbed |= n == 0;
            }
            schedule(c, slot, n, addr, v);
        }

        let mode = seed % 4;
        let mut axes = Vec::new();
        for (axis, &k) in coord.iter().enumerate() {
            let s = k << 1;
            let (lo, hi) = half_bounds(s, size);
            let mut kind = match mode {
                0 => 5 + r.next_u32() % 3,
                1 => 2 + r.next_u32() % 6,
                2 => 2 + r.next_u32() % 3,
                _ => r.next_u32() % 10,
            };
            match r.next_u32() % 10 {
                0 => kind = r.next_u32() % 2,
                1 => kind = 8 + r.next_u32() % 2,
                _ => {}
            }
            if kind >= 8 {
                note(SEEN_EDGE_BOX);
            }
            let (min, max) = axis_box(r, kind, lo, hi);
            put32(c, BOX + BOX_MIN + 4 * axis as u32, min);
            put32(c, BOX + BOX_MAX + 4 * axis as u32, max);
            axes.push(halves(s, size, FpuF32(min), FpuF32(max)));
        }

        let mut children = [0u32; 8];
        for (i, slot) in children.iter_mut().enumerate() {
            *slot = if r.next_u32() % 4 == 0 {
                0
            } else {
                child_word(r, i as u32)
            };
        }
        for (i, (off, _)) in OCTANTS.iter().enumerate() {
            put32(c, ROOT + off, children[i]);
        }
        let mut null_sub = [false; 8];
        for (i, null) in null_sub.iter_mut().enumerate() {
            for j in 0..NODE_CHILDREN {
                let w = if r.next_u32() % 3 == 0 {
                    *null = true;
                    0
                } else {
                    r.next_u32() | 1
                };
                put32(c, BLOCKS + BLOCK_STRIDE * i as u32 + 4 * j, w);
            }
        }

        if level < LEAF_LEVEL {
            note(SEEN_LOW_LEVEL);
        }
        if coord
            .iter()
            .any(|k| (0x4000_0000u32..0xc000_0000).contains(k))
        {
            note(SEEN_WRAP_KEY);
        }
        if !perturbed {
            if level == LEAF_LEVEL {
                note(SEEN_LEAF);
            } else if let Some(i) = axes.iter().position(|a| !a.touches()) {
                note(SEEN_EARLY_X << i);
            } else {
                for (i, (_, half)) in OCTANTS.iter().enumerate() {
                    if children[i] == 0 {
                        note(SEEN_NULL_CHILD);
                    } else if !axes.iter().zip(half).all(|(a, h)| a.overlaps[*h]) {
                        note(SEEN_FAR_CHILD);
                    } else if axes.iter().zip(half).all(|(a, h)| a.inside[*h]) && null_sub[i] {
                        note(SEEN_NULL_SUB);
                    }
                }
            }
        }

        c.g[A0][0] = wide(r);
        c.g[A1][0] = wide(r);
        c.g[A2][0] = wide(r);
        c.g[A3][0] = ptr(r, BOX);
        c.g[T0][0] = ptr(r, ROOT);
        c.g[T1][0] = ptr(r, CELL);
    }

    /// A scrambled machine at the entry, the fakes armed, the image loaded (the `.lit4` margin
    /// words the old body reads), the stack window zeroed, the counter, the unwind and the
    /// mutations reset and the fixture area full of random words (a store that is missing or in
    /// another order shows in the RAM diff), then `world`.
    fn run() {
        SEEN.with(|s| s.set(0));
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
                elf_image(c);
                crate::difftest::put_words(c, 0x004a_0398, &[MARGIN.0; 6]);
                c.pc = ENTRY;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                put32(c, UNWIND_AT, u32::MAX);
                for i in 0..MUT_SLOTS {
                    put32(c, MUTS + 12 * i, u32::MAX);
                }
                fill(c, &mut r, FIXTURE, FIXTURE_WORDS);
                world(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn assert_seen(all: u64) {
        assert_eq!(
            seen() & all,
            all,
            "paths never exercised: {:#x}",
            all & !seen()
        );
    }

    #[test]
    fn cell_gather_objects_recursive_boundary() {
        run();
        assert_seen(
            SEEN_RECURSE
                | SEEN_COLLECT
                | SEEN_FIRST
                | SEEN_SUBTREE
                | SEEN_UNWIND
                | SEEN_MUTATION
                | SEEN_NEG_CHILD
                | SEEN_NEG_COLLECT
                | SEEN_LEAF
                | SEEN_EARLY_X
                | SEEN_EARLY_Y
                | SEEN_EARLY_Z
                | SEEN_NULL_CHILD
                | SEEN_FAR_CHILD
                | SEEN_NULL_SUB
                | SEEN_EDGE_BOX
                | SEEN_WRAP_KEY
                | SEEN_LOW_LEVEL,
        );
    }

    #[test]
    fn cell_gather_objects_recursive_with_real_callees() {
        use crate::worldsphtree_20::tests::walk_with_real_callees;
        fakes::boundary(old, typed, 200, &|c, seed| {
            walk_with_real_callees(c, seed, ENTRY)
        });
    }
}
