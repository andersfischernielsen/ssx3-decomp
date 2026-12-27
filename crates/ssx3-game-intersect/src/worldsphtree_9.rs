//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-9`): `Nash_CollideVolume(grid, query, hits, cap, arg)`, the
//! world tree query that collides a volume with the instances, the objects and the child
//! subtrees of the top-level cells (the C++ `query_5D78` with its eight inlined cell visits).
//!
//! The grid and its tree nodes are typed (`ssx3_game_base::nash`: the hash's roots and cache
//! pointer through `read_hash`, the nodes' words through `read_cell`), each word read where the
//! old body read it (a callee may change them between two reads). A cell's key handed to the
//! recursion is a root of the hash, peeked for the call (the recursion reads it through the
//! pointer; `SpatialKey_ClassifyAABB` peeks its key itself). The collide context (`{ query, hits, cap,
//! &count, arg, cache }`, the volume's box as two quadwords, the hit count and the eight tag
//! bytes the recursion forwards) is a scratch buffer on the guest stack: the register-level
//! callees (`Cell_CollideInstance`, `Cell_CollideObject`, `Cell_CollideVolumeSubtree`,
//! `Cell_CollideVolumeRecursive`) read and fill it through the pointers they are handed, so it
//! must be real guest memory. The cell loop, the cell classes and the instance, object and
//! child walks are typed Rust; the callees and `SpatialKey_ClassifyAABB` are called by address
//! with the registers the old body set for them (`call64`: the whole 64-bit registers, `t0` and
//! `t1` for the recursion).
//!
//! Order of the observable work follows the old body, including every reload: a cell's tree is
//! read once, before its classification (and kept across the call; the old body reads it again
//! right after the check, with nothing in between), the object list head after the instance
//! loop, each next-node pointer right after the node's call, each child pointer after the
//! previous child's call, and the hit count at the very end (the callees add to it through the
//! context). The class is compared as the whole 64-bit `v0`: 0 collides the cell whole, 2
//! recurses, every other value (a nonzero low word included) skips. The first cell and its
//! recursion get the grid register as it came (whole 64 bits); the other cells are the 32-bit
//! sum, sign-extended. The box is handed on as a frame pointer.
//!
//! Not reproduced on purpose: cycle charges, the old 0x100-byte frame, its saved registers and
//! the spill slots of the cell 6 and 7 pointers (they are recomputed from the grid; no callee
//! writes them, the tag bytes are only forwarded), the loops' event checks, the quadword
//! leftovers in `v0`/`a0`, and the `a2`/`a3`/`t*` leftovers the callees do not read. The result
//! is the hit count, sign-extended, as the old body leaves it in `v0`.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{NashHash, read_cell, read_hash};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `SpatialKey_ClassifyAABB(cell, box)`: 0 the box lies within the cell, 1 disjoint, 2 partly
/// overlapping.
const CLASSIFY: u32 = 0x0032_8360;
/// `Cell_CollideInstance(ctx, instance)`.
const COLLIDE_INSTANCE: u32 = 0x0033_5960;
/// `Cell_CollideObject(ctx, object)`.
const COLLIDE_OBJECT: u32 = 0x0033_5b90;
/// `Cell_CollideVolumeSubtree(tree, ctx)`.
const COLLIDE_SUBTREE: u32 = 0x0034_0fa0;
/// `Cell_CollideVolumeRecursive(tag, ctx, ctx, box, t0 = tree, t1 = cell)`.
const COLLIDE_RECURSIVE: u32 = 0x0033_ccf8;

/// The integer argument registers `a0`..`a3`, `t0`..`t3`.
const ARG_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

// --- Guest layouts (`devvydont-ssx3/include/intersect/`). --------------------------------------

