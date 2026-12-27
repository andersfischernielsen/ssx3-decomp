//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-22`): the world's cell-tree subtree gathers and the
//! collision constants' static initialiser.
//!
//! `Cell_GatherObjectsSubtree(tree, ctx)` gathers the objects of a tree node into the context
//! (the register-level `Cell_GatherObjects(ctx, tree)`), then does the same for each of the
//! node's eight children. `Cell_GatherObjInstSubtree(tree, ctx)` also appends, between the two,
//! the node's instance list to the context's instance collector (at `ctx + 0x10`: the list, the
//! pointer to its count and the box) for the instances whose bounds overlap the collector's box.
//! `Collision_StaticInit(initialize, priority)` writes the collision sphere-tree constants (56
//! `sV4_3400D8` vectors at `0x4ff2c0` and the eight corner directions of
//! `gSphTreeAlignAxis_c`) when `priority` is `0xffff` and `initialize` is not zero.
//!
//! The nodes, the instances, the context and its collector stay in guest RAM, where the
//! register-level code still reads them, through the named offsets below. The object gather and
//! the recursions are called by address (whichever body is installed there runs), with
//! the whole `a0`/`a1` the old body passes: the child is the loaded word (sign extended), the
//! context and the node pass on as they came in (only the low words are addresses). A child is
//! read after the previous call returned, the collector's box pointer and the instances' links
//! after each append (the appends may write them), and the count word is stored after the
//! element, in the old order. The six box comparisons go through `FpuF32` in the old order and
//! stop at the first miss.
//!
//! The constants of the static initialiser are plain tables: the old body loads each float from
//! the `.lit4` pool (`gp - 0x2cac` upward) or builds `1.0`/`0.5`/`0` as immediates and stores it,
//! nothing else; the sources never overlap the destinations (`0x4ff2c0..0x4ff6c0`, not in the
//! file image) and no store reads one, so the order is free. A test compares the whole block with
//! the old body's output on the image.
//!
//! Argument registers of the callees (the audit of the incoming `a2`/`a3`): both subtree
//! gathers read only `a0` and `a1` of their own, and set nothing else a callee takes: the
//! callees are `Cell_GatherObjects`, which reads `a0` and `a1` and calls the node objects'
//! virtual slots 44/45 with `this` in `a0` only (the slot targets of the instance nodes, resolved
//! from the vtables the objects can hold, and the slot-12 targets of `tModifierBlock_getBoundBox`
//! `0x352b88` they reach, were scanned: `a1`..`t3` are not read by any), and the recursions
//! themselves. So the incoming `a2`/`a3` of `Cell_GatherObjInstSubtree` (the old body overwrites
//! them right after the gather with the list head and the collector's address) and the stale
//! `a2`/`a3`/`t0`..`t3` the old body hands its callees are unread, and the typed side passes zero.
//! The scan is static: a vtable pointer stored from a computed address is not seen (the same
//! limit as the sibling units).
//!
//! Not reproduced on purpose: cycle charges and the event poll at the instance loop's back edge,
//! the 0x30-byte frames with their saved registers and the 0x90-byte frame of the initialiser,
//! stale argument/temporary registers (`v0` included: the functions are `void`), the FPU
//! leftovers (`f0`/`f1` after the box tests, the initialiser's loaded constants), and the
//! condition bit. `f12`/`f13` are never written by the old bodies before their calls, so the
//! callees see the caller's values on both sides.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::read_cell;

type R<T> = Result<T, Unwound>;

// --- Guest functions. -----------------------------------------------------------------------------

/// `Cell_GatherObjects(ctx, tree)`: the objects of a tree node into the context (called by
/// address: register-level).
const GATHER_OBJECTS: u32 = 0x0033_09d8;
/// `Collision_StaticInit(initialize, priority)`.
const COLLISION_STATIC_INIT: u32 = 0x0034_00d8;
/// `Cell_GatherObjectsSubtree(tree, ctx)`.
const GATHER_OBJECTS_SUBTREE: u32 = 0x0034_0a40;
/// `Cell_GatherObjInstSubtree(tree, ctx)`.
const GATHER_OBJINST_SUBTREE: u32 = 0x0034_0c20;

// --- Guest layouts. ---------------------------------------------------------------------------------

/// A tree node: eight child pointers, then (at `+0x24`) the head of its instance list.
#[cfg(test)]
const NODE_CHILDREN: u32 = 0x00;
#[cfg(test)]
const NODE_INSTANCES: u32 = 0x24;
/// The instance list among a node's `lists`.
const LIST_INSTANCES: usize = 1;

/// An instance (the next one at `+0`): its bounds, `min` then `max`, three floats each.
const OBJ_NEXT: u32 = 0x00;
const OBJ_MIN: u32 = 0x158;
const OBJ_MAX: u32 = 0x164;

/// The context's instance collector, and what it holds: the list, the pointer to its count and the
/// pointer to the box the instances are filtered by.
const CTX_INSTANCES: u32 = 0x10;
const COLL_LIST: u32 = 0x00;
const COLL_COUNT: u32 = 0x04;
const COLL_BOX: u32 = 0x0c;

/// A box: `min` then `max` (the fourth word of each is unused).
const BOX_MIN: u32 = 0x00;
const BOX_MAX: u32 = 0x10;

/// `Collision_StaticInit`: the priority it initialises at, the first of the 56 `sV4_3400D8`
/// vectors and the `gSphTreeAlignAxis_c` table behind them (eight vectors).
const DEFAULT_INIT_PRIORITY: u64 = 0xffff;
const SV4_BASE: u32 = 0x004f_f2c0;
const ALIGN_AXIS: u32 = 0x004f_f640;
const ONE: u32 = 0x3f80_0000;
const MINUS_ONE: u32 = 0xbf80_0000;

