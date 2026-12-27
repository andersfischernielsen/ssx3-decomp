//! `worldsphtree` (the world's sphere tree and its Nash grid), native (`docs/plans/single-loop.md`,
//! cluster n10, list `list-n10-intersect-worldsphtree-21`): the `CollSphereTree` constructor
//! (`cWorldSphTree_cWorldSphTree`, 0x3303f0), the overlap list's gather over the grid's eight
//! octant roots (`cOverlapList_getinstances`, 0x330ba8) and the instance callback
//! `Cell_CollideObjectEx` (`StaticObjectCallback_intersectinstance`, 0x336d40).
//!
//! All three work on guest-RAM structures that register-level code still reads and writes (the
//! tree, its owner, the overlap list, the grid, the callback context, the instance records), kept
//! at their layout and reached through the named offsets below. What was PS2-shaped is gone: the
//! constructor's stack temporary becomes the quadword it held, the gather's eight copies of one
//! octant walk become one loop over the cells and one walk over a root's children, and the
//! callback's goto-style test chain becomes the three paths it is (static box, active
//! sub-object, neither) and one collect. The volume tests are `FpuF32` compares (the PS2 total
//! order) and the constructor's box math is `FpuF32` add and subtract.
//!
//! The only memory below `sp` is the gather's callback buffer (`CB_*`, a genuine legacy ABI
//! buffer: the register-level `Cell_GatherObjects` family reads the instance array, the count
//! pointer, the capacity and the box from it, and writes the flag bytes at `CB_FLAGS`), laid out
//! as the old frame had it.
//!
//! Calls into register-level code are made by address with whole 64-bit registers (`call_args`:
//! `a0`..`a3`, `t0`..`t3`; the ones a callee does not read are zero). The callee ABI, read from
//! the primary disassembly and Ghidra (`target/gate/native/n10/worldsphtree-21/{areads,flow}.py`
//! list the registers each callee reads before writing them; a register not named is not read):
//!
//! | callee | reads |
//! |---|---|
//! | 0x32c590 `SphereTree_GetRadius` | `a0`; the radius is in `f0` |
//! | 0x317d70 `EA_MemAllocNamed` | `a0` (size), `a2`, `a3` (both zero); the name in `a1` is not read |
//! | 0x32c508 `SphereTree_ctor` | `a0` (it calls 0x32c540 `SphereTree_ResetTransform`, `a0` only) |
//! | 0x328360 `SpatialKey_ClassifyAABB` | `a0`, `a1` |
//! | 0x3309d8 `Cell_GatherObjects` | `a0`, `a1`; `a2`..`t3` reach only the slot 44/45 virtuals below |
//! | 0x340a40 `Cell_GatherObjectsSubtree` | `a0` (child), `a1` (context); forwards both to 0x3309d8 |
//! | 0x338920 `Cell_GatherObjectsRecursive` | `a0`..`a3`, `t0`, `t1` (six); `t2`/`t3` reach only 0x3309d8 |
//! | 0x334888 `Collide_VolumeObject` | `a0`..`a3`, `t0` (five; `t1`..`t3` are written before they are read) |
//! | slot 44/45 virtuals (`{ short delta; short; fn }` at `+0x160`/`+0x168` of the sub-object's vtable) | `a0` only |
//!
//! The virtual slots, closed over every vtable a sub-object can have: the sub-object's vtable
//! pointer is `lw(sub + 0xc)`; of the 690 `_vtbl` symbols in `symbol_addrs.txt` the 25 instance-node
//! vtables (20 store their pointer at `+0xc`, five animation nodes at other offsets) resolve to
//! four pairs, all with delta zero (every other vtable with 46 or more entries, the `cFE*`, `cUI*`,
//! `tWP*`, memory-card and graphics classes, stores its pointer at another offset): 0x360a10 /
//! 0x360a18 (`cInstanceNode`: zero), 0x361568 / 0x361570 (`cFlexBridgeNode`: one, `this + 0x90`),
//! 0x361770 / 0x361778 (`cFloatingNode`: one; `lw(this + 0x1c)`, then 0x352b88 or `lw(this + 0x78)`)
//! and 0x3569d0 / 0x356a00 (`cMoveNode`: through `lw(this + 0x1c)` and 0x352b88
//! `tModifierBlock_getBoundBox`, whose own virtual, slot 12, resolves to seven `this`-only leaves
//! 0x361910, 0x361a28, 0x361ad8, 0x361b58, 0x361be0, 0x361d18 and 0x360b80; the other modifier
//! classes' targets 0x360b40, 0x360cf0, 0x360d38 and 0x346060 read `a0` only too). So every
//! virtual call below reads `a0` and nothing else, and its `a1` (the sub-object, as the old body
//! passed it) is not read either; it is passed anyway. That closes the dropped-argument audit rows
//! of this list: the incoming `a2`/`a3` (and `t0`..`t3`) of 0x336d40 reach only the first virtual
//! call at 0x336e28 (everything after it overwrites `a3` at 0x336eec and `a2` at 0x336ef4), so they
//! are unused; 0x3410c0 `Cell_CollideObjectsSubtree` never reads `a2`/`a3`/`t0`..`t3`, it only
//! forwards them to 0x336d40 (0x3410e8) and to its own recursion, so its pairs are unused by
//! induction; and 0x3309d8's pending `a2`/`a3` rows are unused for the same reason.
//!
//! The 64-bit audit (the old bodies forward and test whole registers): the constructor hands the
//! owner register on whole (`SphereTree_GetRadius`), tests the flag register as a whole (`!= 0`
//! in 64 bits) and returns the `this` register whole; the allocation's `v0` is handed on whole to
//! `SphereTree_ctor` (its low word is stored). The gather forwards the box register whole
//! (`ClassifyAABB` and the recursive collector's `a3`) and tests the classifier's answer whole (`0`:
//! inside, exactly `2`: crossing, anything else, an upper half with a zero low word included:
//! skipped). `Cell_CollideObjectEx` forwards the node register whole to `Collide_VolumeObject`,
//! tests `hasBoundBox`'s answer whole (an upper half with a zero low word is a hit) and uses
//! `getBoundBox`'s and `Collide_VolumeObject`'s answers by their low words. Every other value
//! the old bodies test came out of a `lw`/`lh`, so it is the same as its 32-bit value
//! (sign-extended where the old code handed the register on).
//!
//! Order of memory accesses kept from the old bodies (stores can alias their own inputs):
//! - the constructor stores the vtable, the two zero words, the flag and the owner words first, then
//!   reads the owner's sphere quadword (`lq`: the low four address bits are ignored), keeps it as a
//!   value across the radius call, stores the centre, plus and minus quadwords (`sq`, same
//!   alignment), and only then allocates; the node pointer is stored last;
//! - the gather reads the grid and its delete count before its stores, reads the first root after
//!   zeroing the instance count (the count word can be that root's word), reads each root after
//!   the calls of the previous cell, and the children of a root one by one after each call;
//! - the callback reads the flags and the mode word first, the query after the virtual calls (the
//!   instance's sub-object is read again for the second call), and the collect reads the count
//!   pointer, the capacity, the count, the array and the query in that order and re-reads the
//!   count pointer after `Collide_VolumeObject`.
//!
//! Not reproduced on purpose: cycle charges, the stack frames and saved registers of the old
//! bodies, the constructor's stack temporary, the FPU condition bit and `f0`/`f1` leftovers, the
//! register garbage after each function (`v0` of the two void ones, `v1`, `a*`, `t*`, `s*`), and
//! the stale argument registers the old bodies leave for callees that do not read them
//! (`t1` = the array in front of `Collide_VolumeObject`, `t2`/`t3` of the gather's recursive
//! collector).
//!
//! Uncertain: the vtable scan is static (a vtable whose pointer is stored from a computed address
//! would be missed); that 0x334888 does not read `t1`..`t3` before writing them is read from its
//! entry dataflow only, its own virtual calls (`Collide_VolumeObject`'s unit) are not closed here;
//! the C++ reference (`cWorldSphTree_cWorldSphTree`, `cOverlapList_getinstances`,
//! `StaticObjectCallback_intersectinstance`) is a readability aid, the generated twins are the
//! authority.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{NashHash, read_cell, read_hash};
use ssx3_game_base::race::OverlapList;

