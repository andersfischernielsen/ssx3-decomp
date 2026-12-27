//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-18`): `Nash_FindNearestRail(grid, pos, extra, mask, radius)`,
//! the world tree query that looks for the rail nearest to a position in the typed lists and
//! the child subtrees of the grid's eight top-level cells (the C++ `func_00337a48`, its eight
//! inlined cell visits).
//!
//! The grid, its cells and the tree nodes stay in guest RAM where the register-level readers
//! still see them, through the named offsets below. The query record (`{ pos, extra, mask,
//! &count, &dist, &box }`, the box as two quadwords, the count and the distance words and the
//! eight flag bytes the recursion forwards) is a scratch buffer on the guest stack: the
//! register-level callees (`RailModifier_FindClosestPoint`, `FlexRail_FindClosestPoint`,
//! `Rail_FindNearestPoint`, `Cell_FindRailSubtree`, `Cell_FindRailRecursive`) and
//! `SpatialKey_ClassifyAABB` read and fill it through the pointers they are handed, so it must
//! be real guest memory. The cell loop, the cell classes and the list and child walks are typed
//! Rust; the callees are called by address with the registers the old body set for them
//! (`call64`: whole 64-bit registers, `t0`..`t3` where the callee takes them).
//!
//! Order of the observable work follows the old body, including every reload: a cell's node is
//! read once, when the cell is reached (kept across its classification), the typed list head
//! after the classification, each next item right after the item's call, each child pointer
//! after the previous child's call, every query word again at every item call (a callee can
//! change them: the box pointer, the position, the mask, the count and distance pointers, the
//! extra word), and the count at the very end (the callees add to it through the query). The
//! class is compared as the whole 64-bit `v0`: 0 searches the cell's own list and children, 2
//! recurses, every other value (a nonzero low word included) skips. The first cell and its
//! recursion get the grid register as it came (whole 64 bits); the other cells are the 32-bit
//! sum, sign-extended. The box is handed on as a frame pointer; the query words the old body
//! stored with `sw` keep only the low 32 bits of `pos`, `extra` and `mask`.
//!
//! `f12` (the radius) is read once and not written; neither is `f13`, so the callees see what
//! the caller left, as in the old body.
//!
//! VU0 state: the old body does its box arithmetic in VU0 registers (`lqc2`, `sub`, `add`,
//! `sqc2`) and leaves VF3 = the position, VF4 = the radius quadword `(r, r, r, 0)` and VF5 = the
//! box maximum, all four lanes, before it reaches its first callee. A register-level reader (a
//! callee, or the caller when no cell has a node) might still depend on them, so the typed body
//! publishes exactly those three registers from its typed intermediates (`leave_vf`, the
//! `vu0_scratch` setter), at that place: after the box math, before the cell loop; a later
//! callee clobbers them as it did. The math itself never reads the VU0 registers. No other VF
//! register, ACC, I, Q or VI is written. The VU0 status flags are not reproduced.
//!
//! The frame is only the buffer the legacy callees share with this function (the box, the query
//! record, the count and distance words, the flag bytes); every local (the cell loop, the
//! node, the list item, the child, the classification) is a Rust value.
//!
//! Not reproduced on purpose: cycle charges, the old 0x110-byte frame, its saved registers, the
//! radius quadword at +0x20 (no callee is given its address) and the spill slots of the cell 4
//! to 7 pointers (they are recomputed from the grid; no callee is handed an address that
//! reaches them), the loops' event checks, the VU0 status flags of the box arithmetic, and the
//! `a2`/`a3`/`t*`/`v*` leftovers the callees do not read. The flag bytes are never written (the
//! old body leaves them as they were; the oracle body of the recursion never dereferences the
//! flag pointer, it only forwards it by value). The result is the count, sign-extended, as the
//! old body leaves it in `v0`.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{Vec4, VuF32, vu0_scratch};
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
/// `RailModifier_FindClosestPoint(rail, box, box, pos, mask, &count, &dist, extra)`.
const RAIL_FIND_CLOSEST: u32 = 0x0035_c698;
/// `FlexRail_FindClosestPoint`, the same eight registers.
const FLEX_RAIL_FIND_CLOSEST: u32 = 0x0034_8290;
/// `Rail_FindNearestPoint(segment, box, pos, &count, &dist, extra)`.
const RAIL_FIND_NEAREST: u32 = 0x0033_5128;
/// `Cell_FindRailSubtree(cell, query)`.
const FIND_RAIL_SUBTREE: u32 = 0x0034_11b8;
/// `Cell_FindRailRecursive(flag, query, query, box, t0 = node, t1 = cell)`.
const FIND_RAIL_RECURSIVE: u32 = 0x0033_ed60;

/// The integer argument registers `a0`..`a3`, `t0`..`t3`.
const ARG_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

// --- Guest layouts (`devvydont-ssx3/include/intersect/`). --------------------------------------

/// The grid: eight top-level cells (`{ level, x, y, z, node }`, the first at the grid's own
/// address).
const GRID_CELLS: u32 = 8;
/// A cell's key (four words), as the recursion reads it.
const KEY_BYTES: u32 = 0x10;
/// Test fixtures: a top-level cell's size and its node.
#[cfg(test)]
const CELL_SIZE: u32 = 0x14;
#[cfg(test)]
const CELL_NODE: u32 = 0x10;

/// A tree node: the eight children and the head of the typed list (rails, flex rails and
/// spline segments; each item's `next` is its first word).
#[cfg(test)]
const NODE_CHILDREN: u32 = 0x00;
#[cfg(test)]
const NODE_TYPED: u32 = 0x28;
/// The typed list among a node's `lists`.
const LIST_TYPED: usize = 2;

/// A typed item: the next item, its type, the rail it carries and, for a segment, its parent
/// (whose flags are tested against the mask).
const ITEM_NEXT: u32 = 0x00;
const ITEM_TYPE: u32 = 0x08;
const ITEM_RAIL: u32 = 0x0c;
const ITEM_PARENT: u32 = 0x68;
const PARENT_FLAGS: u32 = 0x1c;
const TYPE_SEGMENT: u32 = 1;
const TYPE_RAIL: u32 = 2;
const TYPE_FLEX_RAIL: u32 = 3;

