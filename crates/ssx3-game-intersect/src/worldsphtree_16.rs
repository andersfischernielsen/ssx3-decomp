//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-16`): `Cell_CollideObjectsRecursive(flag, ctx, ctx2, box,
//! node, cell)` (`0x33dfd8`), the box walk that reports the static objects of a cell tree (the
//! C++ `nash_privy_QueryHelper_helpX6` with its inlined `collect_33DFD8`).
//!
//! The walk hands the node's object list to `Cell_CollideObjectEx` with `ctx`, then looks at the
//! eight child slots of the node in the Gray-code order of the old body: a child whose half-cells
//! all overlap the box is reported whole when the box contains all three half-cells (its object
//! list goes to `Cell_CollideObjectEx` with `ctx2`, then each of its eight grandchildren to
//! `Cell_CollideObjectsSubtree` with `ctx2`), and is walked with this function otherwise (the
//! sub-cell `{ level - 1, 2x + hx, 2y + hy, 2z + hz }` in a four-word frame buffer, `t0` the
//! child, `t1` the buffer).
//!
//! The nodes, the object lists, the cell and the box stay in guest RAM where the register-level
//! code still reads them, through the named offsets below. The three callees are called by
//! address with the whole registers the old body set (`call_raw`); the sub-cell buffer is a real
//! frame of the old body's size, so the address handed out is the old body's (`sp - 0xe0`), and
//! the old body's stepping of the buffer's words between two children is kept: each step reads
//! the word back from the buffer.
//!
//! What the old body observes and this body keeps, in the same order: the node's list head is
//! read first and each item's `next` after the call on the item; the cell's level is read after
//! that loop (and only the level on a leaf), then the cell's and the box's words of each axis
//! (the three axes stop the call in x, y, z order, before any child is looked at); each child
//! pointer is read right before the child is handled (after the previous child's calls), the
//! child's list head after that, and each grandchild pointer after the previous grandchild's
//! call. The half-cell bounds are `FpuF32` (`cvt.s.w`, `sub.s`/`add.s` with the `0.2` margin,
//! `mul.s` with `2^(level - 1)` made from the level's bits, `c.lt.s` by the FPU's total order).
//! `flag`, `ctx`, `ctx2` and `box` are kept 64-bit (the old body forwards them unchanged; memory
//! is addressed by their low words); `node` and `cell` are addresses.
//!
//! What the callees consume (so what is not set): `Cell_CollideObjectEx` (`0x336d40`, typed in
//! `worldsphtree_21`) reads `a0` and `a1` only (it writes `a2`, `a3`, `t0` and `t1` before it
//! reads them and no float); `Cell_CollideObjectsSubtree` (`0x3410c0`, typed in
//! `worldsphtree_23`) reads `a0` and `a1` only; the recursion reads `a0..a3`, `t0` and `t1` (its
//! `f12`/`f13` are set before they are read). The old body leaves the x axis's `lo1` bound and
//! the box's x minimum in `f12`/`f13` at every call after the node's list (nothing after the x
//! arithmetic writes them; the node's list is handed out before they are touched), the call
//! journal compares them, and they are set once before the children, so what a callee leaves
//! there stays as in the old body; no other float is set. The `.lit4` margin words (`gp - 0x2cdc
//! ..= gp - 0x2cc8`, six copies, one per half-cell slab) are all `0.2f` in the image: the
//! constant is embedded.
//!
//! Not reproduced on purpose: cycle charges, the old 0xe0-byte frame's saved registers and flag
//! slots (the flags are Rust values), the FPU registers `f0..f16` other than `f12`/`f13` and the
//! condition flag left behind, `HI`/`LO`, the argument registers the callees do not read, the
//! loops' event checks and the `v0` the old body leaves (the function is void). No kernel
//! service is used.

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

/// `Cell_CollideObjectsRecursive(flag, ctx, ctx2, box, t0 = node, t1 = cell)`: this function, for
/// each partly covered child.
const COLLIDE_RECURSIVE: u32 = 0x0033_dfd8;
/// `Cell_CollideObjectEx(ctx, object)`.
const COLLIDE_OBJECT_EX: u32 = 0x0033_6d40;
/// `Cell_CollideObjectsSubtree(grandchild, ctx2)`.
const COLLIDE_SUBTREE: u32 = 0x0034_10c0;

// --- Guest layouts. ---------------------------------------------------------------------------