type R<T> = Result<T, Unwound>;

// --- Layouts (named offsets). ------------------------------------------------------------------

/// The `CollSphereTree`: the owner-less flag (one when the constructor's third argument is
/// zero), two zeroed words, the plus corner, the minus corner and the centre (quadwords at
/// `+0x20`, `+0x30`, `+0x40`), the vtable, the owner (twice) and the node storage.
const TREE_FLAG: u32 = 0x00;
const TREE_W4: u32 = 0x04;
const TREE_W8: u32 = 0x08;
const TREE_PLUS: u32 = 0x20;
const TREE_MINUS: u32 = 0x30;
const TREE_CENTRE: u32 = 0x40;
const TREE_VTABLE: u32 = 0x50;
const TREE_OWNER: u32 = 0x60;
const TREE_OWNER_COPY: u32 = 0x64;
const TREE_NODES: u32 = 0x68;
/// The tree's vtable, the name and the size (bytes) of its node storage.
const TREE_VTABLE_ADDR: u32 = 0x0048_e5f0;
const NODE_STORAGE_NAME: u32 = 0x0048_e550;
const NODE_STORAGE_SIZE: u32 = 0x140;
/// The owner's sphere quadword (centre and `w`).
const OWNER_SPHERE: u32 = 0x80;
/// `1.0f`, the `w` lane of the plus and minus corners.
const ONE: FpuF32 = FpuF32(0x3f80_0000);

/// The overlap list: the Nash grid, the grid's delete count copied at gather time, the instance
/// count (zeroed by the gather), the instance array (`MAX_INSTANCES` words) and the patch and
/// typed counts (both -1: not collected).
const LIST_NASH: u32 = 0x00;
const LIST_DELETE_COUNT: u32 = 0x04;
const LIST_NUM_INSTANCES: u32 = 0x08;
const LIST_INSTANCES: u32 = 0x0c;
const LIST_NUM_PATCHES: u32 = 0x10c;
const LIST_NUM_TYPED: u32 = 0x210;
const MAX_INSTANCES: u32 = 0x40;

/// The Nash grid: the root cell is the grid itself, the other seven follow at `CELL_SIZE` (a cell's
/// sphere tree root at `CELL_TREE`); the delete count follows the last cell. A tree root holds
/// `TREE_CHILDREN` child pointers.
const GRID_CELLS: u32 = 8;
#[cfg(test)]
const CELL_SIZE: u32 = 0x14;
#[cfg(test)]
const CELL_TREE: u32 = 0x10;
#[cfg(test)]
const GRID_DELETE_COUNT: u32 = 0xa0;
/// A cell's key (four words), as the recursion reads it.
const KEY_BYTES: u32 = 0x10;
const TREE_CHILDREN: u32 = 8;

/// The callback buffer the gather builds below `sp` and hands to the register-level walkers: the
/// instance array, the pointer to the count, the capacity, the box, and the eight flag bytes the
/// recursive collector writes.
const CB_INSTANCES: u32 = 0x00;
const CB_NUMBER: u32 = 0x04;
const CB_MAXIMUM: u32 = 0x08;
const CB_BOX: u32 = 0x0c;
const CB_FLAGS: u32 = 0x10;
/// The frame of the old `OverlapList_GatherObjects` (the buffer lives at its bottom).
const FRAME: u32 = 0xa0;

/// The `Cell_CollideObjectEx` context (`StaticObjectCallback`): the query volume, the contact
/// array, its capacity, the pointer to the count and whether ridable instances are included.
const CTX_QUERY: u32 = 0x00;
const CTX_RECORDS: u32 = 0x04;
const CTX_MAX: u32 = 0x08;
const CTX_COUNT: u32 = 0x0c;
const CTX_RIDABLE: u32 = 0x10;
/// The kind `Collide_VolumeObject` is asked for: fixed instances only, or ridable ones too.
const MODE_FIXED: u32 = 1;
const MODE_RIDABLE: u32 = 3;

/// The query volume: the maximum corner at `+0x20`, the minimum corner at `+0x30` (x, y, z, 4
/// bytes apart).
const VOL_MAX: u32 = 0x20;
const VOL_MIN: u32 = 0x30;

/// An instance record: the flags (static box at `+0x60`/`+0x6c`, or an active sub-object whose
/// box a virtual call returns) and the sub-object.
const NODE_FLAGS: u32 = 0x8;
const NODE_SUB: u32 = 0xc;
const NODE_BOX_MIN: u32 = 0x60;
const NODE_BOX_MAX: u32 = 0x6c;
const NODE_STATIC: u32 = 0x20;
const NODE_ACTIVE: u32 = 0x40;

/// The sub-object: its vtable pointer; the slots (`{ short delta; short; fn }`) of the two
/// methods called (`hasBoundBox`, `getBoundBox`). A box: the minimum corner, then the maximum
/// corner at `+0x10`.
const SUB_VTABLE: u32 = 0xc;
const VT_HAS_BOX: u32 = 0x160;
const VT_BOX: u32 = 0x168;
const BOX_MAX: u32 = 0x10;
/// A contact record is 0x80 bytes.
const REC_SHIFT: u32 = 7;

// --- Guest functions called by address. --------------------------------------------------------

/// `SphereTree_GetRadius(owner)`, the radius in `f0`.
const SPHERE_TREE_RADIUS: u32 = 0x0032_c590;
/// `EA_MemAllocNamed(size, name, 0, 0)`.
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `SphereTree_ctor(storage)`.
const SPHERE_TREE_CTOR: u32 = 0x0032_c508;
/// `SpatialKey_ClassifyAABB(cell, box)`: 0 inside, 2 crossing, else outside.
const CLASSIFY_AABB: u32 = 0x0032_8360;
/// `Cell_GatherObjects(context, root)`.
const GATHER_OBJECTS: u32 = 0x0033_09d8;
/// `Cell_GatherObjectsSubtree(child, context)`.
const GATHER_SUBTREE: u32 = 0x0034_0a40;
/// `Cell_GatherObjectsRecursive(flags, context, context, box, root, cell)`.
const GATHER_RECURSIVE: u32 = 0x0033_8920;
/// `Collide_VolumeObject(query, node, &records[n], max - n, mode)`.
const COLLIDE_VOLUME_OBJECT: u32 = 0x0033_4888;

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

/// `lq` (the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> u128 {
    c.bus.read128(a)
}

/// `sq` (same).
fn wrq(c: &mut Cpu, a: u32, v: u128) {
    c.bus.write128(a, v)
}