/// The frame (the old body's was 0x110 bytes with its saved registers; this is what the
/// callees reach): the box (minimum, maximum), the query record, the count, the distance and
/// the eight flag bytes, one per cell, the recursion is handed.
const BOX_MIN: u32 = 0x00;
const BOX_MAX: u32 = 0x10;
const FRAME_QUERY: u32 = 0x30;
const FRAME_COUNT: u32 = 0x50;
const FRAME_DIST: u32 = 0x54;
const FRAME_FLAGS: u32 = 0x58;
const FRAME: u32 = 0x60;

/// The query record in the frame: the position, the caller's third argument, the mask, the
/// pointers to the count and to the distance and the pointer to the box.
const Q_POS: u32 = 0x00;
const Q_EXTRA: u32 = 0x04;
const Q_MASK: u32 = 0x08;
const Q_COUNT_PTR: u32 = 0x0c;
const Q_DIST_PTR: u32 = 0x10;
const Q_BOX_PTR: u32 = 0x14;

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

/// A quadword as the four lanes of a VU0 register.
fn lanes(q: u128) -> [VuF32; 4] {
    std::array::from_fn(|l| VuF32((q >> (32 * l)) as u32))
}

fn quad(v: [VuF32; 4]) -> u128 {
    v.iter()
        .enumerate()
        .fold(0, |q, (l, x)| q | (x.0 as u128) << (32 * l))
}

/// `VF[reg]` = `v`, all four lanes (the legacy VU0 state, see the module docs).
fn leave_vf(c: &mut Cpu, reg: usize, v: [VuF32; 4]) {
    let v = Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    };
    vu0_scratch::set_vf(c, reg, 0b1111, v);
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the query the register-level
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

/// One query word, read from the frame (callees can change them between the calls), as the
/// sign-extended register the old body loaded.
fn query_word(c: &mut Cpu, buf: u32, word: u32) -> u64 {
    sx(rd32(c, plus(buf, FRAME_QUERY + word)))
}

/// The closest-point routine of a rail (a flex rail's takes the same registers): the rail of the
/// item, the box twice, the position, the mask, the pointers to the count and to the distance
/// and the caller's third argument in `a0..a3`, `t0..t3`.
fn find_closest_on_rail(c: &mut Cpu, callee: u32, buf: u32, item: u32) -> R<()> {
    let boxp = query_word(c, buf, Q_BOX_PTR);
    let rail = sx(rd32(c, plus(item, ITEM_RAIL)));
    let args = [
        rail,
        boxp,
        boxp,
        query_word(c, buf, Q_POS),
        query_word(c, buf, Q_MASK),
        query_word(c, buf, Q_COUNT_PTR),
        query_word(c, buf, Q_DIST_PTR),
        query_word(c, buf, Q_EXTRA),
    ];
    call64(c, callee, &args)?;
    Ok(())
}

/// A spline segment is searched only when its parent's flags pass the query's mask.
fn find_nearest_on_segment(c: &mut Cpu, buf: u32, item: u32) -> R<()> {
    let parent = rd32(c, plus(item, ITEM_PARENT));
    let mask = rd32(c, plus(buf, FRAME_QUERY + Q_MASK));
    if rd32(c, plus(parent, PARENT_FLAGS)) & mask == 0 {
        return Ok(());
    }
    let args = [
        sx(item),
        query_word(c, buf, Q_BOX_PTR),
        query_word(c, buf, Q_POS),
        query_word(c, buf, Q_COUNT_PTR),
        query_word(c, buf, Q_DIST_PTR),
        query_word(c, buf, Q_EXTRA),
    ];
    call64(c, RAIL_FIND_NEAREST, &args)?;
    Ok(())
}

/// A cell the box lies within: each item of the node's typed list (the next item is read
/// after the item's call), then each child subtree (the first child after the list, each next
/// child after the previous child's call).
fn search_whole(c: &mut Cpu, buf: u32, node: u32) -> R<()> {
    let mut item = read_cell(c, node, |n| n.lists[LIST_TYPED]);
    while item != 0 {
        match rd32(c, plus(item, ITEM_TYPE)) {
            TYPE_RAIL => find_closest_on_rail(c, RAIL_FIND_CLOSEST, buf, item)?,
            TYPE_FLEX_RAIL => find_closest_on_rail(c, FLEX_RAIL_FIND_CLOSEST, buf, item)?,
            TYPE_SEGMENT => find_nearest_on_segment(c, buf, item)?,
            _ => {}
        }
        item = rd32(c, plus(item, ITEM_NEXT));
    }
    let mut child = read_cell(c, node, |n| n.children[0]);
    for k in 0..8usize {
        if child != 0 {
            let query = sx(plus(buf, FRAME_QUERY));
            call64(c, FIND_RAIL_SUBTREE, &[sx(child), query])?;
        }
        if k < 7 {
            child = read_cell(c, node, |n| n.children[k + 1]);
        }
    }
    Ok(())
}

/// One top-level cell with a node: classify the box against it; inside searches the cell whole,
/// partly overlapping recurses (the flag is an opaque pointer into the frame's flag bytes that
/// the recursion only forwards), anything else is skipped. `cell` is the register the old body
/// held for the cell (the whole grid register for the first one).
fn search_cell(c: &mut Cpu, buf: u32, k: u32, cell: u64, node: u32) -> R<()> {
    let boxp = sx(buf);
    match call64(c, CLASSIFY, &[cell, boxp])? {
        0 => search_whole(c, buf, node),
        2 => {
            let flag = sx(plus(buf, FRAME_FLAGS + k));
            let query = sx(plus(buf, FRAME_QUERY));
            let args = [flag, query, query, boxp, sx(node), cell];
            // The recursion reads the cell's key (the hash's root) through `t1`.
            c.peek_span(cell as u32, KEY_BYTES, |c| {
                call64(c, FIND_RAIL_RECURSIVE, &args)
            })?;
            Ok(())
        }
        _ => Ok(()),
    }
}

