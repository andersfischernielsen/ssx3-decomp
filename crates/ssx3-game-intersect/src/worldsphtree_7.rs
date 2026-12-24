//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-7`): `OverlapList_GatherAll(list, box)`, the world tree
//! query that gathers the nodes, the objects touching the box and the whole all-lists of the
//! top-level cells (the C++ `visit_2DB8` with its eight inlined cell queries).
//!
//! The overlap list, its grid, the cells and the tree nodes stay in guest RAM where the
//! register-level readers still see them, through the named offsets below. The gather context
//! (three `{ list, count*, cap, box* }` records and the eight tag bytes the recursion forwards)
//! is a scratch buffer on the guest stack: the register-level callees (`Cell_GatherObjects`,
//! `Cell_GatherAllSubtree`, `Cell_GatherAllRecursive`) read and fill it through the pointers
//! they are handed, so it must be real guest memory. The cell loop, the cell classes and the
//! object, all-list and child walks are typed Rust; the callees and `SpatialKey_ClassifyAABB`
//! are called by address with the registers the old body set for them (`call64`: the whole
//! 64-bit registers, `t0` and `t1` for the recursion).
//!
//! Order of the observable work follows the old body, including every reload: the objects' box
//! pointer is read again from the context after each object, the list and count pointers
//! before each append (a callee or an aliased list can change them), the next object, item or
//! child pointer right after the previous one's work, and a cell's tree root once, before its
//! classification (kept across the call). The class is compared as the whole 64-bit `v0`: 0
//! gathers the cell whole, 2 recurses, every other value (a nonzero low word included) skips.
//! The box is handed on whole where the old body hands its register on (`a1` of the
//! classification, `a3` of the recursion).
//!
//! Not reproduced on purpose: cycle charges, the old 0xf0-byte frame, its saved registers and
//! its spill slots (the cell pointers of cells 5 to 7 are recomputed; the old body reloads them
//! from slots no callee writes), the loops' event checks, the FPU leftovers in `f0`/`f1` and the
//! condition bit, the `v0`/`a2`/`a3`/`t*` leftovers the callees do not read, and `v0` (the
//! function is `void`). The read of the next cell's root at the end of a cell and the read at
//! the start of the next one are one read here: no store or call sits between them.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `SpatialKey_ClassifyAABB(cell, box)`: 0 the box lies within the cell, 1 disjoint, 2 partly
/// overlapping.
const CLASSIFY: u32 = 0x0032_8360;
/// `Cell_GatherObjects(ctx, tree)`.
const GATHER_OBJECTS: u32 = 0x0033_09d8;
/// `Cell_GatherAllSubtree(tree, ctx)`.
const GATHER_SUBTREE: u32 = 0x0034_0dc0;
/// `Cell_GatherAllRecursive(tag, ctx, ctx, box, t0 = tree, t1 = cell)`.
const GATHER_RECURSIVE: u32 = 0x0033_b748;

/// The integer argument registers `a0`..`a3`, `t0`..`t3`.
const ARG_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

// --- Guest layouts (`devvydont-ssx3/include/intersect/`). --------------------------------------

/// `OverlapList`: the grid pointer, the grid's stamp copy, the node list with its count, the
/// object list with its count and the all-list with its count.
const LIST_GRID: u32 = 0x0;
const LIST_STAMP: u32 = 0x4;
const LIST_NODE_COUNT: u32 = 0x8;
const LIST_NODES: u32 = 0xc;
const LIST_OBJ_COUNT: u32 = 0x10c;
const LIST_OBJS: u32 = 0x110;
const LIST_ALL_COUNT: u32 = 0x210;
const LIST_ALL: u32 = 0x214;
/// The capacities the context carries: nodes, objects, all-list (entries).
const NODES_CAP: u32 = 0x40;
const OBJS_CAP: u32 = 0x40;
const ALL_CAP: u32 = 0x200;

/// The grid: eight top-level cells (`{ level, x, y, z, root }`, the first at the grid's own
/// address) and the stamp word.
const GRID_STAMP: u32 = 0xa0;
const GRID_CELLS: u32 = 8;
const CELL_SIZE: u32 = 0x14;
const CELL_ROOT: u32 = 0x10;

