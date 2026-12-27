//! `worldsphtree` (the world's sphere tree and its Nash grid), native (`docs/plans/single-loop.md`,
//! cluster n10, list `list-n10-intersect-worldsphtree-17`): the overlap list's gather of objects
//! and instances (`OverlapList_GatherObjectsAndInstances`, 0x331e90).
//!
//! It works on guest-RAM structures that register-level code still reads and writes (the overlap
//! list, the grid, the cells' roots and their patch chains, the collector buffer), kept at their
//! layout and reached through the named offsets below. What was PS2-shaped is gone: the eight
//! copies of one octant walk (the cell's classification, the root's objects, its patch chain, its
//! children, or the recursive collector) become one loop over the cells and one walk over a root,
//! the six-compare patch test is the `FpuF32` (PS2 total order) chain, and the spilled cell
//! pointers, the flag pointers and the saved registers are plain values.
//!
//! The only memory below `sp` is the collector buffer (`CB_*`, a genuine legacy ABI buffer: the
//! register-level `Cell_GatherObjects` family reads the two collectors, the instance one and the
//! patch one, from it, and writes the flag bytes at `CB_FLAGS`), laid out as the old frame had it,
//! and this body itself re-reads the patch collector's count pointer, array and box from it (an
//! append can write those words, the callees can too).
//!
//! Calls into register-level code are made by address with whole 64-bit registers (`call_args`:
//! `a0`..`a3`, `t0`..`t3`; the ones a callee does not read are zero). The callee ABI, read from the
//! primary disassembly and the generated twins (`areads.py`/`flow.py` list the registers each
//! callee reads before writing them):
//!
//! | callee | reads |
//! |---|---|
//! | 0x328360 `SpatialKey_ClassifyAABB` | `a0` (cell), `a1` (box, whole) |
//! | 0x3309d8 `Cell_GatherObjects` | `a0` (context), `a1` (root); `a2`..`t3` reach only the slot 44/45 virtuals, which read `a0` only (closed in `worldsphtree_21`) |
//! | 0x340c20 `Cell_GatherObjInstSubtree` | `a0` (child), `a1` (context); it swaps them into 0x3309d8, walks the patch chain and recurses |
//! | 0x33a3d8 `Cell_GatherObjInstRecursive` | `a0`..`a3`, `t0`, `t1` (native in `worldsphtree_15`; `t2`/`t3` are not read) |
//!
//! The 64-bit audit (the old body forwards and tests whole registers): the box register goes whole
//! to the classifier and to the recursive collector's `a3` (its low word is also the box pointer of
//! both collectors); the classifier's answer is tested whole (`0`: inside, exactly `2`: crossing,
//! anything else, an upper half with a zero low word included: skipped). Every other value the old
//! body tests came out of a `lw`, so it is the same as its 32-bit value.
//!
//! Order of memory accesses kept from the old body (stores can alias their own inputs): the grid
//! and its delete count are read before the buffer is built, then the delete count is stored to
//! the list, the instance count and the patch count are zeroed, and the typed count is stored
//! last (-1); each cell's root is read after the calls of the previous cell, the children of a
//! root one by one after each call, and in the patch chain the collector's box pointer is re-read
//! every step and the next link after the append's stores. The grid pointer word `list + 0` is
//! read once (the old body read it twice, with only the stores to `+4`, `+8` and `+0x10c`
//! between, none of which can be that word).
//!
//! Not reproduced on purpose: cycle charges, the old frame's saved registers, the cells' stack
//! spill slots (the cell pointer is `grid + CELL_SIZE * k`, and the old body's reload of it is the
//! same value), the root's second read (`lw v0, 0x24(s5)` then `lw s1, 0x10(...)`, no store or
//! call between), the FPU leftovers (the old body never writes `f12`/`f13`) and the condition
//! bit, the register garbage after the function (`v0`, `v1`, `a*`, `t*`, `s*`: it is `void`), the
//! stale `a2`/`a3`/`t2`/`t3` the old body leaves for callees that do not read them, and a patch
//! array pointed into the old frame beyond the flag bytes (the old body reloads its cell pointers
//! from there; no caller points a collector into a frame).
//!
//! Uncertain: the interior argument reads of 0x340c20 and 0x33a3d8 rest on the entry dataflow and
//! on `worldsphtree_15`; the vtable closure of the slot 44/45 virtuals is inherited from
//! `worldsphtree_21`.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{read_cell, read_hash};
use ssx3_game_base::race::OverlapList;

type R<T> = Result<T, Unwound>;

// --- Layouts (named offsets). ------------------------------------------------------------------

/// The overlap list: the Nash grid, the grid's delete count copied at gather time, the instance
/// count (zeroed by the gather) and array, the patch count (zeroed) and array (`MAX_ENTRIES`
/// words each) and the typed count (-1: not collected).
const LIST_NASH: u32 = 0x00;
const LIST_DELETE_COUNT: u32 = 0x04;
const LIST_NUM_INSTANCES: u32 = 0x08;
const LIST_INSTANCES: u32 = 0x0c;
const LIST_NUM_PATCHES: u32 = 0x10c;
const LIST_PATCHES: u32 = 0x110;
const LIST_NUM_TYPED: u32 = 0x210;
const MAX_ENTRIES: u32 = 0x40;