/// A node: eight child pointers from `+0` (the slots are visited in the order of `CHILDREN`),
/// and the head of the object list (a linked list, `next` is the first word of an item).
#[cfg(test)]
const NODE_OBJECTS: u32 = 0x20;
/// A child node has eight grandchild pointers, from `+0`.
const GRANDCHILDREN: u32 = 8;
/// A cell: the level and the three grid coordinates.
const CELL_LEVEL: u32 = 0x00;
const CELL_X: u32 = 0x04;
const CELL_Y: u32 = 0x08;
const CELL_Z: u32 = 0x0c;
/// The box: the minimum and the maximum corner (three floats each, 16 bytes apart).
const BOX_MIN: u32 = 0x00;
const BOX_MAX: u32 = 0x10;
/// A cell of this level is not walked (only its node's list is handed out).
const LEAF_LEVEL: u32 = 0x0b;
/// The margin the half-cells are widened by (`0.2f`, the six `.lit4` words at `gp - 0x2cdc`).
const MARGIN: FpuF32 = FpuF32(0x3e4c_cccd);
/// The old body's frame; its first four words hold the sub-cell of a recursion.
const FRAME: u32 = 0xe0;
/// The words of the sub-cell buffer: the level, then the three coordinates.
const KEY_LEVEL: u32 = 0x00;
const KEY_X: u32 = 0x04;
const KEY_Y: u32 = 0x08;
const KEY_Z: u32 = 0x0c;

