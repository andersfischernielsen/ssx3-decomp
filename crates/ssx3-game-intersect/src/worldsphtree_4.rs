//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-4`): the query walk of the world's cell tree
//! (`Cell_GatherAllRecursive`, C++ `nash_privy_QueryHelper_helpX4`).
//!
//! The walk gathers the objects of a cell (the register-level `Cell_GatherObjects`), appends the
//! cell's patch chain (filtered by the query's box) and its typed chain to the query context's
//! two collectors, then splits the cell into its eight children (a Gray code walk of the child
//! key) and, for every child the query box touches, either gathers the whole subtree (the box
//! contains the child's slab on all three axes: the second context, `Cell_GatherAllSubtree`) or
//! recurses with the child's key.
//!
//! The cell, the tree nodes, the two chains, the contexts with their collectors and the box
//! stay in guest RAM where the register-level code still reads them, through the named offsets
//! below. The object gather, the subtree gather and the recursion itself (by address, so a
//! unit of the table that replaced it is reached) are called with the argument registers the old
//! body sets for them: the flag, the contexts and the box whole (`a0`..`a3`), the child whole in
//! `t0` and the key buffer in `t1`. The callee of a node only reads `a0`/`a1`; the old body
//! leaves stale `a2`/`a3` for them, which are passed as zero.
//!
//! The child key lives in a Rust array and is written to a 16-byte scratch frame below `sp` for
//! the recursion (its callee only reads it). The slab arithmetic goes through `FpuF32` in the
//! old instruction order; the margin is the `.lit4` pool's `0.2` (all six entries of the pool
//! hold the same word, checked by a test against the image).
//!
//! Whole registers: the flag, the contexts, the box and the node pass through unchanged (their
//! low words are the addresses); the children are loaded words, so canonical.
//!
//! Not reproduced on purpose: cycle charges, the 0xe0-byte frame with its saved registers and
//! the stack copies of the key and of the slab flags, stale argument and temporary registers and
//! the FPU leftovers other than `f12`/`f13` (which the old body leaves at the x axis' second
//! slab's lower bound and the box's x minimum for the callees, and which the typed side sets at
//! the same point, before the first early exit), the condition bit.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `Cell_GatherObjects(ctx, node)`: the node's objects into the context.
const GATHER_OBJECTS: u32 = 0x0033_09d8;
/// `Cell_GatherAllSubtree(node, ctx)`: everything below a node into the context.
const GATHER_ALL_SUBTREE: u32 = 0x0034_0dc0;
/// `Cell_GatherAllRecursive(flag, ctx, ctx2, box; t0 = node, t1 = key*)`: the recursion.
const CELL_GATHER_ALL_RECURSIVE: u32 = 0x0033_b748;

// --- Guest layouts. -----------------------------------------------------------------------------

/// `nash_Cell`: the level (`0xb` is a leaf), then the cell's x, y and z.
const CELL_LEVEL: u32 = 0x0;
const CELL_X: u32 = 0x4;
const CELL_Y: u32 = 0x8;
const CELL_Z: u32 = 0xc;
const LEAF_LEVEL: u32 = 0xb;

/// A tree node: eight child pointers, then the heads of the patch chain and of the typed chain.
const NODE_PATCHES: u32 = 0x24;
const NODE_TYPED: u32 = 0x28;

/// A patch chain element (the next element at +0): its bounds, `min` then `max`, three floats
/// each.
const PATCH_MIN: u32 = 0x158;
const PATCH_MAX: u32 = 0x164;

/// The query context: the patch collector (box filtered) and the typed collector.
const CTX_PATCHES: u32 = 0x10;
const CTX_TYPED: u32 = 0x20;
/// A collector: the list, the pointer to its count and (patch collectors) the query box.
const COLL_LIST: u32 = 0x0;
const COLL_COUNT: u32 = 0x4;
const COLL_BOX: u32 = 0xc;

/// A box: `min` then `max` (the fourth word of each is unused).
const BOX_MIN: u32 = 0x0;
const BOX_MAX: u32 = 0x10;

/// The margin the slabs are grown by (the `.lit4` words at `gp - 0x2d10` .. `gp - 0x2cfc`).
const MARGIN: FpuF32 = FpuF32(0x3e4c_cccd);

/// The key buffer of the recursion: the child level and the doubled cell coordinates.
const KEY_SIZE: u32 = 0x10;