/// The grid (`NashHash`): eight top-level cells (`{ level, x, y, z, tree }`, the first at the
/// grid's own address) and the cache word handed to the callees.
const GRID_CELLS: u32 = 8;
/// Test fixtures: a top-level cell's size and its tree.
#[cfg(test)]
const CELL_SIZE: u32 = 0x14;
#[cfg(test)]
const CELL_TREE: u32 = 0x10;
/// A cell's key (four words), as the recursion reads it.
const KEY_BYTES: u32 = 0x10;

/// Test fixtures: a tree node (`NashCell`): the eight children, the objects list and the
/// instances list (each a linked list whose `next` is the first word).
#[cfg(test)]
const NODE_CHILDREN: u32 = 0x0;
#[cfg(test)]
const NODE_OBJECTS: u32 = 0x20;
#[cfg(test)]
const NODE_INSTANCES: u32 = 0x24;
/// The objects list and the instances list among a node's `lists`.
const LIST_OBJECTS: usize = 0;
const LIST_INSTANCES: usize = 1;

/// The query: the two quadwords of the volume's box (the frame box takes them swapped, the
/// minimum from +0x30 and the maximum from +0x20).
const QUERY_BOX_MAX: u32 = 0x20;
const QUERY_BOX_MIN: u32 = 0x30;

/// The collide context at the bottom of the frame: the query, the hits array and its capacity,
/// the pointer to the hit count, the caller's last argument and the grid's cache word.
const CTX_QUERY: u32 = 0x0;
const CTX_HITS: u32 = 0x4;
const CTX_CAP: u32 = 0x8;
const CTX_COUNT_PTR: u32 = 0xc;
const CTX_ARG: u32 = 0x10;
const CTX_CACHE: u32 = 0x14;
/// The box (minimum, maximum), the hit count and the tag bytes of the recursion (one per
/// cell); the frame is kept 16-byte aligned.
const FRAME_BOX: u32 = 0x20;
const BOX_MIN: u32 = 0x0;
const BOX_MAX: u32 = 0x10;
const FRAME_COUNT: u32 = 0x40;
const FRAME_TAGS: u32 = 0x44;
const FRAME: u32 = 0x50;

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

/// A cell the box lies within: each instance of its tree, then each object, then each child
/// subtree. The object list head is read after the instance calls and the first child pointer
/// after the object calls (a callee can change them); the next node and the next child pointer
/// are read after the previous one's call.
fn collide_whole(c: &mut Cpu, ctx: u32, tree: u32) -> R<()> {
    let mut instance = read_cell(c, tree, |n| n.lists[LIST_INSTANCES]);
    while instance != 0 {
        call64(c, COLLIDE_INSTANCE, &[sx(ctx), sx(instance)])?;
        instance = rd32(c, instance);
    }
    let mut object = read_cell(c, tree, |n| n.lists[LIST_OBJECTS]);
    while object != 0 {
        call64(c, COLLIDE_OBJECT, &[sx(ctx), sx(object)])?;
        object = rd32(c, object);
    }
    let mut child = read_cell(c, tree, |n| n.children[0]);
    for k in 0..8usize {
        if child != 0 {
            call64(c, COLLIDE_SUBTREE, &[sx(child), sx(ctx)])?;
        }
        if k < 7 {
            child = read_cell(c, tree, |n| n.children[k + 1]);
        }
    }
    Ok(())
}

/// One top-level cell with a tree: classify the box against it; inside collides the cell whole,
/// partly overlapping recurses (the tag is an opaque pointer into the frame's tag bytes that
/// the recursion only forwards), anything else is skipped. `cell` is the register the old body
/// held for the cell (the whole grid register for the first one).
fn query_cell(c: &mut Cpu, ctx: u32, k: u32, cell: u64, tree: u32) -> R<()> {
    let boxp = sx(plus(ctx, FRAME_BOX));
    match call64(c, CLASSIFY, &[cell, boxp])? {
        0 => collide_whole(c, ctx, tree),
        2 => {
            let tag = sx(plus(ctx, FRAME_TAGS + k));
            let args = [tag, sx(ctx), sx(ctx), boxp, sx(tree), cell];
            // The recursion reads the cell's key (the hash's root) through `t1`.
            c.peek_span(cell as u32, KEY_BYTES, |c| {
                call64(c, COLLIDE_RECURSIVE, &args)
            })?;
            Ok(())
        }
        _ => Ok(()),
    }
}

