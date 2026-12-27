//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-20`): `Cell_FindRailRecursive(flag, query, query2, box,
//! node, cell)`, the box walk that looks for the rail nearest to a query in a cell tree (the C++
//! `nash_privy_QueryHelper_helpX1` with its inlined rail loops).
//!
//! The walk first runs the node's rail list against `query` (every item by its type: rail and
//! flex rail get their closest-point routine, a spline segment its nearest-point routine when
//! its parent's flags pass the query's mask). Then it looks at the eight child slots of the node
//! in the Gray-code order of the old body: a child whose half-cells all overlap the box is
//! searched whole when the box contains all three half-cells (its rail list against `query2`,
//! then each of its eight grandchildren with `Cell_FindRailSubtree`) and is walked with this
//! function otherwise (the sub-cell `{ level - 1, 2x + hx, 2y + hy, 2z + hz }` in a four-word
//! frame buffer, `t0` the child, `t1` the buffer).
//!
//! The nodes, the item lists, the queries, the cell and the box stay in guest RAM where the
//! register-level code still reads them, through the named offsets below. The callees are
//! register level (or typed in other units) and are called by address with the whole registers
//! the old body set (`call_regs`); the buffer the recursion reads its cell from is a real frame
//! of the old body's size, so the address handed out is the old body's (`sp - 0xf0`; the rail
//! loop of the node runs with that frame too).
//!
//! What the old body observes and this body keeps, in the same order: the node's list head is
//! read first, each item's type, then its fields right before its call and its `next` right
//! after it, so a callee that changes the list, an item, its parent, the query, the cell or the
//! box shows in what is read after it; the cell is read after the node's rail loop (the box
//! after that, before the first child); each child pointer is read right before the child is
//! handled (after the previous child's calls and the key buffer's step), the child's list head
//! after that, and each grandchild pointer after the previous grandchild's call. The key buffer
//! stays in guest RAM and is stepped in place before each child (`z + 1`, `y + 1`, `z - 1`,
//! `x + 1`, `z + 1`, `y - 1`, `z - 1`: also for a child that is skipped), so a callee that
//! writes into it shows in the next sub-cell as in the old body. The half-cell bounds are
//! `FpuF32` (`cvt.s.w`, `sub.s`/`add.s` with the `0.2` margin, `mul.s` with `2^(level - 1 +
//! ...)` made from the level's bits, `c.lt.s` by the FPU's total order). The `.lit4` margin
//! words (`gp - 0x2cc4 ..= gp - 0x2cb0`, six copies) are all `0.2f` in the image: the constant
//! is embedded.
//!
//! 64-bit audit: `flag` goes through the frame (`sw`, then `lw`), so the recursion gets it
//! sign-extended from its low word; `query`, `query2` and `box` (`s3`, `s0`, `s4`) are forwarded
//! whole (memory is addressed by their low words); `node` and `cell` are addresses; every item,
//! child and field is a 32-bit load handed on sign-extended.
//!
//! What the callees consume (so what is set), from the generated bodies and the `argreads`
//! scan (a linear scan for the float registers, not a flow proof):
//! - `RailModifier_FindClosestPoint` (`0x35c698`) and `FlexRail_FindClosestPoint` (`0x348290`):
//!   `a0` the rail, `a3` the box minimum, `t0..t3` the mask, position, hit and box maximum
//!   (`a1`/`a2`, the distance twice, are set as the old body does though the scan says the
//!   callees do not read them); `f12..f15` are written before they are read.
//! - `Rail_FindNearestPoint` (`0x335128`): `a0..a3` and `t0`, `t1`; no `t2`/`t3`.
//! - `Cell_FindRailSubtree` (`0x3411b8`, typed in `worldsphtree_23`): `a0` and `a1` only (the old
//!   body leaves stale `a2`/`a3` there).
//! - this function, for a partly covered child: `a0..a3`, `t0` and `t1`.
//!
//! The old body leaves the x axis's four scaled bounds in `f12..f15` (`lo1`, the box's x
//! minimum, `hi1`, `lo0`) at every call and nothing after the x arithmetic writes them; they are
//! set once before the children and the journal of the test compares them, so what a callee
//! leaves there stays as in the old body.
//!
//! Not reproduced on purpose: cycle charges, the old 0xf0-byte frame's saved registers and flag
//! slots (the flags are Rust values), the FPU registers other than `f12..f15` and the condition
//! flag left behind, `HI`/`LO`, the loops' event checks, the `v0` the old body leaves (the
//! function is void), the stale `a2`/`a3` of the `Cell_FindRailSubtree` calls and the stale
//! `t2`/`t3` of the nearest-point and recursion calls, and the old body's resume entry (a callee
//! that unwinds ends the typed body). No kernel service is used.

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

/// `Cell_FindRailRecursive(flag, query, query2, box, t0 = node, t1 = cell)`: this function, for
/// each partly covered child.
const FIND_RAIL_RECURSIVE: u32 = 0x0033_ed60;
/// `RailModifier_FindClosestPoint(rail, dist, dist, box_min, t0 = mask, t1 = pos, t2 = hit,
/// t3 = box_max)`.
const RAIL_FIND_CLOSEST: u32 = 0x0035_c698;
/// `FlexRail_FindClosestPoint`, the same registers.
const FLEX_RAIL_FIND_CLOSEST: u32 = 0x0034_8290;
/// `Rail_FindNearestPoint(segment, dist, box_min, pos, t0 = hit, t1 = box_max)`.
const RAIL_FIND_NEAREST: u32 = 0x0033_5128;
/// `Cell_FindRailSubtree(grandchild, query2)`.
const FIND_RAIL_SUBTREE: u32 = 0x0034_11b8;

// --- Guest layouts. ---------------------------------------------------------------------------