/// The 56 vectors at `SV4_BASE` (bit patterns of the four floats of each).
#[rustfmt::skip]
const SV4: [[u32; 4]; 56] = [
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f000000],
    [0x3effeeb3, 0x3f800000, 0x3f800000, 0],
    [0x3e04a01b, 0x3f800000, 0x3f800000, 0],
    [0x3e65a6c6, 0x3f70b2fb, 0x3f0ae1ac, 0x39d349bf],
    [0x3eee2fbe, 0x3ea4b685, 0x3f7e8d54, 0],
    [0x3e36323c, 0x3f800000, 0x3f800000, 0],
    [0x3ee1e18f, 0x3ed3e8de, 0x3ea46aa1, 0x3ee1309c],
    [0x3f004157, 0x3e7e75bc, 0x3f800000, 0x3f800000],
    [0x3e8dc24c, 0x3f23ba56, 0x3e0975f3, 0],
    [0x3f64c5da, 0x3f06bead, 0x3f01512f, 0x3f5e6517],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0, 0, 0],
    [0x3f800000, 0x3f0ccccd, 0x3f08f5c3, 0x3f0ccccd],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0, 0, 0],
    [0x3f800000, 0, 0, 0],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f48665e, 0x3d7ccd10, 0x3d233376],
    [0x3f800000, 0x3f800000, 0x3f4c7fdc, 0],
    [0x3f7d198b, 0x3f6c4d01, 0x3eafad08, 0],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f4c3255, 0],
    [0x3f800000, 0x3f6c19b1, 0x3eaf0004, 0],
    [0x3f800000, 0x3f48e64b, 0x3d780022, 0x3d266666],
    [0x3f800000, 0x3f4ccccd, 0x3ee66666, 0x3f800000],
    [0x3f800000, 0x3ea80022, 0x3f800000, 0x3eb5332b],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f5c800f, 0x3ec332f0, 0],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3ea61cbd, 0x3f800000, 0],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0, 0],
    [0x3f336178, 0, 0, 0],
    [0x3f800000, 0x3f48690e, 0x3d7b84dc, 0x3d29d51b],
    [0x3f800000, 0x3ea65626, 0x3f800000, 0x3eb4a255],
    [0x3f800000, 0x3f800000, 0x3f4c386d, 0],
    [0x3f800000, 0x3efcccab, 0x3f800000, 0x3efbccd1],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f4ccccd, 0x3f800000, 0x3f4ccccd],
    [0x3f800000, 0x3f800000, 0, 0],
    [0x3f800000, 0x3f800000, 0, 0],
    [0x3f800000, 0x3f800000, 0, 0],
    [0x3f800000, 0x3ea7995f, 0x3f800000, 0x3eb53309],
    [0x3f800000, 0x3f800000, 0x3d79db23, 0x3d1fbe77],
    [0x3f800000, 0x3f800000, 0x3f4cccab, 0],
    [0x3f800000, 0x3f757ffa, 0x3f1d47f1, 0],
    [0x3f800000, 0x3f6db329, 0x3eae1262, 0],
    [0x3f800000, 0x3f5fb2ff, 0x3e7f4cf5, 0x3c8fffbd],
    [0x3f800000, 0x3f48ccbc, 0x3d7b3312, 0x3d219978],
    [0x3f800000, 0, 0x3f800000, 0],
    [0x3f800000, 0x3f800000, 0, 0],
];

// --- Helpers. -------------------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// Call the guest function `f` with whole 64-bit `a0`..`a3` (`gcall` only sets the words); the
/// callees of this unit read `a0` and `a1` only, so the other two are zero.
fn call_regs(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<()> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)
}

/// `f(child, ctx)` for each non-null child of the node, in order; a child is read after the
/// previous call returned (the callee may change the node).
fn each_child(c: &mut Cpu, node: u32, f: u32, ctx: u64) -> R<()> {
    for k in 0..8usize {
        let child = read_cell(c, node, |n| n.children[k]) as i32 as i64 as u64;
        if child != 0 {
            call_regs(c, f, [child, ctx, 0, 0])?;
        }
    }
    Ok(())
}

/// Append the element `o` to the collector `sub` (`list[*count] = o; ++*count`): the element
/// first, then the count.
fn append(c: &mut Cpu, sub: u32, o: u32) {
    let count = rd32(c, sub.wrapping_add(COLL_COUNT));
    let list = rd32(c, sub.wrapping_add(COLL_LIST));
    let n = rd32(c, count);
    wr32(c, list.wrapping_add(n << 2), o);
    wr32(c, count, n.wrapping_add(1));
}

/// The instance's bounds overlap the box (every comparison `<=`, axis by axis: the box's minimum
/// against the instance's maximum, then the instance's minimum against the box's maximum; the
/// first miss ends the test).
fn box_overlaps(c: &mut Cpu, bx: u32, o: u32) -> bool {
    (0..3).all(|axis| {
        let d = 4 * axis;
        let box_min = rdf(c, bx.wrapping_add(BOX_MIN + d));
        let obj_max = rdf(c, o.wrapping_add(OBJ_MAX + d));
        if !box_min.le(obj_max) {
            return false;
        }
        let obj_min = rdf(c, o.wrapping_add(OBJ_MIN + d));
        let box_max = rdf(c, bx.wrapping_add(BOX_MAX + d));
        obj_min.le(box_max)
    })
}

// --- The functions. -------------------------------------------------------------------------------------

/// `Cell_GatherObjectsSubtree(tree, ctx)`: the node's objects into the context, then each child
/// the same. Both arguments pass on whole.
fn cell_gather_objects_subtree(c: &mut Cpu, tree: u64, ctx: u64) -> R<()> {
    call_regs(c, GATHER_OBJECTS, [ctx, tree, 0, 0])?;
    each_child(c, tree as u32, GATHER_OBJECTS_SUBTREE, ctx)
}