/// The children in the order the walk visits them (a Gray code: one key axis steps between two
/// neighbours): the child offset in the node, the half (x, y, z) of the slab pair it lies in,
/// and the key axis and step taken before it (the key is the child's cell key).
const OCTANTS: [(u32, [usize; 3], Option<(usize, u32)>); 8] = [
    (0x00, [0, 0, 0], None),
    (0x04, [0, 0, 1], Some((3, 1))),
    (0x0c, [0, 1, 1], Some((2, 1))),
    (0x08, [0, 1, 0], Some((3, u32::MAX))),
    (0x18, [1, 1, 0], Some((1, 1))),
    (0x1c, [1, 1, 1], Some((3, 1))),
    (0x14, [1, 0, 1], Some((2, u32::MAX))),
    (0x10, [1, 0, 0], Some((3, u32::MAX))),
];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (a buffer a register-level callee
/// reads); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Call the guest function `f` with whole 64-bit `a0`..`a3` and the `t0`.. registers `t` (the
/// ones it reads; `gcall` only sets the word `a0`..`a3`); its whole `v0`.
fn call_regs(c: &mut Cpu, f: u32, a: [u64; 4], t: &[u64]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    for (i, v) in t.iter().enumerate() {
        c.g[T0 + i][0] = *v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- The walk. ---------------------------------------------------------------------------------

/// Append the element `p` to the collector `sub` (`list[count++] = p`).
fn append(c: &mut Cpu, sub: u32, p: u32) {
    let count = rd32(c, sub.wrapping_add(COLL_COUNT));
    let list = rd32(c, sub.wrapping_add(COLL_LIST));
    let n = rd32(c, count);
    wr32(c, list.wrapping_add(n << 2), p);
    wr32(c, count, n.wrapping_add(1));
}

/// Whether the patch `p`'s bounds overlap the box `boxp` (every comparison `<=`, axis by axis,
/// each side short-circuiting the next).
fn patch_overlaps(c: &mut Cpu, boxp: u32, p: u32) -> bool {
    let bf = |c: &mut Cpu, off: u32| rdf(c, boxp.wrapping_add(off));
    let pf = |c: &mut Cpu, off: u32| rdf(c, p.wrapping_add(off));
    bf(c, BOX_MIN).le(pf(c, PATCH_MAX))
        && pf(c, PATCH_MIN).le(bf(c, BOX_MAX))
        && bf(c, BOX_MIN + 4).le(pf(c, PATCH_MAX + 4))
        && pf(c, PATCH_MIN + 4).le(bf(c, BOX_MAX + 4))
        && bf(c, BOX_MIN + 8).le(pf(c, PATCH_MAX + 8))
        && pf(c, PATCH_MIN + 8).le(bf(c, BOX_MAX + 8))
}

/// The node's patch chain into the context's patch collector, the patches that overlap the
/// collector's box (re-read every step: the appends may write the box pointer or the box).
fn gather_patches(c: &mut Cpu, ctx: u32, node: u32) {
    let sub = ctx.wrapping_add(CTX_PATCHES);
    let mut p = rd32(c, node.wrapping_add(NODE_PATCHES));
    while p != 0 {
        let boxp = rd32(c, sub.wrapping_add(COLL_BOX));
        if patch_overlaps(c, boxp, p) {
            append(c, sub, p);
        }
        p = rd32(c, p);
    }
}

/// The node's typed chain into the context's typed collector (no box test).
fn gather_typed(c: &mut Cpu, ctx: u32, node: u32) {
    let sub = ctx.wrapping_add(CTX_TYPED);
    let mut p = rd32(c, node.wrapping_add(NODE_TYPED));
    while p != 0 {
        append(c, sub, p);
        p = rd32(c, p);
    }
}

/// The node's own gather into the context: its objects (register-level), then its chains.
fn visit(c: &mut Cpu, ctx: u64, node: u64) -> R<()> {
    call_regs(c, GATHER_OBJECTS, [ctx, node, 0, 0], &[])?;
    gather_patches(c, ctx as u32, node as u32);
    gather_typed(c, ctx as u32, node as u32);
    Ok(())
}

/// A node the query box contains: its own gather, then the whole subtree of each of its
/// children (a child is read after the previous subtree's gather returned).
fn collect(c: &mut Cpu, ctx2: u64, node: u32) -> R<()> {
    visit(c, ctx2, sx(node))?;
    for k in 0..8 {
        let child = rd32(c, node.wrapping_add(4 * k));
        if child != 0 {
            call_regs(c, GATHER_ALL_SUBTREE, [sx(child), ctx2, 0, 0], &[])?;
        }
    }
    Ok(())
}

/// The query box against the two slabs of the cell along one axis (the child halves).
struct Axis {
    min: FpuF32,
    max_at: u32,
    lo: [FpuF32; 2],
    hi: [FpuF32; 2],
}

impl Axis {
    /// The slabs `[key - margin, key + 1 + margin]` and `[key + 1 - margin, key + 2 + margin]`
    /// in cell units, scaled by the cell size; the box's `min` of `axis` (0, 1, 2).
    fn new(c: &mut Cpu, bx: u32, axis: u32, key: u32, size: FpuF32) -> Axis {
        let f = |v: u32| FpuF32::from_i32(v as i32);
        let (k1, k2) = (key.wrapping_add(1), key.wrapping_add(2));
        Axis {
            min: rdf(c, bx.wrapping_add(BOX_MIN + 4 * axis)),
            max_at: bx.wrapping_add(BOX_MAX + 4 * axis),
            lo: [(f(key) - MARGIN) * size, (f(k1) - MARGIN) * size],
            hi: [(f(k1) + MARGIN) * size, (f(k2) + MARGIN) * size],
        }
    }

    /// Whether the box overlaps each slab.
    fn overlaps(&self, c: &mut Cpu) -> [bool; 2] {
        let slab =
            |c: &mut Cpu, s: usize| self.min.lt(self.hi[s]) && self.lo[s].lt(rdf(c, self.max_at));
        [slab(c, 0), slab(c, 1)]
    }

    /// Whether the box reaches past both ends of each slab (so it contains the slab).
    fn contains(&self, c: &mut Cpu) -> [bool; 2] {
        let slab =
            |c: &mut Cpu, s: usize| self.min.lt(self.lo[s]) && self.hi[s].lt(rdf(c, self.max_at));
        [slab(c, 0), slab(c, 1)]
    }
}

/// `Cell_GatherAllRecursive`: gather the node into `ctx`, then walk the cell's eight children.
#[allow(clippy::too_many_arguments)]
fn cell_gather_all_recursive(
    c: &mut Cpu,
    flag: u64,
    ctx: u64,
    ctx2: u64,
    bx: u64,
    node: u64,
    cell: u32,
) -> R<()> {
    visit(c, ctx, node)?;
    let level = rd32(c, cell.wrapping_add(CELL_LEVEL));
    if level == LEAF_LEVEL {
        return Ok(());
    }
    let x = rd32(c, cell.wrapping_add(CELL_X));
    let z = rd32(c, cell.wrapping_add(CELL_Z));
    let y = rd32(c, cell.wrapping_add(CELL_Y));
    let mut key = [level.wrapping_sub(1), x << 1, y << 1, z << 1];
    let size = FpuF32(level.wrapping_add(0x7e) << 23);
    let bxa = bx as u32;

    let ax = Axis::new(c, bxa, 0, key[1], size);
    let ox = ax.overlaps(c);
    // The callees of the old body see these (left in `f12`/`f13` by the slab arithmetic).
    c.f[12] = ax.lo[1].0;
    c.f[13] = ax.min.0;
    if !ox[0] && !ox[1] {
        return Ok(());
    }
    let ay = Axis::new(c, bxa, 1, key[2], size);
    let oy = ay.overlaps(c);
    if !oy[0] && !oy[1] {
        return Ok(());
    }
    let az = Axis::new(c, bxa, 2, key[3], size);
    let oz = az.overlaps(c);
    if !oz[0] && !oz[1] {
        return Ok(());
    }
    let (cx, cy, cz) = (ax.contains(c), ay.contains(c), az.contains(c));

    let node = node as u32;
    framed(c, KEY_SIZE, |c, buf| {
        for (off, [i, j, k], step) in OCTANTS {
            let child = rd32(c, node.wrapping_add(off));
            if let Some((axis, d)) = step {
                key[axis] = key[axis].wrapping_add(d);
            }
            if child == 0 || !(ox[i] && oy[j] && oz[k]) {
                continue;
            }
            if cx[i] && cy[j] && cz[k] {
                collect(c, ctx2, child)?;
            } else {
                for (n, w) in key.into_iter().enumerate() {
                    wr32(c, buf.wrapping_add(4 * n as u32), w);
                }
                let regs = [flag, ctx, ctx2, bx];
                call_regs(c, CELL_GATHER_ALL_RECURSIVE, regs, &[sx(child), sx(buf)])?;
            }
        }
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_cell_gather_all_recursive(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_gather_all_recursive(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg(c, 5),
    );
    done_void(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0033_b748,
    a_cell_gather_all_recursive,
    "Cell_GatherAllRecursive",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fresh, Rng, DATA, GAME_GP, SP as STACK_TOP};
    use std::cell::Cell;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8230;
    const MAGIC: u32 = 0x5e0a_0023;
    /// The call counter, the call the fakes unwind at, the scheduled mutations (four entries of
    /// call number, address and value) and the fakes' log: one 0x80-byte slot per call.
    const COUNTER: u32 = DATA + 0x10f00;
    const UNWIND_AT: u32 = DATA + 0x10f04;
    const MUTS: u32 = DATA + 0x10f40;
    const FAKE_LOG: u32 = DATA + 0x11000;
    const SLOT: u32 = 0x80;
    const LOG_SLOTS: u32 = 96;

    /// The fixture (16-aligned stages with room after each word the aliasing test may clobber):
    /// the two contexts with their collectors, the two collector boxes, the query box, the
    /// cell, the node, its children, the pools of patch elements and typed elements, the
    /// collectors' lists and counts and the grandchildren (never read).
    const CTX: u32 = DATA + 0x30000;
    const CTX2: u32 = DATA + 0x30100;
    const QBOX: u32 = DATA + 0x30200;
    const QBOX2: u32 = DATA + 0x30300;
    const BOX: u32 = DATA + 0x30400;
    const CELL: u32 = DATA + 0x30500;
    const NODE: u32 = DATA + 0x30600;
    const CHILD: u32 = DATA + 0x30800;
    const CHILD_SIZE: u32 = 0x80;
    const PATCHES: u32 = DATA + 0x31000;
    const PATCH_SIZE: u32 = 0x200;
    const LISTS: u32 = DATA + 0x36000;
    const COUNTS: u32 = DATA + 0x37000;
    const OBJS: u32 = DATA + 0x38000;
    const OBJ_SIZE: u32 = 0x100;
    const POOL: u32 = 32;
    const GRAND: u32 = DATA + 0x3c000;

    const LEVELS: [u32; 18] = [
        0,
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        8,
        9,
        10,
        0xb,
        0xb,
        0xc,
        0xffff_ffff,
        0x8000_0000,
        0xffff_ff82,
        0xffff_ff83,
    ];
    const COORDS: [u32; 10] = [
        0,
        1,
        2,
        3,
        0xffff_ffff,
        0xffff_fffe,
        0xffff_fffd,
        0x7fff_ffff,
        0x8000_0000,
        0x4000_0000,
    ];
    const FLOATS: [f32; 9] = [-2.0, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 3.0, 4.0];
    /// The offsets of a box's six used words and of a node's slots and chain heads.
    const BOX_WORDS: [u32; 6] = [0x0, 0x4, 0x8, 0x10, 0x14, 0x18];
    const NODE_WORDS: [u32; 10] = [0x0, 0x4, 0x8, 0xc, 0x10, 0x14, 0x18, 0x1c, 0x24, 0x28];

    thread_local! {
        /// Bit `k`: the recursion was called for child `k`; bit `8 + k`: child `k` was gathered
        /// whole.
        static SEEN: Cell<u32> = Cell::new(0);
    }

    fn note(bit: u32) {
        SEEN.with(|s| s.set(s.get() | 1 << bit));
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A 64-bit word in guest RAM (little endian).
    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write32(at, v as u32);
        c.bus.write32(at + 4, (v >> 32) as u32);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> f32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => pickf(r, of).to_bits(),
        }
    }

    /// A register with a random upper half over the low word `v`.
    fn noncanonical(r: &mut Rng, v: u32) -> u64 {
        ((r.next_u32() as u64) << 32) | v as u64
    }

    fn sub_of(q: u32) -> u32 {
        [
            CTX + CTX_PATCHES,
            CTX + CTX_TYPED,
            CTX2 + CTX_PATCHES,
            CTX2 + CTX_TYPED,
        ][q as usize]
    }

    fn list_of(q: u32) -> u32 {
        LISTS + 0x400 * q
    }

    fn count_of(q: u32) -> u32 {
        COUNTS + 0x100 * q
    }

    fn qbox_of(q: u32) -> u32 {
        if q < 2 {
            QBOX
        } else {
            QBOX2
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    /// The scheduled mutations: at call number `n` the word at `address` becomes `value`.
    fn mutate(c: &mut Cpu, n: u32) {
        for i in 0..4 {
            let at = MUTS + 12 * i;
            if c.bus.read32(at) == n {
                let (a, v) = (c.bus.read32(at + 4), c.bus.read32(at + 8));
                c.bus.write32(a, v);
            }
        }
    }

    /// Count the call, log the whole registers `regs` and `f12`/`f13` (at the call's slot) and
    /// apply the scheduled mutations; `None` when this call is the scripted unwind (`pc` is set
    /// to the unwind address). The call number and the log slot otherwise.
    fn enter(c: &mut Cpu, tag: u32, regs: &[usize]) -> Option<(u32, u32)> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let at = FAKE_LOG + SLOT * (n % LOG_SLOTS);
        put32(c, at, tag);
        for (i, &reg) in regs.iter().enumerate() {
            let v = c.g[reg][0];
            put64(c, at + 8 + 8 * i as u32, v);
        }
        let (f12, f13) = (c.f[12], c.f[13]);
        put32(c, at + 0x40, f12);
        put32(c, at + 0x44, f13);
        mutate(c, n);
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
            return None;
        }
        Some((n, at))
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
        // `Cell_GatherObjects(ctx, node)`: logs both (`a2`/`a3` are stale in the old body).
        fake_objects s11 OVERRIDE_003309D8 f_003309d8__generated |c| {
            enter(c, 1, &[A0, A1])?;
            let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            if a0 == CTX2 && (CHILD..CHILD + 8 * CHILD_SIZE).contains(&a1) {
                note(8 + (a1 - CHILD) / CHILD_SIZE);
            }
            Some(0)
        };
        // `Cell_GatherAllSubtree(node, ctx)`: logs both.
        fake_subtree s11 OVERRIDE_00340DC0 f_00340dc0__generated |c| {
            enter(c, 2, &[A0, A1])?;
            Some(0)
        };
        // The recursion: the four argument registers and `t0` whole, `f12`/`f13` and the four
        // words of the key buffer at `t1`.
        fake_recurse s11 OVERRIDE_0033B748 f_0033b748__generated |c| {
            let (_, at) = enter(c, 3, &[A0, A1, A2, A3, T0])?;
            let (t0, t1) = (c.g[T0][0] as u32, c.g[T1][0] as u32);
            if (CHILD..CHILD + 8 * CHILD_SIZE).contains(&t0) {
                note((t0 - CHILD) / CHILD_SIZE);
            }
            for k in 0..4 {
                let w = c.bus.read32(t1.wrapping_add(4 * k));
                put32(c, at + 0x48 + 4 * k, w);
            }
            Some(0)
        };
    }

    /// A scrambled machine at the entry, the fakes armed, the margin words in place, the stack
    /// window zeroed, the call counter, the unwind and the mutations reset, then `fix`.
    fn run(salt: u64, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_0033b748__generated,
            a_cell_gather_all_recursive,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e0a_0023 ^ salt, 0);
                c.pc = CELL_GATHER_ALL_RECURSIVE;
                arm(c);
                for k in 0..6 {
                    put32(c, GAME_GP - 0x2d10 + 4 * k, MARGIN.0);
                }
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK_TOP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                put32(c, UNWIND_AT, u32::MAX);
                for i in 0..4 {
                    put32(c, MUTS + 12 * i, u32::MAX);
                }
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- The fixture. ---------------------------------------------------------------------------

    /// The chain elements the fixture created, in creation (pool index) order: every chain link
    /// goes to a higher index, so the chains never loop.
    #[derive(Default)]
    struct Tree {
        patches: Vec<u32>,
        objs: Vec<u32>,
    }

    struct Opts {
        /// The flag, the contexts, the box, the node and the cell as 64-bit registers with
        /// random upper halves.
        wide: bool,
        /// No typed chains (the aliasing of a patch collector's box pointer would clobber the
        /// typed collector the chains then append to).
        no_typed: bool,
    }

    /// A chain of `len` elements; its head (0 for none). Patch elements get random bounds.
    fn chain(c: &mut Cpu, r: &mut Rng, tree: &mut Tree, typed: bool, len: u32) -> u32 {
        let (mut head, mut prev) = (0, 0);
        for _ in 0..len {
            let pool = if typed {
                &mut tree.objs
            } else {
                &mut tree.patches
            };
            let idx = pool.len() as u32;
            if idx >= POOL {
                break;
            }
            let at = if typed {
                OBJS + OBJ_SIZE * idx
            } else {
                PATCHES + PATCH_SIZE * idx
            };
            pool.push(at);
            if prev == 0 {
                head = at;
            } else {
                put32(c, prev, at);
            }
            prev = at;
            if !typed {
                for k in 0..6 {
                    let v = fpick(r, &FLOATS);
                    put32(c, at + PATCH_MIN + 4 * k, v);
                }
            }
        }
        head
    }

    /// A small query box for a collector.
    fn small_box(c: &mut Cpu, r: &mut Rng, at: u32) {
        for a in 0..3 {
            let lo = fpick(r, &[-2.0, -1.0, -0.5, 0.0, 0.5, 1.0]);
            let hi = fpick(r, &[0.0, 0.5, 1.0, 2.0, 3.0]);
            put32(c, at + BOX_MIN + 4 * a, lo);
            put32(c, at + BOX_MAX + 4 * a, hi);
        }
    }

    /// The query box along one axis: `wide` reaches past both slabs; otherwise the ends are
    /// picked from the slabs' bounds (the exact edges, the sums and products the typed side
    /// computes too) and their neighbours.
    fn axis_box(r: &mut Rng, key: u32, size: FpuF32, wide: bool) -> (u32, u32) {
        let f = |v: u32| FpuF32::from_i32(v as i32);
        let (k1, k2) = (key.wrapping_add(1), key.wrapping_add(2));
        let lo0 = (f(key) - MARGIN) * size;
        let hi0 = (f(k1) + MARGIN) * size;
        let lo1 = (f(k1) - MARGIN) * size;
        let hi1 = (f(k2) + MARGIN) * size;
        if wide {
            return ((lo0 - size).0, (hi1 + size).0);
        }
        let pts = [
            lo0,
            hi0,
            lo1,
            hi1,
            lo0 - size,
            hi1 + size,
            f(key) * size,
            f(k1) * size,
            f(k2) * size,
            FpuF32::ZERO,
        ];
        let one = |r: &mut Rng| match r.next_u32() % 10 {
            0 => r.edge_f32(),
            _ => pts[r.next_u32() as usize % pts.len()].0,
        };
        (one(&mut *r), one(&mut *r))
    }

    /// The whole tree, the collectors, the boxes, the cell and the argument registers.
    fn fixture(c: &mut Cpu, r: &mut Rng, o: &Opts) -> Tree {
        let mut tree = Tree::default();

        let level = pick(r, &LEVELS);
        let (x, y, z) = (pick(r, &COORDS), pick(r, &COORDS), pick(r, &COORDS));
        for (off, v) in [(CELL_LEVEL, level), (CELL_X, x), (CELL_Y, y), (CELL_Z, z)] {
            put32(c, CELL + off, v);
        }
        let size = FpuF32(level.wrapping_add(0x7e) << 23);
        let keys = [x << 1, y << 1, z << 1];
        let all_wide = r.next_u32() % 5 == 0;
        for (a, key) in keys.into_iter().enumerate() {
            let wide = all_wide || r.next_u32() % 4 == 0;
            let (min, max) = axis_box(r, key, size, wide);
            put32(c, BOX + BOX_MIN + 4 * a as u32, min);
            put32(c, BOX + BOX_MAX + 4 * a as u32, max);
        }
        small_box(c, r, QBOX);
        small_box(c, r, QBOX2);

        for q in 0..4 {
            let sub = sub_of(q);
            put32(c, sub + COLL_LIST, list_of(q));
            put32(c, sub + COLL_COUNT, count_of(q));
            let n0 = pick(r, &[0, 0, 1, 2, 5]);
            put32(c, count_of(q), n0);
            if q % 2 == 0 {
                put32(c, sub + COLL_BOX, qbox_of(q));
            }
        }

        let heads = pick(r, &[0, 1, 2, 3, 4]);
        let head = chain(c, r, &mut tree, false, heads);
        put32(c, NODE + NODE_PATCHES, head);
        let typed = if o.no_typed {
            0
        } else {
            pick(r, &[0, 1, 2, 3])
        };
        let head = chain(c, r, &mut tree, true, typed);
        put32(c, NODE + NODE_TYPED, head);
        for s in 0..8 {
            let child = if r.next_u32() % 4 == 0 {
                0
            } else {
                CHILD + CHILD_SIZE * s
            };
            put32(c, NODE + 4 * s, child);
            if child == 0 {
                continue;
            }
            for g in 0..8 {
                let grand = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    GRAND + 0x10 * (8 * s + g)
                };
                put32(c, child + 4 * g, grand);
            }
            let n = pick(r, &[0, 0, 1, 2, 3]);
            let head = chain(c, r, &mut tree, false, n);
            put32(c, child + NODE_PATCHES, head);
            let n = if o.no_typed {
                0
            } else {
                pick(r, &[0, 0, 1, 2])
            };
            let head = chain(c, r, &mut tree, true, n);
            put32(c, child + NODE_TYPED, head);
        }

        let reg = |r: &mut Rng, v: u32| {
            if o.wide {
                noncanonical(r, v)
            } else {
                sx(v)
            }
        };
        let flag = if o.wide {
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64
        } else {
            sx(r.next_u32())
        };
        c.g[A0][0] = flag;
        c.g[A1][0] = reg(r, CTX);
        c.g[A2][0] = reg(r, CTX2);
        c.g[A3][0] = reg(r, BOX);
        c.g[T0][0] = reg(r, NODE);
        c.g[T1][0] = reg(r, CELL);
        tree
    }

    // --- Aliasing: a collector's list is placed so that its appends land on a word the walk
    // reads again. -----------------------------------------------------------------------------

    /// The collector `q` (0 / 2: the patch collectors of the two contexts, 1 / 3: the typed
    /// ones) appends starting at a word of the kind `kind`: its count word (the last write
    /// wins), its own list pointer, a word of the query box, of the collector's box, of the cell,
    /// of the node (a child or a chain head) or of a child, the bounds of a patch element, or
    /// its box pointer. The list pointer is placed so that the first append (count `n0`, which
    /// is also large or wrapping) writes the target word.
    fn alias_to(c: &mut Cpu, r: &mut Rng, tree: &Tree, kind: u32, q: u32) {
        let sub = sub_of(q);
        let target = match kind {
            0 => count_of(q),
            1 => sub + COLL_LIST,
            2 => BOX + pick(r, &BOX_WORDS),
            3 => qbox_of(q) + pick(r, &BOX_WORDS),
            4 => CELL + 4 * (r.next_u32() % 4),
            5 => NODE + pick(r, &NODE_WORDS),
            6 => CHILD + CHILD_SIZE * (r.next_u32() % 8) + pick(r, &NODE_WORDS),
            7 if !tree.patches.is_empty() => {
                let e = tree.patches[r.next_u32() as usize % tree.patches.len()];
                e + PATCH_MIN + 4 * (r.next_u32() % 6)
            }
            7 => BOX,
            _ => sub + COLL_BOX,
        };
        let n0 = pick(r, &[0, 1, 2, 3, 0x4000_0000, 0xffff_ffff]);
        put32(c, count_of(q), n0);
        put32(c, sub + COLL_LIST, target.wrapping_sub(n0 << 2));
    }

    // --- Callbacks that change what the walk reads next. -----------------------------------------

    fn schedule(c: &mut Cpu, i: u32, n: u32, at: u32, v: u32) {
        put32(c, MUTS + 12 * i, n);
        put32(c, MUTS + 12 * i + 4, at);
        put32(c, MUTS + 12 * i + 8, v);
    }

    /// 0 or one of the elements.
    fn element(r: &mut Rng, pool: &[u32]) -> u32 {
        if pool.is_empty() || r.next_u32() % 3 == 0 {
            0
        } else {
            pool[r.next_u32() as usize % pool.len()]
        }
    }

    /// A chain link of the pool: an element's next pointer becomes 0 or a later element.
    fn relink(r: &mut Rng, pool: &[u32]) -> (u32, u32) {
        if pool.is_empty() {
            return (QBOX + 0xc, 0);
        }
        let a = r.next_u32() as usize % pool.len();
        let b = a + 1 + r.next_u32() as usize % (pool.len() - a);
        (pool[a], if b < pool.len() { pool[b] } else { 0 })
    }

    /// One word the walk reads after a callee, and the value it becomes.
    fn mutation(r: &mut Rng, tree: &Tree) -> (u32, u32) {
        let child = |r: &mut Rng| match r.next_u32() % 3 {
            0 => 0,
            _ => CHILD + CHILD_SIZE * (r.next_u32() % 8),
        };
        match r.next_u32() % 12 {
            0 => (NODE + 4 * (r.next_u32() % 8), child(r)),
            1 => {
                let w = r.next_u32() % 4;
                let v = if w == 0 {
                    pick(r, &LEVELS)
                } else {
                    pick(r, &COORDS)
                };
                (CELL + 4 * w, v)
            }
            2 => (BOX + pick(r, &BOX_WORDS), fpick(r, &FLOATS)),
            3 => (
                qbox_of(2 * (r.next_u32() % 2)) + pick(r, &BOX_WORDS),
                fpick(r, &FLOATS),
            ),
            4 => (NODE + NODE_PATCHES, element(r, &tree.patches)),
            5 => (NODE + NODE_TYPED, element(r, &tree.objs)),
            6 => {
                let at = CHILD + CHILD_SIZE * (r.next_u32() % 8);
                match r.next_u32() % 3 {
                    0 => (at + NODE_PATCHES, element(r, &tree.patches)),
                    1 => (at + NODE_TYPED, element(r, &tree.objs)),
                    _ => (
                        at + 4 * (r.next_u32() % 8),
                        pick(r, &[0, GRAND, GRAND + 0x10]),
                    ),
                }
            }
            7 => relink(r, &tree.patches),
            8 => relink(r, &tree.objs),
            9 => {
                let (q, j) = (r.next_u32() % 4, r.next_u32() % 8);
                match r.next_u32() % 4 {
                    0 => (sub_of(q) + COLL_LIST, list_of(r.next_u32() % 4) + 4 * j),
                    1 => (sub_of(q) + COLL_COUNT, count_of(r.next_u32() % 4)),
                    2 => (count_of(q), pick(r, &[0, 1, 2, 7, 0xffff_ffff])),
                    _ => (sub_of(q & 2) + COLL_BOX, pick(r, &[QBOX, QBOX2, BOX])),
                }
            }
            _ => match tree.patches.len() {
                0 => (BOX, fpick(r, &FLOATS)),
                n => {
                    let e = tree.patches[r.next_u32() as usize % n];
                    (e + PATCH_MIN + 4 * (r.next_u32() % 6), fpick(r, &FLOATS))
                }
            },
        }
    }

    // --- Cell_GatherAllRecursive. ----------------------------------------------------------------

    /// Random trees with canonical registers: the leaf level (the walk ends after the node's
    /// own gather), each axis' early exit, every child (null, outside the box, partly inside:
    /// the recursion with its key, or inside the box on all axes: the subtree gather of its
    /// grandchildren), patch chains filtered by the collector's box (equal bounds included) and
    /// typed chains, collectors that start non-empty, and every slab edge case of the box
    /// (`min` / `max` picked at the exact slab bounds, or reaching past all of them). Every
    /// child must have been both recursed into and gathered whole by some seed.
    #[test]
    fn cell_gather_all_recursive_random() {
        SEEN.with(|s| s.set(0));
        run(1, &|c, r| {
            fixture(
                c,
                r,
                &Opts {
                    wide: false,
                    no_typed: false,
                },
            );
        });
        assert_eq!(SEEN.with(Cell::get), 0xffff, "children covered");
    }

    /// The same with the flag, the contexts, the box, the node and the cell as 64-bit registers
    /// with random upper halves: they pass on whole (the callees' logs compare the whole
    /// registers) and only their low words are addresses.
    #[test]
    fn cell_gather_all_recursive_wide_registers() {
        run(2, &|c, r| {
            fixture(
                c,
                r,
                &Opts {
                    wide: true,
                    no_typed: false,
                },
            );
        });
    }

    /// Aliasing: the appends of a collector write a word the walk reads afterwards (see
    /// `alias_to`): the count word written twice, the collector's own list and box pointers,
    /// the box words the patch test re-reads every step, the cell and the node (children,
    /// chain heads) read after the gathers, the next children's chain heads and the patch bounds
    /// not yet tested; with a count that wraps and a list pointer that wraps with it.
    #[test]
    fn cell_gather_all_recursive_aliasing() {
        run(3, &|c, r| {
            let kind = r.next_u32() % 9;
            let q = if kind == 8 {
                2 * (r.next_u32() % 2)
            } else {
                pick(r, &[0, 2, 0, 2, 1, 3])
            };
            let wide = r.next_u32() % 2 == 0;
            let tree = fixture(
                c,
                r,
                &Opts {
                    wide,
                    no_typed: kind == 8,
                },
            );
            alias_to(c, r, &tree, kind, q);
        });
    }

    /// Callbacks: a callee changes the node's children and chain heads, the cell, the boxes, a
    /// chain link, a child's words, a collector's list, count or box pointer or a patch's
    /// bounds, at a call of the walk's own (the first calls are the node's gathers and the
    /// children's subtrees and recursions): the words are read after the call, never before.
    #[test]
    fn cell_gather_all_recursive_callbacks() {
        run(4, &|c, r| {
            let wide = r.next_u32() % 2 == 0;
            let tree = fixture(
                c,
                r,
                &Opts {
                    wide,
                    no_typed: false,
                },
            );
            for i in 0..1 + r.next_u32() % 2 {
                let n = r.next_u32() % 12;
                let (at, v) = mutation(r, &tree);
                schedule(c, i, n, at, v);
            }
        });
    }

    /// A callee that unwinds (a fake returning elsewhere) ends the walk at once, whatever it
    /// was in the middle of: no later call, no later append, the same RAM.
    #[test]
    fn cell_gather_all_recursive_unwind() {
        run(5, &|c, r| {
            let wide = r.next_u32() % 2 == 0;
            fixture(
                c,
                r,
                &Opts {
                    wide,
                    no_typed: false,
                },
            );
            let n = r.next_u32() % 24;
            put32(c, UNWIND_AT, n);
        });
    }

    /// The six `.lit4` margins the old body loads from the image are the constant the typed side
    /// uses.
    #[test]
    fn margin_matches_the_image() {
        let mut c = fresh();
        elf_image(&mut c);
        for k in 0..6 {
            assert_eq!(
                c.bus.read32(GAME_GP - 0x2d10 + 4 * k),
                MARGIN.0,
                "entry {k}"
            );
        }
    }
}