/// A node: eight child pointers from `+0` (the slots are visited in the order of `CHILDREN`),
/// and the head of the rail list (a linked list, `next` is the first word of an item).
#[cfg(test)]
const NODE_RAILS: u32 = 0x28;
/// The rail list among a node's `lists`.
const LIST_RAILS: usize = 2;
/// A child node has eight grandchild pointers, from `+0`.
const GRANDCHILDREN: u32 = 8;
/// A rail list item: `next`, the type, the rail it holds (rail and flex rail), and, for a
/// segment, the parent whose flags the query's mask is tested against.
const ITEM_NEXT: u32 = 0x00;
const ITEM_TYPE: u32 = 0x08;
const ITEM_RAIL: u32 = 0x0c;
const ITEM_PARENT: u32 = 0x68;
const PARENT_FLAGS: u32 = 0x1c;
const TYPE_SEGMENT: u32 = 1;
const TYPE_RAIL: u32 = 2;
const TYPE_FLEX_RAIL: u32 = 3;
/// The query record the routines work on: the box minimum and maximum, the mask, the position,
/// the hit and the distance (all words, passed on as the old body loads them).
const QUERY_BOX_MIN: u32 = 0x00;
const QUERY_BOX_MAX: u32 = 0x04;
const QUERY_MASK: u32 = 0x08;
const QUERY_POS: u32 = 0x0c;
const QUERY_HIT: u32 = 0x10;
const QUERY_DIST: u32 = 0x14;
/// A cell: the level and the three grid coordinates.
const CELL_LEVEL: u32 = 0x00;
const CELL_X: u32 = 0x04;
const CELL_Y: u32 = 0x08;
const CELL_Z: u32 = 0x0c;
/// The box: the minimum and the maximum corner (three floats each, 16 bytes apart).
const BOX_MIN: u32 = 0x00;
const BOX_MAX: u32 = 0x10;
/// A cell of this level is not walked (only its node's rails are searched).
const LEAF_LEVEL: u32 = 0x0b;
/// The margin the half-cells are widened by (`0.2f`, the six `.lit4` words at `gp - 0x2cc4`).
const MARGIN: FpuF32 = FpuF32(0x3e4c_cccd);
/// The old body's frame; its first four words hold the sub-cell of a recursion.
const FRAME: u32 = 0xf0;
/// The sub-cell buffer: the level and the three doubled coordinates.
const KEY_LEVEL: u32 = 0x00;
const KEY_X: u32 = 0x04;
const KEY_Y: u32 = 0x08;
const KEY_Z: u32 = 0x0c;

/// A step of a sub-cell word (a wrapping add).
const UP: u32 = 1;
const DOWN: u32 = u32::MAX;