/// `Cell_GatherObjInstSubtree(tree, ctx)`: the node's objects into the context, the node's
/// instances whose bounds overlap the collector's box (the box pointer is read again for every
/// instance, the next link after the append) into the collector, then each child the same.
fn cell_gather_objinst_subtree(c: &mut Cpu, tree: u64, ctx: u64) -> R<()> {
    call_regs(c, GATHER_OBJECTS, [ctx, tree, 0, 0])?;
    let node = tree as u32;
    let sub = (ctx as u32).wrapping_add(CTX_INSTANCES);
    let mut o = read_cell(c, node, |n| n.lists[LIST_INSTANCES]);
    while o != 0 {
        let bx = rd32(c, sub.wrapping_add(COLL_BOX));
        if box_overlaps(c, bx, o) {
            append(c, sub, o);
        }
        o = rd32(c, o.wrapping_add(OBJ_NEXT));
    }
    each_child(c, node, GATHER_OBJINST_SUBTREE, ctx)
}

/// One `sV4`: four words from `at`.
fn store_v4(c: &mut Cpu, at: u32, v: [u32; 4]) {
    for (k, w) in v.into_iter().enumerate() {
        wr32(c, at.wrapping_add(4 * k as u32), w);
    }
}

/// `gSphTreeAlignAxis_c`'s vector `i`: the corner direction, `-1`/`1` on x, y and z by the bits
/// 4, 2 and 1 of `i`, and a zero.
fn align_axis_corner(i: u32) -> [u32; 4] {
    let sign = |bit: u32| if i & bit != 0 { ONE } else { MINUS_ONE };
    [sign(4), sign(2), sign(1), 0]
}

/// `Collision_StaticInit(initialize, priority)`: both arguments are compared whole (a
/// `priority` with other upper bits, or an `initialize` that is non-zero only above the low
/// word, counts as it does in the old body). The initialiser has no calls.
fn collision_static_init(c: &mut Cpu, initialize: u64, priority: u64) {
    if priority != DEFAULT_INIT_PRIORITY || initialize == 0 {
        return;
    }
    for (i, v) in SV4.iter().enumerate() {
        store_v4(c, SV4_BASE + 16 * i as u32, *v);
    }
    for corner in 0..8 {
        store_v4(c, ALIGN_AXIS + 16 * corner, align_axis_corner(corner));
    }
}

// --- The adapters and the table. -----------------------------------------------------------------------------

/// Finish a `void` function that made calls: the caller's return address back (nothing if a
/// callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_collision_static_init(c: &mut Cpu) {
    collision_static_init(c, arg64(c, 0), arg64(c, 1));
    crate::abi::ret(c);
}