/// The Nash grid: the root cell is the grid itself, the other seven follow at `CELL_SIZE` (a
/// cell's root at `CELL_ROOT`); the delete count follows the last cell. A root holds
/// `ROOT_CHILDREN` child pointers, then the head of its patch chain.
const GRID_CELLS: u32 = 8;
const CELL_SIZE: u32 = 0x14;
#[cfg(test)]
const CELL_ROOT: u32 = 0x10;
/// The bytes of a root's key (level and coordinates).
const KEY_BYTES: u32 = 0x10;
#[cfg(test)]
const GRID_DELETE_COUNT: u32 = 0xa0;
const ROOT_CHILDREN: u32 = 8;
#[cfg(test)]
const ROOT_PATCHES: u32 = 0x24;

/// A patch chain element (the next element at +0): its bounds, `min` then `max`, three floats
/// each.
const PATCH_MIN: u32 = 0x158;
const PATCH_MAX: u32 = 0x164;

/// A box: `min` then `max` (the fourth word of each is unused).
const BOX_MIN: u32 = 0x0;
const BOX_MAX: u32 = 0x10;

/// The collector buffer the gather builds below `sp`: the instance collector, the patch
/// collector (each: the array, the pointer to its count, the capacity, the box pointer) and the
/// eight flag bytes the recursive collector writes.
const CB_INSTANCES: u32 = 0x00;
const CB_PATCHES: u32 = 0x10;
const COLL_LIST: u32 = 0x0;
const COLL_COUNT: u32 = 0x4;
const COLL_MAX: u32 = 0x8;
const COLL_BOX: u32 = 0xc;
const CB_FLAGS: u32 = 0x20;
/// The frame of the old body (the buffer lives at its bottom).
const FRAME: u32 = 0xe0;

// --- Guest functions called by address. --------------------------------------------------------

/// `SpatialKey_ClassifyAABB(cell, box)`: 0 inside, 2 crossing, else outside.
const CLASSIFY_AABB: u32 = 0x0032_8360;
/// `Cell_GatherObjects(context, root)`.
const GATHER_OBJECTS: u32 = 0x0033_09d8;
/// `Cell_GatherObjInstSubtree(child, context)`.
const GATHER_SUBTREE: u32 = 0x0034_0c20;
/// `Cell_GatherObjInstRecursive(flags, context, context, box, root, cell)`.
const GATHER_RECURSIVE: u32 = 0x0033_a3d8;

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

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame: the buffer the
/// register-level callees read and fill); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Call the guest function at `f` with whole 64-bit registers `a0`..`a3`, `t0`..`t3` (the ones
/// the callee does not take are zero); its `v0` stays in the register, whole.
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

// --- The gather. -------------------------------------------------------------------------------

/// Whether the patch `p`'s bounds overlap the box `boxp` (every comparison `<=`, axis by axis,
/// each side short-circuiting the next).
fn patch_overlaps(c: &mut Cpu, boxp: u32, p: u32) -> bool {
    let bf = |c: &mut Cpu, off: u32| rdf(c, at(boxp, off));
    let pf = |c: &mut Cpu, off: u32| rdf(c, at(p, off));
    bf(c, BOX_MIN).le(pf(c, PATCH_MAX))
        && pf(c, PATCH_MIN).le(bf(c, BOX_MAX))
        && bf(c, BOX_MIN + 4).le(pf(c, PATCH_MAX + 4))
        && pf(c, PATCH_MIN + 4).le(bf(c, BOX_MAX + 4))
        && bf(c, BOX_MIN + 8).le(pf(c, PATCH_MAX + 8))
        && pf(c, PATCH_MIN + 8).le(bf(c, BOX_MAX + 8))
}

/// Append the element `p` to the collector `sub` (`list[count++] = p`, no capacity check).
fn append(c: &mut Cpu, sub: u32, p: u32) {
    let count = rd32(c, at(sub, COLL_COUNT));
    let list = rd32(c, at(sub, COLL_LIST));
    let n = rd32(c, count);
    wr32(c, at(list, n << 2), p);
    wr32(c, count, n.wrapping_add(1));
}

/// The root's patch chain into the buffer's patch collector, the patches that overlap the
/// collector's box (re-read every step: the appends may write the box pointer or the box, and the
/// next link is read after the append's stores).
fn gather_patches(c: &mut Cpu, ctx: u32, root: u32) {
    let sub = at(ctx, CB_PATCHES);
    let mut p = read_cell(c, root, |n| n.lists[1]);
    while p != 0 {
        let boxp = rd32(c, at(sub, COLL_BOX));
        if patch_overlaps(c, boxp, p) {
            append(c, sub, p);
        }
        p = rd32(c, p);
    }
}