/// A tree node: the eight children, the objects list and the all-list (each a linked list whose
/// `next` is the first word).
const NODE_CHILDREN: u32 = 0x0;
const NODE_OBJECTS: u32 = 0x24;
const NODE_ALL: u32 = 0x28;
/// An object's box: the minimum corner and the maximum corner (x, y, z words).
const OBJ_MIN: u32 = 0x158;
const OBJ_MAX: u32 = 0x164;
/// The query box: the minimum corner at +0, the maximum corner at +0x10.
const BOX_MAX: u32 = 0x10;

/// The gather context: three records `{ list, count*, cap, box* }` (nodes, objects, all) and the
/// tag bytes of the recursion; the frame is kept 16-byte aligned.
const CTX_LIST: u32 = 0x0;
const CTX_COUNT: u32 = 0x4;
const CTX_CAP: u32 = 0x8;
const CTX_BOX: u32 = 0xc;
const CTX_NODES: u32 = 0x0;
const CTX_OBJS: u32 = 0x10;
const CTX_ALL: u32 = 0x20;
const CTX_TAGS: u32 = 0x30;
const FRAME: u32 = 0x40;

// --- Helpers. ----------------------------------------------------------------------------------

fn plus(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the context the register-level
/// callees fill, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Call the guest function at `f` with whole 64-bit registers `a0`..`a3`, `t0`..`t3` (the
/// ones past the given list keep their values, except `a0`..`a3`, which are zeroed so nothing
/// stale reaches the callee); its whole `v0`.
fn call64(c: &mut Cpu, f: u32, args: &[u64]) -> R<u64> {
    for (i, reg) in ARG_REGS.into_iter().enumerate() {
        if let Some(v) = args.get(i) {
            c.g[reg][0] = *v;
        } else if i < 4 {
            c.g[reg][0] = 0;
        }
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// One `{ list, count*, cap, box* }` record of the context.
fn put_query(c: &mut Cpu, at: u32, list: u32, count: u32, cap: u32, aabb: u32) {
    wr32(c, plus(at, CTX_LIST), list);
    wr32(c, plus(at, CTX_COUNT), count);
    wr32(c, plus(at, CTX_CAP), cap);
    wr32(c, plus(at, CTX_BOX), aabb);
}

/// `q.list[(*q.count)++] = item`: the count pointer, the list pointer and the count are read
/// in this order, the item is stored before the count.
fn append(c: &mut Cpu, q: u32, item: u32) {
    let count = rd32(c, plus(q, CTX_COUNT));
    let list = rd32(c, plus(q, CTX_LIST));
    let n = rd32(c, count);
    wr32(c, plus(list, n << 2), item);
    wr32(c, count, n.wrapping_add(1));
}

/// `a <= b` on the floats at two addresses (`c.le.s`).
fn le_at(c: &mut Cpu, a: u32, b: u32) -> bool {
    let x = rdf(c, a);
    let y = rdf(c, b);
    x.le(y)
}

/// Whether the object's box touches the query box: per axis the box's minimum against the
/// object's maximum, then the object's minimum against the box's maximum, stopping at the
/// first failure.
fn object_overlaps(c: &mut Cpu, obj: u32, aabb: u32) -> bool {
    (0..3u32).all(|axis| {
        let d = 4 * axis;
        le_at(c, plus(aabb, d), plus(obj, OBJ_MAX + d))
            && le_at(c, plus(obj, OBJ_MIN + d), plus(aabb, BOX_MAX + d))
    })
}

/// A cell the box lies within: its root's nodes are gathered by the callee, then the objects
/// of the root whose box touches the query box and its whole all-list are appended, then each
/// child subtree is gathered whole. The object, all-list and child heads are read after the
/// callee ran (it can change them); each child pointer is read after the previous child's call.
fn gather_whole(c: &mut Cpu, ctx: u32, root: u32) -> R<()> {
    call64(c, GATHER_OBJECTS, &[sx(ctx), sx(root)])?;
    let objs = plus(ctx, CTX_OBJS);
    let mut obj = rd32(c, plus(root, NODE_OBJECTS));
    if obj != 0 {
        let mut aabb = rd32(c, plus(objs, CTX_BOX));
        loop {
            if object_overlaps(c, obj, aabb) {
                append(c, objs, obj);
            }
            obj = rd32(c, obj);
            if obj == 0 {
                break;
            }
            aabb = rd32(c, plus(objs, CTX_BOX));
        }
    }
    let mut item = rd32(c, plus(root, NODE_ALL));
    while item != 0 {
        append(c, plus(ctx, CTX_ALL), item);
        item = rd32(c, item);
    }
    let mut child = rd32(c, plus(root, NODE_CHILDREN));
    for k in 0..8u32 {
        if child != 0 {
            call64(c, GATHER_SUBTREE, &[sx(child), sx(ctx)])?;
        }
        if k < 7 {
            child = rd32(c, plus(root, NODE_CHILDREN + 4 * (k + 1)));
        }
    }
    Ok(())
}

/// One top-level cell with a tree: classify the box against it; inside gathers the cell whole,
/// partly overlapping recurses (the tag is an opaque pointer into the context's tag bytes that
/// the recursion only forwards), anything else is skipped.
fn query_cell(c: &mut Cpu, ctx: u32, k: u32, cell: u32, root: u32, aabb: u64) -> R<()> {
    match call64(c, CLASSIFY, &[sx(cell), aabb])? {
        0 => gather_whole(c, ctx, root),
        2 => {
            let tag = sx(plus(ctx, CTX_TAGS + k));
            let args = [tag, sx(ctx), sx(ctx), aabb, sx(root), sx(cell)];
            call64(c, GATHER_RECURSIVE, &args)?;
            Ok(())
        }
        _ => Ok(()),
    }
}

// --- The function. -----------------------------------------------------------------------------

/// `void OverlapList_GatherAll(OverlapList* this, const float* box)` (0x332db8): the grid's
/// stamp is copied into the list, the three counts are reset, then each of the grid's eight
/// cells that has a tree is queried. `aabb` is the whole `a1` register: its low word is the
/// pointer the context and the object tests use, the whole value is what the classification and
/// the recursion are handed.
pub fn overlap_list_gather_all(c: &mut Cpu, this: u32, aabb: u64) -> R<()> {
    // The box is usually a rider's own bounds (`bounds_min`, `bounds_max`).
    c.peek_at(&[aabb as u32], |c| gather_all(c, this, aabb))
}

fn gather_all(c: &mut Cpu, this: u32, aabb: u64) -> R<()> {
    let grid = rd32(c, plus(this, LIST_GRID));
    let stamp = rd32(c, plus(grid, GRID_STAMP));
    framed(c, FRAME, |c, ctx| {
        let b = aabb as u32;
        put_query(
            c,
            plus(ctx, CTX_NODES),
            plus(this, LIST_NODES),
            plus(this, LIST_NODE_COUNT),
            NODES_CAP,
            b,
        );
        put_query(
            c,
            plus(ctx, CTX_OBJS),
            plus(this, LIST_OBJS),
            plus(this, LIST_OBJ_COUNT),
            OBJS_CAP,
            b,
        );
        put_query(
            c,
            plus(ctx, CTX_ALL),
            plus(this, LIST_ALL),
            plus(this, LIST_ALL_COUNT),
            ALL_CAP,
            b,
        );
        wr32(c, plus(this, LIST_STAMP), stamp);
        wr32(c, plus(this, LIST_NODE_COUNT), 0);
        wr32(c, plus(this, LIST_OBJ_COUNT), 0);
        wr32(c, plus(this, LIST_ALL_COUNT), 0);
        let grid = rd32(c, plus(this, LIST_GRID));
        for k in 0..GRID_CELLS {
            let cell = plus(grid, CELL_SIZE * k);
            let root = rd32(c, plus(cell, CELL_ROOT));
            if root != 0 {
                query_cell(c, ctx, k, cell, root, aabb)?;
            }
        }
        Ok(())
    })
}

// --- The override-table adapter. ---------------------------------------------------------------

fn a_overlap_list_gather_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, aabb) = (arg(c, 0), arg64(c, 1));
    let r = overlap_list_gather_all(c, this, aabb);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0033_2db8,
    a_overlap_list_gather_all,
    "OverlapList_GatherAll",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};

    const SEEDS: u32 = 300;
    const ENTRY: u32 = 0x0033_2db8;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8260;
    const MAGIC: u32 = 0x5e0a_0026;
    /// The call counter, the call index at which a fake unwinds (`u32::MAX`: none), the callback
    /// bits, the classification answers (one whole register per cell) and the fakes' log: one
    /// 0xc0-byte slot per call (a tag at +0x00, the registers the callee takes, whole, from
    /// +0x08, the two pointer differences at +0x48 and a copy of the context at +0x58).
    const COUNTER: u32 = DATA + 0x10f00;
    const UNWIND_AT: u32 = DATA + 0x10f04;
    const MASK: u32 = DATA + 0x10f08;
    const SCRIPT: u32 = DATA + 0x10f40;
    const FAKE_LOG: u32 = DATA + 0x11000;
    const SLOT: u32 = 0xc0;
    const SLOTS: u32 = 96;
    const REL: u32 = 0x48;
    const CTX_COPY: u32 = 0x58;
    const STACK: u32 = crate::difftest::SP;
    /// Fixture data (all 16-aligned): the list, the grid, the eight roots (0x40 bytes each),
    /// their 64 children, the objects (0x200 bytes each) and the all-list items (0x40 bytes),
    /// the boxes and the lists and counts the callbacks swap in.
    const THIS: u32 = DATA + 0x20000;
    const GRID: u32 = DATA + 0x21000;
    const ROOTS: u32 = DATA + 0x22000;
    const NODE: u32 = 0x40;
    const CHILDREN: u32 = DATA + 0x23000;
    const OBJS: u32 = DATA + 0x24000;
    const OBJ_SIZE: u32 = 0x200;
    const ALT_OBJ: u32 = DATA + 0x27000;
    const ITEMS: u32 = DATA + 0x28000;
    const ITEM_SIZE: u32 = 0x40;
    const ALT_ITEM: u32 = DATA + 0x28800;
    const BOX: u32 = DATA + 0x29000;
    const BOX2: u32 = DATA + 0x29100;
    const ALT_COUNT: u32 = DATA + 0x29200;
    const ALT_COUNT2: u32 = DATA + 0x29300;
    const ALT_ALIAS: u32 = DATA + 0x2a000;
    const ALT_ALIAS2: u32 = DATA + 0x2b000;
    const ALT_LIST: u32 = DATA + 0x2c000;
    const ALT_LIST2: u32 = DATA + 0x2d000;
    /// The callback bits: the objects callee swaps the objects' box pointer, the objects' list
    /// and count pointers, the all-list's, makes the list pointer and the count pointer one
    /// word (objects, all-list), toggles the object and all-list heads of the root; the
    /// subtree callee changes the next child pointer of its root; the classification changes
    /// the roots of its cell and the next one.
    const M_BOX: u32 = 0x01;
    const M_OBJS_ALT: u32 = 0x02;
    const M_ALL_ALT: u32 = 0x04;
    const M_OBJS_SAME: u32 = 0x08;
    const M_ALL_SAME: u32 = 0x10;
    const M_HEADS: u32 = 0x20;
    const M_CHILD: u32 = 0x40;
    const M_ROOTS: u32 = 0x80;
    const M_ALL: u32 = 0xff;
    /// The tags of the callees in the log.
    const TAG_CLASSIFY: u64 = 1;
    const TAG_OBJECTS: u64 = 2;
    const TAG_SUBTREE: u64 = 3;
    const TAG_RECURSIVE: u64 = 4;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A 64-bit word in guest RAM (little endian).
    fn put64(c: &mut Cpu, at: u32, v: u64) {
        put32(c, at, v as u32);
        put32(c, at + 4, (v >> 32) as u32);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A register for the address `v` whose upper half is not the sign extension (the old body
    /// uses its low word, the box is handed on whole).
    fn noncanonical(r: &mut Rng, v: u32) -> u64 {
        ((r.next_u32() | 1) as u64) << 32 | v as u64
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    /// A whole register for the log. The bodies pass buffers of their own frames, which sit at
    /// other stack addresses in the old and the typed body: a low word in the stack window is
    /// logged as 1 (the upper half is kept).
    fn reg64(c: &mut Cpu, reg: usize) -> u64 {
        let v = c.g[reg][0];
        if (STACK - 0x1000..STACK).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    fn slot_of(n: u32) -> u32 {
        FAKE_LOG + SLOT * (n % SLOTS)
    }

    /// Count the call and log the tag, the registers the callee takes (whole) and, for the
    /// callees that get the context in `ctx`, a copy of it; `None` when this call is the
    /// scripted unwind (`pc` is set to the unwind address).
    fn enter(c: &mut Cpu, tag: u64, regs: &[usize], ctx: Option<usize>) -> Option<u32> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let at = slot_of(n);
        put64(c, at, tag);
        for (i, &reg) in regs.iter().enumerate() {
            let v = reg64(c, reg);
            put64(c, at + 8 + 8 * i as u32, v);
        }
        if let Some(reg) = ctx {
            let q = c.g[reg][0] as u32;
            for i in 0..12 {
                let w = c.bus.read32(q.wrapping_add(4 * i));
                put32(c, at + CTX_COPY + 4 * i, w);
            }
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
            return None;
        }
        Some(n)
    }

    /// Return to the caller with `v0`.
    fn leave(c: &mut Cpu, v0: u64) {
        c.g[V0][0] = v0;
        c.pc = c.g[RA][0] as u32;
    }

    /// What a gather callee does to its context: append to the record at `q` (its list and
    /// count pointers read from the context) while there is room.
    fn push(c: &mut Cpu, q: u32, v: u32) {
        let list = c.bus.read32(q + CTX_LIST);
        let count = c.bus.read32(q + CTX_COUNT);
        let cap = c.bus.read32(q + CTX_CAP);
        let n = c.bus.read32(count);
        if n < cap {
            put32(c, list.wrapping_add(n << 2), v);
            put32(c, count, n + 1);
        }
    }

    /// The classification: its two registers, then the scripted whole answer of the cell; with
    /// the roots bit it changes the root of its cell (after the caller read it) and of the next.
    fn fake_classify(c: &mut Cpu) {
        let Some(n) = enter(c, TAG_CLASSIFY, &[A0, A1], None) else {
            return;
        };
        let cell = c.g[A0][0] as u32;
        let j = cell.wrapping_sub(GRID) / CELL_SIZE;
        if c.bus.read32(MASK) & M_ROOTS != 0 && j < 8 {
            put32(c, cell + CELL_ROOT, ROOTS + NODE * ((j + 3) % 8));
            if j < 7 {
                let next = if n % 2 == 0 {
                    0
                } else {
                    ROOTS + NODE * ((j + 5) % 8)
                };
                put32(c, cell + CELL_SIZE + CELL_ROOT, next);
            }
        }
        let answer = c.bus.read64(SCRIPT + 8 * (j % 8));
        leave(c, answer);
    }

    /// `Cell_GatherObjects(ctx, tree)`: appends the tree to the nodes, then (by the bits)
    /// changes the context's pointers and the tree's heads, as a real callee could.
    fn fake_objects(c: &mut Cpu) {
        let Some(_) = enter(c, TAG_OBJECTS, &[A0, A1], Some(A0)) else {
            return;
        };
        let ctx = c.g[A0][0] as u32;
        let root = c.g[A1][0] as u32;
        push(c, ctx + CTX_NODES, root);
        let mask = c.bus.read32(MASK);
        if mask & M_BOX != 0 {
            put32(c, ctx + CTX_OBJS + CTX_BOX, BOX2);
        }
        if mask & M_OBJS_ALT != 0 {
            put32(c, ctx + CTX_OBJS + CTX_LIST, ALT_LIST);
            put32(c, ctx + CTX_OBJS + CTX_COUNT, ALT_COUNT);
        }
        if mask & M_ALL_ALT != 0 {
            put32(c, ctx + CTX_ALL + CTX_LIST, ALT_LIST2);
            put32(c, ctx + CTX_ALL + CTX_COUNT, ALT_COUNT2);
        }
        if mask & M_OBJS_SAME != 0 {
            put32(c, ctx + CTX_OBJS + CTX_LIST, ALT_ALIAS);
            put32(c, ctx + CTX_OBJS + CTX_COUNT, ALT_ALIAS);
        }
        if mask & M_ALL_SAME != 0 {
            put32(c, ctx + CTX_ALL + CTX_LIST, ALT_ALIAS2);
            put32(c, ctx + CTX_ALL + CTX_COUNT, ALT_ALIAS2);
        }
        if mask & M_HEADS != 0 {
            let objs = c.bus.read32(root + NODE_OBJECTS);
            put32(c, root + NODE_OBJECTS, if objs == 0 { ALT_OBJ } else { 0 });
            let all = c.bus.read32(root + NODE_ALL);
            put32(c, root + NODE_ALL, if all == 0 { ALT_ITEM } else { 0 });
        }
        leave(c, 0x5eed_0000_dead_beef);
    }

    /// `Cell_GatherAllSubtree(tree, ctx)`: appends the child to the all-list; with the child
    /// bit it changes the next child pointer of the root the child belongs to.
    fn fake_subtree(c: &mut Cpu) {
        let Some(_) = enter(c, TAG_SUBTREE, &[A0, A1], Some(A1)) else {
            return;
        };
        let child = c.g[A0][0] as u32;
        let ctx = c.g[A1][0] as u32;
        push(c, ctx + CTX_ALL, child);
        if c.bus.read32(MASK) & M_CHILD != 0 {
            let idx = child.wrapping_sub(CHILDREN) / NODE;
            if idx < 64 && idx % 8 < 7 {
                let slot = ROOTS + NODE * (idx / 8) + NODE_CHILDREN + 4 * (idx % 8 + 1);
                let cur = c.bus.read32(slot);
                put32(c, slot, if cur == 0 { CHILDREN + NODE * 63 } else { 0 });
            }
        }
        leave(c, 0x5eed_0000_dead_beef);
    }

    /// `Cell_GatherAllRecursive(tag, ctx, ctx, box, tree, cell)`: all six registers whole (the
    /// tag and the second context as their distance from the first, which the two bodies lay
    /// out at different stack addresses).
    fn fake_recursive(c: &mut Cpu) {
        let regs = [A0, A1, A2, A3, T0, T1];
        let Some(n) = enter(c, TAG_RECURSIVE, &regs, Some(A1)) else {
            return;
        };
        let (tag, ctx, ctx2) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        let at = slot_of(n);
        put64(c, at + REL, tag.wrapping_sub(ctx) as u64);
        put64(c, at + REL + 8, ctx2.wrapping_sub(ctx) as u64);
        leave(c, 0x5eed_0000_dead_beef);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $body:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) = $body;
                    f(c)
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
        gate_classify s10 OVERRIDE_00328360 f_00328360__generated fake_classify;
        gate_objects s11 OVERRIDE_003309D8 f_003309d8__generated fake_objects;
        gate_subtree s11 OVERRIDE_00340DC0 f_00340dc0__generated fake_subtree;
        gate_recursive s11 OVERRIDE_0033B748 f_0033b748__generated fake_recursive;
    }

    // --- The fixture. --------------------------------------------------------------------------

    /// What a test varies: the registers with random upper halves (`this`, the box), whole
    /// classification answers with nonzero upper halves, the callbacks that may run (bits), the
    /// box placed inside the list so the appends change it, the callee unwinding at a call, and
    /// edge floats in the boxes.
    #[derive(Clone, Copy)]
    struct Opts {
        wide: bool,
        classes: bool,
        mask: u32,
        alias: bool,
        unwind: bool,
        edge: bool,
    }

    const BASIC: Opts = Opts {
        wide: false,
        classes: false,
        mask: 0,
        alias: false,
        unwind: false,
        edge: false,
    };

    /// The floats the boxes are made of.
    const VALS: [f32; 7] = [0.0, 1.0, -1.0, 0.5, 2.0, -0.25, 3.0];

    /// An object: `next`, a box that hits the query box `[0, 1]` (minimum -1, maximum 3), but
    /// for one of the six tests (the object's maximum below the box's minimum or its minimum
    /// above the box's maximum, per axis) that it misses, a hit that touches the box exactly,
    /// or a box of random values (and, with `edge`, an edge float in one of the words).
    fn object(c: &mut Cpu, r: &mut Rng, at: u32, next: u32, edge: bool) {
        fill(c, r, at, 0x80);
        put32(c, at, next);
        let mut v = [-1.0f32, -1.0, -1.0, 3.0, 3.0, 3.0];
        match r.next_u32() % 12 {
            m @ 0..=5 => {
                let (i, val) = [
                    (3, -1.0),
                    (0, 2.0),
                    (4, -1.0),
                    (1, 2.0),
                    (5, -1.0),
                    (2, 2.0),
                ][m as usize];
                v[i] = val;
            }
            6 => v = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
            7 => {
                for x in v.iter_mut() {
                    *x = VALS[r.next_u32() as usize % VALS.len()];
                }
            }
            _ => {}
        }
        let mut bits = v.map(f32::to_bits);
        if edge && r.next_u32() % 2 == 0 {
            bits[r.next_u32() as usize % 6] = r.edge_f32();
        }
        for i in 0..3 {
            put32(c, at + OBJ_MIN + 4 * i, bits[i as usize]);
            put32(c, at + OBJ_MAX + 4 * i, bits[3 + i as usize]);
        }
    }

    /// The query box `[min, max]` (words at +0 and +0x10) at `at`, the lanes between zero.
    fn put_box(c: &mut Cpu, at: u32, min: f32, max: f32) {
        for i in 0..3 {
            put32(c, at + 4 * i, min.to_bits());
            put32(c, at + BOX_MAX + 4 * i, max.to_bits());
        }
    }

    /// The machine of the fixture: the list with its grid (eight cells, three quarters of them
    /// with a tree), the eight trees (children null or not in every slot; no, one or more
    /// objects and items), the classification answers and the callback bits, and the registers.
    fn setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = ENTRY;
        arm(c);
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
        put32(c, COUNTER, 0);
        let unwind_at = if o.unwind {
            r.next_u32() % 14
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

        fill(c, &mut r, THIS, 0x290);
        put32(c, THIS + LIST_GRID, GRID);
        fill(c, &mut r, GRID, 0x2c);
        let (mut objs, mut items) = (0, 0);
        for j in 0..8 {
            let node = ROOTS + NODE * j;
            fill(c, &mut r, node, 0x10);
            for i in 0..8 {
                let child = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    CHILDREN + NODE * (8 * j + i)
                };
                put32(c, node + NODE_CHILDREN + 4 * i, child);
            }
            let n_objs = pick(&mut r, &[0, 0, 1, 2, 3]);
            for m in 0..n_objs {
                let at = OBJS + OBJ_SIZE * (objs + m);
                let next = if m + 1 < n_objs { at + OBJ_SIZE } else { 0 };
                object(c, &mut r, at, next, o.edge);
            }
            let first = if n_objs == 0 {
                0
            } else {
                OBJS + OBJ_SIZE * objs
            };
            put32(c, node + NODE_OBJECTS, first);
            objs += n_objs;
            let n_items = pick(&mut r, &[0, 1, 2, 4]);
            for m in 0..n_items {
                let at = ITEMS + ITEM_SIZE * (items + m);
                fill(c, &mut r, at, 0x10);
                put32(c, at, if m + 1 < n_items { at + ITEM_SIZE } else { 0 });
            }
            let first = if n_items == 0 {
                0
            } else {
                ITEMS + ITEM_SIZE * items
            };
            put32(c, node + NODE_ALL, first);
            items += n_items;
            let present = r.next_u32() % 4 != 0;
            put32(
                c,
                GRID + CELL_SIZE * j + CELL_ROOT,
                if present { node } else { 0 },
            );
            let answers: &[u64] = if o.classes {
                &[
                    0,
                    0,
                    0,
                    2,
                    2,
                    2,
                    1,
                    1,
                    1 << 32,
                    0x1_0000_0002,
                    !0,
                    0xffff_ffff_0000_0000,
                    0x2_0000_0000,
                ]
            } else {
                &[0, 0, 2, 1]
            };
            let answer = pick64(&mut r, answers);
            put64(c, SCRIPT + 8 * j, answer);
        }
        object(c, &mut r, ALT_OBJ, 0, o.edge);
        for m in 0..2 {
            let at = ALT_ITEM + ITEM_SIZE * m;
            fill(c, &mut r, at, 0x10);
            put32(c, at, if m == 0 { at + ITEM_SIZE } else { 0 });
        }
        put32(c, ALT_ALIAS, 0);
        put32(c, ALT_ALIAS2, 0);
        put32(c, ALT_COUNT, 2);
        put32(c, ALT_COUNT2, 3);
        put_box(c, BOX2, 0.5, 4.0);

        let box_at = if o.alias {
            THIS + pick(&mut r, &[0x8, 0xfc, 0x10c, 0x204, 0x20c])
        } else {
            BOX
        };
        let min = if o.edge { -0.0 } else { 0.0 };
        put_box(c, box_at, min, 1.0);
        if o.wide && r.next_u32() % 4 != 0 {
            c.g[A0][0] = noncanonical(&mut r, THIS);
            c.g[A1][0] = noncanonical(&mut r, box_at);
        } else {
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(box_at);
        }
    }

    fn run(o: Opts) {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_00332db8__generated,
            a_overlap_list_gather_all,
            SEEDS,
            &|c, seed| setup(c, seed, o),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: each of the eight cells with and without a tree (a root of zero beside random
    // cell words); the classification answering 0 (the objects callee, then the object list of
    // the root: none, one or more objects, each of the six overlap tests failing in turn, the
    // exact touch, random boxes; the all-list none or several; each of the eight child slots
    // null or not), 2 (the recursion with its tag and the tree and cell registers) and 1
    // (skipped). The calls compare through the fakes' log (every register the callee takes, the
    // tag distance, the context copy) and the lists, counts and stamp through the RAM.
    #[test]
    fn overlap_list_gather_all_boundary() {
        run(BASIC);
    }

    // Branches: `this` and the box with random upper halves (the box is handed to the
    // classification and the recursion whole, its low word is the pointer); the classification
    // answers with nonzero upper halves and zero or two low words (only the whole 0 gathers
    // whole and the whole 2 recurses), all ones, and the like.
    #[test]
    fn overlap_list_gather_all_wide_boundary() {
        run(Opts {
            wide: true,
            classes: true,
            ..BASIC
        });
    }

    // Branches: the callees changing what the old body reloads: the objects' box pointer, the
    // objects' and all-list's list and count pointers (separate words, and the list pointer
    // equal to the count pointer so the item store hits the count), the object and all-list
    // heads of the root (read after the objects callee), the next child pointer of the root
    // (read after each subtree call), and the roots of the cell (held across the
    // classification) and of the next cell, all in random combinations.
    #[test]
    fn overlap_list_gather_all_callbacks_boundary() {
        run(Opts {
            mask: M_ALL,
            classes: true,
            ..BASIC
        });
    }

    // Branches: the query box inside the list (over the node list and its count, the objects'
    // count and first entries, the end of the objects and the start of the all-list), so the
    // appends rewrite the box words between the object tests: the box is read again for each
    // object and the item is stored before the count.
    #[test]
    fn overlap_list_gather_all_alias_boundary() {
        run(Opts {
            alias: true,
            ..BASIC
        });
    }

    // Branches: the callee that unwinds at call 0 to 13 (the classification, the objects, a
    // subtree or the recursion): nothing after it runs and the RAM written before stays.
    #[test]
    fn overlap_list_gather_all_unwind_boundary() {
        run(Opts {
            unwind: true,
            classes: true,
            mask: M_ALL,
            ..BASIC
        });
    }

    // Branches: edge floats (zeros of both signs, denormals, exponent 255, ones, small
    // integers and halves) in the object boxes and a negative zero box minimum, the
    // comparisons going through the PS2 float ordering.
    #[test]
    fn overlap_list_gather_all_float_boundary() {
        run(Opts {
            edge: true,
            alias: true,
            ..BASIC
        });
    }

    // Everything at once.
    #[test]
    fn overlap_list_gather_all_mixed_boundary() {
        run(Opts {
            wide: true,
            classes: true,
            mask: M_ALL,
            alias: true,
            unwind: true,
            edge: true,
        });
    }

    // The fixture reaches what the tests above claim: over the seeds of the basic fixture every
    // callee is called, objects and items are appended, and the nodes are listed.
    #[test]
    fn overlap_list_gather_all_fixture_reaches_branches() {
        let mut calls = [0u32; 5];
        let (mut objs, mut items, mut nodes) = (0u32, 0u32, 0u32);
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, BASIC);
            a_overlap_list_gather_all(&mut c);
            let n = c.bus.read32(COUNTER);
            for k in 0..n.min(SLOTS) {
                let tag = c.bus.read32(slot_of(k)) as usize;
                calls[tag] += 1;
            }
            objs += c.bus.read32(THIS + LIST_OBJ_COUNT);
            items += c.bus.read32(THIS + LIST_ALL_COUNT);
            nodes += c.bus.read32(THIS + LIST_NODE_COUNT);
        }
        assert!(calls[1..].iter().all(|&n| n > 0), "calls {calls:?}");
        assert!(objs > 0 && items > 0 && nodes > 0, "{objs} {items} {nodes}");
    }
}