/// The child slots in the order the old body visits them, each with the half (0 or 1) of the
/// cell along x, y and z it covers and the sub-cell word stepped before it (one coordinate flips
/// per step).
const CHILDREN: [(u32, [u32; 3], Option<(u32, u32)>); 8] = [
    (0x00, [0, 0, 0], None),
    (0x04, [0, 0, 1], Some((KEY_Z, UP))),
    (0x0c, [0, 1, 1], Some((KEY_Y, UP))),
    (0x08, [0, 1, 0], Some((KEY_Z, DOWN))),
    (0x18, [1, 1, 0], Some((KEY_X, UP))),
    (0x1c, [1, 1, 1], Some((KEY_Z, UP))),
    (0x14, [1, 0, 1], Some((KEY_Y, DOWN))),
    (0x10, [1, 0, 0], Some((KEY_Z, DOWN))),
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
/// hands on unchanged, or sign-extended words it loaded).
fn call_regs(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<()> {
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

// --- Rails. -----------------------------------------------------------------------------------

/// The closest-point routine of a rail or a flex rail: the rail, the distance twice and the box
/// minimum in `a0..a3`, the mask, the position, the hit and the box maximum in `t0..t3`.
fn find_closest(c: &mut Cpu, callee: u32, item: u32, q: u32) -> R<()> {
    let dist = rd32(c, plus(q, QUERY_DIST));
    let rail = rd32(c, plus(item, ITEM_RAIL));
    let box_min = rd32(c, plus(q, QUERY_BOX_MIN));
    let mask = rd32(c, plus(q, QUERY_MASK));
    let pos = rd32(c, plus(q, QUERY_POS));
    let hit = rd32(c, plus(q, QUERY_HIT));
    let box_max = rd32(c, plus(q, QUERY_BOX_MAX));
    for (reg, v) in [T0, T1, T2, T3].into_iter().zip([mask, pos, hit, box_max]) {
        c.g[reg][0] = sx(v);
    }
    call_regs(c, callee, [sx(rail), sx(dist), sx(dist), sx(box_min)])
}

/// The nearest-point routine of a spline segment, called when the parent's flags pass the mask
/// of the query: the segment, the distance, the box minimum and the position in `a0..a3`, the
/// hit and the box maximum in `t0`, `t1`.
fn find_nearest(c: &mut Cpu, item: u32, q: u32) -> R<()> {
    let parent = rd32(c, plus(item, ITEM_PARENT));
    let mask = rd32(c, plus(q, QUERY_MASK));
    if rd32(c, plus(parent, PARENT_FLAGS)) & mask == 0 {
        return Ok(());
    }
    let dist = rd32(c, plus(q, QUERY_DIST));
    let box_min = rd32(c, plus(q, QUERY_BOX_MIN));
    let pos = rd32(c, plus(q, QUERY_POS));
    let hit = rd32(c, plus(q, QUERY_HIT));
    let box_max = rd32(c, plus(q, QUERY_BOX_MAX));
    c.g[T0][0] = sx(hit);
    c.g[T1][0] = sx(box_max);
    call_regs(
        c,
        RAIL_FIND_NEAREST,
        [sx(item), sx(dist), sx(box_min), sx(pos)],
    )
}

/// Run the rail list from `head` against the query `q`: each item by its type (the next item is
/// read after the item's call).
fn find_on_rails(c: &mut Cpu, head: u32, q: u32) -> R<()> {
    let mut item = head;
    while item != 0 {
        match rd32(c, plus(item, ITEM_TYPE)) {
            TYPE_RAIL => find_closest(c, RAIL_FIND_CLOSEST, item, q)?,
            TYPE_FLEX_RAIL => find_closest(c, FLEX_RAIL_FIND_CLOSEST, item, q)?,
            TYPE_SEGMENT => find_nearest(c, item, q)?,
            _ => {}
        }
        item = rd32(c, plus(item, ITEM_NEXT));
    }
    Ok(())
}

/// A child the box contains: its rails against `query2`, then each grandchild (read after the
/// rails and after the previous grandchild's call) to `Cell_FindRailSubtree` with `query2`
/// whole.
fn search_whole(c: &mut Cpu, child: u32, query2: u64) -> R<()> {
    let head = read_cell(c, child, |n| n.lists[LIST_RAILS]);
    find_on_rails(c, head, query2 as u32)?;
    for k in 0..GRANDCHILDREN {
        let grand = read_cell(c, child, |n| n.children[k as usize]);
        if grand != 0 {
            call_regs(c, FIND_RAIL_SUBTREE, [sx(grand), query2, 0, 0])?;
        }
    }
    Ok(())
}

// --- The walk. --------------------------------------------------------------------------------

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
/// one). `lo0`, `lo1`, `hi1` and `min` are what the old body's FPU leaves in `f15`, `f12`, `f14`
/// and `f13` after the x axis.
#[derive(Clone, Copy)]
struct Axis {
    s: u32,
    lo0: FpuF32,
    lo1: FpuF32,
    hi1: FpuF32,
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
            lo0,
            lo1,
            hi1,
            min,
            overlap: [min.lt(hi0) && lo0.lt(max), min.lt(hi1) && lo1.lt(max)],
            contained: [min.lt(lo0) && hi0.lt(max), min.lt(lo1) && hi1.lt(max)],
        }
    }

    fn overlaps(&self) -> bool {
        self.overlap[0] || self.overlap[1]
    }
}

/// `Cell_FindRailRecursive`.
pub fn cell_find_rail_recursive(
    c: &mut Cpu,
    flag: u32,
    query: u64,
    query2: u64,
    bx: u64,
    node: u32,
    cell: u32,
) -> R<()> {
    framed(c, FRAME, |c, key| {
        let head = read_cell(c, node, |n| n.lists[LIST_RAILS]);
        find_on_rails(c, head, query as u32)?;
        let level = rd32(c, plus(cell, CELL_LEVEL));
        if level == LEAF_LEVEL {
            return Ok(());
        }
        let size = FpuF32(level.wrapping_add(0x7e) << 23);
        let box_at = bx as u32;
        let coord_x = rd32(c, plus(cell, CELL_X));
        let coord_z = rd32(c, plus(cell, CELL_Z));
        let coord_y = rd32(c, plus(cell, CELL_Y));
        let x = Axis::new(c, size, coord_x, box_at, 0);
        // The callees see what the x arithmetic leaves in `f12..f15` (the journal of the calls
        // compares them); they are not set again, so what a callee leaves stays.
        c.f[12] = x.lo1.0;
        c.f[13] = x.min.0;
        c.f[14] = x.hi1.0;
        c.f[15] = x.lo0.0;
        if !x.overlaps() {
            return Ok(());
        }
        let y = Axis::new(c, size, coord_y, box_at, 4);
        if !y.overlaps() {
            return Ok(());
        }
        let z = Axis::new(c, size, coord_z, box_at, 8);
        if !z.overlaps() {
            return Ok(());
        }
        wr32(c, plus(key, KEY_LEVEL), level.wrapping_sub(1));
        wr32(c, plus(key, KEY_X), x.s);
        wr32(c, plus(key, KEY_Y), y.s);
        wr32(c, plus(key, KEY_Z), z.s);
        for (slot, [hx, hy, hz], step) in CHILDREN {
            if let Some((word, by)) = step {
                let at = plus(key, word);
                let v = rd32(c, at);
                wr32(c, at, v.wrapping_add(by));
            }
            let child = read_cell(c, node, |n| n.children[(slot / 4) as usize]);
            let (hx, hy, hz) = (hx as usize, hy as usize, hz as usize);
            if child == 0 || !(x.overlap[hx] && y.overlap[hy] && z.overlap[hz]) {
                continue;
            }
            if x.contained[hx] && y.contained[hy] && z.contained[hz] {
                search_whole(c, child, query2)?;
            } else {
                c.g[T0][0] = sx(child);
                c.g[T1][0] = sx(key);
                call_regs(c, FIND_RAIL_RECURSIVE, [sx(flag), query, query2, bx])?;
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

fn a_cell_find_rail_recursive(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_find_rail_recursive(
        c,
        arg(c, 0),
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
    FIND_RAIL_RECURSIVE,
    a_cell_find_rail_recursive,
    "Cell_FindRailRecursive",
)];

// --- Tests. ----------------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};

    const SEEDS: u32 = 300;
    const ENTRY: u32 = FIND_RAIL_RECURSIVE;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x81b0;
    const MAGIC: u32 = 0x5e0a_001b;

    /// The call counter, the call index at which a fake unwinds (`u32::MAX`: none), the enabled
    /// callback kinds (bits), the tag of the call that unwound (0: none), the count of callbacks
    /// that changed something per kind and the per-call script words (which kinds run after
    /// call `n`: `script[n % 32] & mask`); then the fakes' log: one 0x80-byte slot per call (a
    /// tag at +0x00, the registers the callee takes, whole, from +0x08, `f12..f15` at +0x48, the
    /// four words at `sp` at +0x58 and `sp` at +0x68).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const MASK: u32 = DATA + 0x10008;
    const UNWOUND: u32 = DATA + 0x1000c;
    const POKES: u32 = DATA + 0x10010;
    const SCRIPT: u32 = DATA + 0x10040;
    const LOG: u32 = DATA + 0x10100;
    const SLOT: u32 = 0x80;
    const SLOTS: u32 = 160;
    const REGS: u32 = 0x08;
    const FLOATS: u32 = 0x48;
    const KEY_COPY: u32 = 0x58;
    const SP_COPY: u32 = 0x68;
    const TAG_CLOSEST: u64 = 1;
    const TAG_FLEX: u64 = 2;
    const TAG_NEAREST: u64 = 3;
    const TAG_SUBTREE: u64 = 4;
    const TAG_RECURSIVE: u64 = 5;

    /// The callback kinds (the callees change what the old body reads again after them): the
    /// `next` of the item just called (or the next grandchild pointer), the next item's type, the
    /// next item's parent or the parent's flags, a query word, a cell or box word, a later child
    /// slot, a later child's rail list head, a word of the sub-cell buffer.
    const K_NEXT: u32 = 0;
    const K_TYPE: u32 = 1;
    const K_PARENT: u32 = 2;
    const K_QUERY: u32 = 3;
    const K_CELL: u32 = 4;
    const K_SLOT: u32 = 5;
    const K_HEAD: u32 = 6;
    const K_KEY: u32 = 7;
    const M_ITEMS: u32 = 1 << K_NEXT | 1 << K_TYPE | 1 << K_PARENT | 1 << K_QUERY;
    const M_TREE: u32 = 1 << K_CELL | 1 << K_SLOT | 1 << K_HEAD | 1 << K_KEY;
    const M_ALL: u32 = M_ITEMS | M_TREE;

    /// The child slots in the old body's order (the fixture puts child `j` at `ORDER[j]`).
    const ORDER: [u32; 8] = [0x00, 0x04, 0x0c, 0x08, 0x18, 0x1c, 0x14, 0x10];

    /// Fixture data (all 4-aligned, in `DATA + 0x20000 ..`): the node (0x40 bytes), its eight
    /// children, the node the callbacks swap in, the grandchildren (values only: the fakes
    /// never read through them), the rail lists (0x80 bytes per item, at most three items per
    /// list, the lists the callbacks append after them), the parents, the two queries, the box
    /// and the cell. The rail of an item is the item plus `RAIL_BIAS`.
    const NODE: u32 = 0x40;
    const ITEM: u32 = 0x80;
    const RAIL_BIAS: u32 = 0x1000;
    const ROOT: u32 = DATA + 0x20000;
    const CHILD: u32 = DATA + 0x20100;
    const ALT_CHILD: u32 = DATA + 0x20400;
    const GRAND: u32 = DATA + 0x20800;
    const ALT_GRAND: u32 = DATA + 0x21800;
    const TOP_ITEMS: u32 = DATA + 0x22000;
    const CHILD_ITEMS: u32 = DATA + 0x22400;
    const ALT_ITEMS: u32 = DATA + 0x23400;
    const ALT_CHILD_ITEMS: u32 = DATA + 0x23600;
    const PARENTS: u32 = DATA + 0x23800;
    const Q1: u32 = DATA + 0x23c00;
    const Q2: u32 = DATA + 0x23c40;
    const BOX: u32 = DATA + 0x23d20;
    const CELL: u32 = DATA + 0x23d80;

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
    /// Item types (the three the walk knows, weighted, then others: zero, one past, the sign bit
    /// with a known type in the low bits, a known type in a higher byte, all ones), the flags of
    /// a parent and the masks of a query.
    const TYPES: [u32; 12] = [2, 2, 3, 3, 1, 1, 1, 0, 4, 0x8000_0002, 0x100, 0xffff_ffff];
    const FLAGS: [u32; 10] = [0, 1, 2, 3, 4, 0x80, 0xffff_ffff, 0x8000_0000, 1, 2];
    const MASKS: [u32; 8] = [0, 1, 2, 3, 0x80, 0xffff_ffff, 4, 1];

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

    /// Count the call and log the tag, the registers the callee takes (whole), `f12..f15`, the
    /// four words at `sp` and `sp`; the call index, or `None` when this call is the scripted
    /// unwind (`pc` is set to the unwind address and the tag is recorded).
    fn enter(c: &mut Cpu, tag: u64, regs: &[usize]) -> Option<u32> {
        let n = get32(c, COUNTER);
        put32(c, COUNTER, n + 1);
        let at = slot_of(n);
        put64(c, at, tag);
        for (i, &reg) in regs.iter().enumerate() {
            let v = c.g[reg][0];
            put64(c, at + REGS + 8 * i as u32, v);
        }
        for i in 0..4 {
            let f = c.f[12 + i];
            put32(c, at + FLOATS + 4 * i as u32, f);
        }
        let sp = c.g[SP][0] as u32;
        for i in 0..4 {
            let w = get32(c, sp.wrapping_add(4 * i));
            put32(c, at + KEY_COPY + 4 * i, w);
        }
        put32(c, at + SP_COPY, sp);
        if n == get32(c, UNWIND_AT) {
            put32(c, UNWOUND, tag as u32);
            c.pc = 0xdead_0000 | (n << 4);
            return None;
        }
        Some(n)
    }

    /// Return to the caller with a junk `v0` (every callee here is void to this body).
    fn leave(c: &mut Cpu) {
        c.g[V0][0] = 0x5eed_0000_dead_beef;
        c.pc = c.g[RA][0] as u32;
    }

    /// Set the word at `at` to `v`; it counts as a callback of `kind` when that changes it.
    fn poke(c: &mut Cpu, kind: u32, at: u32, v: u32) {
        if get32(c, at) != v {
            put32(c, at, v);
            let n = get32(c, POKES + 4 * kind);
            put32(c, POKES + 4 * kind, n + 1);
        }
    }

    /// Toggle the word at `at` between none and `alt`.
    fn toggle(c: &mut Cpu, kind: u32, at: u32, alt: u32) {
        let cur = get32(c, at);
        poke(c, kind, at, if cur == 0 { alt } else { 0 });
    }

    /// The list items of the fixture (the lists the walk follows).
    fn is_item(x: u32) -> bool {
        (TOP_ITEMS..PARENTS).contains(&x) && (x - TOP_ITEMS) % ITEM == 0
    }

    /// The items the callbacks append (their `next` is never changed: no cycle).
    fn in_alt(x: u32) -> bool {
        (ALT_ITEMS..ALT_ITEMS + 0x200).contains(&x)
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

    /// What a callee was called on: a list item, a grandchild (root child index, slot), a child
    /// (root child index) or nothing the callbacks know.
    #[derive(Clone, Copy)]
    enum Spot {
        None,
        Item(u32),
        Grand(usize, u32),
        Child(usize),
    }

    /// The list item the body reads next after a call on `spot`: the item's `next`, or the head
    /// of the following root child's list.
    fn next_item(c: &mut Cpu, spot: Spot) -> Option<u32> {
        let it = match spot {
            Spot::Item(it) => get32(c, it + ITEM_NEXT),
            Spot::Grand(j, _) | Spot::Child(j) if j + 1 < 8 => {
                let child = get32(c, ROOT + ORDER[j + 1]);
                if child == 0 {
                    return None;
                }
                get32(c, child + NODE_RAILS)
            }
            _ => return None,
        };
        is_item(it).then_some(it)
    }

    /// What the callee at call `n` does to what the body reads after it, by the enabled kinds
    /// (the script word of the call selects which of them run, a hash of it and the call index
    /// what they do): all deterministic in the fixture, so the old and the typed body see the
    /// same changes while they behave the same.
    fn after(c: &mut Cpu, n: u32, spot: Spot) {
        let w = get32(c, SCRIPT + 4 * (n % 32)) & get32(c, MASK);
        if w == 0 {
            return;
        }
        let h = fakes::mix((w as u64) << 32 | n as u64);
        let on = |k: u32| w >> k & 1 != 0;
        let sel = |k: u32| (h >> (8 * k)) as u32 & 0xff;
        if on(K_NEXT) {
            match spot {
                Spot::Item(it) if !in_alt(it) => toggle(c, K_NEXT, it + ITEM_NEXT, ALT_ITEMS),
                Spot::Grand(j, k) if k < 7 => {
                    let child = get32(c, ROOT + ORDER[j]);
                    toggle(c, K_NEXT, child + 4 * (k + 1), ALT_GRAND + NODE * (k + 1));
                }
                _ => {}
            }
        }
        let next = next_item(c, spot);
        if on(K_TYPE) {
            if let Some(it) = next {
                let t = TYPES[sel(K_TYPE) as usize % TYPES.len()];
                poke(c, K_TYPE, it + ITEM_TYPE, t);
            }
        }
        if on(K_PARENT) {
            if let Some(it) = next {
                let s = sel(K_PARENT);
                if s & 1 == 0 {
                    poke(
                        c,
                        K_PARENT,
                        it + ITEM_PARENT,
                        PARENTS + NODE * ((s >> 1) % 8),
                    );
                } else {
                    let parent = get32(c, it + ITEM_PARENT);
                    let flags = get32(c, parent + PARENT_FLAGS);
                    poke(
                        c,
                        K_PARENT,
                        parent + PARENT_FLAGS,
                        flags ^ (1u32 << ((s >> 1) % 8)),
                    );
                }
            }
        }
        if on(K_QUERY) {
            let s = sel(K_QUERY);
            let q = if s & 1 == 0 { Q1 } else { Q2 };
            let idx = (s >> 1) % 6;
            let at = q + 4 * idx;
            let cur = get32(c, at);
            let v = if at == q + QUERY_MASK {
                cur ^ (1u32 << ((s >> 4) % 8))
            } else {
                cur.wrapping_add(n + 1)
            };
            poke(c, K_QUERY, at, v);
        }
        if on(K_CELL) {
            let s = sel(K_CELL);
            let (at, v) = match s % 8 {
                0 => {
                    let level = get32(c, CELL);
                    (CELL, if level == LEAF_LEVEL { 5 } else { LEAF_LEVEL })
                }
                i @ 1..=3 => (CELL + 4 * i, get32(c, CELL + 4 * i).wrapping_add(1)),
                i @ 4..=6 => (
                    BOX + 4 * (i - 4),
                    get32(c, BOX + 4 * (i - 4)).wrapping_add(1),
                ),
                _ => {
                    let at = BOX + 0x10 + 4 * ((s >> 3) % 3);
                    (at, get32(c, at).wrapping_add(1))
                }
            };
            poke(c, K_CELL, at, v);
        }
        let first = match spot {
            Spot::Grand(j, _) | Spot::Child(j) => j + 1,
            _ => 0,
        };
        if first < 8 {
            if on(K_SLOT) {
                let j = first + sel(K_SLOT) as usize % (8 - first);
                toggle(c, K_SLOT, ROOT + ORDER[j], ALT_CHILD);
            }
            if on(K_HEAD) {
                let j = first + sel(K_HEAD) as usize % (8 - first);
                let child = get32(c, ROOT + ORDER[j]);
                if child != 0 {
                    toggle(c, K_HEAD, child + NODE_RAILS, ALT_ITEMS);
                }
            }
        }
        if on(K_KEY) {
            let sp = c.g[SP][0] as u32;
            let s = sel(K_KEY);
            let at = sp + 4 * (s % 4);
            let cur = get32(c, at);
            poke(c, K_KEY, at, cur.wrapping_add(1 + s / 4 % 3));
        }
    }

    /// `RailModifier_FindClosestPoint` / `FlexRail_FindClosestPoint`: all eight registers whole;
    /// the rail is the item plus `RAIL_BIAS`.
    fn do_rail(c: &mut Cpu, tag: u64) {
        let Some(n) = enter(c, tag, &[A0, A1, A2, A3, T0, T1, T2, T3]) else {
            return;
        };
        let item = (c.g[A0][0] as u32).wrapping_sub(RAIL_BIAS);
        after(
            c,
            n,
            if is_item(item) {
                Spot::Item(item)
            } else {
                Spot::None
            },
        );
        leave(c);
    }

    fn do_closest(c: &mut Cpu) {
        do_rail(c, TAG_CLOSEST);
    }

    fn do_flex(c: &mut Cpu) {
        do_rail(c, TAG_FLEX);
    }

    /// `Rail_FindNearestPoint(segment, dist, box_min, pos, hit, box_max)`.
    fn do_nearest(c: &mut Cpu) {
        let Some(n) = enter(c, TAG_NEAREST, &[A0, A1, A2, A3, T0, T1]) else {
            return;
        };
        let item = c.g[A0][0] as u32;
        after(
            c,
            n,
            if is_item(item) {
                Spot::Item(item)
            } else {
                Spot::None
            },
        );
        leave(c);
    }

    /// `Cell_FindRailSubtree(grandchild, query2)`: only `a0` and `a1` are taken.
    fn do_subtree(c: &mut Cpu) {
        let Some(n) = enter(c, TAG_SUBTREE, &[A0, A1]) else {
            return;
        };
        let grand = c.g[A0][0] as u32;
        let spot = locate_grand(c, grand).map_or(Spot::None, |(j, k)| Spot::Grand(j, k));
        after(c, n, spot);
        leave(c);
    }

    /// `Cell_FindRailRecursive(flag, query, query2, box, node, cell)`: all six registers whole.
    fn do_recursive(c: &mut Cpu) {
        let Some(n) = enter(c, TAG_RECURSIVE, &[A0, A1, A2, A3, T0, T1]) else {
            return;
        };
        let node = c.g[T0][0] as u32;
        let spot = root_index(c, node).map_or(Spot::None, Spot::Child);
        after(c, n, spot);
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
        gate_closest do_closest s11 OVERRIDE_0035C698 f_0035c698__generated;
        gate_flex do_flex s11 OVERRIDE_00348290 f_00348290__generated;
        gate_nearest do_nearest s11 OVERRIDE_00335128 f_00335128__generated;
        gate_subtree do_subtree s11 OVERRIDE_003411B8 f_003411b8__generated;
        gate_recursive do_recursive s11 OVERRIDE_0033ED60 f_0033ed60__generated;
    }

    // --- The fixture. --------------------------------------------------------------------------

    /// What a test varies: the registers with random upper halves, the callback kinds that may
    /// run (bits) and the callee unwinding at a call.
    #[derive(Clone, Copy)]
    struct Opts {
        wide: bool,
        mask: u32,
        unwind: bool,
    }

    const BASIC: Opts = Opts {
        wide: false,
        mask: 0,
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

    /// A linked list of `n` items (0x80 bytes each, `next` first) from `base`: random types,
    /// the rail of each item its address plus `RAIL_BIAS`, a parent of the pool; its head.
    fn list(c: &mut Cpu, r: &mut Rng, base: u32, n: u32) -> u32 {
        for m in 0..n {
            let at = base + ITEM * m;
            fill(c, r, at, 0x20);
            put32(c, at + ITEM_NEXT, if m + 1 < n { at + ITEM } else { 0 });
            put32(c, at + ITEM_TYPE, pick(r, &TYPES));
            put32(c, at + ITEM_RAIL, at + RAIL_BIAS);
            put32(c, at + ITEM_PARENT, PARENTS + NODE * (r.next_u32() % 8));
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

    /// The machine of the fixture: the cell (level, coordinates), the box around its half-cell
    /// bounds, the node with its eight children (some null, some with null grandchildren, rail
    /// lists of none to three items), the parents and queries, the callbacks, the margin
    /// constants and the registers. The tree and the registers come from one random stream that
    /// does not depend on `opts` (the same seed with and without callbacks builds the same tree);
    /// the callbacks' script and the upper register halves come from another.
    fn setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        let mut pr = Rng(0x2545_f491_4f6c_dd1d ^ (seed as u64) << 12);
        c.pc = ENTRY;
        arm(c);
        put_words(c, GAME_GP - 0x2cc4, &[0x3e4c_cccd; 6]);
        put32(c, COUNTER, 0);
        put32(c, UNWOUND, 0);
        for k in 0..8 {
            put32(c, POKES + 4 * k, 0);
        }
        let unwind_at = if o.unwind {
            pr.next_u32() % 24
        } else {
            u32::MAX
        };
        put32(c, UNWIND_AT, unwind_at);
        put32(c, MASK, o.mask);
        for i in 0..32 {
            let w = pr.next_u32() & pr.next_u32();
            put32(c, SCRIPT + 4 * i, w);
        }

        let level = if r.next_u32() % 8 == 0 {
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
        let kinds: [u32; 3] = match r.next_u32() % 8 {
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

        for p in 0..8 {
            let at = PARENTS + NODE * p;
            fill(c, &mut r, at, 0x10);
            put32(c, at + PARENT_FLAGS, pick(&mut r, &FLAGS));
        }
        for q in [Q1, Q2] {
            fill(c, &mut r, q, 8);
            put32(c, q + QUERY_MASK, pick(&mut r, &MASKS));
        }

        let full = r.next_u32() % 3 == 0;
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
            let n = pick(&mut r, &[0, 0, 1, 2, 3]);
            let head = list(c, &mut r, CHILD_ITEMS + 0x200 * j, n);
            put32(c, child + NODE_RAILS, head);
        }
        let n = pick(&mut r, &[0, 1, 2, 3, 3]);
        let head = list(c, &mut r, TOP_ITEMS, n);
        put32(c, ROOT + NODE_RAILS, head);

        fill(c, &mut r, ALT_CHILD, 0x10);
        for k in 0..8 {
            put32(c, ALT_CHILD + 4 * k, ALT_GRAND + NODE * k);
        }
        let n = 1 + r.next_u32() % 2;
        let head = list(c, &mut r, ALT_CHILD_ITEMS, n);
        put32(c, ALT_CHILD + NODE_RAILS, head);
        let n = 1 + r.next_u32() % 2;
        list(c, &mut r, ALT_ITEMS, n);

        let shared = r.next_u32() % 6 == 0;
        let flag = r.next_u32();
        c.g[A0][0] = if o.wide {
            ((pr.next_u32() as u64) << 32) | flag as u64
        } else {
            sx(flag)
        };
        c.g[A1][0] = reg(o.wide, &mut pr, Q1);
        c.g[A2][0] = reg(o.wide, &mut pr, if shared { Q1 } else { Q2 });
        c.g[A3][0] = reg(o.wide, &mut pr, BOX);
        c.g[T0][0] = reg(o.wide, &mut pr, ROOT);
        c.g[T1][0] = reg(o.wide, &mut pr, CELL);
    }

    fn run(o: Opts) {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_0033ed60__generated,
            a_cell_find_rail_recursive,
            SEEDS,
            &|c, seed| setup(c, seed, o),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: a leaf cell (level 11: only the node's rails are searched, the cell's other
    // words and the box never read), the axis exits (x, y or z with both halves missed: no child
    // is looked at; `f12..f15` are set after the x axis whatever follows); the node's rail list
    // of none to three items with a type of each kind (rail, flex rail, segment with the
    // parent's flags passing or not the query's mask, and the types that are none of them) whose
    // calls compare through the journal with all eight registers (`a0..a3`, `t0..t3`, whole),
    // `f12..f15`, the words at `sp` and `sp`; a box that is, per axis, around the exact bounds of
    // the halves (one ulp below, on, above), enormous, or past the cell; all eight children (null
    // or not, in the Gray-code order) for each half combination: skipped when a half does not
    // overlap, searched whole when all three halves are contained (the child's rails against
    // the second query, then each non-null grandchild with it whole) and walked otherwise (the
    // sub-cell words, `t0`, `t1` = the frame buffer and the four registers, whole, through the
    // journal); the second query the same as the first on some seeds; strange levels (the scale
    // from the level's bits overflowing, negative, zero) and coordinates (the doubling and the
    // `+1`/`+2` wrapping, big integers rounding in `cvt.s.w`).
    #[test]
    fn cell_find_rail_recursive_boundary() {
        run(BASIC);
    }

    // Branches: `a0..a3`, `t0` and `t1` with random upper halves (the queries, the box, the node
    // and the cell addressed by their low words; the three forwarded registers and the whole
    // second query handed to the subtree callee compare through the journal; the flag comes back
    // sign-extended from its low word).
    #[test]
    fn cell_find_rail_recursive_wide_boundary() {
        run(Opts {
            wide: true,
            ..BASIC
        });
    }

    // Branches: callees that change what the old body reads again, after the item lists (the
    // `next` of the item just called, the next item's type, its parent or the parent's flags,
    // every query word, each re-read for the next item and the next callee), in random
    // combinations after each kind of callee.
    #[test]
    fn cell_find_rail_recursive_item_callbacks_boundary() {
        run(Opts {
            mask: M_ITEMS,
            ..BASIC
        });
    }

    // Branches: callees that change the cell and the box (read after the node's rails), the
    // child slots (read right before each child), the rails head of a later child (read when it
    // is searched whole), the grandchild pointer after the one just called (read after each
    // call) and the words of the sub-cell buffer (read by the next step and by the recursion).
    #[test]
    fn cell_find_rail_recursive_tree_callbacks_boundary() {
        run(Opts {
            mask: M_TREE,
            ..BASIC
        });
    }

    // Branches: the callee that unwinds at call 0 to 23 (any of the five): nothing after it
    // runs, the RAM written before stays and the frame is given back.
    #[test]
    fn cell_find_rail_recursive_unwind_boundary() {
        run(Opts {
            mask: M_ALL,
            unwind: true,
            ..BASIC
        });
    }

    // Everything at once.
    #[test]
    fn cell_find_rail_recursive_mixed_boundary() {
        run(Opts {
            wide: true,
            mask: M_ALL,
            unwind: true,
        });
    }

    /// The tags of the calls the rail list from `head` makes against a query with `mask`, in
    /// order, and the number of segments the mask filters and of items of no known type.
    fn expected_calls(c: &mut Cpu, head: u32, mask: u32) -> (Vec<u64>, u32, u32) {
        let (mut tags, mut filtered, mut other) = (Vec::new(), 0, 0);
        let mut item = head;
        while item != 0 {
            match get32(c, item + ITEM_TYPE) {
                TYPE_RAIL => tags.push(TAG_CLOSEST),
                TYPE_FLEX_RAIL => tags.push(TAG_FLEX),
                TYPE_SEGMENT => {
                    let parent = get32(c, item + ITEM_PARENT);
                    if get32(c, parent + PARENT_FLAGS) & mask != 0 {
                        tags.push(TAG_NEAREST);
                    } else {
                        filtered += 1;
                    }
                }
                _ => other += 1,
            }
            item = get32(c, item + ITEM_NEXT);
        }
        (tags, filtered, other)
    }

    /// The axes of the fixture's cell and box.
    fn fixture_axes(c: &mut Cpu, level: u32) -> [Axis; 3] {
        let size = FpuF32(level.wrapping_add(0x7e) << 23);
        let (cx, cy, cz) = (
            get32(c, CELL + CELL_X),
            get32(c, CELL + CELL_Y),
            get32(c, CELL + CELL_Z),
        );
        [
            Axis::new(c, size, cx, BOX, 0),
            Axis::new(c, size, cy, BOX, 4),
            Axis::new(c, size, cz, BOX, 8),
        ]
    }

    // The fixture reaches what the tests above claim, and the typed body does what the tree
    // says (no callbacks): over the seeds all eight octants are walked with the exact sub-cell
    // (the level one lower, twice the coordinate plus the half, in the order of the children),
    // leaf cells and the three axis exits occur, children are skipped, searched whole and walked,
    // all five callees are called, the first calls are the node's rail list in order (a segment
    // only when its parent's flags pass the mask), the number of calls of each kind is the one
    // the tree implies (the rail lists of the whole children against the second query, one
    // subtree call per non-null grandchild, one recursion per walked child), the recursion's
    // `t1` is the frame the journal logged, and the walk stays below the log's size.
    #[test]
    fn cell_find_rail_recursive_fixture_reaches_branches() {
        let mut octants = [false; 8];
        let (mut leaves, mut walked, mut exits) = (0u32, 0u32, [0u32; 3]);
        let (mut skipped, mut whole, mut partial) = (0u32, 0u32, 0u32);
        let (mut filtered, mut other) = (0u32, 0u32);
        let mut seen = [0u32; 6];
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, BASIC);
            let q = c.g[A1][0] as u32;
            let q2 = c.g[A2][0] as u32;
            let level = get32(&mut c, CELL);
            let mask = get32(&mut c, q + QUERY_MASK);
            let mask2 = get32(&mut c, q2 + QUERY_MASK);
            let head = get32(&mut c, ROOT + NODE_RAILS);
            let (top, f, o) = expected_calls(&mut c, head, mask);
            filtered += f;
            other += o;
            let mut want = [0u32; 6];
            for t in &top {
                want[*t as usize] += 1;
            }
            let mut keys: Vec<[u32; 4]> = Vec::new();
            if level == LEAF_LEVEL {
                leaves += 1;
            } else {
                let [x, y, z] = fixture_axes(&mut c, level);
                if !x.overlaps() {
                    exits[0] += 1;
                } else if !y.overlaps() {
                    exits[1] += 1;
                } else if !z.overlaps() {
                    exits[2] += 1;
                } else {
                    walked += 1;
                    for (slot, [hx, hy, hz], _) in CHILDREN {
                        let child = get32(&mut c, ROOT + slot);
                        let (ux, uy, uz) = (hx as usize, hy as usize, hz as usize);
                        if child == 0 || !(x.overlap[ux] && y.overlap[uy] && z.overlap[uz]) {
                            skipped += 1;
                        } else if x.contained[ux] && y.contained[uy] && z.contained[uz] {
                            whole += 1;
                            let head = get32(&mut c, child + NODE_RAILS);
                            let (tags, f, o) = expected_calls(&mut c, head, mask2);
                            filtered += f;
                            other += o;
                            for t in tags {
                                want[t as usize] += 1;
                            }
                            for k in 0..8 {
                                if get32(&mut c, child + 4 * k) != 0 {
                                    want[TAG_SUBTREE as usize] += 1;
                                }
                            }
                        } else {
                            partial += 1;
                            want[TAG_RECURSIVE as usize] += 1;
                            octants[ux * 4 + uy * 2 + uz] = true;
                            keys.push([
                                level.wrapping_sub(1),
                                x.s.wrapping_add(hx),
                                y.s.wrapping_add(hy),
                                z.s.wrapping_add(hz),
                            ]);
                        }
                    }
                }
            }
            a_cell_find_rail_recursive(&mut c);
            let calls = get32(&mut c, COUNTER);
            assert!(calls < SLOTS, "seed {seed}: {calls} calls");
            assert!(calls as usize >= top.len(), "seed {seed}: {calls} calls");
            let mut got = [0u32; 6];
            let mut got_keys: Vec<[u32; 4]> = Vec::new();
            for k in 0..calls {
                let at = slot_of(k);
                let tag = get32(&mut c, at) as u64;
                got[tag as usize] += 1;
                if (k as usize) < top.len() {
                    assert_eq!(tag, top[k as usize], "seed {seed}: call {k}");
                }
                if tag == TAG_RECURSIVE {
                    let sp = get32(&mut c, at + SP_COPY);
                    assert_eq!(get32(&mut c, at + REGS + 8 * 5), sp, "seed {seed}: t1");
                    let mut key = [0u32; 4];
                    for (i, w) in key.iter_mut().enumerate() {
                        *w = get32(&mut c, at + KEY_COPY + 4 * i as u32);
                    }
                    got_keys.push(key);
                }
            }
            assert_eq!(got, want, "seed {seed}");
            assert_eq!(got_keys, keys, "seed {seed}");
            for (s, n) in seen.iter_mut().zip(got) {
                *s += n;
            }
        }
        assert!(octants.iter().all(|&o| o), "octants {octants:?}");
        assert!(leaves > 0 && walked > 0, "{leaves} {walked}");
        assert!(exits.iter().all(|&e| e > 0), "exits {exits:?}");
        assert!(
            skipped > 0 && whole > 0 && partial > 0,
            "{skipped} {whole} {partial}"
        );
        assert!(filtered > 0 && other > 0, "{filtered} {other}");
        assert!(seen[1..].iter().all(|&n| n > 0), "calls by tag {seen:?}");
    }

    // The callbacks change something: every kind runs on many seeds, and the calls the body
    // makes differ from those of the same tree without callbacks on some of them.
    #[test]
    fn cell_find_rail_recursive_callbacks_are_effective() {
        let mut pokes = [0u32; 8];
        let mut changed = 0u32;
        for seed in 0..SEEDS {
            let mut plain = crate::difftest::fresh();
            setup(&mut plain, seed, BASIC);
            a_cell_find_rail_recursive(&mut plain);
            let mut c = crate::difftest::fresh();
            setup(
                &mut c,
                seed,
                Opts {
                    mask: M_ALL,
                    ..BASIC
                },
            );
            a_cell_find_rail_recursive(&mut c);
            let (n0, n1) = (get32(&mut plain, COUNTER), get32(&mut c, COUNTER));
            assert!(n1 < 4 * SLOTS, "seed {seed}: {n1} calls");
            changed += (n0 != n1) as u32;
            for (k, p) in pokes.iter_mut().enumerate() {
                *p += get32(&mut c, POKES + 4 * k as u32);
            }
        }
        assert!(pokes.iter().all(|&p| p >= 5), "callbacks by kind {pokes:?}");
        assert!(changed >= 10, "{changed} seeds changed their calls");
    }

    // The scripted unwind happens in every kind of callee and ends the walk at once (the call
    // that unwound is the last one).
    #[test]
    fn cell_find_rail_recursive_unwinds_every_callee() {
        let mut by_tag = [0u32; 6];
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            setup(
                &mut c,
                seed,
                Opts {
                    mask: M_ALL,
                    unwind: true,
                    ..BASIC
                },
            );
            a_cell_find_rail_recursive(&mut c);
            let tag = get32(&mut c, UNWOUND) as usize;
            by_tag[tag] += 1;
            if tag != 0 {
                let at = get32(&mut c, UNWIND_AT);
                assert_eq!(get32(&mut c, COUNTER), at + 1, "seed {seed}");
            }
        }
        assert!(
            by_tag[1..].iter().all(|&n| n > 0),
            "unwound by tag {by_tag:?}"
        );
    }

    // The margin constant the body embeds is what the six `.lit4` words of the image hold.
    #[test]
    fn cell_find_rail_recursive_margins_are_point_two() {
        let mut c = crate::difftest::fresh();
        crate::difftest::elf_image(&mut c);
        for i in 0..6 {
            assert_eq!(
                get32(&mut c, GAME_GP - 0x2cc4 + 4 * i),
                MARGIN.0,
                "margin {i}"
            );
        }
    }

    /// A level-12 (or leaf, 11) cell whose eight children are null or leaves, a list of rails,
    /// flex rails and other items on the node, and a box that overlaps some child cells and
    /// contains others; with the real callees. For this walk and `Cell_GatherObjectsRecursive`.
    pub(crate) fn walk_with_real_callees(c: &mut Cpu, seed: u32, entry: u32) {
        const QUERY: u32 = DATA + 0x1000;
        const QUERY2: u32 = DATA + 0x1100;
        const BOUNDS: u32 = DATA + 0x1200;
        const KEY: u32 = DATA + 0x1300;
        const TREE: u32 = DATA + 0x2000;
        const LEAF: u32 = DATA + 0x3000;
        const LIST: u32 = DATA + 0x8000;
        let mut r = fakes::machine(c, seed, entry as u64 & 0xffff, 0);
        c.pc = entry;
        // The six margin words of each walk.
        let margins = if entry == ENTRY { 0x2cc4 } else { 0x2d58 };
        put_words(c, GAME_GP - margins, &[0.2f32.to_bits(); 6]);
        for i in 0..0x40 {
            put32(c, QUERY + 4 * i, r.next_u32() & 0x3f);
            put32(c, QUERY2 + 4 * i, r.next_u32() & 0x3f);
        }
        put32(c, KEY, if seed % 7 == 0 { 11 } else { 12 });
        for k in 1..4 {
            put32(c, KEY + 4 * k, r.next_u32() % 3);
        }
        let mut mins = [0f32; 3];
        for (k, min) in (0..).zip(&mut mins) {
            *min = (r.next_u32() % 9000) as f32 - 1000.0;
            put32(c, BOUNDS + 4 * k, min.to_bits());
        }
        for (k, min) in (0..).zip(mins) {
            let span = if seed % 3 == 0 {
                20000.0
            } else {
                (r.next_u32() % 7000) as f32
            };
            put32(c, BOUNDS + 0x10 + 4 * k, (min + span).to_bits());
        }
        for k in 0..8 {
            let present = r.next_u32() % 4 != 0;
            put32(c, TREE + 4 * k, if present { LEAF + 0x100 * k } else { 0 });
        }
        let mut head = 0;
        for k in 0..r.next_u32() % 4 {
            let item = LIST + 0x40 * k;
            put32(c, item, head);
            put32(c, item + 8, 1 + r.next_u32() % 3);
            put32(c, item + 0xc, LIST + 0x1000 + 0x100 * k);
            head = item;
        }
        put32(c, TREE + 0x28, head);
        let args = [seed % 2, QUERY, QUERY2, BOUNDS, TREE, KEY];
        for (reg, v) in [A0, A1, A2, A3, T0, T1].into_iter().zip(args) {
            c.g[reg][0] = v as u64;
        }
    }

    #[test]
    fn cell_find_rail_recursive_with_real_callees() {
        fakes::boundary(
            ssx3_ee::s11::f_0033ed60__generated,
            a_cell_find_rail_recursive,
            200,
            &|c, seed| walk_with_real_callees(c, seed, ENTRY),
        );
    }
}