// --- The function. -----------------------------------------------------------------------------

/// `int Nash_CollideVolume(Nash* grid, Query* query, Hit* hits, int cap, int arg)` (0x335d78):
/// the context is set up (the query's box quadwords, swapped, into the frame; the hit count
/// zero), then each of the grid's eight cells that has a tree is queried. `grid` is the whole
/// `a0` register: its low word is the pointer the reads use, the whole value is what the first
/// cell's classification and recursion are handed. Returns the hit count the callees left
/// (sign-extended, as `v0`).
pub fn nash_collide_volume(
    c: &mut Cpu,
    grid: u64,
    query: u32,
    hits: u32,
    cap: u32,
    last: u32,
) -> R<u64> {
    let base = grid as u32;
    let box_max = c.bus.read128(plus(query, QUERY_BOX_MAX));
    let cache = read_hash(c, base, |h| h.fwd_diff_cache);
    let box_min = c.bus.read128(plus(query, QUERY_BOX_MIN));
    let first_tree = read_hash(c, base, |h| h.roots[0].cell);
    framed(c, FRAME, |c, ctx| {
        wr32(c, plus(ctx, CTX_HITS), hits);
        wr32(c, plus(ctx, CTX_CAP), cap);
        wr32(c, plus(ctx, CTX_COUNT_PTR), plus(ctx, FRAME_COUNT));
        wr32(c, plus(ctx, CTX_ARG), last);
        wr32(c, plus(ctx, CTX_CACHE), cache);
        c.bus.write128(plus(ctx, FRAME_BOX + BOX_MIN), box_min);
        c.bus.write128(plus(ctx, FRAME_BOX + BOX_MAX), box_max);
        wr32(c, plus(ctx, CTX_QUERY), query);
        wr32(c, plus(ctx, FRAME_COUNT), 0);
        for k in 0..GRID_CELLS {
            let tree = if k == 0 {
                first_tree
            } else {
                read_hash(c, base, |h| h.roots[k as usize].cell)
            };
            if tree != 0 {
                let cell = if k == 0 {
                    grid
                } else {
                    sx(plus(base, NashHash::root_offset(k)))
                };
                query_cell(c, ctx, k, cell, tree)?;
            }
        }
        Ok(c.lw(plus(ctx, FRAME_COUNT)))
    })
}

// --- The override-table adapter. ---------------------------------------------------------------