// --- The function. -----------------------------------------------------------------------------

/// `int Nash_FindNearestRail(Nash* grid, t4Vector* pos, int extra, int mask, float radius)`
/// (0x337a48): the box is the position's quadword widened by the radius on x, y and z (the
/// VU0 lane arithmetic, w unchanged), the query record points at the position, the count, the
/// distance and the box; each of the grid's eight cells that has a node is then searched.
/// `grid` is the whole `a0` register: its low word is the pointer the reads use, the whole
/// value is what the first cell's classification and recursion are handed. `radius` is the raw
/// `f12`. Returns the count the callees left (the caller sign-extends it into `v0`).
pub fn nash_find_nearest_rail(
    c: &mut Cpu,
    grid: u64,
    pos: u32,
    extra: u32,
    mask: u32,
    radius: u32,
) -> R<u32> {
    let base = grid as u32;
    let at = lanes(c.bus.read128(pos));
    let ext = [VuF32(radius), VuF32(radius), VuF32(radius), VuF32::ZERO];
    let min: [VuF32; 4] = std::array::from_fn(|l| at[l] - ext[l]);
    let max: [VuF32; 4] = std::array::from_fn(|l| at[l] + ext[l]);
    // The old body's VU0 writes, all before its first call: the position, the radius quadword
    // and the box maximum (the minimum only went through VF5 to memory).
    leave_vf(c, 3, at);
    leave_vf(c, 4, ext);
    leave_vf(c, 5, max);
    framed(c, FRAME, |c, buf| {
        c.bus.write128(plus(buf, BOX_MIN), quad(min));
        c.bus.write128(plus(buf, BOX_MAX), quad(max));
        let q = plus(buf, FRAME_QUERY);
        wr32(c, plus(q, Q_POS), pos);
        wr32(c, plus(q, Q_EXTRA), extra);
        wr32(c, plus(q, Q_MASK), mask);
        wr32(c, plus(q, Q_COUNT_PTR), plus(buf, FRAME_COUNT));
        wr32(c, plus(q, Q_DIST_PTR), plus(buf, FRAME_DIST));
        wr32(c, plus(q, Q_BOX_PTR), buf);
        wr32(c, plus(buf, FRAME_COUNT), 0);
        wr32(c, plus(buf, FRAME_DIST), 0);
        for k in 0..GRID_CELLS {
            let cell_at = plus(base, NashHash::root_offset(k));
            let node = read_hash(c, base, |h| h.roots[k as usize].cell);
            if node != 0 {
                let cell = if k == 0 { grid } else { sx(cell_at) };
                search_cell(c, buf, k, cell, node)?;
            }
        }
        Ok(rd32(c, plus(buf, FRAME_COUNT)))
    })
}

// --- The override-table adapter. ---------------------------------------------------------------