/// Four lanes (x, y, z, w) as a quadword.
fn quad(lanes: [FpuF32; 4]) -> u128 {
    lanes
        .iter()
        .enumerate()
        .fold(0, |q, (i, l)| q | (l.0 as u128) << (32 * i))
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

/// Whether the box `min`/`max` (three floats each) overlaps the volume: per axis the box's
/// minimum is below the volume's maximum, then the volume's minimum is below the box's maximum
/// (x, then y, then z, stopping at the first that fails).
fn overlaps(c: &mut Cpu, vol: u32, min: u32, max: u32) -> bool {
    for axis in 0..3 {
        let k = 4 * axis;
        let (lo, hi) = (rdf(c, at(min, k)), rdf(c, at(vol, VOL_MAX + k)));
        if !lo.lt(hi) {
            return false;
        }
        let (lo, hi) = (rdf(c, at(vol, VOL_MIN + k)), rdf(c, at(max, k)));
        if !lo.lt(hi) {
            return false;
        }
    }
    true
}

// --- CollSphereTree constructor. ---------------------------------------------------------------

/// `CollSphereTree* CollSphereTree(this, owner, flag)` (0x3303f0): sets the vtable and the
/// counters, ties the tree to `owner` (`flag` zero: the flag word is one), derives the plus and
/// minus corners of the owner's sphere (centre at `owner + 0x80`, radius from
/// `SphereTree_GetRadius`; `w` is one in both) and stores the centre and the two corners, then
/// allocates the node storage (0x140 bytes) and constructs a sphere tree over it. Returns `this`
/// (the register, whole).
fn world_sph_tree_construct(c: &mut Cpu, this_reg: u64, owner_reg: u64, flag_reg: u64) -> R<u64> {
    let (this, owner) = (this_reg as u32, owner_reg as u32);
    wr32(c, at(this, TREE_VTABLE), TREE_VTABLE_ADDR);
    wr32(c, at(this, TREE_W8), 0);
    wr32(c, at(this, TREE_W4), 0);
    wr32(c, at(this, TREE_FLAG), (flag_reg == 0) as u32);
    wr32(c, at(this, TREE_OWNER_COPY), owner);
    wr32(c, at(this, TREE_OWNER), owner);
    // The sphere is read after those stores (the tree can overlap the owner) and kept as a value:
    // the old body held it in a stack temporary the callees cannot reach.
    let centre = rdq(c, at(owner, OWNER_SPHERE));
    call_args(c, SPHERE_TREE_RADIUS, [owner_reg, 0, 0, 0, 0, 0, 0, 0])?;
    let r = FpuF32(c.f[0]);

    let lane = |i: u32| FpuF32((centre >> (32 * i)) as u32);
    let plus = quad([lane(0) + r, lane(1) + r, lane(2) + r, ONE]);
    let minus = quad([lane(0) - r, lane(1) - r, lane(2) - r, ONE]);
    wrq(c, at(this, TREE_CENTRE), centre);
    wrq(c, at(this, TREE_PLUS), plus);
    wrq(c, at(this, TREE_MINUS), minus);

    call_args(
        c,
        MEM_ALLOC_NAMED,
        [
            NODE_STORAGE_SIZE as u64,
            sx(NODE_STORAGE_NAME),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let nodes = c.g[V0][0];
    call_args(c, SPHERE_TREE_CTOR, [nodes, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, at(this, TREE_NODES), nodes as u32);
    Ok(this_reg)
}

// --- OverlapList_GatherObjects. ----------------------------------------------------------------

/// A root with a tree whose whole subtree is inside the box: the root goes to the callback
/// (`Cell_GatherObjects`), then each of its children, read after the previous call, to the
/// subtree walker.
fn gather_inside(c: &mut Cpu, ctx: u32, tree: u32) -> R<()> {
    call_args(c, GATHER_OBJECTS, [sx(ctx), sx(tree), 0, 0, 0, 0, 0, 0])?;
    for j in 0..TREE_CHILDREN {
        let child = read_cell(c, tree, |n| n.children[j as usize]);
        if child != 0 {
            call_args(c, GATHER_SUBTREE, [sx(child), sx(ctx), 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

/// Octant `k` of the grid: nothing without a tree (read now, after the calls of the previous
/// cell); otherwise the cell is classified against the box. Inside (0): the root and its
/// children go to the callback walkers. Crossing (exactly 2): the cell goes to the recursive
/// collector with its flag byte. Anything else: outside, skipped.
fn gather_cell(c: &mut Cpu, grid: u32, k: u32, ctx: u32, box_reg: u64) -> R<()> {
    let cell = at(grid, NashHash::root_offset(k));
    let tree = read_hash(c, grid, |h| h.roots[k as usize].cell);
    if tree == 0 {
        return Ok(());
    }
    call_args(c, CLASSIFY_AABB, [sx(cell), box_reg, 0, 0, 0, 0, 0, 0])?;
    match c.g[V0][0] {
        0 => gather_inside(c, ctx, tree),
        2 => {
            let args = [
                sx(at(ctx, CB_FLAGS + k)),
                sx(ctx),
                sx(ctx),
                box_reg,
                sx(tree),
                sx(cell),
                0,
                0,
            ];
            // The recursion reads the cell's key (the hash's root) through `t1`.
            c.peek_span(cell, KEY_BYTES, |c| call_args(c, GATHER_RECURSIVE, args))
        }
        _ => Ok(()),
    }
}

/// `void OverlapList_GatherObjects(List *self, tBoundBox *box)` (0x330ba8): collects into
/// `self`'s instance array the instances whose bounds overlap `box`, walking the Nash grid's
/// eight octant roots. The delete count is copied from the grid, the instance count is cleared,
/// and the patch and typed counts end at -1 (not collected).
fn overlap_list_gather_objects(c: &mut Cpu, list: u32, box_reg: u64) -> R<()> {
    framed(c, FRAME, |c, ctx| {
        let grid = rd32(c, at(list, LIST_NASH));
        let deletes = read_hash(c, grid, |h| h.removals);
        wr32(c, at(ctx, CB_INSTANCES), at(list, LIST_INSTANCES));
        wr32(c, at(list, LIST_DELETE_COUNT), deletes);
        wr32(c, at(ctx, CB_NUMBER), at(list, LIST_NUM_INSTANCES));
        wr32(c, at(ctx, CB_MAXIMUM), MAX_INSTANCES);
        wr32(c, at(ctx, CB_BOX), box_reg as u32);
        wr32(c, at(list, LIST_NUM_INSTANCES), 0);
        for k in 0..GRID_CELLS {
            gather_cell(c, grid, k, ctx, box_reg)?;
        }
        wr32(c, at(list, LIST_NUM_TYPED), !0);
        wr32(c, at(list, LIST_NUM_PATCHES), !0);
        Ok(())
    })
}

// --- Cell_CollideObjectEx. ---------------------------------------------------------------------

/// Call the method in slot `slot` of the sub-object's vtable (`this + delta`, the sub-object in
/// `a1`); its whole `v0`.
fn sub_call(c: &mut Cpu, sub: u32, slot: u32) -> R<u64> {
    let vt = rd32(c, at(sub, SUB_VTABLE));
    let delta = c.lh(at(vt, slot)) as u32;
    let f = rd32(c, at(vt, slot + 4));
    call_args(c, f, [sx(at(sub, delta)), sx(sub), 0, 0, 0, 0, 0, 0])?;
    Ok(c.g[V0][0])
}

/// `void Cell_CollideObjectEx(Context *ctx, Instance *node)` (0x336d40): an instance whose box
/// (its own when it has the static bit, which wins; else the one its active sub-object returns,
/// asked for only if it has one) overlaps the query volume is intersected by
/// `Collide_VolumeObject` into the free part of the contact array, and the number of contacts it
/// found is added to the count. The sub-object is never null-checked (as in the old body).
fn cell_collide_object_ex(c: &mut Cpu, ctx: u32, node_reg: u64) -> R<()> {
    let node = node_reg as u32;
    let flags = rd32(c, at(node, NODE_FLAGS));
    let mode = if rd32(c, at(ctx, CTX_RIDABLE)) != 0 {
        MODE_RIDABLE
    } else {
        MODE_FIXED
    };
    if flags & NODE_STATIC != 0 {
        let query = rd32(c, at(ctx, CTX_QUERY));
        if !overlaps(c, query, at(node, NODE_BOX_MIN), at(node, NODE_BOX_MAX)) {
            return Ok(());
        }
    } else if flags & NODE_ACTIVE != 0 {
        let sub = rd32(c, at(node, NODE_SUB));
        if sub_call(c, sub, VT_HAS_BOX)? == 0 {
            return Ok(());
        }
        let sub = rd32(c, at(node, NODE_SUB));
        let boxed = sub_call(c, sub, VT_BOX)? as u32;
        let query = rd32(c, at(ctx, CTX_QUERY));
        if !overlaps(c, query, boxed, at(boxed, BOX_MAX)) {
            return Ok(());
        }
    } else {
        return Ok(());
    }

    let count_at = rd32(c, at(ctx, CTX_COUNT));
    let max = rd32(c, at(ctx, CTX_MAX));
    let n = rd32(c, count_at);
    let records = rd32(c, at(ctx, CTX_RECORDS));
    let query = rd32(c, at(ctx, CTX_QUERY));
    call_args(
        c,
        COLLIDE_VOLUME_OBJECT,
        [
            sx(query),
            node_reg,
            sx(at(records, n << REC_SHIFT)),
            sx(max.wrapping_sub(n)),
            sx(mode),
            0,
            0,
            0,
        ],
    )?;
    let found = c.g[V0][0] as u32;
    let count_at = rd32(c, at(ctx, CTX_COUNT));
    let n = rd32(c, count_at);
    wr32(c, count_at, n.wrapping_add(found));
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_coll_sphere_tree_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_sph_tree_construct(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    if let Ok(this) = r {
        c.g[V0][0] = this;
    }
    done(c, ra, r.map(|_| ()));
}

fn a_overlap_list_gather_objects(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (list, box_reg) = (arg(c, 0), arg64(c, 1));
    // Nothing in the game calls this one, so it lends the list to the old walk.
    let r =
        c.lend_object::<OverlapList, _>(list, |c| overlap_list_gather_objects(c, list, box_reg));
    done(c, ra, r);
}

fn a_cell_collide_object_ex(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_collide_object_ex(c, arg(c, 0), arg64(c, 1));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0033_03f0, a_coll_sphere_tree_ctor, "CollSphereTree_ctor"),
    (
        0x0033_0ba8,
        a_overlap_list_gather_objects,
        "OverlapList_GatherObjects",
    ),
    (
        0x0033_6d40,
        a_cell_collide_object_ex,
        "Cell_CollideObjectEx",
    ),
];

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
    const GATE: u32 = DATA + 0x81d0;
    const MAGIC: u32 = 0x5e0a_001d;
    const CTOR_ENTRY: u32 = 0x0033_03f0;
    const GATHER_ENTRY: u32 = 0x0033_0ba8;
    const COLLIDE_ENTRY: u32 = 0x0033_6d40;

    /// The control words (all in `DATA + 0x10000..0x40000`): the call counter, the call number at
    /// which the fakes unwind (`u32::MAX`: none), the outcome the wrappers store (the whole `v0` at
    /// +0, the `pc` at +8), the grid the classifier numbers its cells from, the radius bits, the
    /// scheduled mutations (call number, address, value; 12 bytes each), the scripted whole answers
    /// (the classifier's answer for cell `k` at `8 * k`, then the allocation's, `hasBoundBox`'s,
    /// `getBoundBox`'s and `Collide_VolumeObject`'s), the scripted count increments (16 words),
    /// the word `Collide_VolumeObject` stores, and the journal: one 0x100-byte slot per call
    /// (tag and call number, the registers the callee reads, whole, from +0x08, five context words
    /// at +0x48 and the count they lead to at +0x5c, a snapshot of the tree at +0x80).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const RESULT: u32 = DATA + 0x10010;
    const GRID_WORD: u32 = DATA + 0x10020;
    const RADIUS_WORD: u32 = DATA + 0x10024;
    const MUTS: u32 = DATA + 0x10100;
    const MUT_SLOTS: u32 = 4;
    const SCRIPT: u32 = DATA + 0x10200;
    const ANS_ALLOC: u32 = DATA + 0x10240;
    const ANS_HAS: u32 = DATA + 0x10248;
    const ANS_BOX: u32 = DATA + 0x10250;
    const ANS_COLLIDE: u32 = DATA + 0x10258;
    const ADDS: u32 = DATA + 0x10300;
    const PATTERN: u32 = DATA + 0x10340;
    const JOURNAL: u32 = DATA + 0x12000;
    const SLOT: u32 = 0x100;
    const SLOTS: u32 = 128;

    /// The fixture area (random words, 16-aligned) and what sits in it. The constructor's: the
    /// tree block, the owner block and the node storage the allocation hands out. The gather's: the
    /// overlap list, the grid, eight trees (0x40 bytes each) and the box. The callback's: the
    /// context, the instance, the volume and the one a mutation swaps in, the two sub-objects and
    /// their vtables, the box `getBoundBox` returns, two count words, a spare word and the
    /// contact array.
    const FIXTURE: u32 = DATA + 0x1c000;
    const FIXTURE_WORDS: u32 = 0x1000;
    const THIS_BLOCK: u32 = FIXTURE + 0x100;
    const OWNER_BLOCK: u32 = FIXTURE + 0x400;
    const NODES: u32 = FIXTURE + 0x800;
    const LIST: u32 = FIXTURE + 0x40;
    const GRID: u32 = FIXTURE + 0x400;
    const TREES: u32 = FIXTURE + 0x600;
    const TREE_STRIDE: u32 = 0x40;
    const BOX_ARG: u32 = FIXTURE + 0x800;
    const CTX: u32 = FIXTURE + 0x000;
    const NODE: u32 = FIXTURE + 0x100;
    const VOL: u32 = FIXTURE + 0x200;
    const VOL2: u32 = FIXTURE + 0x240;
    const SUB: u32 = FIXTURE + 0x300;
    const SUB2: u32 = FIXTURE + 0x340;
    const VT: u32 = FIXTURE + 0x400;
    const VT2: u32 = FIXTURE + 0x600;
    const BOX: u32 = FIXTURE + 0x800;
    const COUNT: u32 = FIXTURE + 0x900;
    const COUNT2: u32 = FIXTURE + 0x910;
    const SPARE: u32 = FIXTURE + 0x920;
    const RECORDS: u32 = FIXTURE + 0xa00;

    const FLOATS: [f32; 10] = [
        0.0, -0.0, 0.5, 1.0, -1.0, 2.5, 100.0, -75.25, 3.0e38, 1.0e-40,
    ];

    thread_local! {
        /// The paths this test thread's fakes and fixtures saw (the bits below).
        static SEEN: Cell<u32> = const { Cell::new(0) };
    }

    const SEEN_RADIUS: u32 = 1 << 0;
    const SEEN_ALLOC: u32 = 1 << 1;
    const SEEN_TREE_CTOR: u32 = 1 << 2;
    const SEEN_FLAG_UPPER: u32 = 1 << 3;
    const SEEN_CLASSIFY_0: u32 = 1 << 4;
    const SEEN_CLASSIFY_2: u32 = 1 << 5;
    const SEEN_CLASSIFY_OTHER: u32 = 1 << 6;
    const SEEN_INSIDE: u32 = 1 << 7;
    const SEEN_SUBTREE: u32 = 1 << 8;
    const SEEN_RECURSIVE: u32 = 1 << 9;
    const SEEN_LATER_CELL: u32 = 1 << 10;
    const SEEN_LAST_CELL: u32 = 1 << 11;
    const SEEN_EMPTY_CELL: u32 = 1 << 12;
    const SEEN_COUNT: u32 = 1 << 13;
    const SEEN_HAS_ZERO: u32 = 1 << 14;
    const SEEN_HAS_HIT: u32 = 1 << 15;
    const SEEN_GET_BOX: u32 = 1 << 16;
    const SEEN_SWAPPED_SUB: u32 = 1 << 17;
    const SEEN_COLLIDE_STATIC: u32 = 1 << 18;
    const SEEN_COLLIDE_DYNAMIC: u32 = 1 << 19;
    const SEEN_BOTH_FLAGS: u32 = 1 << 20;
    const SEEN_MODE_FIXED: u32 = 1 << 21;
    const SEEN_MODE_RIDABLE: u32 = 1 << 22;
    const SEEN_WRAP: u32 = 1 << 23;
    const SEEN_NEITHER: u32 = 1 << 24;
    const SEEN_UNWIND: u32 = 1 << 25;
    const SEEN_MUTATION: u32 = 1 << 26;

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
    /// upper half (the old bodies hand such registers on whole or use their low word only).
    fn junk(r: &mut Rng, v: u32) -> u64 {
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

    /// Open the journal slot of this call: its tag and number, the whole registers `regs` (the ones
    /// the callee reads) from +0x08, the five words of a context at `ctx.0` and the count its word
    /// at offset `ctx.1` points to, and 0x80 bytes of the tree at `snap`. Then apply the scheduled
    /// mutations; `None` when this call is the scripted unwind (`pc` is set to the unwind address).
    /// The call number otherwise.
    fn enter(
        c: &mut Cpu,
        tag: u32,
        regs: &[usize],
        ctx: Option<(u32, u32)>,
        snap: Option<u32>,
    ) -> Option<u32> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + SLOT * (n % SLOTS);
        put32(c, slot, tag);
        put32(c, slot + 4, n);
        for (i, &reg) in regs.iter().enumerate() {
            let v = reg64(c, reg);
            put64(c, slot + 8 + 8 * i as u32, v);
        }
        if let Some((ctx, count_off)) = ctx {
            for i in 0..5 {
                let w = c.bus.read32(ctx.wrapping_add(4 * i));
                put32(c, slot + 0x48 + 4 * i, w);
            }
            let count_at = c.bus.read32(ctx.wrapping_add(count_off));
            let count = c.bus.read32(count_at);
            put32(c, slot + 0x5c, count);
        }
        if let Some(base) = snap {
            for i in 0..32 {
                let w = c.bus.read32(base + 4 * i);
                put32(c, slot + 0x80 + 4 * i, w);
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

    /// What a gather callee does to the instance count (the scripted increment of call `n`).
    fn add_count(c: &mut Cpu, ctx: u32, n: u32) {
        let count_at = c.bus.read32(ctx.wrapping_add(CB_NUMBER));
        let add = c.bus.read32(ADDS + 4 * (n % 16));
        let count = c.bus.read32(count_at).wrapping_add(add);
        put32(c, count_at, count);
        if add != 0 {
            note(SEEN_COUNT);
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
        // `SphereTree_GetRadius(owner)` (reads `a0` only): the scripted radius in `f0`; the
        // tree's block is logged to show which of the constructor's stores came before.
        fake_radius s10 OVERRIDE_0032C590 f_0032c590__generated |c| {
            enter(c, 1, &[A0], None, Some(THIS_BLOCK))?;
            note(SEEN_RADIUS);
            c.f[0] = c.bus.read32(RADIUS_WORD);
            Some(fakes::mix(c.bus.read32(COUNTER) as u64))
        };
        // `EA_MemAllocNamed(size, name, 0, 0)` (reads `a0`, `a2`, `a3`): the scripted whole
        // answer; the tree's block logged.
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            enter(c, 2, &[A0, A1, A2, A3], None, Some(THIS_BLOCK))?;
            note(SEEN_ALLOC);
            Some(c.bus.read64(ANS_ALLOC))
        };
        // `SphereTree_ctor(storage)` (reads `a0` only, returns it): the tree's block logged
        // (the node pointer is stored after this call).
        fake_tree_ctor s10 OVERRIDE_0032C508 f_0032c508__generated |c| {
            enter(c, 3, &[A0], None, Some(THIS_BLOCK))?;
            note(SEEN_TREE_CTOR);
            Some(c.g[A0][0])
        };
        // `SpatialKey_ClassifyAABB(cell, box)`: the scripted whole answer of the cell (by its
        // number in the grid); both registers logged.
        fake_classify s10 OVERRIDE_00328360 f_00328360__generated |c| {
            let cell = c.g[A0][0] as u32;
            enter(c, 4, &[A0, A1], None, None)?;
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
        // `Cell_GatherObjects(context, root)` (reads `a0`, `a1`): both logged with the context;
        // the instance count grows by the scripted increment.
        fake_gather s11 OVERRIDE_003309D8 f_003309d8__generated |c| {
            let ctx = c.g[A0][0] as u32;
            let n = enter(c, 5, &[A0, A1], Some((ctx, CB_NUMBER)), None)?;
            note(SEEN_INSIDE);
            add_count(c, ctx, n);
            Some(fakes::mix(n as u64))
        };
        // `Cell_GatherObjectsSubtree(child, context)` (reads `a0`, `a1`).
        fake_subtree s11 OVERRIDE_00340A40 f_00340a40__generated |c| {
            let ctx = c.g[A1][0] as u32;
            let n = enter(c, 6, &[A0, A1], Some((ctx, CB_NUMBER)), None)?;
            note(SEEN_SUBTREE);
            add_count(c, ctx, n);
            Some(fakes::mix(n as u64 ^ 1 << 40))
        };
        // `Cell_GatherObjectsRecursive(flags, context, context, box, root, cell)` (reads `a0`..`a3`,
        // `t0`, `t1`): all six logged whole.
        fake_recursive s11 OVERRIDE_00338920 f_00338920__generated |c| {
            let ctx = c.g[A1][0] as u32;
            let n = enter(c, 7, &[A0, A1, A2, A3, T0, T1], Some((ctx, CB_NUMBER)), None)?;
            note(SEEN_RECURSIVE);
            add_count(c, ctx, n);
            Some(fakes::mix(n as u64 ^ 2 << 40))
        };
        // `cFlexBridgeNode::hasBoundBox(this)` (0x361568, reads `a0` only): the scripted whole
        // answer.
        fake_has_box s12 OVERRIDE_00361568 f_00361568__generated |c| {
            enter(c, 8, &[A0, A1], Some((CTX, CTX_COUNT)), None)?;
            let v = c.bus.read64(ANS_HAS);
            note(if v == 0 { SEEN_HAS_ZERO } else { SEEN_HAS_HIT });
            Some(v)
        };
        // `cFlexBridgeNode::getBoundBox(this)` (0x361570, reads `a0` only) and
        // `cInstanceNode::getBoundBox(this)` (0x360a18, the vtable the sub-object swapped in
        // by a mutation has): the scripted whole answer.
        fake_get_box s12 OVERRIDE_00361570 f_00361570__generated |c| {
            enter(c, 9, &[A0, A1], Some((CTX, CTX_COUNT)), None)?;
            note(SEEN_GET_BOX);
            Some(c.bus.read64(ANS_BOX))
        };
        fake_get_box_node s12 OVERRIDE_00360A18 f_00360a18__generated |c| {
            enter(c, 10, &[A0, A1], Some((CTX, CTX_COUNT)), None)?;
            note(SEEN_SWAPPED_SUB);
            Some(c.bus.read64(ANS_BOX))
        };
        // `Collide_VolumeObject(query, node, &records[n], max - n, mode)` (reads `a0`..`a3`, `t0`):
        // four pattern words at the array slot (they can land on the count word or on the
        // context's count pointer), the scripted whole answer.
        fake_collide s11 OVERRIDE_00334888 f_00334888__generated |c| {
            enter(c, 11, &[A0, A1, A2, A3, T0], Some((CTX, CTX_COUNT)), None)?;
            let (node, out) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
            let flags = c.bus.read32(node.wrapping_add(NODE_FLAGS));
            if flags & NODE_STATIC != 0 {
                note(SEEN_COLLIDE_STATIC);
                if flags & NODE_ACTIVE != 0 {
                    note(SEEN_BOTH_FLAGS);
                }
            } else {
                note(SEEN_COLLIDE_DYNAMIC);
            }
            note(match c.g[T0][0] {
                1 => SEEN_MODE_FIXED,
                _ => SEEN_MODE_RIDABLE,
            });
            let count_at = c.bus.read32(CTX + CTX_COUNT);
            if c.bus.read32(count_at) >= 0x0200_0000 {
                note(SEEN_WRAP);
            }
            let pattern = c.bus.read32(PATTERN);
            if (FIXTURE..FIXTURE + 4 * FIXTURE_WORDS).contains(&out) {
                for i in 0..4 {
                    c.bus.write32(out + 4 * i, pattern);
                }
            }
            Some(c.bus.read64(ANS_COLLIDE))
        };
    }

    /// The outcome the oracle compares: the `pc` (the unwind address when a callee unwound) and,
    /// when the function returned, its whole `v0` (`with_v0`; the other two are `void`).
    fn outcome(c: &mut Cpu, ra: u64, with_v0: bool) {
        let pc = c.pc;
        put32(c, RESULT + 8, pc);
        if with_v0 && pc == ra as u32 {
            let v = c.g[V0][0];
            put64(c, RESULT, v);
        }
    }

    fn old_ctor(c: &mut Cpu) {
        let ra = c.g[RA][0];
        ssx3_ee::s11::f_003303f0__generated(c);
        outcome(c, ra, true);
    }

    fn typed_ctor(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_coll_sphere_tree_ctor(c);
        outcome(c, ra, true);
    }

    fn old_gather(c: &mut Cpu) {
        let ra = c.g[RA][0];
        ssx3_ee::s11::f_00330ba8__generated(c);
        outcome(c, ra, false);
    }

    fn typed_gather(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_overlap_list_gather_objects(c);
        outcome(c, ra, false);
    }

    fn old_collide(c: &mut Cpu) {
        let ra = c.g[RA][0];
        ssx3_ee::s11::f_00336d40__generated(c);
        outcome(c, ra, false);
    }

    fn typed_collide(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_cell_collide_object_ex(c);
        outcome(c, ra, false);
    }

    /// A scrambled machine at `entry`, the fakes armed, the stack window zeroed, the counter, the
    /// unwind and the mutations reset and the fixture area full of random words (a store that is
    /// missing or in another order shows in the RAM diff), then `fix` (with the seed).
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        SEEN.with(|s| s.set(0));
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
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

    // --- CollSphereTree constructor. -----------------------------------------------------------

    /// A constructor call. The tree block is aligned or (one seed in three) not (the `sq`s ignore
    /// the low four bits); the flag register is zero (flag word one), one, 1 << 32 (non-zero in
    /// 64 bits with a zero low word), -1, 0xffff_ffff_0000_0000 or random; `this`, the owner and the
    /// allocation's answer carry a random upper half one time in four; the sphere's lanes are
    /// mostly round numbers with an edge case (denormal, NaN, infinity) now and then, `w` random;
    /// the radius is a scripted float (also an edge case). Every fourth seed aliases the owner's
    /// sphere quadword with the tree's own stores (the vtable, the flag and counters, the owner
    /// words: the sphere must be read after them) or sits the owner on the tree. Mutations after
    /// the radius call rewrite the owner's sphere (it is held as a value, not re-read) and, after the
    /// allocation, the corner and centre words and the node word (nothing may be stored after
    /// the allocation but the node pointer); the unwind is at any of the three calls.
    fn ctor_world(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let alias = seed % 4 == 3;
        let class = (seed / 4) % 4;
        let this = THIS_BLOCK + if seed % 3 == 1 { r.next_u32() % 16 } else { 0 };
        let owner = if alias {
            let j = r.next_u32() % 16;
            match class {
                0 => this - 0x30 + j,
                1 => this - 0x20 + j,
                2 => this - 0x80 + j,
                _ => this,
            }
        } else {
            OWNER_BLOCK + if seed % 5 == 0 { r.next_u32() % 16 } else { 0 }
        };
        let sphere = (owner + OWNER_SPHERE) & !0xf;
        if !alias || class == 3 {
            for i in 0..3 {
                let w = fpick(r, &FLOATS);
                put32(c, sphere + 4 * i, w);
            }
            let w = r.next_u32();
            put32(c, sphere + 12, w);
        }
        let radius = fpick(r, &FLOATS);
        put32(c, RADIUS_WORD, radius);
        let nodes = junk(r, NODES);
        put64(c, ANS_ALLOC, nodes);

        let flag = pick(
            r,
            &[
                0,
                0,
                0,
                1,
                1 << 32,
                !0,
                0xffff_ffff_0000_0000,
                0x1_0000_0001,
            ],
        );
        if flag == 1 << 32 {
            note(SEEN_FLAG_UPPER);
        }

        for slot in 0..MUT_SLOTS {
            if r.next_u32() % 2 == 0 {
                continue;
            }
            let n = r.next_u32() % 3;
            let i = r.next_u32() % 12;
            let addr = match r.next_u32() % 3 {
                0 => sphere + 4 * (i % 4),
                1 => THIS_BLOCK + TREE_PLUS + 4 * i,
                _ => this + TREE_NODES,
            };
            let v = r.next_u32();
            schedule(c, slot, n, addr, v);
        }
        if r.next_u32() % 3 == 0 {
            let n = r.next_u32() % 3;
            put32(c, UNWIND_AT, n);
        }
        c.g[A0][0] = junk(r, this);
        c.g[A1][0] = junk(r, owner);
        c.g[A2][0] = flag;
    }

    #[test]
    fn coll_sphere_tree_ctor_boundary() {
        run(old_ctor, typed_ctor, CTOR_ENTRY, &ctor_world);
        assert_seen(
            SEEN_RADIUS
                | SEEN_ALLOC
                | SEEN_TREE_CTOR
                | SEEN_FLAG_UPPER
                | SEEN_UNWIND
                | SEEN_MUTATION,
        );
    }

    // --- OverlapList_GatherObjects. ------------------------------------------------------------

    /// A gather over a grid of eight cells. Each cell has a tree (one in six does not: skipped
    /// without a classification) of the eight in the fixture, whose child words are zero one time
    /// in three; the classifier answers per cell 0, 2, 1, 1 << 32, 2 | 1 << 32, -1 and a word with
    /// a zero low half (the three answers that are not 0 and not exactly 2 skip the cell); the box
    /// and the list register carry a random upper half one time in four (the box goes on whole);
    /// the callees add scripted counts to the instance count (the count word is one of the
    /// words the first tree's children read in the aliasing seeds). Mutations (up to four, at calls
    /// 0..9) rewrite a cell's tree pointer (the next cells' are read after the calls before them), a
    /// child word of a tree (read after the call before it) or the instance count; the unwind is
    /// at any of the first 14 calls. Every third seed aliases: the grid sits on the list so that the
    /// first cell's tree word is the list's instance count (zeroed first: no tree) or its delete
    /// count (copied first: the tree), or the first cell's tree overlaps the list's count words,
    /// or another cell's tree overlaps the list's delete count or the grid's own tree words (the
    /// children are read from memory the callees and the mutations change).
    fn gather_world(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let alias = seed % 3 == 2;
        let class = (seed / 3) % 5;
        let mut grid = GRID;
        let mut trees = [0u32; 8];
        for t in trees.iter_mut() {
            *t = if r.next_u32() % 6 == 0 {
                note(SEEN_EMPTY_CELL);
                0
            } else {
                TREES + TREE_STRIDE * (r.next_u32() % 8)
            };
        }
        for i in 0..8 {
            for j in 0..TREE_CHILDREN {
                let w = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                };
                put32(c, TREES + TREE_STRIDE * i + 4 * j, w);
            }
        }
        let k = 1 + r.next_u32() % 7;
        let j = r.next_u32() % 8;
        if alias {
            match class {
                0 => grid = LIST - 8,
                1 => grid = LIST - 0xc,
                2 => trees[0] = LIST + LIST_NUM_INSTANCES - 4 * j,
                3 => trees[k as usize] = LIST + LIST_DELETE_COUNT - 4 * j,
                _ => trees[k as usize] = grid + CELL_TREE - 4 * j,
            }
        }
        for (i, t) in trees.iter().enumerate() {
            put32(c, grid + CELL_SIZE * i as u32 + CELL_TREE, *t);
        }
        if alias && class == 1 {
            put32(c, grid + GRID_DELETE_COUNT, TREES);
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
                    0xdead_beef_0000_0000,
                ],
            );
            put64(c, SCRIPT + 8 * i, v);
        }
        for i in 0..16 {
            let w = if r.next_u32() % 2 == 0 {
                0
            } else {
                1 + r.next_u32() % 3
            };
            put32(c, ADDS + 4 * i, w);
        }

        for slot in 0..MUT_SLOTS {
            if r.next_u32() % 2 == 0 {
                continue;
            }
            let n = r.next_u32() % 10;
            let (addr, v) = match r.next_u32() % 3 {
                0 => {
                    let cell = r.next_u32() % GRID_CELLS;
                    let tree = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        TREES + TREE_STRIDE * (r.next_u32() % 8)
                    };
                    (grid + CELL_SIZE * cell + CELL_TREE, tree)
                }
                1 => {
                    let tree = TREES + TREE_STRIDE * (r.next_u32() % 8);
                    let v = if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    };
                    (tree + 4 * (r.next_u32() % TREE_CHILDREN), v)
                }
                _ => (LIST + LIST_NUM_INSTANCES, r.next_u32() % 4),
            };
            schedule(c, slot, n, addr, v);
        }
        if r.next_u32() % 4 == 0 {
            let n = r.next_u32() % 14;
            put32(c, UNWIND_AT, n);
        }
        c.g[A0][0] = junk(r, LIST);
        c.g[A1][0] = junk(r, BOX_ARG);
        hold_live::<OverlapList>(c, LIST);
    }

    #[test]
    fn overlap_list_gather_objects_boundary() {
        run(old_gather, typed_gather, GATHER_ENTRY, &gather_world);
        assert_seen(
            SEEN_CLASSIFY_0
                | SEEN_CLASSIFY_2
                | SEEN_CLASSIFY_OTHER
                | SEEN_INSIDE
                | SEEN_SUBTREE
                | SEEN_RECURSIVE
                | SEEN_LATER_CELL
                | SEEN_LAST_CELL
                | SEEN_EMPTY_CELL
                | SEEN_COUNT
                | SEEN_UNWIND
                | SEEN_MUTATION,
        );
    }

    // --- Cell_CollideObjectEx. -----------------------------------------------------------------

    /// A box and a volume (three axes each): per axis the volume's maximum and minimum, the box's
    /// minimum and maximum, in halves so that all six compares of `overlaps` pass. `fail` makes
    /// compare `j` (axis `j / 2`; even: box minimum below volume maximum, odd: volume minimum
    /// below box maximum) fail, by a margin of zero (equal), a half or two; `edge` replaces one of
    /// the 12 floats by an edge case (zero, denormal, exponent 255, ...).
    fn put_overlap(
        c: &mut Cpu,
        r: &mut Rng,
        vol: u32,
        min: u32,
        max: u32,
        fail: Option<u32>,
        edge: bool,
    ) {
        let mut words: Vec<(u32, u32)> = Vec::new();
        for a in 0..3u32 {
            let vmin = half(r, -4, 0);
            let vmax = vmin + 1.0 + half(r, 0, 4);
            let mut bmin = vmax - 0.5 - half(r, 0, 4);
            let mut bmax = vmin + 0.5 + half(r, 0, 4);
            if let Some(j) = fail.filter(|j| *j / 2 == a) {
                let slack = [0.0, 0.5, 2.0][r.next_u32() as usize % 3];
                if j % 2 == 0 {
                    bmin = vmax + slack;
                } else {
                    bmax = vmin - slack;
                }
            }
            words.push((at(vol, VOL_MAX + 4 * a), vmax.to_bits()));
            words.push((at(vol, VOL_MIN + 4 * a), vmin.to_bits()));
            words.push((at(min, 4 * a), bmin.to_bits()));
            words.push((at(max, 4 * a), bmax.to_bits()));
        }
        if edge {
            let i = r.next_u32() as usize % words.len();
            words[i].1 = r.edge_f32();
        }
        for (a, v) in words {
            put32(c, a, v);
        }
    }

    /// A call of the callback over an instance. Two seeds in three are random: neither flag bit
    /// (nothing happens), the static bit (the box in the instance), both (static wins) or the
    /// active bit alone (the sub-object's box; the sub-object is never null here: the old body does
    /// not check); `hasBoundBox` answering zero, one, 1 << 32, -1, 2 or a non-zero word with a
    /// zero low half; the vtables' deltas random halfwords (negative too) with a random upper
    /// halfword; `getBoundBox`'s register with a random upper half; the box failing any one of
    /// the six compares (equal, a half or two off; an edge-case operand every seventh seed); the mode
    /// word zero or not (`t0` of the collect is 1 or 3); the count 0 to 3 (bit 25 on one seed in
    /// 13, which the `<< 7` drops), the capacity 0 to 5 (below the count too); the collect fake
    /// answering 0, 1, 2, 3, -1 and words with an upper half (the count adds the low word).
    /// Mutations: in a dynamic instance the first call replaces its sub-object (the second call must
    /// read it again: its vtable, its `this`) and the second call replaces the query volume (the box
    /// is tested against the new one, the old one fails); every seed may also rewrite, at any
    /// call, the count pointer, the count word, the capacity, the array, the mode word or the flags
    /// (the collect reads the count pointer, capacity, count, array and query in that order,
    /// after the calls, and the count pointer once more after the collect). The unwind is at any
    /// of the first three calls. The third seed always collides and aliases the fake's stores with
    /// what is read after the call: the count word inside the array's free part, or the
    /// context's count pointer there (it is read again after). The incoming `a2`, `a3` and `t0`..`t3`
    /// are scrambled: the body may not use them.
    fn collide_world(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let alias = seed % 3 == 2;
        let class = (seed / 3) % 8;
        let kind = if alias {
            1 + 2 * (r.next_u32() % 2)
        } else {
            r.next_u32() % 6
        };
        let mut flags = r.next_u32() & !(NODE_STATIC | NODE_ACTIVE);
        flags |= match kind {
            0 => 0,
            1 => NODE_STATIC,
            2 => NODE_STATIC | NODE_ACTIVE,
            _ => NODE_ACTIVE,
        };
        put32(c, at(NODE, NODE_FLAGS), flags);
        let fail = match r.next_u32() % 12 {
            f if !alias && f < 6 => Some(f),
            _ => None,
        };
        let edge = !alias && r.next_u32() % 7 == 0;
        let dynamic = flags & NODE_STATIC == 0 && flags & NODE_ACTIVE != 0;
        let swap_sub = dynamic && r.next_u32() % 4 == 0;
        let swap_vol = dynamic && r.next_u32() % 4 == 0;
        if flags & (NODE_STATIC | NODE_ACTIVE) == 0 {
            note(SEEN_NEITHER);
        }
        if flags & NODE_STATIC != 0 {
            put_overlap(
                c,
                r,
                VOL,
                at(NODE, NODE_BOX_MIN),
                at(NODE, NODE_BOX_MAX),
                fail,
                edge,
            );
        } else {
            put32(c, at(NODE, NODE_SUB), SUB);
            put32(c, at(SUB, SUB_VTABLE), VT);
            put32(c, at(SUB2, SUB_VTABLE), VT2);
            // The first sub-object is a `cFlexBridgeNode`, the one a mutation swaps in a
            // `cInstanceNode` (its `hasBoundBox`, 0x360a10, is never asked: the first call is on
            // the first one).
            for (vt, has, get) in [
                (VT, 0x0036_1568, 0x0036_1570),
                (VT2, 0x0036_0a10, 0x0036_0a18),
            ] {
                for (slot, f) in [(VT_HAS_BOX, has), (VT_BOX, get)] {
                    let delta = r.next_u32();
                    put32(c, at(vt, slot), delta);
                    put32(c, at(vt, slot + 4), f);
                }
            }
            let has: &[u64] = if alias {
                &[1, 1 << 32, !0, 2, 0xdead_beef_0000_0001]
            } else {
                &[0, 1, 1, 1 << 32, !0, 2, 0xdead_beef_0000_0000]
            };
            let has = pick(r, has);
            put64(c, ANS_HAS, has);
            let boxed = junk(r, BOX);
            put64(c, ANS_BOX, boxed);
            let vol = if swap_vol {
                put32(c, at(VOL, VOL_MAX), (-100.0f32).to_bits());
                VOL2
            } else {
                VOL
            };
            put_overlap(c, r, vol, BOX, at(BOX, BOX_MAX), fail, edge);
        }

        let idx = r.next_u32() % 4;
        let wrap = if r.next_u32() % 13 == 5 {
            0x0200_0000
        } else {
            0
        };
        let (mut records, mut count_at) = (RECORDS, COUNT);
        if alias {
            if class < 4 {
                count_at = RECORDS + idx * 0x80 + 4 * class;
            } else {
                records = CTX + CTX_COUNT - 4 * (class - 4) - idx * 0x80;
            }
        }
        let max = r.next_u32() % 6;
        let ridable = if r.next_u32() % 2 == 0 {
            0
        } else {
            r.next_u32() | 1
        };
        put32(c, at(CTX, CTX_QUERY), VOL);
        put32(c, at(CTX, CTX_RECORDS), records);
        put32(c, at(CTX, CTX_MAX), max);
        put32(c, at(CTX, CTX_COUNT), count_at);
        put32(c, at(CTX, CTX_RIDABLE), ridable);
        put32(c, count_at, idx | wrap);
        let n2 = r.next_u32() % 4;
        put32(c, COUNT2, n2);
        put32(c, PATTERN, SPARE);
        let found = pick(
            r,
            &[0, 1, 2, 3, !0, 1 << 32 | 1, 0xdead_0000_0000_0003, 1 << 32],
        );
        put64(c, ANS_COLLIDE, found);

        if swap_sub {
            schedule(c, 0, 0, at(NODE, NODE_SUB), SUB2);
        }
        if swap_vol {
            schedule(c, 1, 1, at(CTX, CTX_QUERY), VOL2);
        }
        for slot in 2..MUT_SLOTS {
            if r.next_u32() % 2 == 0 {
                continue;
            }
            let n = r.next_u32() % 3;
            let (addr, v) = match r.next_u32() % 6 {
                0 => (at(CTX, CTX_COUNT), COUNT2),
                1 => (count_at, r.next_u32() % 4),
                2 => (at(CTX, CTX_MAX), r.next_u32() % 8),
                3 => (at(CTX, CTX_RIDABLE), r.next_u32()),
                4 => (at(NODE, NODE_FLAGS), r.next_u32()),
                _ => (at(CTX, CTX_RECORDS), RECORDS + 0x80 * (r.next_u32() % 3)),
            };
            schedule(c, slot, n, addr, v);
        }
        if r.next_u32() % 4 == 0 {
            let n = r.next_u32() % 3;
            put32(c, UNWIND_AT, n);
        }
        c.g[A0][0] = junk(r, CTX);
        c.g[A1][0] = junk(r, NODE);
    }

    #[test]
    fn cell_collide_object_ex_boundary() {
        run(old_collide, typed_collide, COLLIDE_ENTRY, &collide_world);
        assert_seen(
            SEEN_HAS_ZERO
                | SEEN_HAS_HIT
                | SEEN_GET_BOX
                | SEEN_SWAPPED_SUB
                | SEEN_COLLIDE_STATIC
                | SEEN_COLLIDE_DYNAMIC
                | SEEN_BOTH_FLAGS
                | SEEN_MODE_FIXED
                | SEEN_MODE_RIDABLE
                | SEEN_WRAP
                | SEEN_NEITHER
                | SEEN_UNWIND
                | SEEN_MUTATION,
        );
    }
}