/// A root whose whole subtree is inside the box: the root goes to the callback walker
/// (`Cell_GatherObjects`), then its patches are filtered into the patch collector, then each
/// child, read after the previous call, to the subtree walker.
fn gather_inside(c: &mut Cpu, ctx: u32, root: u32) -> R<()> {
    call_args(c, GATHER_OBJECTS, [sx(ctx), sx(root), 0, 0, 0, 0, 0, 0])?;
    gather_patches(c, ctx, root);
    for j in 0..ROOT_CHILDREN {
        let child = read_cell(c, root, |n| n.children[j as usize]);
        if child != 0 {
            call_args(c, GATHER_SUBTREE, [sx(child), sx(ctx), 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

/// Octant `k` of the grid: nothing without a root (read now, after the calls of the previous
/// cell); otherwise the cell is classified against the box. Inside (0): the root, its patches and
/// its children go to the walkers. Crossing (exactly 2): the cell goes to the recursive collector
/// with its flag byte. Anything else: outside, skipped.
fn gather_cell(c: &mut Cpu, grid: u32, k: u32, ctx: u32, box_reg: u64) -> R<()> {
    let cell = at(grid, CELL_SIZE * k);
    let root = read_hash(c, grid, |h| h.roots[k as usize].cell);
    if root == 0 {
        return Ok(());
    }
    // The register-level callees read the root's key (the hash's word) through `cell`.
    c.peek_span(cell, KEY_BYTES, |c| {
        call_args(c, CLASSIFY_AABB, [sx(cell), box_reg, 0, 0, 0, 0, 0, 0])
    })?;
    match c.g[V0][0] {
        0 => gather_inside(c, ctx, root),
        2 => c.peek_span(cell, KEY_BYTES, |c| {
            call_args(
                c,
                GATHER_RECURSIVE,
                [
                    sx(at(ctx, CB_FLAGS + k)),
                    sx(ctx),
                    sx(ctx),
                    box_reg,
                    sx(root),
                    sx(cell),
                    0,
                    0,
                ],
            )
        }),
        _ => Ok(()),
    }
}

/// `void OverlapList_GatherObjectsAndInstances(List *self, tBoundBox *box)` (0x331e90): collects
/// into `self`'s instance array the instances whose bounds overlap `box`, and into its patch array
/// the overlapping patches, walking the Nash grid's eight octant roots. The delete count is
/// copied from the grid, the instance and patch counts are cleared, and the typed count ends at -1
/// (not collected).
fn overlap_list_gather_objects_and_instances(c: &mut Cpu, list: u32, box_reg: u64) -> R<()> {
    framed(c, FRAME, |c, ctx| {
        let grid = rd32(c, at(list, LIST_NASH));
        let deletes = read_hash(c, grid, |h| h.removals);
        for (coll, array, count) in [
            (CB_INSTANCES, LIST_INSTANCES, LIST_NUM_INSTANCES),
            (CB_PATCHES, LIST_PATCHES, LIST_NUM_PATCHES),
        ] {
            wr32(c, at(ctx, coll + COLL_LIST), at(list, array));
            wr32(c, at(ctx, coll + COLL_COUNT), at(list, count));
            wr32(c, at(ctx, coll + COLL_MAX), MAX_ENTRIES);
            wr32(c, at(ctx, coll + COLL_BOX), box_reg as u32);
        }
        wr32(c, at(list, LIST_DELETE_COUNT), deletes);
        wr32(c, at(list, LIST_NUM_INSTANCES), 0);
        wr32(c, at(list, LIST_NUM_PATCHES), 0);
        for k in 0..GRID_CELLS {
            gather_cell(c, grid, k, ctx, box_reg)?;
        }
        wr32(c, at(list, LIST_NUM_TYPED), !0);
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_overlap_list_gather_objects_and_instances(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (list, box_reg) = (arg(c, 0), arg64(c, 1));
    // Nothing in the game calls this one, so it lends the list to the old walk.
    let r = c.lend_object::<OverlapList, _>(list, |c| {
        overlap_list_gather_objects_and_instances(c, list, box_reg)
    });
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0033_1e90,
    a_overlap_list_gather_objects_and_instances,
    "OverlapList_GatherObjectsAndInstances",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, SP as STACK, fill, hold_live};
    use std::cell::Cell;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic (also the
    /// machine salt of this list).
    const GATE: u32 = DATA + 0x8180;
    const MAGIC: u32 = 0x5e0a_0018;
    const ENTRY: u32 = 0x0033_1e90;

    /// The control words (all in `DATA + 0x10000..0x70000`): the call counter, the call number at
    /// which the fakes unwind (`u32::MAX`: none), the outcome the wrapper stores (the `pc` at +8),
    /// the grid the classifier numbers its cells from, the scheduled mutations (call number,
    /// address, value; 12 bytes each), the scripted whole classifier answers (`8 * k` for cell
    /// `k`), the scripted count increments of the two collectors (16 words each) and the journal:
    /// one 0x100-byte slot per call (tag and call number, the registers the callee reads, whole,
    /// from +0x08, the buffer's eight collector words at +0x48 and the two counts they lead to at
    /// +0x68).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const RESULT: u32 = DATA + 0x10010;
    const GRID_WORD: u32 = DATA + 0x10020;
    const MUTS: u32 = DATA + 0x10100;
    const MUT_SLOTS: u32 = 6;
    const SCRIPT: u32 = DATA + 0x10200;
    const ADDS: u32 = DATA + 0x10300;
    const ADDS2: u32 = DATA + 0x10340;
    const JOURNAL: u32 = DATA + 0x12000;
    const SLOT: u32 = 0x100;
    const SLOTS: u32 = 128;

    /// The fixture area (random words, 16-aligned) and what sits in it: the overlap list, the grid
    /// and a second one a mutation swaps in, eight roots, the box and a second one, the spare
    /// count word and array a mutation swaps in, and eight patches (apart from the rest, so that
    /// the appends, which have no capacity check, never reach them).
    const FIXTURE: u32 = DATA + 0x1c000;
    const FIXTURE_WORDS: u32 = 0x1000;
    const LIST: u32 = FIXTURE + 0x40;
    const GRID: u32 = FIXTURE + 0x800;
    const GRID2: u32 = FIXTURE + 0x900;
    const ROOTS: u32 = FIXTURE + 0xa00;
    const ROOT_STRIDE: u32 = 0x40;
    const BOX: u32 = FIXTURE + 0xc00;
    const BOX2: u32 = FIXTURE + 0xc40;
    const COUNT_ALT: u32 = FIXTURE + 0xc80;
    const ARRAY_ALT: u32 = FIXTURE + 0xd00;
    const PATCHES: u32 = FIXTURE + 0x2000;
    const PATCH_STRIDE: u32 = 0x180;
    const PATCH_COUNT: u32 = 8;

    const FLOATS: [f32; 10] = [
        0.0, -0.0, 0.5, 1.0, -1.0, 2.5, 100.0, -75.25, 3.0e38, 1.0e-40,
    ];

    thread_local! {
        /// The paths this test thread's fakes and fixtures saw (the bits below).
        static SEEN: Cell<u32> = const { Cell::new(0) };
    }

    const SEEN_CLASSIFY_0: u32 = 1 << 0;
    const SEEN_CLASSIFY_2: u32 = 1 << 1;
    const SEEN_CLASSIFY_OTHER: u32 = 1 << 2;
    const SEEN_INSIDE: u32 = 1 << 3;
    const SEEN_SUBTREE: u32 = 1 << 4;
    const SEEN_RECURSIVE: u32 = 1 << 5;
    const SEEN_LATER_CELL: u32 = 1 << 6;
    const SEEN_LAST_CELL: u32 = 1 << 7;
    const SEEN_EMPTY_CELL: u32 = 1 << 8;
    const SEEN_COUNT: u32 = 1 << 9;
    const SEEN_COUNT2: u32 = 1 << 10;
    const SEEN_UNWIND: u32 = 1 << 11;
    const SEEN_MUTATION: u32 = 1 << 12;
    const SEEN_HIT: u32 = 1 << 13;
    const SEEN_CHAIN2: u32 = 1 << 14;
    const SEEN_HITS2: u32 = 1 << 15;
    const SEEN_CHILD_ZERO: u32 = 1 << 16;
    const SEEN_BOX_ALT: u32 = 1 << 17;
    const SEEN_COUNT_ALT: u32 = 1 << 18;
    const SEEN_ARRAY_ALT: u32 = 1 << 19;
    const SEEN_ALIAS: u32 = 1 << 20;
    const SEEN_NO_PATCHES: u32 = 1 << 21;
    const SEEN_BOX_UPPER: u32 = 1 << 22;
    const SEEN_BOX_OVERWRITTEN: u32 = 1 << 23;
    /// Bit `SEEN_FAIL + i`: the first failing compare of a patch (of the six) was `i`.
    const SEEN_FAIL: u32 = 24;
    const SEEN_ALL: u32 = (1 << 30) - 1;

    fn note(bit: u32) {
        SEEN.with(|s| s.set(s.get() | bit));
    }

    fn seen() -> u32 {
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

    fn put_f(c: &mut Cpu, a: u32, v: f32) {
        put32(c, a, v.to_bits());
    }

    fn pick(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A multiple of one half in `lo..=hi`.
    fn half(r: &mut Rng, lo: i32, hi: i32) -> f32 {
        lo as f32 + (r.next_u32() % (2 * (hi - lo) as u32 + 1)) as f32 * 0.5
    }

    /// A float's bits: mostly one of the given values, sometimes an edge case (denormal, NaN,
    /// infinity, ...).
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    /// An argument register for the low word `v`: sign-extended, one time in four with a random
    /// upper half (the old body hands such registers on whole or uses their low word only).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    fn in_fixture(a: u32) -> bool {
        (FIXTURE..FIXTURE + 4 * FIXTURE_WORDS - 0x200).contains(&a)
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
                note(match v {
                    BOX2 => SEEN_BOX_ALT,
                    COUNT_ALT => SEEN_COUNT_ALT,
                    ARRAY_ALT => SEEN_ARRAY_ALT,
                    _ => 0,
                });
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
    /// ones the callee reads) from +0x08, the buffer's eight collector words at +0x48 and the two
    /// counts they lead to at +0x68. Then apply the scheduled mutations; `None` when this call is
    /// the scripted unwind (`pc` is set to the unwind address). The call number otherwise.
    fn enter(c: &mut Cpu, tag: u32, regs: &[usize]) -> Option<u32> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let buf = c.g[SP][0] as u32;
        let slot = JOURNAL + SLOT * (n % SLOTS);
        put32(c, slot, tag);
        put32(c, slot + 4, n);
        for (i, &reg) in regs.iter().enumerate() {
            let v = reg64(c, reg);
            put64(c, slot + 8 + 8 * i as u32, v);
        }
        for i in 0..8 {
            let w = c.bus.read32(buf + 4 * i);
            put32(c, slot + 0x48 + 4 * i, w);
        }
        for (i, off) in [CB_INSTANCES + COLL_COUNT, CB_PATCHES + COLL_COUNT]
            .into_iter()
            .enumerate()
        {
            let count_at = c.bus.read32(buf + off);
            let count = c.bus.read32(count_at);
            put32(c, slot + 0x68 + 4 * i as u32, count);
        }
        let boxp = c.bus.read32(buf + CB_PATCHES + COLL_BOX);
        if (PATCHES..PATCHES + PATCH_STRIDE * PATCH_COUNT).contains(&boxp) {
            note(SEEN_BOX_OVERWRITTEN);
        }
        mutate(c, n);
        if n == c.bus.read32(UNWIND_AT) {
            note(SEEN_UNWIND);
            c.pc = 0xdead_0000 | n << 4;
            return None;
        }
        Some(n)
    }

    /// What a gather callee does to the two counts (the scripted increments of call `n`).
    fn add_counts(c: &mut Cpu, n: u32) {
        let buf = c.g[SP][0] as u32;
        for (coll, table, bit) in [
            (CB_INSTANCES, ADDS, SEEN_COUNT),
            (CB_PATCHES, ADDS2, SEEN_COUNT2),
        ] {
            let count_at = c.bus.read32(buf + coll + COLL_COUNT);
            let add = c.bus.read32(table + 4 * (n % 16));
            let count = c.bus.read32(count_at).wrapping_add(add);
            put32(c, count_at, count);
            if add != 0 {
                note(bit);
            }
        }
    }

    /// The first of the six compares (in the order the old body makes them) that fails for the
    /// patch `p` against the box `boxp`, or `None` when the patch overlaps.
    fn first_fail(c: &mut Cpu, boxp: u32, p: u32) -> Option<u32> {
        let pairs = [
            (boxp + BOX_MIN, p + PATCH_MAX),
            (p + PATCH_MIN, boxp + BOX_MAX),
            (boxp + BOX_MIN + 4, p + PATCH_MAX + 4),
            (p + PATCH_MIN + 4, boxp + BOX_MAX + 4),
            (boxp + BOX_MIN + 8, p + PATCH_MAX + 8),
            (p + PATCH_MIN + 8, boxp + BOX_MAX + 8),
        ];
        for (i, (a, b)) in pairs.into_iter().enumerate() {
            let (x, y) = (FpuF32(c.bus.read32(a)), FpuF32(c.bus.read32(b)));
            if !x.le(y) {
                return Some(i as u32);
            }
        }
        None
    }

    /// The coverage of a root's patch chain against the patch collector's box, as the typed body
    /// is about to walk it (only the fixture's own chains: a root outside them is a bug the
    /// oracle reports).
    fn note_root(c: &mut Cpu, root: u32) {
        if !in_fixture(root) {
            return;
        }
        let buf = c.g[SP][0] as u32;
        let boxp = c.bus.read32(buf + CB_PATCHES + COLL_BOX);
        if !in_fixture(boxp) {
            return;
        }
        if (0..ROOT_CHILDREN).any(|j| c.bus.read32(root + 4 * j) == 0) {
            note(SEEN_CHILD_ZERO);
        }
        let mut p = c.bus.read32(root + ROOT_PATCHES);
        if p == 0 {
            note(SEEN_NO_PATCHES);
        }
        let (mut len, mut hits) = (0, 0);
        while p != 0 && in_fixture(p) && len < 16 {
            len += 1;
            match first_fail(c, boxp, p) {
                None => {
                    hits += 1;
                    note(SEEN_HIT);
                }
                Some(i) => note(1 << (SEEN_FAIL + i)),
            }
            p = c.bus.read32(p);
        }
        if len >= 2 {
            note(SEEN_CHAIN2);
        }
        if hits >= 2 {
            note(SEEN_HITS2);
        }
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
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
        // `SpatialKey_ClassifyAABB(cell, box)` (reads `a0`, `a1`): the scripted whole answer of
        // the cell (by its number in the grid); both registers logged.
        fake_classify s10 OVERRIDE_00328360 f_00328360__generated |c| {
            let cell = c.g[A0][0] as u32;
            enter(c, 1, &[A0, A1])?;
            let k = cell.wrapping_sub(c.bus.read32(GRID_WORD)) / CELL_SIZE % GRID_CELLS;
            let v = c.bus.read64(SCRIPT + 8 * k);
            note(match v {
                0 => SEEN_CLASSIFY_0,
                2 => SEEN_CLASSIFY_2,
                _ => SEEN_CLASSIFY_OTHER,
            });
            if k > 0 {
                note(SEEN_LATER_CELL);
            }
            if k == GRID_CELLS - 1 {
                note(SEEN_LAST_CELL);
            }
            Some(v)
        };
        // `Cell_GatherObjects(context, root)` (reads `a0`, `a1`): both logged with the buffer; the
        // two counts grow by the scripted increments; the root's patch chain is rated.
        fake_gather s11 OVERRIDE_003309D8 f_003309d8__generated |c| {
            let root = c.g[A1][0] as u32;
            let n = enter(c, 2, &[A0, A1])?;
            note(SEEN_INSIDE);
            add_counts(c, n);
            note_root(c, root);
            Some(fakes::mix(n as u64))
        };
        // `Cell_GatherObjInstSubtree(child, context)` (reads `a0`, `a1`).
        fake_subtree s11 OVERRIDE_00340C20 f_00340c20__generated |c| {
            let n = enter(c, 3, &[A0, A1])?;
            note(SEEN_SUBTREE);
            add_counts(c, n);
            Some(fakes::mix(n as u64 ^ 1 << 40))
        };
        // `Cell_GatherObjInstRecursive(flags, context, context, box, root, cell)` (reads `a0`..`a3`,
        // `t0`, `t1`): all six logged whole.
        fake_recursive s11 OVERRIDE_0033A3D8 f_0033a3d8__generated |c| {
            let n = enter(c, 4, &[A0, A1, A2, A3, T0, T1])?;
            note(SEEN_RECURSIVE);
            add_counts(c, n);
            Some(fakes::mix(n as u64 ^ 2 << 40))
        };
    }

    /// The outcome the oracle compares: the `pc` (the unwind address when a callee unwound; the
    /// function is `void`, so there is no `v0`).
    fn outcome(c: &mut Cpu) {
        let pc = c.pc;
        put32(c, RESULT + 8, pc);
    }

    fn old_gather(c: &mut Cpu) {
        ssx3_ee::s11::f_00331e90__generated(c);
        outcome(c);
    }

    fn typed_gather(c: &mut Cpu) {
        a_overlap_list_gather_objects_and_instances(c);
        outcome(c);
    }

    /// A scrambled machine at the entry, the fakes armed, the stack window zeroed, the counter, the
    /// unwind and the mutations reset and the fixture area full of random words (a store that is
    /// missing or in another order shows in the RAM diff), then `fix` (with the seed).
    fn run(fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        SEEN.with(|s| s.set(0));
        fakes::boundary_mapped(
            old_gather,
            typed_gather,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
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
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn assert_seen(all: u32) {
        assert_eq!(
            seen() & all,
            all,
            "paths never exercised: {:#x}",
            all & !seen()
        );
    }

    // --- The fixture. ---------------------------------------------------------------------------

    /// The bounds of a patch against the box `bmin`/`bmax` (per axis, in halves so that all six
    /// compares pass; equal edges pass too). `fail` makes compare `j` (axis `j / 2`; even: the
    /// box's minimum below the patch's maximum, odd: the patch's minimum below the box's maximum)
    /// fail by a half or two (the others still pass, so `j` is the first that fails); `edge` (one
    /// patch in seven) replaces one of the six floats by an edge case (denormal, NaN, ...).
    fn put_patch(
        c: &mut Cpu,
        r: &mut Rng,
        p: u32,
        bmin: &[f32; 3],
        bmax: &[f32; 3],
        fail: Option<u32>,
    ) {
        let mut words = [0u32; 6];
        for a in 0..3 {
            let mut pmin = bmax[a] - half(r, 0, 2);
            let mut pmax = bmin[a] + half(r, 0, 2);
            if let Some(j) = fail.filter(|j| *j / 2 == a as u32) {
                let slack = [0.5, 2.0][r.next_u32() as usize % 2];
                if j % 2 == 0 {
                    pmax = bmin[a] - slack;
                } else {
                    pmin = bmax[a] + slack;
                }
            }
            words[a] = pmin.to_bits();
            words[3 + a] = pmax.to_bits();
        }
        if r.next_u32() % 7 == 0 {
            let i = r.next_u32() as usize % 6;
            words[i] = r.edge_f32();
        }
        for (i, w) in words.into_iter().enumerate() {
            put32(c, p + PATCH_MIN + 4 * i as u32, w);
        }
    }

    /// A gather over a grid of eight cells. Patches: eight, the next link of each a later patch or
    /// zero (the chains stay acyclic whatever a mutation does), the head words (`+0x24`: a patch
    /// used as a root has one) zero or a patch, the words in between random (they are only passed
    /// on as children); one in three overlaps the box, the others fail one of the six compares
    /// (and one in seven has an edge-case float). Roots: eight, the children zero one time in
    /// three (the children are only handed to the walker), the patch head zero one time in four or
    /// a patch. Each cell has a root (one in six does not: skipped without a classification); the
    /// classifier answers per cell 0, 2, 1, 1 << 32, 2 | 1 << 32, -1, 3 and a word with a zero low
    /// half (the answers that are not 0 and not exactly 2 skip the cell); the box register and the
    /// list register carry a random upper half one time in four (the box goes on whole); the
    /// callees add scripted counts to the two collectors' counts. The list's two arrays hold zero
    /// or patches (the aliasing seeds read them as roots, and as chain heads).
    ///
    /// Every third seed aliases (the class is `(seed / 3) % 4`): the grid sits on the list so that
    /// the first cell's root word is the list's instance count (zeroed first: no root; the others'
    /// words are in the instance array: the roots are put there), or its delete count (copied
    /// first: the root is what the grid's delete count word held), or the first cell's root word is
    /// the patch count (zeroed) and the others sit in the patch array (the appends write patches
    /// over them), or the roots point into the patch array (their children and heads are the
    /// array's words, which the appends change).
    ///
    /// Mutations (up to six, at calls 0..11) rewrite: a cell's root word (the next cells' are read
    /// after the calls before them), a root's child word, a root's patch head, a patch's next link
    /// (to a later patch or zero), the buffer's patch collector words (the box pointer, the count
    /// pointer, the array: re-read by every append and every compare, and the box pointer a later
    /// patch walk), a box float, a patch float, the list's grid word (it is read once: a negative
    /// control), or a count word. Every seventh seed that does not alias is the overwrite case: its
    /// very first call points the patch array at the buffer's own box pointer word, the count
    /// scripts are zero, one chain of three patches (the first overlaps the box; no other mutation)
    /// hangs on the first cell's root: the first append overwrites the box pointer with a patch,
    /// and the next compare reads that patch as the box (three appends reach the flag bytes and
    /// no further: the old body keeps its cell pointers in the words after them, and the typed
    /// body, which does not, is not asked to reproduce a collector that overwrites them).
    /// The unwind is at any of the first 20 calls (not in the overwrite case).
    fn gather_world(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let alias = seed % 3 == 2;
        let class = (seed / 3) % 4;
        let overwrite = seed % 7 == 3 && !alias;
        let buf = (c.g[SP][0] as u32).wrapping_sub(FRAME);
        let patch = |i: u32| PATCHES + PATCH_STRIDE * i;
        let root = |i: u32| ROOTS + ROOT_STRIDE * i;
        if alias {
            note(SEEN_ALIAS);
        }

        let (mut bmin, mut bmax) = ([0f32; 3], [0f32; 3]);
        for a in 0..3usize {
            bmin[a] = half(r, -4, 0);
            bmax[a] = bmin[a] + half(r, 0, 4);
            let lo = half(r, -6, 2);
            let hi = lo + half(r, 0, 6);
            let k = 4 * a as u32;
            put_f(c, BOX + BOX_MIN + k, bmin[a]);
            put_f(c, BOX + BOX_MAX + k, bmax[a]);
            put_f(c, BOX2 + BOX_MIN + k, lo);
            put_f(c, BOX2 + BOX_MAX + k, hi);
        }
        put32(c, COUNT_ALT, r.next_u32() % 8);

        for i in 0..PATCH_COUNT {
            let p = patch(i);
            let next = if i + 1 < PATCH_COUNT && r.next_u32() % 3 != 0 {
                patch(i + 1 + r.next_u32() % (PATCH_COUNT - 1 - i))
            } else {
                0
            };
            put32(c, p, next);
            for j in 1..ROOT_CHILDREN {
                let w = r.next_u32();
                put32(c, p + 4 * j, w);
            }
            let head = if r.next_u32() % 2 == 0 {
                0
            } else {
                patch(r.next_u32() % PATCH_COUNT)
            };
            put32(c, p + ROOT_PATCHES, head);
            let fail = match r.next_u32() % 3 {
                0 => None,
                _ => Some(r.next_u32() % 6),
            };
            put_patch(c, r, p, &bmin, &bmax, fail);
        }
        if overwrite {
            // One chain of three patches, the first of which overlaps: at most three appends,
            // which stay within the buffer's words up to the flag bytes (the old body keeps its
            // cell pointers in the words after them).
            for i in 0..3 {
                put32(c, patch(i), if i < 2 { patch(i + 1) } else { 0 });
            }
            put_patch(c, r, patch(0), &bmin, &bmax, None);
        }
        if r.next_u32() % 9 == 0 {
            let off = [
                BOX_MIN,
                BOX_MIN + 4,
                BOX_MIN + 8,
                BOX_MAX,
                BOX_MAX + 4,
                BOX_MAX + 8,
            ];
            let a = BOX + off[r.next_u32() as usize % 6];
            let w = r.edge_f32();
            put32(c, a, w);
        }

        for i in 0..8 {
            let b = root(i);
            for j in 0..ROOT_CHILDREN {
                let w = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                };
                put32(c, b + 4 * j, w);
            }
            let head = if r.next_u32() % 4 == 0 {
                0
            } else {
                patch(r.next_u32() % PATCH_COUNT)
            };
            put32(c, b + ROOT_PATCHES, head);
        }
        if overwrite {
            for i in 0..8 {
                put32(c, root(i) + ROOT_PATCHES, if i == 0 { patch(0) } else { 0 });
            }
        }

        for w in 0..0x81 {
            let a = LIST + LIST_INSTANCES + 4 * w;
            if a == LIST + LIST_NUM_PATCHES {
                continue;
            }
            let v = if r.next_u32() % 2 == 0 {
                0
            } else {
                patch(r.next_u32() % PATCH_COUNT)
            };
            put32(c, a, v);
        }

        let mut roots = [0u32; 8];
        for (k, t) in roots.iter_mut().enumerate() {
            let empty = r.next_u32() % 6 == 0 && !(overwrite && k == 0);
            *t = if empty {
                note(SEEN_EMPTY_CELL);
                0
            } else if alias && class == 2 {
                LIST + LIST_PATCHES + 4 * (r.next_u32() % 24)
            } else if overwrite {
                root(k as u32)
            } else {
                root(r.next_u32() % 8)
            };
        }
        let grid = match (alias, class) {
            (true, 0) => LIST + LIST_NUM_INSTANCES - CELL_ROOT,
            (true, 1) => LIST + LIST_DELETE_COUNT - CELL_ROOT,
            (true, 3) => LIST + LIST_NUM_PATCHES - CELL_ROOT,
            _ => GRID,
        };
        for (k, t) in roots.iter().enumerate() {
            put32(c, grid + CELL_SIZE * k as u32 + CELL_ROOT, *t);
        }
        if alias && class == 1 {
            let w = if r.next_u32() % 4 == 0 {
                0
            } else {
                root(r.next_u32() % 8)
            };
            put32(c, grid + GRID_DELETE_COUNT, w);
        }
        for k in 0..GRID_CELLS {
            let w = if r.next_u32() % 4 == 0 {
                0
            } else {
                root(r.next_u32() % 8)
            };
            put32(c, GRID2 + CELL_SIZE * k + CELL_ROOT, w);
        }
        put32(c, LIST + LIST_NASH, grid);
        put32(c, GRID_WORD, grid);

        for i in 0..GRID_CELLS {
            let v = pick(
                r,
                &[
                    0,
                    0,
                    0,
                    2,
                    2,
                    2,
                    1,
                    1 << 32,
                    2 | 1 << 32,
                    !0,
                    3,
                    0xdead_beef_0000_0000,
                ],
            );
            put64(c, SCRIPT + 8 * i, if overwrite && i == 0 { 0 } else { v });
        }
        for i in 0..16 {
            let w = if r.next_u32() % 2 == 0 {
                0
            } else {
                1 + r.next_u32() % 3
            };
            put32(c, ADDS + 4 * i, w);
            let w2 = if overwrite || r.next_u32() % 2 == 0 {
                0
            } else {
                1 + r.next_u32() % 3
            };
            put32(c, ADDS2 + 4 * i, w2);
        }

        if overwrite {
            let sub = buf + CB_PATCHES;
            schedule(c, 0, 0, sub + COLL_LIST, sub + COLL_BOX);
        }
        for slot in 0..MUT_SLOTS {
            if overwrite || r.next_u32() % 2 == 0 {
                continue;
            }
            let n = r.next_u32() % 12;
            let sub = buf + CB_PATCHES;
            let (addr, v) = match r.next_u32() % 11 {
                0 => {
                    let cell = r.next_u32() % GRID_CELLS;
                    let t = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        root(r.next_u32() % 8)
                    };
                    (grid + CELL_SIZE * cell + CELL_ROOT, t)
                }
                1 => {
                    let v = if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    };
                    (
                        root(r.next_u32() % 8) + 4 * (r.next_u32() % ROOT_CHILDREN),
                        v,
                    )
                }
                2 => {
                    let v = if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        patch(r.next_u32() % PATCH_COUNT)
                    };
                    (root(r.next_u32() % 8) + ROOT_PATCHES, v)
                }
                3 => {
                    let i = r.next_u32() % (PATCH_COUNT - 1);
                    let v = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        patch(i + 1 + r.next_u32() % (PATCH_COUNT - 1 - i))
                    };
                    (patch(i), v)
                }
                4 => (sub + COLL_BOX, BOX2),
                5 => (sub + COLL_COUNT, COUNT_ALT),
                6 => (sub + COLL_LIST, ARRAY_ALT),
                7 => {
                    let off = [
                        BOX_MIN,
                        BOX_MIN + 4,
                        BOX_MIN + 8,
                        BOX_MAX,
                        BOX_MAX + 4,
                        BOX_MAX + 8,
                    ];
                    let v = fpick(r, &FLOATS);
                    (BOX + off[r.next_u32() as usize % 6], v)
                }
                8 => {
                    let v = fpick(r, &FLOATS);
                    (
                        patch(r.next_u32() % PATCH_COUNT) + PATCH_MIN + 4 * (r.next_u32() % 6),
                        v,
                    )
                }
                9 => (LIST + LIST_NASH, GRID2),
                _ => {
                    let count = [
                        LIST + LIST_NUM_INSTANCES,
                        LIST + LIST_NUM_PATCHES,
                        COUNT_ALT,
                    ];
                    (count[r.next_u32() as usize % 3], r.next_u32() % 4)
                }
            };
            schedule(c, slot, n, addr, v);
        }
        if !overwrite && r.next_u32() % 4 == 0 {
            let n = r.next_u32() % 20;
            put32(c, UNWIND_AT, n);
        }
        let list_reg = junk(r, LIST);
        let box_reg = junk(r, BOX);
        if box_reg >> 32 != 0 {
            note(SEEN_BOX_UPPER);
        }
        c.g[A0][0] = list_reg;
        c.g[A1][0] = box_reg;
        // The incoming `a2`, `a3` and `t0`..`t3` are scrambled by the machine: the body may not
        // use them (the callees that read them get the typed body's own values).
        hold_live::<OverlapList>(c, LIST);
    }

    #[test]
    fn overlap_list_gather_objects_and_instances_boundary() {
        run(&gather_world);
        assert_seen(SEEN_ALL);
    }
}