/// The child slots in the order the old body visits them, each with the half (0 or 1) of the
/// cell along x, y and z it covers, and the word of the sub-cell buffer stepped (and the step)
/// before the slot is looked at: one coordinate flips per step; the first child steps nothing.
const CHILDREN: [(u32, [usize; 3], u32, i32); 8] = [
    (0x00, [0, 0, 0], KEY_Z, 0),
    (0x04, [0, 0, 1], KEY_Z, 1),
    (0x0c, [0, 1, 1], KEY_Y, 1),
    (0x08, [0, 1, 0], KEY_Z, -1),
    (0x18, [1, 1, 0], KEY_X, 1),
    (0x1c, [1, 1, 1], KEY_Z, 1),
    (0x14, [1, 0, 1], KEY_Y, -1),
    (0x10, [1, 0, 0], KEY_Z, -1),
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

// --- Walking. ---------------------------------------------------------------------------------

/// Hand the object list from `head` to `Cell_CollideObjectEx` with `ctx` whole (the item's
/// `next` is read after the call on it).
fn collide_list(c: &mut Cpu, ctx: u64, head: u32) -> R<()> {
    let mut item = head;
    while item != 0 {
        call_raw(c, COLLIDE_OBJECT_EX, [ctx, sx(item), 0, 0])?;
        item = rd32(c, item);
    }
    Ok(())
}

/// A child the box contains: its object list to `ctx2`, then each grandchild (read after the list
/// and after the previous grandchild's call) to `Cell_CollideObjectsSubtree` with `ctx2` whole.
fn collide_whole(c: &mut Cpu, child: u32, ctx2: u64) -> R<()> {
    let head = read_cell(c, child, |n| n.lists[0]);
    collide_list(c, ctx2, head)?;
    for k in 0..GRANDCHILDREN {
        let grand = read_cell(c, child, |n| n.children[k as usize]);
        if grand != 0 {
            call_raw(c, COLLIDE_SUBTREE, [sx(grand), ctx2, 0, 0])?;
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

/// `Cell_CollideObjectsRecursive`.
pub fn cell_collide_objects_recursive(
    c: &mut Cpu,
    flag: u64,
    ctx: u64,
    ctx2: u64,
    bx: u64,
    node: u32,
    cell: u32,
) -> R<()> {
    framed(c, FRAME, |c, buf| {
        let head = read_cell(c, node, |n| n.lists[0]);
        collide_list(c, ctx, head)?;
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
        wr32(c, plus(buf, KEY_LEVEL), level.wrapping_sub(1));
        wr32(c, plus(buf, KEY_X), x.s);
        wr32(c, plus(buf, KEY_Y), y.s);
        wr32(c, plus(buf, KEY_Z), z.s);
        for (slot, [hx, hy, hz], word, step) in CHILDREN {
            if step != 0 {
                let v = rd32(c, plus(buf, word));
                wr32(c, plus(buf, word), v.wrapping_add(step as u32));
            }
            let child = read_cell(c, node, |n| n.children[(slot / 4) as usize]);
            if child == 0 || !(x.overlap[hx] && y.overlap[hy] && z.overlap[hz]) {
                continue;
            }
            if x.contained[hx] && y.contained[hy] && z.contained[hz] {
                collide_whole(c, child, ctx2)?;
            } else {
                c.g[T0][0] = sx(child);
                c.g[T1][0] = sx(buf);
                call_raw(c, COLLIDE_RECURSIVE, [flag, ctx, ctx2, bx])?;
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

fn a_cell_collide_objects_recursive(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_collide_objects_recursive(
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
    COLLIDE_RECURSIVE,
    a_cell_collide_objects_recursive,
    "Cell_CollideObjectsRecursive",
)];

// --- Tests. ----------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};

    const SEEDS: u32 = 300;
    const ENTRY: u32 = COLLIDE_RECURSIVE;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8170;
    const MAGIC: u32 = 0x5e0a_0017;

    /// The call counter, the call index at which a fake unwinds (`u32::MAX`: none), the "a fake
    /// unwound" flag and the scripted mutation (its kind, the first call index it may run at,
    /// two parameters and whether it ran); then the fakes' log: one 0x80-byte slot per call (a
    /// tag at +0x00, the registers the callee takes, whole, from +0x08 (`a0`, `a1` for the two
    /// object callees, `a0..a3`, `t0`, `t1` for the recursion), the four words at `t1` at +0x38
    /// (recursion only)).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const MUT_CALL: u32 = DATA + 0x10008;
    const UNWOUND: u32 = DATA + 0x1000c;
    const MUT_KIND: u32 = DATA + 0x10010;
    const MUT_ARG: u32 = DATA + 0x10014;
    const MUT_VAL: u32 = DATA + 0x10018;
    const MUT_FIRED: u32 = DATA + 0x1001c;
    const LOG: u32 = DATA + 0x10100;
    const SLOT: u32 = 0x80;
    const SLOTS: u32 = 192;
    const REGS: u32 = 0x08;
    const KEY_COPY: u32 = 0x38;
    const TAG_OBJECT: u64 = 1;
    const TAG_SUBTREE: u64 = 2;
    const TAG_RECURSIVE: u64 = 3;

    /// The scripted mutations (one per run, done by the first call at or after `MUT_CALL` it
    /// fits): what a callee can change that the old body reads again after the call.
    /// The `next` link of the item just called; the cell's level (a leaf now, or not); one of the
    /// cell's coordinates; one of the box's words; a child slot; a child's object list head; a
    /// grandchild pointer; a word of the sub-cell buffer the recursion was handed.
    const M_LINK: u32 = 1;
    const M_LEVEL: u32 = 2;
    const M_CELL: u32 = 3;
    const M_BOX: u32 = 4;
    const M_SLOT: u32 = 5;
    const M_HEAD: u32 = 6;
    const M_GRAND: u32 = 7;
    const M_KEY: u32 = 8;
    const MUTATIONS: u32 = 8;

    /// The box's words: the minimum then the maximum corner.
    const BOX_WORDS: [u32; 6] = [0, 4, 8, 0x10, 0x14, 0x18];

    /// Fixture data (all 4-aligned, in `DATA + 0x20000 ..`): the node, its eight children (0x40
    /// bytes each), the node the mutations swap in, the grandchildren (values only: the fakes
    /// never read through them), the object lists (0x40 bytes per item), the box and the cell.
    /// `ctx` and `ctx2` are addresses the fakes only log.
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
    const BOX: u32 = DATA + 0x23420;
    const CELL: u32 = DATA + 0x23520;

    const HUGE: u32 = 0x7149_f2ca;
    const SIGN: u32 = 0x8000_0000;

    /// Levels (the realistic ones twice, then the strange: the exponent of `2^(level - 1)`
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

    /// The low word of the `i`th register logged in the slot at `at`.
    fn logged(c: &mut Cpu, at: u32, i: u32) -> u32 {
        get32(c, at + REGS + 8 * i)
    }

    /// The call a fake is running, for the mutations.
    #[derive(Clone, Copy)]
    enum Call {
        /// `Cell_CollideObjectEx` on an item of the node's own list (`ctx`).
        Node(u32),
        /// `Cell_CollideObjectEx` on an item of a collected child (`ctx2`).
        Collect(u32),
        Subtree,
        /// The recursion, with the sub-cell buffer (`t1`).
        Recursive(u32),
    }

    /// Count the call and log the tag and the registers the callee takes (whole); the call index
    /// and the slot's address, or `None` when this call is the scripted unwind (`pc` is set to the
    /// unwind address and the flag is raised).
    fn enter(c: &mut Cpu, tag: u64, regs: &[usize]) -> Option<(u32, u32)> {
        let n = get32(c, COUNTER);
        put32(c, COUNTER, n + 1);
        let at = slot_of(n);
        put64(c, at, tag);
        for (i, &reg) in regs.iter().enumerate() {
            let v = c.g[reg][0];
            put64(c, at + REGS + 8 * i as u32, v);
        }
        if n == get32(c, UNWIND_AT) {
            put32(c, UNWOUND, 1);
            c.pc = 0xdead_0000 | (n << 4);
            return None;
        }
        Some((n, at))
    }

    /// Return to the caller with a junk `v0` (all three functions are void).
    fn leave(c: &mut Cpu) {
        c.g[V0][0] = 0x5eed_0000_dead_beef;
        c.pc = c.g[RA][0] as u32;
    }

    /// Toggle the word at `at` between none and `alt`.
    fn toggle(c: &mut Cpu, at: u32, alt: u32) {
        let cur = get32(c, at);
        put32(c, at, if cur == 0 { alt } else { 0 });
    }

    fn fits(kind: u32, call: Call) -> bool {
        match kind {
            M_LINK => matches!(call, Call::Node(_) | Call::Collect(_)),
            M_LEVEL | M_CELL | M_BOX => matches!(call, Call::Node(_)),
            M_KEY => matches!(call, Call::Recursive(_)),
            _ => true,
        }
    }

    /// The scripted mutation, once: by the first call at or after `MUT_CALL` it fits.
    fn mutate(c: &mut Cpu, n: u32, call: Call) {
        let kind = get32(c, MUT_KIND);
        if kind == 0 || get32(c, MUT_FIRED) != 0 || n < get32(c, MUT_CALL) || !fits(kind, call) {
            return;
        }
        put32(c, MUT_FIRED, 1);
        let arg = get32(c, MUT_ARG);
        let val = get32(c, MUT_VAL);
        match kind {
            M_LINK => {
                if let Call::Node(item) | Call::Collect(item) = call {
                    // An item of the alternative list would link to itself.
                    if !(ALT_ITEMS..ALT_ITEMS + 0x100).contains(&item) {
                        toggle(c, item, ALT_ITEMS);
                    }
                }
            }
            M_LEVEL => {
                let cur = get32(c, CELL);
                put32(c, CELL, if cur == LEAF_LEVEL { val } else { LEAF_LEVEL });
            }
            M_CELL => {
                let at = CELL + 4 + 4 * (arg % 3);
                let v = get32(c, at);
                put32(c, at, v.wrapping_add(1 + (arg / 3) % 2));
            }
            M_BOX => put32(c, BOX + BOX_WORDS[arg as usize % 6], val),
            M_SLOT => toggle(c, ROOT + 4 * (arg % 8), ALT_CHILD),
            M_HEAD => {
                let child = get32(c, ROOT + 4 * (arg % 8));
                if child != 0 {
                    toggle(c, child + NODE_OBJECTS, ALT_ITEMS);
                }
            }
            M_GRAND => {
                let child = get32(c, ROOT + 4 * (arg % 8));
                if child != 0 {
                    toggle(c, child + 4 * ((arg / 8) % 8), ALT_GRAND + NODE * (arg % 8));
                }
            }
            _ => {
                if let Call::Recursive(buf) = call {
                    put32(c, buf + 4 * (arg % 4), val);
                }
            }
        }
    }

    /// `Cell_CollideObjectEx(ctx, object)`: `a0` and `a1`, whole.
    fn do_object(c: &mut Cpu) {
        let Some((n, _)) = enter(c, TAG_OBJECT, &[A0, A1]) else {
            return;
        };
        let item = c.g[A1][0] as u32;
        let call = if c.g[A0][0] as u32 == CTX {
            Call::Node(item)
        } else {
            Call::Collect(item)
        };
        mutate(c, n, call);
        leave(c);
    }

    /// `Cell_CollideObjectsSubtree(grandchild, ctx2)`: `a0` and `a1`, whole.
    fn do_subtree(c: &mut Cpu) {
        let Some((n, _)) = enter(c, TAG_SUBTREE, &[A0, A1]) else {
            return;
        };
        mutate(c, n, Call::Subtree);
        leave(c);
    }

    /// `Cell_CollideObjectsRecursive(flag, ctx, ctx2, box, node, cell)`: all six registers whole
    /// and the four words of the cell buffer.
    fn do_recursive(c: &mut Cpu) {
        let Some((n, at)) = enter(c, TAG_RECURSIVE, &[A0, A1, A2, A3, T0, T1]) else {
            return;
        };
        let buf = c.g[T1][0] as u32;
        for i in 0..4 {
            let w = get32(c, buf.wrapping_add(4 * i));
            put32(c, at + KEY_COPY + 4 * i, w);
        }
        mutate(c, n, Call::Recursive(buf));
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
        gate_object do_object s11 OVERRIDE_00336D40 f_00336d40__generated;
        gate_subtree do_subtree s11 OVERRIDE_003410C0 f_003410c0__generated;
        gate_recursive do_recursive s11 OVERRIDE_0033DFD8 f_0033dfd8__generated;
    }

    // --- The fixture. --------------------------------------------------------------------------

    /// What a test varies: the registers with random upper halves, the scripted mutation, and the
    /// callee unwinding at a call.
    #[derive(Clone, Copy)]
    struct Opts {
        wide: bool,
        mutate: bool,
        unwind: bool,
    }

    const BASIC: Opts = Opts {
        wide: false,
        mutate: false,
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

    /// A linked list of `n` items (`next` first, 0x40 bytes each) from `base`; its head.
    fn list(c: &mut Cpu, r: &mut Rng, base: u32, n: u32) -> u32 {
        for m in 0..n {
            let at = base + NODE * m;
            fill(c, r, at, 0x10);
            put32(c, at, if m + 1 < n { at + NODE } else { 0 });
        }
        if n == 0 { 0 } else { base }
    }

    /// The minimum and maximum of the box along an axis of the cell (bits): 0 independent values
    /// around the half-cell bounds, 1 the box contains everything, 2 it misses the cell, 3 a
    /// minimum near a low bound and a maximum near a high one (one ulp either way).
    fn axis_box(r: &mut Rng, size: FpuF32, coord: u32, kind: u32) -> (u32, u32) {
        let b = bounds(size, coord << 1);
        let near = |r: &mut Rng, v: FpuF32| v.0.wrapping_add(pick(r, &[0, 1, u32::MAX]));
        match kind {
            1 => (HUGE | SIGN, HUGE),
            2 => {
                let v = if r.next_u32() % 2 == 0 {
                    HUGE
                } else {
                    HUGE | SIGN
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
    /// bounds, the node with its eight children (some null, some with null grandchildren, lists
    /// of none to three items), the scripted mutation, the margin constants and the registers.
    fn setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = ENTRY;
        arm(c);
        put_words(c, GAME_GP - 0x2cdc, &[0x3e4c_cccd; 6]);
        put32(c, COUNTER, 0);
        put32(c, UNWOUND, 0);
        put32(c, MUT_FIRED, 0);
        let unwind_at = if o.unwind {
            r.next_u32() % 30
        } else {
            u32::MAX
        };
        put32(c, UNWIND_AT, unwind_at);
        let mutation = if o.mutate {
            1 + r.next_u32() % MUTATIONS
        } else {
            0
        };
        let early = matches!(mutation, M_LINK | M_LEVEL | M_CELL | M_BOX);
        let first = r.next_u32() % if early { 3 } else { 10 };
        let edge = r.edge_f32();
        let val = match mutation {
            M_LEVEL => pick(&mut r, &LEVELS),
            M_BOX => pick(&mut r, &[HUGE, HUGE | SIGN, 0, SIGN, edge]),
            M_KEY => pick(&mut r, &[0, 1, 5, u32::MAX]),
            _ => 0,
        };
        put32(c, MUT_KIND, mutation);
        put32(c, MUT_CALL, first);
        put32(c, MUT_ARG, r.next_u32());
        put32(c, MUT_VAL, val);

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

        let full = r.next_u32() % 3 == 0;
        fill(c, &mut r, ROOT, 0x10);
        for j in 0..8u32 {
            let child = CHILD + NODE * j;
            let present = full || r.next_u32() % 4 != 0;
            put32(
                c,
                ROOT + CHILDREN[j as usize].0,
                if present { child } else { 0 },
            );
            fill(c, &mut r, child, 0x10);
            for k in 0..GRANDCHILDREN {
                let grand = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    GRAND + NODE * (8 * j + k)
                };
                put32(c, child + 4 * k, grand);
            }
            let n = pick(&mut r, &[0, 0, 1, 2, 3]);
            let head = list(c, &mut r, CHILD_ITEMS + 0x100 * j, n);
            put32(c, child + NODE_OBJECTS, head);
        }
        let n = pick(&mut r, &[0, 0, 1, 2, 3]);
        let head = list(c, &mut r, ROOT_ITEMS, n);
        put32(c, ROOT + NODE_OBJECTS, head);

        fill(c, &mut r, ALT_CHILD, 0x10);
        for k in 0..GRANDCHILDREN {
            put32(c, ALT_CHILD + 4 * k, ALT_GRAND + NODE * k);
        }
        let n = 1 + r.next_u32() % 2;
        let head = list(c, &mut r, ALT_CHILD_ITEMS, n);
        put32(c, ALT_CHILD + NODE_OBJECTS, head);
        let n = 1 + r.next_u32() % 2;
        list(c, &mut r, ALT_ITEMS, n);

        c.g[A0][0] = if o.wide {
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64
        } else {
            sx(r.next_u32())
        };
        c.g[A1][0] = reg(o.wide, &mut r, CTX);
        c.g[A2][0] = reg(o.wide, &mut r, CTX2);
        c.g[A3][0] = reg(o.wide, &mut r, BOX);
        c.g[T0][0] = reg(o.wide, &mut r, ROOT);
        c.g[T1][0] = reg(o.wide, &mut r, CELL);
    }

    fn run(o: Opts) {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_0033dfd8__generated,
            a_cell_collide_objects_recursive,
            SEEDS,
            &|c, seed| setup(c, seed, o),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: a leaf cell (level 11: only the node's list is handed out, the cell's
    // coordinates and the box never read), and the axis exits (x, y or z with both halves
    // missed: no child is looked at); the node's list of none to three items (`Cell_CollideObjectEx`
    // with `ctx` whole, the item's `next` read after the call); a box that is, per axis, around
    // the exact bounds of the halves (one ulp below, on, above), enormous, or past the cell; all
    // eight children (null or not, in the Gray-code order) for each half combination: skipped
    // when a half does not overlap, reported whole when all three halves are contained (the
    // child's list with `ctx2`, then each non-null grandchild with `ctx2` whole) and walked
    // otherwise (the sub-cell words, the frame buffer address and the four registers, whole,
    // through the log); strange levels (the scale from the level's bits overflowing, negative,
    // zero) and coordinates (the doubling and the `+1`/`+2` wrapping, big integers rounding in
    // `cvt.s.w`); at every call the journal compares `a0..a3` (the two object callees take `a0`
    // and `a1`) and `f12`/`f13`, which the machine scrambles and only the x arithmetic sets (its
    // `lo1` bound, the box's x minimum), so the node's list sees them untouched.
    #[test]
    fn cell_collide_objects_recursive_boundary() {
        run(BASIC);
    }

    // Branches: `a0..a3`, `t0` and `t1` with random upper halves (the node, the cell and the box
    // addressed by their low words; `flag`, `ctx`, `ctx2` and `box` forwarded whole: `ctx` to the
    // node's objects and the recursion, `ctx2` to the collected objects, the subtrees and the
    // recursion).
    #[test]
    fn cell_collide_objects_recursive_wide_boundary() {
        run(Opts {
            wide: true,
            ..BASIC
        });
    }

    // Branches: the callees changing what the old body reads again after a call (one mutation
    // per seed, by the first call at or after a scripted index): the `next` of the item just
    // called (read after the call: the list ends or continues in another one), the cell's level
    // and coordinates and the box's words (read after the node's list), a child slot (read right
    // before the child is handled), a child's list head (read when it is reported), a grandchild
    // pointer (read after the previous grandchild's call) and a word of the sub-cell buffer
    // (read back before each step).
    #[test]
    fn cell_collide_objects_recursive_callbacks_boundary() {
        run(Opts {
            mutate: true,
            ..BASIC
        });
    }

    // Branches: the callee that unwinds at call 0 to 29 (an object callee, a subtree callee or a
    // recursion): nothing after it runs, the RAM written before stays and the frame is given
    // back.
    #[test]
    fn cell_collide_objects_recursive_unwind_boundary() {
        run(Opts {
            unwind: true,
            ..BASIC
        });
    }

    // Everything at once.
    #[test]
    fn cell_collide_objects_recursive_mixed_boundary() {
        run(Opts {
            wide: true,
            mutate: true,
            unwind: true,
        });
    }

    /// What the walk does to a child slot of the node.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Fate {
        Null,
        Skipped,
        Collected,
        Walked,
    }

    /// Why the walk ends after the node's list.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Stop {
        Leaf,
        X,
        Y,
        Z,
    }

    /// What the walk does on the fixture in `c`, from its words alone (the children in the
    /// visiting order).
    fn plan(c: &mut Cpu) -> Result<[Fate; 8], Stop> {
        let level = get32(c, CELL);
        if level == LEAF_LEVEL {
            return Err(Stop::Leaf);
        }
        let size = FpuF32(level.wrapping_add(0x7e) << 23);
        let mut axes = Vec::new();
        for (i, stop) in [Stop::X, Stop::Y, Stop::Z].into_iter().enumerate() {
            let coord = get32(c, CELL + 4 + 4 * i as u32);
            let axis = Axis::new(c, size, coord, BOX, 4 * i as u32);
            if !axis.overlaps() {
                return Err(stop);
            }
            axes.push(axis);
        }
        let mut fates = [Fate::Null; 8];
        for (j, (slot, [hx, hy, hz], _, _)) in CHILDREN.into_iter().enumerate() {
            let child = get32(c, ROOT + slot);
            fates[j] = if child == 0 {
                Fate::Null
            } else if !(axes[0].overlap[hx] && axes[1].overlap[hy] && axes[2].overlap[hz]) {
                Fate::Skipped
            } else if axes[0].contained[hx] && axes[1].contained[hy] && axes[2].contained[hz] {
                Fate::Collected
            } else {
                Fate::Walked
            };
        }
        Ok(fates)
    }

    /// A call the walk makes: the tag, then (as the log reads them) `a0`, `a1` of an object or
    /// subtree call, `a1`, `t0` of a recursion, and its sub-cell.
    struct Want {
        tag: u64,
        a: u32,
        b: u32,
        key: Option<[u32; 4]>,
    }

    /// The calls the walk makes on the fixture in `c`, in order, from its words alone.
    fn expected(c: &mut Cpu, walk: &Result<[Fate; 8], Stop>) -> Vec<Want> {
        let level = get32(c, CELL);
        let coords = [get32(c, CELL + 4), get32(c, CELL + 8), get32(c, CELL + 12)];
        let mut out = Vec::new();
        let mut item = get32(c, ROOT + NODE_OBJECTS);
        while item != 0 {
            out.push(Want {
                tag: TAG_OBJECT,
                a: CTX,
                b: item,
                key: None,
            });
            item = get32(c, item);
        }
        let Ok(fates) = walk else {
            return out;
        };
        for (j, fate) in fates.iter().enumerate() {
            let (slot, halves, _, _) = CHILDREN[j];
            let child = get32(c, ROOT + slot);
            match fate {
                Fate::Collected => {
                    let mut item = get32(c, child + NODE_OBJECTS);
                    while item != 0 {
                        out.push(Want {
                            tag: TAG_OBJECT,
                            a: CTX2,
                            b: item,
                            key: None,
                        });
                        item = get32(c, item);
                    }
                    for k in 0..GRANDCHILDREN {
                        let grand = get32(c, child + 4 * k);
                        if grand != 0 {
                            out.push(Want {
                                tag: TAG_SUBTREE,
                                a: grand,
                                b: CTX2,
                                key: None,
                            });
                        }
                    }
                }
                Fate::Walked => {
                    let key = [
                        level.wrapping_sub(1),
                        (coords[0] << 1).wrapping_add(halves[0] as u32),
                        (coords[1] << 1).wrapping_add(halves[1] as u32),
                        (coords[2] << 1).wrapping_add(halves[2] as u32),
                    ];
                    out.push(Want {
                        tag: TAG_RECURSIVE,
                        a: CTX,
                        b: child,
                        key: Some(key),
                    });
                }
                _ => {}
            }
        }
        out
    }

    // The fixture reaches what the tests above claim, and the typed body makes exactly the calls
    // the fixture's words say it must (the calls are derived from the cell, the box and the
    // tree, not from the body): over the seeds of the basic fixture a leaf cell and each axis
    // exit make only the node's calls; each of the eight children is null, skipped, reported
    // whole (with empty and non-empty lists, null and non-null grandchildren) and walked (the
    // sub-cell is the doubled cell plus 0 or 1 per axis, the level one lower, `t1` the frame
    // buffer under the walk's, `a0`, `a2` and `a3` the walk's own).
    #[test]
    fn cell_collide_objects_recursive_fixture_reaches_branches() {
        let mut stops = [0u32; 4];
        let mut fates = [[0u32; 4]; 8];
        let (mut node_calls, mut collect_calls, mut subtree_calls) = (0u32, 0u32, 0u32);
        let (mut empty_lists, mut null_grands, mut empty_node) = (0u32, 0u32, 0u32);
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, BASIC);
            let top = c.g[SP][0] as u32;
            let flag = c.g[A0][0] as u32;
            let walk = plan(&mut c);
            let want = expected(&mut c, &walk);
            empty_node += (get32(&mut c, ROOT + NODE_OBJECTS) == 0) as u32;
            match walk {
                Err(stop) => stops[stop as usize] += 1,
                Ok(list) => {
                    for (j, fate) in list.into_iter().enumerate() {
                        fates[j][fate as usize] += 1;
                        if fate == Fate::Collected {
                            let child = get32(&mut c, ROOT + CHILDREN[j].0);
                            empty_lists += (get32(&mut c, child + NODE_OBJECTS) == 0) as u32;
                            null_grands += (0..GRANDCHILDREN)
                                .any(|k| get32(&mut c, child + 4 * k) == 0)
                                as u32;
                        }
                    }
                }
            }
            a_cell_collide_objects_recursive(&mut c);
            let calls = get32(&mut c, COUNTER);
            assert!(calls < SLOTS, "{calls} calls");
            assert_eq!(calls as usize, want.len(), "seed {seed}: number of calls");
            for (k, w) in want.iter().enumerate() {
                let at = slot_of(k as u32);
                let tag = get32(&mut c, at) as u64;
                assert_eq!(tag, w.tag, "seed {seed} call {k}");
                let (a, b) = if tag == TAG_RECURSIVE {
                    (logged(&mut c, at, 1), logged(&mut c, at, 4))
                } else {
                    (logged(&mut c, at, 0), logged(&mut c, at, 1))
                };
                assert_eq!((a, b), (w.a, w.b), "seed {seed} call {k}");
                match tag {
                    TAG_OBJECT if w.a == CTX => node_calls += 1,
                    TAG_OBJECT => collect_calls += 1,
                    TAG_SUBTREE => subtree_calls += 1,
                    _ => {}
                }
                if let Some(key) = w.key {
                    assert_eq!(logged(&mut c, at, 0), flag, "seed {seed} call {k}: flag");
                    assert_eq!(logged(&mut c, at, 2), CTX2, "seed {seed} call {k}: ctx2");
                    assert_eq!(logged(&mut c, at, 3), BOX, "seed {seed} call {k}: box");
                    assert_eq!(
                        logged(&mut c, at, 5),
                        top - FRAME,
                        "seed {seed} call {k}: t1"
                    );
                    for (i, word) in key.into_iter().enumerate() {
                        let got = get32(&mut c, at + KEY_COPY + 4 * i as u32);
                        assert_eq!(got, word, "seed {seed} call {k}: key word {i}");
                    }
                }
            }
        }
        assert!(stops.iter().all(|&n| n > 0), "stops {stops:?}");
        for (j, f) in fates.iter().enumerate() {
            for fate in [Fate::Null, Fate::Collected, Fate::Walked] {
                assert!(f[fate as usize] > 0, "child {j}: {fate:?} {f:?}");
            }
        }
        assert!(
            fates.iter().any(|f| f[Fate::Skipped as usize] > 0),
            "{fates:?}"
        );
        assert!(node_calls > 0 && collect_calls > 0 && subtree_calls > 0);
        assert!(empty_lists > 0 && null_grands > 0 && empty_node > 0);
    }

    // Every scripted mutation really runs on some seeds (it needs a call of the right kind at or
    // after its index), so the callbacks test is not vacuous.
    #[test]
    fn cell_collide_objects_recursive_mutations_fire() {
        let mut fired = [0u32; MUTATIONS as usize + 1];
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            setup(
                &mut c,
                seed,
                Opts {
                    mutate: true,
                    ..BASIC
                },
            );
            let kind = get32(&mut c, MUT_KIND) as usize;
            a_cell_collide_objects_recursive(&mut c);
            fired[kind] += get32(&mut c, MUT_FIRED);
        }
        for (kind, n) in fired.iter().enumerate().skip(1) {
            assert!(*n > 0, "mutation {kind} never ran: {fired:?}");
        }
    }
}