fn a_nash_collide_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let grid = arg64(c, 0);
    let (query, hits, cap, last) = (arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    let r = nash_collide_volume(c, grid, query, hits, cap, last);
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0033_5d78, a_nash_collide_volume, "Nash_CollideVolume")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};

    const SEEDS: u32 = 300;
    const ENTRY: u32 = 0x0033_5d78;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8280;
    const MAGIC: u32 = 0x5e0a_0028;
    /// The call counter, the call index at which a fake unwinds (`u32::MAX`: none), the callback
    /// bits, the "a fake unwound" flag, the tree of the cell being classified, the result of the
    /// call, the classification answers (one whole register per cell) and the fakes' log: one
    /// 0x90-byte slot per call (a tag at +0x00, the registers the callee takes, whole, from
    /// +0x08, the pointer differences at +0x38, a copy of the context at +0x50, the hit count
    /// at +0x68 and the frame's box at +0x6c).
    const COUNTER: u32 = DATA + 0x10f00;
    const UNWIND_AT: u32 = DATA + 0x10f04;
    const MASK: u32 = DATA + 0x10f08;
    const UNWOUND: u32 = DATA + 0x10f0c;
    const CUR_TREE: u32 = DATA + 0x10f10;
    const RESULT: u32 = DATA + 0x10f18;
    const SCRIPT: u32 = DATA + 0x10f40;
    const FAKE_LOG: u32 = DATA + 0x11000;
    const SLOT: u32 = 0x90;
    const SLOTS: u32 = 192;
    const REGS: u32 = 0x08;
    const REL: u32 = 0x38;
    const CTX_COPY: u32 = 0x50;
    const COUNT_COPY: u32 = 0x68;
    const BOX_COPY: u32 = 0x6c;
    /// A fake that is called this many times unwinds (an aliased list can loop for ever).
    const FUSE: u32 = 190;
    const STACK: u32 = crate::difftest::SP;
    /// The frame of the old body.
    const OLD_FRAME: u32 = 0x100;
    /// Fixture data (all 16-aligned): the grid, the eight trees (0x40 bytes each), their 64
    /// children, the instances and the objects (four per tree, 0x40 bytes each, 0x100 apart),
    /// the nodes the callbacks swap in, the query and the hits.
    const GRID: u32 = DATA + 0x21000;
    const TREES: u32 = DATA + 0x22000;
    const NODE: u32 = 0x40;
    const CHILDREN: u32 = DATA + 0x23000;
    const INSTS: u32 = DATA + 0x24000;
    const OBJS: u32 = DATA + 0x25000;
    const ALT_INST: u32 = DATA + 0x26000;
    const ALT_OBJ: u32 = DATA + 0x26100;
    const ALT_CHILD: u32 = DATA + 0x26200;
    const QUERY: u32 = DATA + 0x27000;
    const HITS: u32 = DATA + 0x28000;
    /// The callback bits: the instance and object callees change the next pointer of their
    /// node, the instance callee toggles the object list head of the tree, the object callee
    /// the first child, the subtree callee the next child; the classification changes the
    /// trees of its cell (held across the call) and of the next cell (read after).
    const M_NEXT: u32 = 0x01;
    const M_OBJHEAD: u32 = 0x02;
    const M_CHILD0: u32 = 0x04;
    const M_CHILD: u32 = 0x08;
    const M_TREES: u32 = 0x10;
    const M_ALL: u32 = 0x1f;
    /// The tags of the callees in the log.
    const TAG_CLASSIFY: u64 = 1;
    const TAG_INSTANCE: u64 = 2;
    const TAG_OBJECT: u64 = 3;
    const TAG_SUBTREE: u64 = 4;
    const TAG_RECURSIVE: u64 = 5;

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
    /// uses its low word; only the grid register and the classifications see the whole).
    fn noncanonical(r: &mut Rng, v: u32) -> u64 {
        (((r.next_u32() | 1) as u64) << 32) | v as u64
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

    /// Count the call and log the tag, the registers the callee takes (whole) and the context at
    /// `ctx` (its words, the count pointer as a distance from `ctx`, the hit count and the
    /// box); `None` when this call is the scripted unwind or the fuse (`pc` is set to the
    /// unwind address and the flag is raised).
    fn enter(c: &mut Cpu, tag: u64, regs: &[usize], ctx: u32) -> Option<u32> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let at = slot_of(n);
        put64(c, at, tag);
        for (i, &reg) in regs.iter().enumerate() {
            let v = reg64(c, reg);
            put64(c, at + REGS + 8 * i as u32, v);
        }
        for i in 0..6 {
            let mut w = c.bus.read32(ctx.wrapping_add(4 * i));
            if i == 3 {
                w = w.wrapping_sub(ctx);
            }
            put32(c, at + CTX_COPY + 4 * i, w);
        }
        let count = c.bus.read32(ctx.wrapping_add(FRAME_COUNT));
        put32(c, at + COUNT_COPY, count);
        for i in 0..8 {
            let w = c.bus.read32(ctx.wrapping_add(FRAME_BOX + 4 * i));
            put32(c, at + BOX_COPY + 4 * i, w);
        }
        if n == c.bus.read32(UNWIND_AT) || n >= FUSE {
            put32(c, UNWOUND, 1);
            c.pc = 0xdead_0000 | (n << 4);
            return None;
        }
        Some(n)
    }

    /// Return to the caller with `v0`.
    fn leave(c: &mut Cpu, v0: u64) {
        c.g[V0][0] = v0;
        c.pc = c.g[RA][0] as u32;
    }

    /// What a collide callee does to its context: add a hit (the item) to the hits array while
    /// there is room, through the pointers of the context.
    fn append(c: &mut Cpu, ctx: u32, item: u32) {
        let count = c.bus.read32(ctx + CTX_COUNT_PTR);
        let hits = c.bus.read32(ctx + CTX_HITS);
        let cap = c.bus.read32(ctx + CTX_CAP);
        let n = c.bus.read32(count);
        if n < cap {
            put32(c, hits.wrapping_add(n << 2), item);
            put32(c, count, n + 1);
        }
    }

    /// Change the `next` word of `node` (unless it is the node swapped in): none becomes `alt`,
    /// a node becomes none.
    fn flip_next(c: &mut Cpu, node: u32, alt: u32) {
        if node != alt {
            let next = c.bus.read32(node);
            put32(c, node, if next == 0 { alt } else { 0 });
        }
    }

    /// Toggle the word at `at` between none and `alt`.
    fn toggle(c: &mut Cpu, at: u32, alt: u32) {
        let cur = c.bus.read32(at);
        put32(c, at, if cur == 0 { alt } else { 0 });
    }

    /// The classification: its two registers, then the scripted whole answer of the cell. It
    /// remembers the cell's tree for the other fakes; with the trees bit it changes the tree of
    /// its cell (after the caller read it) and of the next one.
    fn fake_classify(c: &mut Cpu) {
        let cell = c.g[A0][0] as u32;
        let ctx = (c.g[A1][0] as u32).wrapping_sub(FRAME_BOX);
        let Some(n) = enter(c, TAG_CLASSIFY, &[A0, A1], ctx) else {
            return;
        };
        let j = cell.wrapping_sub(GRID) / CELL_SIZE;
        let tree = c.bus.read32(cell.wrapping_add(CELL_TREE));
        put32(c, CUR_TREE, tree);
        if c.bus.read32(MASK) & M_TREES != 0 && j < 8 {
            put32(c, cell + CELL_TREE, TREES + NODE * ((j + 3) % 8));
            if j < 7 {
                let next = if n % 2 == 0 {
                    0
                } else {
                    TREES + NODE * ((j + 5) % 8)
                };
                put32(c, cell + CELL_SIZE + CELL_TREE, next);
            }
        }
        let answer = c.bus.read64(SCRIPT + 8 * (j % 8));
        leave(c, answer);
    }

    /// `Cell_CollideInstance(ctx, instance)`: adds the instance as a hit; by the bits it changes
    /// the instance's `next` and the object list head of the tree, as a real callee could.
    fn fake_instance(c: &mut Cpu) {
        let (ctx, node) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let Some(_) = enter(c, TAG_INSTANCE, &[A0, A1], ctx) else {
            return;
        };
        append(c, ctx, node);
        let mask = c.bus.read32(MASK);
        if mask & M_NEXT != 0 {
            flip_next(c, node, ALT_INST);
        }
        if mask & M_OBJHEAD != 0 {
            let tree = c.bus.read32(CUR_TREE);
            toggle(c, tree + NODE_OBJECTS, ALT_OBJ);
        }
        leave(c, 0x5eed_0000_dead_beef);
    }

    /// `Cell_CollideObject(ctx, object)`: adds the object as a hit; by the bits it changes the
    /// object's `next` and the first child of the tree.
    fn fake_object(c: &mut Cpu) {
        let (ctx, node) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let Some(_) = enter(c, TAG_OBJECT, &[A0, A1], ctx) else {
            return;
        };
        append(c, ctx, node);
        let mask = c.bus.read32(MASK);
        if mask & M_NEXT != 0 {
            flip_next(c, node, ALT_OBJ);
        }
        if mask & M_CHILD0 != 0 {
            let tree = c.bus.read32(CUR_TREE);
            toggle(c, tree + NODE_CHILDREN, ALT_CHILD);
        }
        leave(c, 0x5eed_0000_dead_beef);
    }

    /// `Cell_CollideVolumeSubtree(tree, ctx)`: adds the child as a hit; with the child bit it
    /// changes the child pointer after the child's own slot in the tree.
    fn fake_subtree(c: &mut Cpu) {
        let (child, ctx) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let Some(_) = enter(c, TAG_SUBTREE, &[A0, A1], ctx) else {
            return;
        };
        append(c, ctx, child);
        if c.bus.read32(MASK) & M_CHILD != 0 {
            let tree = c.bus.read32(CUR_TREE);
            for i in 0..7 {
                if c.bus.read32(tree + NODE_CHILDREN + 4 * i) == child {
                    toggle(c, tree + NODE_CHILDREN + 4 * (i + 1), ALT_CHILD);
                    break;
                }
            }
        }
        leave(c, 0x5eed_0000_dead_beef);
    }

    /// `Cell_CollideVolumeRecursive(tag, ctx, ctx, box, tree, cell)`: all six registers whole
    /// (the tag, the second context and the box as their distance from the first context, which
    /// the two bodies lay out at different stack addresses); adds the tree as a hit.
    fn fake_recursive(c: &mut Cpu) {
        let regs = [A0, A1, A2, A3, T0, T1];
        let ctx = c.g[A1][0] as u32;
        let Some(n) = enter(c, TAG_RECURSIVE, &regs, ctx) else {
            return;
        };
        let (tag, ctx2, bx) = (c.g[A0][0] as u32, c.g[A2][0] as u32, c.g[A3][0] as u32);
        let tree = c.g[T0][0] as u32;
        let at = slot_of(n);
        put64(c, at + REL, tag.wrapping_sub(ctx) as u64);
        put64(c, at + REL + 8, ctx2.wrapping_sub(ctx) as u64);
        put64(c, at + REL + 16, bx.wrapping_sub(ctx) as u64);
        append(c, ctx, tree);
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
        gate_instance s11 OVERRIDE_00335960 f_00335960__generated fake_instance;
        gate_object s11 OVERRIDE_00335B90 f_00335b90__generated fake_object;
        gate_subtree s11 OVERRIDE_00340FA0 f_00340fa0__generated fake_subtree;
        gate_recursive s11 OVERRIDE_0033CCF8 f_0033ccf8__generated fake_recursive;
    }

    // --- The fixture. --------------------------------------------------------------------------

    /// What a test varies: the registers with random upper halves, the query at an unaligned
    /// address, whole classification answers with nonzero upper halves, the callbacks that may
    /// run (bits), the hits array placed over the trees and node lists so the appends change
    /// them, and the callee unwinding at a call.
    #[derive(Clone, Copy)]
    struct Opts {
        wide: bool,
        skew: bool,
        classes: bool,
        mask: u32,
        alias: bool,
        unwind: bool,
    }

    const BASIC: Opts = Opts {
        wide: false,
        skew: false,
        classes: false,
        mask: 0,
        alias: false,
        unwind: false,
    };

    /// A linked list of none to three nodes (`next` first, 0x40 bytes each) from `base`, its
    /// head word at `head`.
    fn list(c: &mut Cpu, r: &mut Rng, head: u32, base: u32) {
        let n = pick(r, &[0, 0, 1, 2, 3]);
        for m in 0..n {
            let at = base + NODE * m;
            fill(c, r, at, 0x10);
            put32(c, at, if m + 1 < n { at + NODE } else { 0 });
        }
        put32(c, head, if n == 0 { 0 } else { base });
    }

    /// The machine of the fixture: the grid (eight cells, three quarters of them with a tree),
    /// the eight trees (children null or not in every slot; no, one or more instances and
    /// objects), the classification answers, the callback bits and the registers.
    fn setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = ENTRY;
        arm(c);
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
        // The hit count word of both frames starts as junk: a count not set to zero shows.
        put32(c, STACK - OLD_FRAME + FRAME_COUNT, 0x7777_7777);
        put32(c, STACK - FRAME + FRAME_COUNT, 0x5555_5555);
        put32(c, COUNTER, 0);
        put32(c, UNWOUND, 0);
        let unwind_at = if o.unwind {
            r.next_u32() % 30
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

        fill(c, &mut r, GRID, 0x2c);
        for j in 0..8 {
            let tree = TREES + NODE * j;
            fill(c, &mut r, tree, 0x10);
            for i in 0..8 {
                let child = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    CHILDREN + NODE * (8 * j + i)
                };
                put32(c, tree + NODE_CHILDREN + 4 * i, child);
            }
            list(c, &mut r, tree + NODE_INSTANCES, INSTS + 0x100 * j);
            list(c, &mut r, tree + NODE_OBJECTS, OBJS + 0x100 * j);
            let present = r.next_u32() % 4 != 0;
            put32(
                c,
                GRID + CELL_SIZE * j + CELL_TREE,
                if present { tree } else { 0 },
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
        for at in [ALT_INST, ALT_OBJ, ALT_CHILD] {
            fill(c, &mut r, at, 0x10);
        }
        put32(c, ALT_INST, 0);
        put32(c, ALT_OBJ, 0);

        fill(c, &mut r, QUERY, 0x40);
        let query = QUERY + if o.skew { r.next_u32() % 16 } else { 0 };
        let (hits, cap) = if o.alias {
            let region = pick(&mut r, &[TREES, TREES, INSTS, OBJS]);
            let span = if region == TREES { 0x80 } else { 0x200 };
            let hits = region + 4 * (r.next_u32() % span);
            (hits, pick(&mut r, &[1, 2, 5, 12]))
        } else {
            (
                HITS + pick(&mut r, &[0, 4]),
                pick(&mut r, &[0, 1, 2, 5, 40, 200]),
            )
        };
        let extra = r.next_u32();
        if o.wide {
            c.g[A0][0] = if r.next_u32() % 4 != 0 {
                noncanonical(&mut r, GRID)
            } else {
                sx(GRID)
            };
            c.g[A1][0] = noncanonical(&mut r, query);
            c.g[A2][0] = noncanonical(&mut r, hits);
            c.g[A3][0] = noncanonical(&mut r, cap);
            c.g[T0][0] = noncanonical(&mut r, extra);
        } else {
            c.g[A0][0] = sx(GRID);
            c.g[A1][0] = sx(query);
            c.g[A2][0] = sx(hits);
            c.g[A3][0] = sx(cap);
            c.g[T0][0] = sx(extra);
        }
    }

    // The result goes to RAM (the oracle compares RAM, not registers): all of `v0`, when the
    // call came back.
    fn keep_result(c: &mut Cpu) {
        if c.bus.read32(UNWOUND) == 0 {
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
    }

    fn old_nash(c: &mut Cpu) {
        ssx3_ee::s11::f_00335d78__generated(c);
        keep_result(c);
    }

    fn new_nash(c: &mut Cpu) {
        a_nash_collide_volume(c);
        keep_result(c);
    }

    fn run(o: Opts) {
        fakes::boundary_mapped(
            old_nash,
            new_nash,
            SEEDS,
            &|c, seed| setup(c, seed, o),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: each of the eight cells with and without a tree (a tree word of zero beside
    // random cell words); the classification answering 0 (the instance list of the tree: none,
    // one or more; then the object list the same; each of the eight child slots null or not),
    // 2 (the recursion with its tag, the context twice, the box, the tree and the cell
    // registers) and 1 (skipped); hits capped at 0, 1, 2, 5, 40 and 200 so appends stop when
    // the array is full. The calls compare through the fakes' log (every register the callee
    // takes, the tag distances, the context copy with the query, hits, cap, count pointer, arg
    // and cache words, the box quadwords swapped from the query, the count so far) and the hits
    // array and the result through the RAM; the count starts as junk in both frames.
    #[test]
    fn nash_collide_volume_boundary() {
        run(BASIC);
    }

    // Branches: the grid register and the query, hits, cap and arg registers with random upper
    // halves (only the first cell's classification and recursion get the grid whole; the other
    // cells are the sign-extended 32-bit sum, the rest are words), the query at an unaligned
    // address (the box quadwords are read from the address with its low four bits cleared);
    // classification answers with nonzero upper halves and zero or two low words (only the
    // whole 0 collides the cell whole and the whole 2 recurses), all ones, and the like.
    #[test]
    fn nash_collide_volume_wide_boundary() {
        run(Opts {
            wide: true,
            skew: true,
            classes: true,
            ..BASIC
        });
    }

    // Branches: the callees changing what the old body reloads: the next pointer of an
    // instance and of an object (read after the call), the object list head of the tree (read
    // after the instance loop), the first child of the tree (read after the object loop), the
    // child after the one just called (read after each subtree call), and the trees of the
    // cell (held across the classification) and of the next cell (read after the cell), all in
    // random combinations.
    #[test]
    fn nash_collide_volume_callbacks_boundary() {
        run(Opts {
            mask: M_ALL,
            classes: true,
            ..BASIC
        });
    }

    // Branches: the hits array over the trees, the instances and the objects, so the appends
    // rewrite child pointers, list heads and next pointers the walks read: every list and child
    // pointer is read again after the call, and the count and the hits are read through the
    // context (a loop the appends close is cut by the fuse in both bodies).
    #[test]
    fn nash_collide_volume_alias_boundary() {
        run(Opts {
            alias: true,
            classes: true,
            ..BASIC
        });
    }

    // Branches: the callee that unwinds at call 0 to 29 (the classification, an instance, an
    // object, a subtree or the recursion of some cell): nothing after it runs, the RAM written
    // before stays and no result is left.
    #[test]
    fn nash_collide_volume_unwind_boundary() {
        run(Opts {
            unwind: true,
            classes: true,
            mask: M_ALL,
            ..BASIC
        });
    }

    // Everything at once.
    #[test]
    fn nash_collide_volume_mixed_boundary() {
        run(Opts {
            wide: true,
            skew: true,
            classes: true,
            mask: M_ALL,
            alias: true,
            unwind: true,
        });
    }

    // The fixture reaches what the tests above claim: over the seeds of the basic fixture every
    // callee is called, some cells are skipped for want of a tree, hits are counted and the
    // result is the count.
    #[test]
    fn nash_collide_volume_fixture_reaches_branches() {
        let mut calls = [0u32; 6];
        let mut results = 0u64;
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, BASIC);
            new_nash(&mut c);
            let n = c.bus.read32(COUNTER);
            for k in 0..n.min(SLOTS) {
                let tag = c.bus.read32(slot_of(k)) as usize;
                calls[tag] += 1;
            }
            results += c.bus.read64(RESULT);
        }
        assert!(calls[1..].iter().all(|&n| n > 0), "calls {calls:?}");
        let classified = calls[TAG_CLASSIFY as usize];
        assert!(classified < 8 * SEEDS, "calls {calls:?}");
        assert!(results > 0, "{results}");
    }
}