fn a_nash_find_nearest_rail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let grid = arg64(c, 0);
    let (pos, extra, mask) = (arg(c, 1), arg(c, 2), arg(c, 3));
    let radius = c.f[12];
    if let Ok(count) = nash_find_nearest_rail(c, grid, pos, extra, mask, radius) {
        c.g[V0][0] = sx(count);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0033_7a48,
    a_nash_find_nearest_rail,
    "Nash_FindNearestRail",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use std::sync::atomic::{AtomicU32, Ordering};

    const SEEDS: u32 = 300;
    const ENTRY: u32 = 0x0033_7a48;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8190;
    const MAGIC: u32 = 0x5e0a_0019;
    const STACK: u32 = crate::difftest::SP;
    /// The frame of the old body.
    const OLD_FRAME: u32 = 0x110;
    /// The call counter, the call index at which a fake unwinds (`u32::MAX`: none), the callback
    /// bits, the "a fake unwound" flag, the node and the cell being searched, the word the
    /// count and distance increments add, the result of the call, the redirect targets of the
    /// count and distance pointers (callbacks rewrite the query with them), the classification
    /// answers (one whole register per cell) and the fakes' log: one 0xa0-byte slot per call
    /// (a tag at +0x00, the registers the callee takes, whole, from +0x08, `f12`/`f13` at
    /// +0x48, the query record at +0x50 (its pointers as distances into the frame), the count
    /// and the distance at +0x68 and the frame's box at +0x70).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const MASK: u32 = DATA + 0x10008;
    const UNWOUND: u32 = DATA + 0x1000c;
    const CUR_NODE: u32 = DATA + 0x10010;
    const CUR_CELL: u32 = DATA + 0x10014;
    const INC: u32 = DATA + 0x10018;
    const RESULT: u32 = DATA + 0x10020;
    const REDIR: u32 = DATA + 0x10040;
    const SCRIPT: u32 = DATA + 0x10080;
    const FAKE_LOG: u32 = DATA + 0x11000;
    const SLOT: u32 = 0xa0;
    const SLOTS: u32 = 192;
    const REGS: u32 = 0x08;
    const F_REGS: u32 = 0x48;
    const QUERY_COPY: u32 = 0x50;
    const COUNT_COPY: u32 = 0x68;
    const BOX_COPY: u32 = 0x70;
    /// The VU0 side (see `vu_fixture`): the clobber seed (non-zero: every fake call overwrites
    /// part of VF1..VF15 and ACC), the whole VU0 state after the call (VF1..VF31 as quadwords at
    /// `+ 0x10 * n`, then ACC at +0x200, I at +0x210, Q at +0x214), and the same state at the
    /// entry and at the return of every fake call (one 0x220-byte slot per call, from the
    /// journal index).
    const CLOBBER: u32 = DATA + 0x10300;
    const VUOUT: u32 = DATA + 0x10400;
    const VU_ENTRY: u32 = DATA + 0x30000;
    const VU_RETURN: u32 = DATA + 0x50000;
    const VU_SLOT: u32 = 0x220;
    /// A fake that is called this many times unwinds (an aliased list can loop for ever).
    const FUSE: u32 = 190;
    /// What the item and subtree callees leave in `v0` (the old body ignores it).
    const JUNK: u64 = 0x5eed_0000_dead_beef;
    /// Fixture data (all 16-aligned): the grid, the eight nodes (0x40 bytes each), their 64
    /// children, the typed items (four per node, 0x80 bytes each, 0x200 apart), the eight
    /// segment parents, the position quadword and what the callbacks swap in.
    const GRID: u32 = DATA + 0x20000;
    const NODES: u32 = DATA + 0x21000;
    const NODE: u32 = 0x40;
    const CHILDREN: u32 = DATA + 0x22000;
    const ITEMS: u32 = DATA + 0x24000;
    const ITEM: u32 = 0x80;
    const PARENTS: u32 = DATA + 0x26000;
    const PARENT: u32 = 0x20;
    const POS: u32 = DATA + 0x27000;
    const ALT_ITEM: u32 = DATA + 0x28000;
    const ALT_CHILD: u32 = DATA + 0x28100;
    const ALT_BOX: u32 = DATA + 0x28200;
    const ALT_COUNT: u32 = DATA + 0x28300;
    /// The callback bits: the item callees change the next pointer of their item and the first
    /// child of the node, the subtree callee the next child, all callees rewrite the query
    /// record (the mask, the extra word, the position and the box, count and distance
    /// pointers) and the next cell's node, the classification changes the list head of its
    /// node (read after it) and the nodes of its own cell (held across the call) and of the
    /// next cell (read after).
    const M_NEXT: u32 = 0x01;
    const M_CB: u32 = 0x02;
    const M_CHILD0: u32 = 0x04;
    const M_CHILD: u32 = 0x08;
    const M_HEAD: u32 = 0x10;
    const M_NODES: u32 = 0x20;
    const M_ALL: u32 = 0x3f;
    /// The tags of the callees in the log.
    const TAG_CLASSIFY: u64 = 1;
    const TAG_RAIL: u64 = 2;
    const TAG_FLEX: u64 = 3;
    const TAG_NEAREST: u64 = 4;
    const TAG_SUBTREE: u64 = 5;
    const TAG_RECURSIVE: u64 = 6;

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

    /// A register for the value `v` whose upper half is not the sign extension (the old body
    /// uses its low word; only the grid register and the classifications see the whole).
    fn noncanonical(r: &mut Rng, v: u32) -> u64 {
        (((r.next_u32() | 1) as u64) << 32) | v as u64
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    /// The frame the body left `sp` at while it calls (both bodies call with `sp` at the bottom
    /// of their frame).
    fn frame(c: &Cpu) -> u32 {
        c.g[SP][0] as u32
    }

    /// A word that may point into the frame, as its distance (the old and the typed body lay
    /// the frame out at other stack addresses).
    fn rel(buf: u32, w: u32) -> u32 {
        let d = w.wrapping_sub(buf);
        if d < FRAME { 0x8000_0000 | d } else { w }
    }

    /// A whole register for the log: a low word in the frame is logged as its distance (the
    /// upper half is kept).
    fn reg64(c: &Cpu, reg: usize, buf: u32) -> u64 {
        let v = c.g[reg][0];
        let d = (v as u32).wrapping_sub(buf);
        if d < FRAME {
            (v & !0xffff_ffff) | 0x8000_0000 | d as u64
        } else {
            v
        }
    }

    fn slot_of(n: u32) -> u32 {
        FAKE_LOG + SLOT * (n % SLOTS)
    }

    // --- The VU0 state. ------------------------------------------------------------------------

    /// The VU0 state a register-level reader could see: VF1..VF31 (index 1..31), ACC, I and Q.
    type VuState = ([[u32; 4]; 32], [u32; 4], u32, u32);

    fn vu_state(c: &mut Cpu) -> VuState {
        let mut vf = [[0; 4]; 32];
        for (r, v) in vf.iter_mut().enumerate().skip(1) {
            *v = c.bus.plat.vf(r);
        }
        let acc = c.bus.plat.acc();
        (vf, acc, c.bus.plat.read_ctrl(21), c.bus.plat.read_ctrl(22))
    }

    /// The words the oracle compares: the whole VU0 state into RAM, so that a typed body that
    /// leaves a register different (or touches Q or I) shows as a RAM difference.
    fn store_vu(c: &mut Cpu, at: u32, s: &VuState) {
        for (r, v) in s.0.iter().enumerate().skip(1) {
            for (l, w) in v.iter().enumerate() {
                put32(c, at + 0x10 * r as u32 + 4 * l as u32, *w);
            }
        }
        for (l, w) in s.1.iter().enumerate() {
            put32(c, at + 0x200 + 4 * l as u32, *w);
        }
        put32(c, at + 0x210, s.2);
        put32(c, at + 0x214, s.3);
    }

    /// What the old body wrote, over all the seeds without a clobber seed (a fake could write
    /// more): bit n = VF n differs from its value on entry for some seed (1..15), `VU_ACC` the
    /// accumulator, `VU_I_Q` I or Q, `VU_HIGH` any of VF16..VF31.
    const VU_ACC: u32 = 1 << 16;
    const VU_I_Q: u32 = 1 << 17;
    const VU_HIGH: u32 = 1 << 18;
    static NASH_VU: AtomicU32 = AtomicU32::new(0);

    fn note_vu(c: &mut Cpu, before: &VuState, after: &VuState) {
        if c.bus.read32(CLOBBER) != 0 {
            return;
        }
        let mut mask = 0;
        for (r, (b, a)) in before.0.iter().zip(&after.0).enumerate().take(16).skip(1) {
            if b != a {
                mask |= 1 << r;
            }
        }
        if before.0[16..] != after.0[16..] {
            mask |= VU_HIGH;
        }
        if before.1 != after.1 {
            mask |= VU_ACC;
        }
        if (before.2, before.3) != (after.2, after.3) {
            mask |= VU_I_Q;
        }
        NASH_VU.fetch_or(mask, Ordering::Relaxed);
    }

    /// With the clobber seed set, a fake call leaves VU0 as a callee that uses it would: a
    /// pseudo-random half of VF1..VF15 (all lanes) and, one time in two, ACC overwritten, from
    /// the seed, the fake's tag and the journal index (the same on both sides). Q, I and VF16..
    /// stay.
    fn clobber(c: &mut Cpu, tag: u64, n: u32) {
        let seed = c.bus.read32(CLOBBER);
        if seed == 0 {
            return;
        }
        let mut h =
            ((seed as u64) << 32 | tag << 16 | n as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut quad = || {
            let mut word = || {
                h ^= h << 13;
                h ^= h >> 7;
                h ^= h << 17;
                h
            };
            let (a, b) = (word(), word());
            [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32]
        };
        for reg in 1..16 {
            let (v, pick) = (quad(), quad());
            if pick[0] & 1 != 0 {
                c.bus.plat.set_vf(reg, v);
            }
        }
        let (v, pick) = (quad(), quad());
        if pick[0] & 1 != 0 {
            c.bus.plat.set_acc(v);
        }
    }

    /// The fixture's VU0 side: random I and Q (nothing may write them; VF1..VF31 and ACC are
    /// random from the scrambled machine) and, on half of the seeds, the clobber seed.
    fn vu_fixture(c: &mut Cpu, r: &mut Rng) {
        let (i, q) = (r.next_u32(), r.next_u32());
        c.bus.plat.write_ctrl(21, i);
        c.bus.plat.write_ctrl(22, q);
        let seed = if r.next_u32() % 2 == 0 {
            r.next_u32() | 1
        } else {
            0
        };
        put32(c, CLOBBER, seed);
    }

    /// Count the call and log the tag, the registers the callee takes (whole), `f12`/`f13`, the
    /// query record, the count, the distance, the box and the whole VU0 state at the call; the
    /// fake then clobbers VU0 if the fixture says so. `None` when this call is the scripted
    /// unwind or the fuse (`pc` is set to the unwind address and the flag is raised).
    fn enter(c: &mut Cpu, tag: u64, regs: &[usize]) -> Option<u32> {
        let buf = frame(c);
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let at = slot_of(n);
        put64(c, at, tag);
        for &reg in regs {
            let i = ARG_REGS.iter().position(|&x| x == reg).unwrap() as u32;
            let v = reg64(c, reg, buf);
            put64(c, at + REGS + 8 * i, v);
        }
        let (f12, f13) = (c.f[12], c.f[13]);
        put32(c, at + F_REGS, f12);
        put32(c, at + F_REGS + 4, f13);
        for i in 0..6 {
            let w = c.bus.read32(buf + FRAME_QUERY + 4 * i);
            put32(
                c,
                at + QUERY_COPY + 4 * i,
                if i >= 3 { rel(buf, w) } else { w },
            );
        }
        let count = c.bus.read32(buf + FRAME_COUNT);
        let dist = c.bus.read32(buf + FRAME_DIST);
        put32(c, at + COUNT_COPY, count);
        put32(c, at + COUNT_COPY + 4, dist);
        for i in 0..8 {
            let w = c.bus.read32(buf + 4 * i);
            put32(c, at + BOX_COPY + 4 * i, w);
        }
        let vu = vu_state(c);
        store_vu(c, VU_ENTRY + VU_SLOT * (n % SLOTS), &vu);
        if n == c.bus.read32(UNWIND_AT) || n >= FUSE {
            put32(c, UNWOUND, 1);
            c.pc = 0xdead_0000 | (n << 4);
            return None;
        }
        clobber(c, tag, n);
        Some(n)
    }

    /// Return to the caller with `v0`, journaling the whole VU0 state the caller gets back (the
    /// fakes never run nested, so the call is the last counted one).
    fn leave(c: &mut Cpu, v0: u64) {
        let n = c.bus.read32(COUNTER).wrapping_sub(1);
        let vu = vu_state(c);
        store_vu(c, VU_RETURN + VU_SLOT * (n % SLOTS), &vu);
        c.g[V0][0] = v0;
        c.pc = c.g[RA][0] as u32;
    }

    /// What a callee does to the query: add to the word at `at` (the count or the distance,
    /// through the pointer it was handed).
    fn bump(c: &mut Cpu, at: u32, by: u32) {
        let v = c.bus.read32(at);
        put32(c, at, v.wrapping_add(by));
    }

    /// Toggle the word at `at` between none and `alt`.
    fn toggle(c: &mut Cpu, at: u32, alt: u32) {
        let cur = c.bus.read32(at);
        put32(c, at, if cur == 0 { alt } else { 0 });
    }

    /// Change the `next` word of `item` (unless it is the item swapped in): none becomes the
    /// swapped-in item, an item becomes none.
    fn flip_next(c: &mut Cpu, item: u32) {
        if item != ALT_ITEM {
            toggle(c, item + ITEM_NEXT, ALT_ITEM);
        }
    }

    /// A callback rewrites the query record the old body re-reads at every item call: flips a
    /// mask bit, moves the extra word and the position, points the count and distance words at
    /// the redirect targets (or back into the frame) and the box word at the swapped-in box.
    fn rewrite_query(c: &mut Cpu, buf: u32, n: u32) {
        let q = buf + FRAME_QUERY;
        let mask = c.bus.read32(q + Q_MASK);
        put32(c, q + Q_MASK, mask ^ (1 << (n % 5)));
        let extra = c.bus.read32(q + Q_EXTRA);
        put32(c, q + Q_EXTRA, extra.wrapping_add(0x100));
        let pos = c.bus.read32(q + Q_POS);
        put32(c, q + Q_POS, pos.wrapping_add(4));
        let r1 = c.bus.read32(REDIR + 4 * (n % 8));
        let r2 = c.bus.read32(REDIR + 4 * ((n + 3) % 8));
        put32(
            c,
            q + Q_COUNT_PTR,
            if n % 3 == 0 { buf + FRAME_COUNT } else { r1 },
        );
        put32(
            c,
            q + Q_DIST_PTR,
            if n % 2 == 0 { buf + FRAME_DIST } else { r2 },
        );
        put32(c, q + Q_BOX_PTR, if n % 4 == 1 { ALT_BOX } else { buf });
    }

    /// The callbacks every callee shares: the query rewrite and the next cell's node.
    fn common_effects(c: &mut Cpu, buf: u32, n: u32, mask: u32) {
        if mask & M_CB != 0 {
            rewrite_query(c, buf, n);
        }
        if mask & M_NODES != 0 {
            let cell = c.bus.read32(CUR_CELL);
            let j = cell.wrapping_sub(GRID) / CELL_SIZE;
            if j < 7 {
                toggle(
                    c,
                    cell + CELL_SIZE + CELL_NODE,
                    NODES + NODE * ((j + 2) % 8),
                );
            }
        }
    }

    /// The classification: its two registers, then the scripted whole answer of the cell. It
    /// remembers the cell and its node for the other fakes; with the head bit it changes the
    /// list head of the node (after the caller read it), with the nodes bit the node of its
    /// own cell (held across the call) and of the next cell (read after).
    fn fake_classify(c: &mut Cpu) {
        let Some(n) = enter(c, TAG_CLASSIFY, &[A0, A1]) else {
            return;
        };
        let cell = c.g[A0][0] as u32;
        let j = cell.wrapping_sub(GRID) / CELL_SIZE;
        let node = c.bus.read32(cell + CELL_NODE);
        put32(c, CUR_NODE, node);
        put32(c, CUR_CELL, cell);
        let mask = c.bus.read32(MASK);
        if mask & M_HEAD != 0 {
            toggle(c, node + NODE_TYPED, ALT_ITEM);
        }
        if mask & M_NODES != 0 && j < 8 {
            put32(c, cell + CELL_NODE, NODES + NODE * ((j + 3) % 8));
            if j < 7 {
                let next = if n % 2 == 0 {
                    0
                } else {
                    NODES + NODE * ((j + 5) % 8)
                };
                put32(c, cell + CELL_SIZE + CELL_NODE, next);
            }
        }
        let answer = c.bus.read64(SCRIPT + 8 * (j % 8));
        leave(c, answer);
    }

    /// The three item callees (`a0` is the item in the fixture: the rail word of an item is its
    /// own address): add to the count and the distance through the pointers the callee takes
    /// (`count`, `dist`: the registers, which differ), and by the bits change the item's `next`,
    /// the first child of the node and the query.
    fn fake_item(c: &mut Cpu, tag: u64, regs: &[usize], count: usize, dist: usize) {
        let buf = frame(c);
        let Some(n) = enter(c, tag, regs) else {
            return;
        };
        let item = c.g[A0][0] as u32;
        let inc = c.bus.read32(INC);
        let (cp, dp) = (c.g[count][0] as u32, c.g[dist][0] as u32);
        bump(c, cp, inc);
        bump(c, dp, 2 * inc);
        let mask = c.bus.read32(MASK);
        if mask & M_NEXT != 0 {
            flip_next(c, item);
        }
        if mask & M_CHILD0 != 0 {
            let node = c.bus.read32(CUR_NODE);
            toggle(c, node + NODE_CHILDREN, ALT_CHILD);
        }
        common_effects(c, buf, n, mask);
        leave(c, JUNK);
    }

    /// `RailModifier_FindClosestPoint(rail, box, box, pos, mask, &count, &dist, extra)`.
    fn fake_rail(c: &mut Cpu) {
        fake_item(c, TAG_RAIL, &ARG_REGS, T1, T2);
    }

    /// `FlexRail_FindClosestPoint`, the same eight registers.
    fn fake_flex(c: &mut Cpu) {
        fake_item(c, TAG_FLEX, &ARG_REGS, T1, T2);
    }

    /// `Rail_FindNearestPoint(segment, box, pos, &count, &dist, extra)`.
    fn fake_nearest(c: &mut Cpu) {
        fake_item(c, TAG_NEAREST, &[A0, A1, A2, A3, T0, T1], A3, T0);
    }

    /// `Cell_FindRailSubtree(child, query)`: adds to the count through the query; with the child
    /// bit it changes the child pointer after the child's own slot in the node.
    fn fake_subtree(c: &mut Cpu) {
        let buf = frame(c);
        let Some(n) = enter(c, TAG_SUBTREE, &[A0, A1]) else {
            return;
        };
        let child = c.g[A0][0] as u32;
        let q = c.g[A1][0] as u32;
        let cp = c.bus.read32(q + Q_COUNT_PTR);
        let inc = c.bus.read32(INC);
        bump(c, cp, inc);
        let mask = c.bus.read32(MASK);
        if mask & M_CHILD != 0 {
            let node = c.bus.read32(CUR_NODE);
            for i in 0..7 {
                if c.bus.read32(node + NODE_CHILDREN + 4 * i) == child {
                    toggle(c, node + NODE_CHILDREN + 4 * (i + 1), ALT_CHILD);
                    break;
                }
            }
        }
        common_effects(c, buf, n, mask);
        leave(c, JUNK);
    }

    /// `Cell_FindRailRecursive(flag, query, query, box, node, cell)`: all six registers whole
    /// (the pointers into the frame as distances); adds to the count through the query.
    fn fake_recursive(c: &mut Cpu) {
        let buf = frame(c);
        let regs = [A0, A1, A2, A3, T0, T1];
        let Some(n) = enter(c, TAG_RECURSIVE, &regs) else {
            return;
        };
        let q = c.g[A1][0] as u32;
        let cp = c.bus.read32(q + Q_COUNT_PTR);
        let inc = c.bus.read32(INC);
        bump(c, cp, 3 * inc);
        let mask = c.bus.read32(MASK);
        common_effects(c, buf, n, mask);
        leave(c, JUNK);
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
        gate_rail s11 OVERRIDE_0035C698 f_0035c698__generated fake_rail;
        gate_flex s11 OVERRIDE_00348290 f_00348290__generated fake_flex;
        gate_nearest s11 OVERRIDE_00335128 f_00335128__generated fake_nearest;
        gate_subtree s11 OVERRIDE_003411B8 f_003411b8__generated fake_subtree;
        gate_recursive s11 OVERRIDE_0033ED60 f_0033ed60__generated fake_recursive;
    }

    // --- The fixture. --------------------------------------------------------------------------

    /// What a test varies: the registers with random upper halves, the position at an unaligned
    /// address, whole classification answers with nonzero upper halves, the callbacks that may
    /// run (bits), the count and distance increments landing on the lists, the children and
    /// the cell nodes (the redirect targets of the query rewrite are those words), and the
    /// callee unwinding at a call.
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

    /// A typed item at `at` with the given next item: small random words (a pointer made of
    /// them, which an aliased increment can reach, stays in RAM), a type of every kind (and
    /// two that match none), the rail word its own address and a parent of the eight.
    fn item(c: &mut Cpu, r: &mut Rng, at: u32, next: u32) {
        for i in 0..ITEM / 4 {
            let w = r.next_u32() & 0xfc;
            put32(c, at + 4 * i, w);
        }
        put32(c, at + ITEM_NEXT, next);
        let ty = pick(r, &[1, 1, 1, 2, 2, 3, 3, 0, 4, 0x8000_0002, 0xffff_ffff]);
        put32(c, at + ITEM_TYPE, ty);
        put32(c, at + ITEM_RAIL, at);
        let parent = PARENTS + PARENT * (r.next_u32() % 8);
        put32(c, at + ITEM_PARENT, parent);
    }

    /// The machine of the fixture: the grid (eight cells, three quarters of them with a node),
    /// the eight nodes (children null or not in every slot; none to four typed items of every
    /// type), the eight parents (flags against the mask), the classification answers, the
    /// callback bits, the position, the radius and the registers.
    fn setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = ENTRY;
        arm(c);
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
        // The count and distance words of both frames start as junk: words not set to zero
        // show.
        put32(c, STACK - OLD_FRAME + FRAME_COUNT, 0x7777_7777);
        put32(c, STACK - OLD_FRAME + FRAME_DIST, 0x7777_7776);
        put32(c, STACK - FRAME + FRAME_COUNT, 0x5555_5555);
        put32(c, STACK - FRAME + FRAME_DIST, 0x5555_5554);
        put32(c, COUNTER, 0);
        put32(c, UNWOUND, 0);
        let unwind_at = if o.unwind {
            r.next_u32() % 30
        } else {
            u32::MAX
        };
        put32(c, UNWIND_AT, unwind_at);
        let mut mask = if o.mask == 0 {
            0
        } else {
            r.next_u32() & o.mask
        };
        if o.alias {
            mask |= M_CB;
        }
        put32(c, MASK, mask);
        let inc = if o.alias {
            pick(&mut r, &[0x40, 0x80])
        } else {
            pick(&mut r, &[1, 2])
        };
        put32(c, INC, inc);

        fill(c, &mut r, GRID, 8 * CELL_SIZE / 4);
        for j in 0..8u32 {
            let node = NODES + NODE * j;
            fill(c, &mut r, node, NODE / 4);
            for i in 0..8 {
                let child = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    CHILDREN + NODE * (8 * j + i)
                };
                put32(c, node + NODE_CHILDREN + 4 * i, child);
            }
            let n = pick(&mut r, &[0, 1, 1, 2, 3, 4]);
            let list = ITEMS + 0x200 * j;
            for m in 0..n {
                let next = if m + 1 < n { list + ITEM * (m + 1) } else { 0 };
                item(c, &mut r, list + ITEM * m, next);
            }
            put32(c, node + NODE_TYPED, if n == 0 { 0 } else { list });
            let present = r.next_u32() % 4 != 0;
            let cell_node = if present { node } else { 0 };
            put32(c, GRID + CELL_SIZE * j + CELL_NODE, cell_node);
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
        // The segment parents: flags that pass and fail the masks below.
        for p in 0..8 {
            let at = PARENTS + PARENT * p;
            fill(c, &mut r, at, PARENT / 4);
            let flags = pick(
                &mut r,
                &[0, 1, 2, 3, 4, 8, 0x8000_0000, 0xffff_ffff, 0x0f0f_0f0f],
            );
            put32(c, at + PARENT_FLAGS, flags);
        }
        item(c, &mut r, ALT_ITEM, 0);
        for at in [ALT_BOX, ALT_COUNT] {
            fill(c, &mut r, at, 8);
        }
        for i in 0..8u32 {
            let target = if o.alias {
                match r.next_u32() % 4 {
                    0 => ITEMS + 0x200 * (r.next_u32() % 8) + ITEM * (r.next_u32() % 4),
                    1 => NODES + NODE * (r.next_u32() % 8) + 4 * (r.next_u32() % 8),
                    2 => NODES + NODE * (r.next_u32() % 8) + NODE_TYPED,
                    _ => GRID + CELL_SIZE * (r.next_u32() % 8) + CELL_NODE,
                }
            } else {
                ALT_COUNT + 4 * i
            };
            put32(c, REDIR + 4 * i, target);
        }

        for i in 0..4 {
            let v = r.edge_f32();
            put32(c, POS + 4 * i, v);
        }
        let pos = POS + if o.skew { r.next_u32() % 16 } else { 0 };
        c.f[12] = r.edge_f32();
        let extra = r.next_u32();
        let rnd = r.next_u32();
        let masks = [0, 1, 2, 4, 8, 3, 0x8000_0000, 0xffff_ffff, rnd];
        let mask_arg = pick(&mut r, &masks);
        if o.wide {
            c.g[A0][0] = if r.next_u32() % 4 != 0 {
                noncanonical(&mut r, GRID)
            } else {
                sx(GRID)
            };
            c.g[A1][0] = noncanonical(&mut r, pos);
            c.g[A2][0] = noncanonical(&mut r, extra);
            c.g[A3][0] = noncanonical(&mut r, mask_arg);
        } else {
            c.g[A0][0] = sx(GRID);
            c.g[A1][0] = sx(pos);
            c.g[A2][0] = sx(extra);
            c.g[A3][0] = sx(mask_arg);
        }
        vu_fixture(c, &mut r);
    }

    // The result goes to RAM (the oracle compares RAM, not registers): all of `v0`, when the
    // call came back.
    fn keep_result(c: &mut Cpu) {
        if c.bus.read32(UNWOUND) == 0 {
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
    }

    // The wrappers also store the whole VU0 state after the call (an unwound body leaves what it
    // wrote before the callee unwound), and the old one notes which registers it wrote.
    fn old_nash(c: &mut Cpu) {
        let before = vu_state(c);
        ssx3_ee::s11::f_00337a48__generated(c);
        let after = vu_state(c);
        note_vu(c, &before, &after);
        store_vu(c, VUOUT, &after);
        keep_result(c);
    }

    fn new_nash(c: &mut Cpu) {
        a_nash_find_nearest_rail(c);
        let after = vu_state(c);
        store_vu(c, VUOUT, &after);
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
        // What the old body wrote of VU0 (the test compares all of it, the typed side must
        // match): VF3, VF4 and VF5 and nothing else; ACC, Q, I and the other VF never.
        let written = NASH_VU.load(Ordering::Relaxed);
        assert_eq!(
            written,
            (1 << 3) | (1 << 4) | (1 << 5),
            "VU0 registers the old body wrote"
        );
    }

    // Branches: each of the eight cells with and without a node (a node word of zero beside
    // random cell words); the classification answering 0 (the typed list of the node: none to
    // four items; a rail, a flex rail and a spline segment each with their registers, the
    // segment only when its parent's flags pass the mask and an item of any other type, or
    // none; then each of the eight child slots null or not), 2 (the recursion with its flag
    // pointer, the query twice, the box, the node and the cell registers) and 1 (skipped).
    // The calls compare through the fakes' log (every register the callee takes, whole, with
    // `f12`/`f13`, the query record with the position, extra, mask and the distances of the
    // count, distance and box pointers, the count and distance so far, the box quadwords as
    // the radius widens them) and the count and the distance through the RAM; the count and
    // distance words of the frame start as junk in both bodies. The VU0 state compares at the
    // entry and at the return of every fake call and after the function (VF1..VF31, ACC, I and
    // Q, seeded random by the scrambled machine and the fixture): the old body's VF3 (the
    // position), VF4 (the radius quadword) and VF5 (the box maximum) are published from the
    // typed intermediates before the first callee, so the first callee already sees them, and
    // nothing else changes; half of the seeds make every fake call overwrite part of VF1..VF15
    // and ACC (the published registers included), so a publication that came later than the old
    // body's, or that was done again after a call, shows. Cells without a node leave the
    // published values for the caller.
    #[test]
    fn nash_find_nearest_rail_boundary() {
        run(BASIC);
    }

    // Branches: the grid, position, extra and mask registers with random upper halves (only
    // the first cell's classification and recursion get the grid whole; the other cells are
    // the sign-extended 32-bit sum; the other three are words in the query), the position at
    // an unaligned address (the quadword is read from the address with its low four bits
    // cleared; the query keeps the address); classification answers with nonzero upper halves
    // and zero or two low words (only the whole 0 searches the cell and the whole 2 recurses),
    // all ones, and the like; the radius and the position lanes with zeros of both signs,
    // denormals and exponent 255 (the VU0 sub and add of every lane, w unchanged).
    #[test]
    fn nash_find_nearest_rail_wide_boundary() {
        run(Opts {
            wide: true,
            skew: true,
            classes: true,
            ..BASIC
        });
    }

    // Branches: the callees changing what the old body re-reads: the next pointer of an item
    // (read after its call), the first child of the node (read after the list), the child after
    // the one just called (read after each subtree call), the query record (the mask bits the
    // segments test, the extra word, the position, the count, distance and box pointers: read
    // again at every item call, the count redirected away from the frame), the list head
    // (read after the classification) and the nodes of the cell (held across the
    // classification) and of the next cell (read after the cell), all in random combinations.
    #[test]
    fn nash_find_nearest_rail_callbacks_boundary() {
        run(Opts {
            mask: M_ALL,
            classes: true,
            ..BASIC
        });
    }

    // Branches: the count and distance pointers redirected onto the next pointers of the items,
    // the child slots, the list heads and the cell nodes, so the increments rewrite words the
    // walks read: every list, child and node pointer is read again after the call (a loop the
    // increments close is cut by the fuse in both bodies).
    #[test]
    fn nash_find_nearest_rail_alias_boundary() {
        run(Opts {
            alias: true,
            classes: true,
            mask: M_ALL,
            ..BASIC
        });
    }

    // Branches: the callee that unwinds at call 0 to 29 (the classification, an item callee, a
    // subtree or the recursion of some cell): nothing after it runs, the RAM written before
    // stays and no result is left.
    #[test]
    fn nash_find_nearest_rail_unwind_boundary() {
        run(Opts {
            unwind: true,
            classes: true,
            mask: M_ALL,
            ..BASIC
        });
    }

    // Everything at once.
    #[test]
    fn nash_find_nearest_rail_mixed_boundary() {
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
    // callee is called, some cells are skipped for want of a node, segments both pass and fail
    // the mask filter, the result is the count, and the VU0 clobber is on for some seeds and
    // off for the others.
    #[test]
    fn nash_find_nearest_rail_fixture_reaches_branches() {
        let mut calls = [0u32; 7];
        let (mut passed, mut filtered, mut results, mut clobbered) = (0u32, 0u32, 0u64, 0u32);
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, BASIC);
            clobbered += (c.bus.read32(CLOBBER) != 0) as u32;
            let mask = c.g[A3][0] as u32;
            for j in 0..8 {
                if c.bus.read32(GRID + CELL_SIZE * j + CELL_NODE) == 0 {
                    continue;
                }
                let mut at = c.bus.read32(NODES + NODE * j + NODE_TYPED);
                while at != 0 {
                    if c.bus.read32(at + ITEM_TYPE) == TYPE_SEGMENT {
                        let parent = c.bus.read32(at + ITEM_PARENT);
                        if c.bus.read32(parent + PARENT_FLAGS) & mask != 0 {
                            passed += 1;
                        } else {
                            filtered += 1;
                        }
                    }
                    at = c.bus.read32(at + ITEM_NEXT);
                }
            }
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
        assert!(passed > 0 && filtered > 0, "{passed} {filtered}");
        assert!(results > 0, "{results}");
        assert!(clobbered > 0 && clobbered < SEEDS, "{clobbered}");
    }
}