fn a_cell_gather_objects_subtree(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_gather_objects_subtree(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cell_gather_objinst_subtree(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_gather_objinst_subtree(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        COLLISION_STATIC_INIT,
        a_collision_static_init,
        "Collision_StaticInit",
    ),
    (
        GATHER_OBJECTS_SUBTREE,
        a_cell_gather_objects_subtree,
        "Cell_GatherObjectsSubtree",
    ),
    (
        GATHER_OBJINST_SUBTREE,
        a_cell_gather_objinst_subtree,
        "Cell_GatherObjInstSubtree",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image, fill, fresh};
    use ssx3_ee_rt::cpu::sx;
    use std::cell::Cell;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic (also the
    /// machine salt).
    const GATE: u32 = DATA + 0x81e0;
    const MAGIC: u32 = 0x5e0a_001e;

    // The fakes' state: the call counter, the call index at which a fake unwinds (`u32::MAX`:
    // none), the flag that lets the recursions run the old body on the children (the real tree),
    // the scripted pokes (six `(call index, address, value)` triples: when the fake of that call
    // returns it stores the word, as a callee that changes the tree, the box or the collector
    // would) and the journal (one slot per call: a tag, `a0` and `a1` whole, `f12`, `f13`).
    const COUNTER: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const REAL: u32 = DATA + 0x1_0008;
    const POKES: u32 = DATA + 0x1_0040;
    const POKE_COUNT: u32 = 6;
    const LOG: u32 = DATA + 0x1_0100;
    const LOG_SLOT: u32 = 0x80;
    const LOG_SLOTS: u32 = 96;

    // The fixture: the context with its instance collector, the two boxes, the two count words
    // and lists, a scratch area, the nodes (a strict tree: the children of a node are later
    // nodes) and the pool of instances (their links only point forward; 0x200 bytes each, so
    // that a run of appends starting on one object's bounds cannot reach the next one's link).
    const CTX: u32 = DATA + 0x2_0000;
    const BOX: u32 = DATA + 0x2_0200;
    const BOX2: u32 = DATA + 0x2_0240;
    const COUNT: u32 = DATA + 0x2_0300;
    const COUNT2: u32 = DATA + 0x2_0340;
    const SCRATCH: u32 = DATA + 0x2_0400;
    const LIST: u32 = DATA + 0x2_1000;
    const LIST2: u32 = DATA + 0x2_1800;
    const NODES: u32 = DATA + 0x2_2000;
    const NODE_SIZE: u32 = 0x100;
    const NODE_COUNT: u32 = 12;
    const OBJS: u32 = DATA + 0x2_4000;
    const OBJ_SIZE: u32 = 0x200;
    const OBJ_COUNT: u32 = 32;

    /// The offsets of a box's six used words.
    const BOX_WORDS: [u32; 6] = [0x0, 0x4, 0x8, 0x10, 0x14, 0x18];
    /// Box coordinates: zeros of both signs, units, halves, twos.
    const SMALL: [u32; 8] = [
        0x0000_0000,
        0x8000_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x3f00_0000,
        0xbf00_0000,
        0x4000_0000,
        0xc000_0000,
    ];

    // The bits of `SEEN` (what the fakes and the fixtures saw): 0..7 the recursion called with
    // the root's child `k`, 8..15 the root's slot `k` empty, the instance list of a gathered node
    // empty or not, the failing step 0..5 of the box test of an instance (or 6: it passed), a
    // callee unwound, a poke applied, a node other than the root gathered.
    const B_NULL: u32 = 8;
    const B_EMPTY: u32 = 16;
    const B_LIST: u32 = 17;
    const B_VERDICT: u32 = 18;
    const B_UNWIND: u32 = 30;
    const B_POKED: u32 = 31;
    const B_DEEP: u32 = 32;

    thread_local! {
        static SEEN: Cell<u64> = const { Cell::new(0) };
        /// The walk under test gathers instances: the gather fake classifies the box test.
        static OBJINST: Cell<bool> = const { Cell::new(false) };
    }

    fn see(bit: u32) {
        SEEN.with(|s| s.set(s.get() | 1u64 << bit));
    }

    fn covered(want: &[u32]) {
        let seen = SEEN.with(|s| s.get());
        let missing: Vec<u32> = want
            .iter()
            .copied()
            .filter(|&b| seen & (1u64 << b) == 0)
            .collect();
        assert!(
            missing.is_empty(),
            "branches never reached (bits): {missing:?}"
        );
    }

    /// The bits `first..16` (the root's slots: recursed into, empty) and `extra`.
    fn want(first: u32, extra: &[u32]) -> Vec<u32> {
        (first..16).chain(extra.iter().copied()).collect()
    }

    fn verdicts() -> Vec<u32> {
        (0..7).map(|v| B_VERDICT + v).collect()
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn get32(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn word64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// The register for the word `v`: its sign extension, or (`wide`) a doubleword with the same
    /// low word and a non-zero high word.
    fn word_reg(r: &mut Rng, v: u32, wide: bool) -> u64 {
        let hi = ((r.next_u32() & 0x7fff_fffe) | 1) as u64;
        if wide { hi << 32 | v as u64 } else { sx(v) }
    }

    fn small(r: &mut Rng) -> u32 {
        pick(r, &SMALL)
    }

    fn node_at(i: u32) -> u32 {
        NODES + NODE_SIZE * i
    }

    /// The word of node `i` that holds child `k`.
    fn slot_of(i: u32, k: u32) -> u32 {
        node_at(i) + NODE_CHILDREN + 4 * k
    }

    fn obj_at(i: u32) -> u32 {
        OBJS + OBJ_SIZE * i
    }

    // --- The fake callees (gated by `GATE`: the real bodies run when it is off). -----------------

    /// Count the call; `None` when this call is the scripted unwind (`pc` is set to an address
    /// that is no return address).
    fn enter(c: &mut Cpu) -> Option<u32> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n.wrapping_add(1));
        if n == c.bus.read32(UNWIND_AT) {
            see(B_UNWIND);
            c.pc = 0xdead_0000 | n << 4;
            return None;
        }
        Some(n)
    }

    /// Apply the pokes scripted for call `n`, then return to the caller.
    fn leave(c: &mut Cpu, n: u32) {
        for k in 0..POKE_COUNT {
            let p = POKES + 12 * k;
            if c.bus.read32(p) == n {
                let (a, v) = (c.bus.read32(p + 4), c.bus.read32(p + 8));
                put32(c, a, v);
                see(B_POKED);
            }
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// The journal slot of call `n`: the tag, `a0` and `a1` whole, `f12` and `f13`.
    fn log(c: &mut Cpu, n: u32, tag: u32) {
        let at = LOG + LOG_SLOT * (n % LOG_SLOTS);
        let (a0, a1) = (c.g[A0][0], c.g[A1][0]);
        let (f12, f13) = (c.f[12], c.f[13]);
        put32(c, at, tag);
        put64(c, at + 8, a0);
        put64(c, at + 16, a1);
        put32(c, at + 0x20, f12);
        put32(c, at + 0x24, f13);
    }

    /// What the box test of the walk makes of the node's instances now: the failing step of each
    /// (the x axis's two comparisons, then y's, then z's) or that it passes.
    fn classify(c: &mut Cpu, ctx: u32, node: u32) {
        let bx = get32(c, ctx.wrapping_add(CTX_INSTANCES + COLL_BOX));
        let mut o = get32(c, node.wrapping_add(NODE_INSTANCES));
        see(if o == 0 { B_EMPTY } else { B_LIST });
        for _ in 0..OBJ_COUNT {
            if o == 0 {
                break;
            }
            let mut verdict = 6;
            for step in 0..6u32 {
                let axis = 4 * (step / 2);
                let (lo, hi) = if step % 2 == 0 {
                    (
                        bx.wrapping_add(BOX_MIN + axis),
                        o.wrapping_add(OBJ_MAX + axis),
                    )
                } else {
                    (
                        o.wrapping_add(OBJ_MIN + axis),
                        bx.wrapping_add(BOX_MAX + axis),
                    )
                };
                let (lo, hi) = (FpuF32(get32(c, lo)), FpuF32(get32(c, hi)));
                if !lo.le(hi) {
                    verdict = step;
                    break;
                }
            }
            see(B_VERDICT + verdict);
            o = get32(c, o.wrapping_add(OBJ_NEXT));
        }
    }

    /// `Cell_GatherObjects(ctx, node)`: journals both whole (the old body leaves `a2`/`a3`
    /// stale), then the pokes, then classifies the node's instances as the loop will see them.
    fn gather_objects(c: &mut Cpu) {
        let Some(n) = enter(c) else {
            return;
        };
        log(c, n, 1);
        let (ctx, node) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        if node != node_at(0) {
            see(B_DEEP);
        }
        leave(c, n);
        if OBJINST.with(Cell::get) {
            classify(c, ctx, node);
        }
    }

    /// One of the subtree walks called on a child: the child (`a0`) and the context (`a1`),
    /// whole.
    fn recurse(c: &mut Cpu, tag: u32) {
        let Some(n) = enter(c) else {
            return;
        };
        let child = c.g[A0][0] as u32;
        if let Some(k) = (0..8).find(|&k| c.bus.read32(slot_of(0, k)) == child) {
            see(k);
        }
        log(c, n, tag);
        leave(c, n)
    }

    macro_rules! gated_fakes {
        ($($name:ident $slot:ident $gen:ident $real:literal $body:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC || ($real && c.bus.read32(REAL) != 0) {
                        return fall_back(c, prev_cell($name), ssx3_ee::s11::$gen);
                    }
                    let f: fn(&mut Cpu) = $body;
                    f(c)
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::s11::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // The recursions run the old body on the children when `REAL` is set (the whole tree is
    // walked by the two bodies); otherwise they only journal.
    gated_fakes! {
        fake_gather_objects OVERRIDE_003309D8 f_003309d8__generated false |c| gather_objects(c);
        fake_objects_subtree OVERRIDE_00340A40 f_00340a40__generated true |c| recurse(c, 2);
        fake_objinst_subtree OVERRIDE_00340C20 f_00340c20__generated true |c| recurse(c, 3);
    }

    // --- The machine. -------------------------------------------------------------------------

    /// A scrambled machine at the old body's entry (the twins need `pc`), the fakes armed, no
    /// pokes and no unwind, then `fix`.
    fn run(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        objinst: bool,
        real: bool,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        SEEN.with(|s| s.set(0));
        OBJINST.with(|o| o.set(objinst));
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                put32(c, COUNTER, 0);
                put32(c, UNWIND_AT, u32::MAX);
                put32(c, REAL, real as u32);
                for k in 0..POKE_COUNT {
                    put32(c, POKES + 12 * k, u32::MAX);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Six scripted pokes: the call after which each is applied (one draw in four: none, else
    /// one of the first `calls`) and the word it stores (`make`).
    fn put_pokes(c: &mut Cpu, r: &mut Rng, calls: u32, make: &dyn Fn(&mut Rng) -> (u32, u32)) {
        for k in 0..POKE_COUNT {
            let n = if r.next_u32() % 4 == 0 {
                u32::MAX
            } else {
                r.next_u32() % calls
            };
            let (addr, v) = make(r);
            let p = POKES + 12 * k;
            put32(c, p, n);
            put32(c, p + 4, addr);
            put32(c, p + 8, v);
        }
    }

    // --- The fixture. -------------------------------------------------------------------------

    #[derive(Clone, Copy, Default)]
    struct Opts {
        /// The node and the context as 64-bit registers with random upper halves (one in two
        /// each).
        wide: bool,
        /// Scripted pokes: callees that change the tree, the box or the collector.
        pokes: bool,
        /// A fake unwinds at a chosen call (two seeds in three).
        unwind: bool,
        /// The collector's list is placed so that the appends land on a word the walk reads
        /// again (see `alias_to`).
        alias: bool,
    }

    /// A word on the given side of `v` for a `<=` comparison: at or above it when `up`, else at
    /// or below (strictly, for a miss): `v` itself, its other zero, the next float, a member of
    /// `SMALL` or a far one.
    fn beside(r: &mut Rng, v: u32, up: bool, strict: bool) -> u32 {
        let f = f32::from_bits(v);
        let sign = if up { 1.0f32 } else { -1.0 };
        let set: Vec<u32> = SMALL
            .iter()
            .copied()
            .filter(|&s| {
                let d = (f32::from_bits(s) - f) * sign;
                if strict { d > 0.0 } else { d >= 0.0 }
            })
            .collect();
        let neighbour = if (f >= 0.0) == up {
            v.wrapping_add(1)
        } else {
            v.wrapping_sub(1)
        };
        match r.next_u32() % 4 {
            0 if !strict => v,
            1 if f != 0.0 => neighbour,
            2 if !strict && f == 0.0 => v ^ 0x8000_0000,
            _ if !set.is_empty() => set[r.next_u32() as usize % set.len()],
            _ => {
                if up {
                    0x4040_0000
                } else {
                    0xc040_0000
                }
            }
        }
    }

    /// The bounds of the instance `o` against the box `bx`: the first `verdict` comparisons of
    /// the six pass (some with equal values, some one step off, `0` against `-0`), the one at
    /// `verdict` misses (a verdict of 6 or 7: all pass), the later ones are free.
    fn put_bounds(c: &mut Cpu, r: &mut Rng, o: u32, bx: u32) {
        let verdict = r.next_u32() % 8;
        for step in 0..6u32 {
            let axis = 4 * (step / 2);
            let miss = step == verdict;
            let free = step > verdict;
            let (at, v) = if step % 2 == 0 {
                let lo = get32(c, bx + BOX_MIN + axis);
                let v = if free {
                    small(r)
                } else {
                    beside(r, lo, !miss, miss)
                };
                (o + OBJ_MAX + axis, v)
            } else {
                let hi = get32(c, bx + BOX_MAX + axis);
                let v = if free {
                    small(r)
                } else {
                    beside(r, hi, miss, miss)
                };
                (o + OBJ_MIN + axis, v)
            };
            put32(c, at, v);
        }
    }

    /// A box: small coordinates (ties and inverted ranges included).
    fn put_box(c: &mut Cpu, r: &mut Rng, at: u32) {
        fill(c, r, at, 8);
        for axis in 0..3 {
            let lo = small(r);
            let hi = if r.next_u32() % 4 == 0 { lo } else { small(r) };
            put32(c, at + BOX_MIN + 4 * axis, lo);
            put32(c, at + BOX_MAX + 4 * axis, hi);
        }
    }

    /// `nodes` nodes of the tree, each later one a child of the root (three in four) or of an
    /// earlier node, in a free slot (a node whose parent is full stays unattached); the other
    /// words of the nodes are random.
    fn tree(c: &mut Cpu, r: &mut Rng, nodes: u32) {
        for i in 0..NODE_COUNT {
            fill(c, r, node_at(i), 0x40);
            for k in 0..8 {
                put32(c, slot_of(i, k), 0);
            }
        }
        for i in 1..nodes {
            let parent = if r.next_u32() % 4 != 0 {
                0
            } else {
                r.next_u32() % i
            };
            let free: Vec<u32> = (0..8)
                .filter(|&k| get32(c, slot_of(parent, k)) == 0)
                .collect();
            if free.is_empty() {
                continue;
            }
            let k = free[r.next_u32() as usize % free.len()];
            put32(c, slot_of(parent, k), node_at(i));
        }
        for k in 0..8 {
            if get32(c, slot_of(0, k)) == 0 {
                see(B_NULL + k);
            }
        }
    }

    /// A chain of none to four instances for every node (from a pool of `OBJ_COUNT`), the
    /// chains following forward links; the number of instances created.
    fn instances(c: &mut Cpu, r: &mut Rng) -> u32 {
        let mut used = 0;
        for i in 0..NODE_COUNT {
            let (mut head, mut prev) = (0, 0);
            for _ in 0..pick(r, &[0, 0, 1, 2, 3, 4]) {
                if used == OBJ_COUNT {
                    break;
                }
                let at = obj_at(used);
                used += 1;
                fill(c, r, at, 0x5c);
                let reference = if r.next_u32() % 4 == 0 { BOX2 } else { BOX };
                put_bounds(c, r, at, reference);
                put32(c, at + OBJ_NEXT, 0);
                if prev == 0 {
                    head = at;
                } else {
                    put32(c, prev + OBJ_NEXT, at);
                }
                prev = at;
            }
            put32(c, node_at(i) + NODE_INSTANCES, head);
        }
        used
    }

    /// A poke a callee of the walk could make: a child slot (none or a later node: the tree
    /// stays a tree), a node's instance head or an instance's link (none or an instance of a
    /// later chain position: forward only), the collector's box pointer, a box word, an
    /// instance's bounds, the collector's list or count pointer or a count.
    fn poke(r: &mut Rng, objs: u32, objinst: bool) -> (u32, u32) {
        let later = |r: &mut Rng, i: u32| -> u32 {
            if i + 1 >= NODE_COUNT || r.next_u32() % 3 == 0 {
                0
            } else {
                node_at(i + 1 + r.next_u32() % (NODE_COUNT - 1 - i))
            }
        };
        let sub = CTX + CTX_INSTANCES;
        let node = r.next_u32() % NODE_COUNT;
        let slot = r.next_u32() % 8;
        match r.next_u32() % 8 {
            2 if objinst => {
                let head = if objs == 0 || r.next_u32() % 3 == 0 {
                    0
                } else {
                    obj_at(r.next_u32() % objs)
                };
                (node_at(node) + NODE_INSTANCES, head)
            }
            3 if objinst && objs > 0 => {
                let j = r.next_u32() % objs;
                let next = if j + 1 >= objs || r.next_u32() % 3 == 0 {
                    0
                } else {
                    obj_at(j + 1 + r.next_u32() % (objs - 1 - j))
                };
                (obj_at(j) + OBJ_NEXT, next)
            }
            4 if objinst => (sub + COLL_BOX, pick(r, &[BOX, BOX2])),
            5 if objinst => {
                let word = pick(r, &[BOX, BOX2]) + pick(r, &BOX_WORDS);
                (word, small(r))
            }
            6 if objinst && objs > 0 => {
                let o = obj_at(r.next_u32() % objs);
                let side = pick(r, &[OBJ_MIN, OBJ_MAX]);
                (o + side + 4 * (r.next_u32() % 3), small(r))
            }
            7 if objinst => match r.next_u32() % 4 {
                0 => (sub + COLL_LIST, LIST2),
                1 => (sub + COLL_COUNT, COUNT2),
                2 => (COUNT, pick(r, &[0, 1, 2, 7, 0xffff_ffff])),
                _ => (COUNT2, pick(r, &[0, 1, 2, 7, 0xffff_ffff])),
            },
            _ => (slot_of(node, slot), later(r, node)),
        }
    }

    /// The collector's list is placed so that the first append (the count `n0`, which also wraps
    /// and is large) writes a word of the kind `kind`: the count word (the last write wins), the
    /// collector's own list pointer, its box pointer, a box word, the bounds of an instance (not
    /// yet tested), a child slot of the root (read after the loop), the root's instance head or
    /// unread words. The words that follow the first one are never links.
    fn alias_to(c: &mut Cpu, r: &mut Rng, objs: u32) {
        let sub = CTX + CTX_INSTANCES;
        let kind = r.next_u32() % 8;
        let target = match kind {
            0 => COUNT,
            1 => sub + COLL_LIST,
            2 => sub + COLL_BOX,
            3 => pick(r, &[BOX, BOX2]) + pick(r, &BOX_WORDS),
            4 if objs > 0 => {
                let side = pick(
                    r,
                    &[OBJ_MIN, OBJ_MIN + 4, OBJ_MIN + 8, OBJ_MAX, OBJ_MAX + 4],
                );
                obj_at(r.next_u32() % objs) + side
            }
            5 => slot_of(0, r.next_u32() % 8),
            6 => node_at(0) + NODE_INSTANCES,
            _ => SCRATCH + 4 * (r.next_u32() % 16),
        };
        let n0 = pick(r, &[0, 1, 2, 3, 0x4000_0000, 0xffff_ffff]);
        put32(c, COUNT, n0);
        put32(c, sub + COLL_LIST, target.wrapping_sub(n0 << 2));
    }

    /// The whole fixture of a walk: the boxes, the tree (and its instances), the collector, the
    /// aliasing, the pokes, the unwind and the argument registers (`a0` the root, `a1` the
    /// context).
    fn walker(c: &mut Cpu, r: &mut Rng, seed: u32, objinst: bool, o: Opts) {
        put_box(c, r, BOX);
        put_box(c, r, BOX2);
        let nodes = 1 + r.next_u32() % NODE_COUNT;
        tree(c, r, nodes);
        let objs = if objinst { instances(c, r) } else { 0 };

        fill(c, r, CTX, 0x10);
        let sub = CTX + CTX_INSTANCES;
        put32(c, sub + COLL_LIST, LIST);
        put32(c, sub + COLL_COUNT, COUNT);
        let bx = if r.next_u32() % 4 == 0 { BOX2 } else { BOX };
        put32(c, sub + COLL_BOX, bx);
        let n0 = pick(r, &[0, 0, 1, 2, 5]);
        put32(c, COUNT, n0);
        let n1 = pick(r, &[0, 1, 3]);
        put32(c, COUNT2, n1);
        if o.alias {
            alias_to(c, r, objs);
        }
        if o.pokes {
            put_pokes(c, r, 12, &|r| poke(r, objs, objinst));
        }
        if o.unwind && seed % 3 != 0 {
            let n = r.next_u32() % 10;
            put32(c, UNWIND_AT, n);
        }

        let w = r.next_u32();
        let root = word_reg(r, node_at(0), o.wide && w & 1 != 0);
        let ctx = word_reg(r, CTX, o.wide && w & 2 != 0);
        c.g[A0][0] = root;
        c.g[A1][0] = ctx;
    }

    fn objects_run(real: bool, o: Opts, want: &[u32]) {
        run(
            GATHER_OBJECTS_SUBTREE,
            ssx3_ee::s11::f_00340a40__generated,
            a_cell_gather_objects_subtree,
            false,
            real,
            &|c, r, seed| walker(c, r, seed, false, o),
        );
        covered(want);
    }

    fn objinst_run(real: bool, o: Opts, want: &[u32]) {
        run(
            GATHER_OBJINST_SUBTREE,
            ssx3_ee::s11::f_00340c20__generated,
            a_cell_gather_objinst_subtree,
            true,
            real,
            &|c, r, seed| walker(c, r, seed, true, o),
        );
        covered(want);
    }

    // --- Cell_GatherObjectsSubtree. -------------------------------------------------------------

    // Branches: `Cell_GatherObjects(ctx, tree)` first (swapped, both whole); then the eight child
    // slots of the root (empty on some seeds, else the recursion with the child, sign extended,
    // and the context whole; the children read in order, after the previous call returned). The
    // recursion is faked: the call journal compares the child, the context, `f12` and `f13`.
    // Every slot must have been empty and recursed into by some seed.
    #[test]
    fn cell_gather_objects_subtree_random() {
        objects_run(false, Opts::default(), &want(0, &[]));
    }

    // The same with the tree and the context as 64-bit registers with random upper halves: they
    // pass on whole and only their low words are addresses.
    #[test]
    fn cell_gather_objects_subtree_wide_registers() {
        let o = Opts {
            wide: true,
            ..Opts::default()
        };
        objects_run(false, o, &want(0, &[]));
    }

    // Callbacks: a callee changes a child slot of a node (none or a later node), at one of the
    // first calls: the next child is read after the previous call returned, never before.
    #[test]
    fn cell_gather_objects_subtree_callbacks() {
        let o = Opts {
            wide: true,
            pokes: true,
            ..Opts::default()
        };
        objects_run(false, o, &want(0, &[B_POKED]));
    }

    // A callee that unwinds (a fake returning elsewhere) ends the walk at once: no later call,
    // the same RAM.
    #[test]
    fn cell_gather_objects_subtree_unwind() {
        let o = Opts {
            wide: true,
            unwind: true,
            ..Opts::default()
        };
        objects_run(false, o, &want(0, &[B_UNWIND]));
    }

    // The real tree: the recursions run the old body on the children, so the two sides walk
    // whole trees (up to twelve nodes: the gather of every node, in the same order, is
    // journaled), with callbacks that change the tree.
    #[test]
    fn cell_gather_objects_subtree_real_tree() {
        let o = Opts {
            wide: true,
            pokes: true,
            ..Opts::default()
        };
        objects_run(true, o, &want(8, &[B_DEEP, B_POKED]));
    }

    // The real tree with a fake that unwinds at a chosen call: nothing runs after it, on either
    // side, at any depth.
    #[test]
    fn cell_gather_objects_subtree_real_tree_unwind() {
        let o = Opts {
            wide: true,
            unwind: true,
            ..Opts::default()
        };
        objects_run(true, o, &want(8, &[B_DEEP, B_UNWIND]));
    }

    // --- Cell_GatherObjInstSubtree. -------------------------------------------------------------

    // Branches: `Cell_GatherObjects(ctx, tree)` first; the node's instance list empty or of one
    // to four instances; each instance's bounds against the collector's box (the six
    // comparisons `<=` in order, the first miss stops: the verdict of every step is reached,
    // equal values and `0`/`-0` pass, a box pointer that is the other box on some seeds);
    // passing instances appended to the collector (the element, then the count; a collector that
    // starts non-empty); the next instance read after the append; then the eight children as for
    // the objects walk.
    #[test]
    fn cell_gather_objinst_subtree_random() {
        let mut extra = verdicts();
        extra.extend([B_EMPTY, B_LIST]);
        objinst_run(false, Opts::default(), &want(0, &extra));
    }

    // The same with the tree and the context on random halves of doublewords.
    #[test]
    fn cell_gather_objinst_subtree_wide_registers() {
        let o = Opts {
            wide: true,
            ..Opts::default()
        };
        let mut extra = verdicts();
        extra.extend([B_EMPTY, B_LIST]);
        objinst_run(false, o, &want(0, &extra));
    }

    // Aliasing: the first append writes a word the walk reads afterwards (see `alias_to`): the
    // count word written twice (the element first, then the count), the collector's own list
    // pointer and box pointer (read again for every instance), the box words the test re-reads,
    // the bounds of an instance not yet tested, the root's child slots and instance head; with a
    // count that wraps and a list pointer that wraps with it.
    #[test]
    fn cell_gather_objinst_subtree_aliasing() {
        let o = Opts {
            wide: true,
            alias: true,
            ..Opts::default()
        };
        objinst_run(false, o, &[B_VERDICT + 6, B_LIST]);
    }

    // Callbacks: a callee changes a child slot, a node's instance head, an instance's link or
    // bounds, the collector's box, list or count pointer, a box word or a count, at one of the
    // first calls (the gathers and the recursions): every word is read after the call, never
    // before; the box pointer again for every instance.
    #[test]
    fn cell_gather_objinst_subtree_callbacks() {
        let o = Opts {
            wide: true,
            pokes: true,
            ..Opts::default()
        };
        objinst_run(false, o, &want(0, &[B_POKED, B_EMPTY, B_LIST]));
    }

    // A callee that unwinds ends the walk at once: no later call, no later append, the same RAM.
    #[test]
    fn cell_gather_objinst_subtree_unwind() {
        let o = Opts {
            wide: true,
            unwind: true,
            ..Opts::default()
        };
        objinst_run(false, o, &want(0, &[B_UNWIND, B_LIST]));
    }

    // The real tree: the recursions run the old body on the children; whole trees of up to
    // twelve nodes with their instance chains are walked by both sides, with callbacks that
    // change the tree, the instances, the box and the collector.
    #[test]
    fn cell_gather_objinst_subtree_real_tree() {
        let o = Opts {
            wide: true,
            pokes: true,
            ..Opts::default()
        };
        let mut extra = verdicts();
        extra.extend([B_DEEP, B_POKED, B_EMPTY, B_LIST]);
        objinst_run(true, o, &want(8, &extra));
    }

    // The real tree with a fake that unwinds at a chosen call.
    #[test]
    fn cell_gather_objinst_subtree_real_tree_unwind() {
        let o = Opts {
            wide: true,
            unwind: true,
            ..Opts::default()
        };
        objinst_run(true, o, &want(8, &[B_DEEP, B_UNWIND, B_LIST]));
    }

    // --- Collision_StaticInit. ------------------------------------------------------------------

    /// The registers of seed `seed`: initialise at `0xffff` (a non-canonical `initialize`, one
    /// that is non-zero only above the low word), skip (`initialize` zero, the priority another
    /// one, with upper bits or the sign extension of `0xffff_ffff`), or random words.
    fn static_init_args(r: &mut Rng, seed: u32) -> (u64, u64) {
        match seed % 12 {
            0 => (1, 0xffff),
            1 => (u64::MAX, 0xffff),
            2 => (1u64 << 32, 0xffff),
            3 => (0, 0xffff),
            4 => (1, 0xfffe),
            5 => (1, 1u64 << 32 | 0xffff),
            6 => (1, u64::MAX),
            7 => (1, 0),
            8 => (1, 0xffff_ffff),
            9 => (word64(r) | 1, 0xffff),
            10 => (word64(r), word64(r)),
            _ => (0, 0),
        }
    }

    /// The machine of the initialiser: the game image (the `.lit4` constants the old body loads),
    /// random words over the table block (it is not in the image: the old body's stores, or
    /// their absence, show), the arguments.
    fn static_init_machine(c: &mut Cpu, seed: u32, initialize: Option<(u64, u64)>) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ COLLISION_STATIC_INIT as u64, 0);
        elf_image(c);
        crate::difftest::colour_pool(c, 0x004a_0444, |k| SV4[k / 4][k % 4]);
        c.pc = COLLISION_STATIC_INIT;
        fill(c, &mut r, SV4_BASE, 4 * SV4.len() as u32 + 32);
        let (a0, a1) = initialize.unwrap_or_else(|| static_init_args(&mut r, seed));
        c.g[A0][0] = a0;
        c.g[A1][0] = a1;
    }

    // Branches: both registers compared whole (`initialize` zero, non-zero in the low word only
    // or in the upper word only; `priority` `0xffff`, `0xfffe`, with upper bits, the sign
    // extension of `0xffff_ffff`, zero, random): the stores of the 56 vectors and the eight
    // corners on a match (the block starts as random words, so every word shows), none otherwise
    // (the block stays as it was). The callee-less body leaves no calls to compare.
    #[test]
    fn collision_static_init_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_003400d8__generated,
            a_collision_static_init,
            SEEDS,
            &|c, seed| static_init_machine(c, seed, None),
            fakes::kernel_map,
            &[],
        );
    }

    // The old body does write the tables the test above compares: on the image it stores the 56
    // vectors and the eight corners of `gSphTreeAlignAxis_c` (the typed constants) over a random
    // block, and leaves the block as it was when the priority does not match.
    #[test]
    fn collision_static_init_old_body_writes_the_tables() {
        let mut c = fresh();
        static_init_machine(&mut c, 1, Some((1, 0xffff)));
        ssx3_ee::s11::f_003400d8__generated(&mut c);
        for (i, v) in SV4.iter().enumerate() {
            for (k, w) in v.iter().enumerate() {
                let at = SV4_BASE + 16 * i as u32 + 4 * k as u32;
                assert_eq!(c.bus.read32(at), *w, "vector {i} word {k}");
            }
        }
        for corner in 0..8u32 {
            for (k, w) in align_axis_corner(corner).iter().enumerate() {
                let at = ALIGN_AXIS + 16 * corner + 4 * k as u32;
                assert_eq!(c.bus.read32(at), *w, "corner {corner} word {k}");
            }
        }

        let mut before = fresh();
        static_init_machine(&mut before, 1, Some((1, 0xfffe)));
        let mut after = fresh();
        static_init_machine(&mut after, 1, Some((1, 0xfffe)));
        ssx3_ee::s11::f_003400d8__generated(&mut after);
        for w in 0..4 * SV4.len() as u32 + 32 {
            let at = SV4_BASE + 4 * w;
            assert_eq!(after.bus.read32(at), before.bus.read32(at), "word {w}");
        }
    }
}
