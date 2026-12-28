//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-14`): the column probe of the world sphere tree and the
//! two small functions the tree code ends with.
//!
//! * `Cell_CollideColumnRecursive(flag, q, q2, ctx, t0 = node, t1 = cell)` (`0x33dbe8`): the
//!   query `q` walks the cell tree along the point `**ctx` (a box of zero extent in x and y: the
//!   column over one point). The cell (`{ level, x, y, z }`) is classified against the point by
//!   its x and y spans (`[(c - 0.2) * 2^level, (c + 1 + 0.2) * 2^level]`, the scale made from the
//!   level's bits); a cell the point is outside of ends the call. Otherwise the node's instance
//!   list (`+0x24`, `Cell_CollideInstance`) and object list (`+0x20`, `Cell_CollideObject`) are
//!   handed to the query, and unless the cell is at the leaf level (11) its eight children are
//!   walked with this function: the sub-cell `{ level - 1, 2x, 2y, 2z }` lives in a four-word
//!   buffer in the old frame (`sp - 0x90`, handed to the child in `t1`), and the child slots are
//!   visited in a Gray-code order, one coordinate word of the buffer stepped between two slots
//!   (the word is stepped before the slot is looked at: a null slot still moves the buffer).
//! * `Nash_ProbeVertical(grid, pos, out_p, out_n)` (`0x3369d8`): a vertical `CollSegment` from
//!   `pos.z - 100000` to `pos.z + 100000` at `(pos.x, pos.y)`, gathered over the up to eight cells
//!   of the grid (`Cell_CollideColumnRecursive` with `ctx` holding `pos`), and the hit whose z is
//!   nearest to `pos.z` copied to `out_p`/`out_n` (ties go by the hit's two object keys).
//! * `AIFwdDiffCacheEntry_ctor(this)` (`0x340970`): the three member arrays are built by empty
//!   element constructors: nothing is written, `this` comes back.
//! * `Boost_v01(this, flags)` (`0x3415a8`, the deleting destructor): the vtable word (`+0xc`) is
//!   put back to the base class's table, then `WorldObj_dtor(this, flags)`.
//!
//! The grid and the tree nodes are typed (`ssx3_game_base::nash`: the hash's roots and hint
//! through `read_hash`, a node's words through `read_cell`, each read where the old body read
//! it). The cell key handed to the column walk for a top-level cell is a root of the hash: the
//! walk reads it through the pointer, so it is peeked for the call. The cell, the point, the
//! query, the hits and the caches stay in guest RAM at the old layouts (register-level callees
//! read them), through the named offsets below. The callees
//! (`Cell_CollideInstance`/`Object`, `CollSegment_ctor`, `WorldObj_dtor` and the recursion) are
//! called by address with the whole registers the old body set; the frame buffers the callees
//! read (the sub-cell buffer, the query, the two segment vectors, the hit array) are at the old
//! frames' addresses and offsets, so the addresses handed out are the old ones.
//!
//! What the old bodies observe and these keep, in order: the cell words, the point pointer and
//! its x float are read before the first test and the cell's y and the point's y only if x
//! passed; the item lists are read item by item (`next` after the call on the item); the
//! object list's head after the instance loop; the cell's level again after both lists; the
//! cell's z, x and y after that (so a callee that changes the cell is seen); the sub-cell
//! buffer words are read back from RAM before each step (a callee that changes the buffer
//! shows); each child slot is read right before it is used; the grid's hint and first node after
//! the segment constructor, every later cell's node after the previous cell's call, and `pos.z`
//! again after all cells (the first read only makes the segment). The 64-bit registers the old
//! bodies forward (`flag`, `q`, `q2`, `ctx` of the column walk; `grid` as `t1` of the first cell;
//! `this` and `flags` of the destructor) are kept whole; every other argument is addressed by
//! its low word.
//!
//! What the callees consume (so what is not set): `Cell_CollideInstance` and `Cell_CollideObject`
//! (`0x335960`, `0x335b90`, typed in `worldsphtree_3`) read `a0` and `a1` only; `CollSegment_ctor`
//! (`0x32e100`, typed in `riderspheretree_3`) reads `a0..a3` and `f12` (the probe parameter is
//! left in `f12`, and `f13` is left alone, as in the old body); `WorldObj_dtor` (`0x34fbf0`, typed
//! in `object_lifetimes`) reads `a0` and `a1` (the deleting flag, passed on to the destructors
//! below it). The recursion reads `a0..a3`, `t0` and `t1`.
//!
//! Constants of the image: the margin `0.2f` (`gp - 0x2ce0`) and the segment range `100000.0f`
//! (`gp - 0x2d5c`) are embedded; the probe's `20.0f` and `1.0f` are immediates in the old body.
//! The probe parameter is `t = (z + 20 - lo) / (hi - lo)`, clamped as the old body does (`0 <= t`:
//! `min(t, 1)`, else `0`). It is about `0.5` for an ordinary `z` and `1` where `z - 100000` and
//! `z + 100000` round onto the same float (the division by zero); a `t < 0` is not reachable by
//! any `z` the tests build, but the branch is kept.
//!
//! The old column function classifies into three classes (0 whole subtree, 1 outside, 2 partial)
//! and calls `Cell_CollideVolumeSubtree` for class 0; the class is only ever 1 or 2 (both tests
//! of the four set it before it is read), so that branch is dead and not ported.
//!
//! Not reproduced on purpose: cycle charges, the frames' saved registers and spills (the Nash
//! function's `sp + 0x20e0..0x20e8` spills of `out_p`, `out_n` and the last cell are Rust
//! locals), the flag bytes the Nash function hands to each cell (their addresses are kept, the
//! callee's flag writes are its own), the loops' event checks, the FPU registers `f0..f6` and
//! the condition flag the old bodies leave, `HI`/`LO`, the `a*`/`t*`/`v*` registers the callees
//! do not read, the `v0` the column walk, the destructor and the callees leave (void functions)
//! and the `__entries` resume form of the Nash function (a callee that unwinds ends the call).
//! No kernel service is used.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{NashHash, read_cell, read_hash};

type R<T> = Result<T, Unwound>;

// --- Guest functions. ------------------------------------------------------------------------

/// `Cell_CollideColumnRecursive(flag, q, q2, ctx, t0 = node, t1 = cell)`: this function, for each
/// child, and for each cell of the Nash grid.
const COLLIDE_COLUMN: u32 = 0x0033_dbe8;
/// `Nash_ProbeVertical(grid, pos, out_p, out_n) -> hit`.
const PROBE_VERTICAL: u32 = 0x0033_69d8;
/// `AIFwdDiffCacheEntry_ctor(this) -> this`.
const CACHE_ENTRY_CTOR: u32 = 0x0034_0970;
/// `Boost_v01(this, flags)`.
const BOOST_V01: u32 = 0x0034_15a8;
/// `Cell_CollideInstance(q, item)`.
const COLLIDE_INSTANCE: u32 = 0x0033_5960;
/// `Cell_CollideObject(q, item)`.
const COLLIDE_OBJECT: u32 = 0x0033_5b90;
/// `CollSegment_ctor(this, p0, p1, state)` with the parameter in `f12`.
const SEGMENT_CTOR: u32 = 0x0032_e100;
/// `WorldObj_dtor(this, flags)`.
const WORLD_OBJ_DTOR: u32 = 0x0034_fbf0;

// --- Guest layouts. --------------------------------------------------------------------------

/// A node (`NashCell`): eight child pointers, the head of the object list (`lists[0]`, `+0x20`) and
/// of the instance list (`lists[1]`, `+0x24`; linked lists, `next` is the first word of an item).
const LIST_OBJECTS: usize = 0;
const LIST_INSTANCES: usize = 1;
/// A cell: the level and the three grid coordinates.
const CELL_LEVEL: u32 = 0x00;
const CELL_X: u32 = 0x04;
const CELL_Y: u32 = 0x08;
const CELL_Z: u32 = 0x0c;
/// A cell of this level is not walked further (only its node's lists are handed out).
const LEAF_LEVEL: u32 = 0x0b;
/// The margin the cell's spans are widened by (`0.2f`).
const MARGIN: FpuF32 = FpuF32(0x3e4c_cccd);
/// The column walk's frame; its first four words hold the sub-cell of a recursion.
const COLUMN_FRAME: u32 = 0x90;

/// The child slots after the first (child 0), in the order the old body visits them (the child's
/// index), each with the word of the sub-cell buffer it steps before the slot is looked at, and
/// the step.
const STEPS: [(usize, u32, i32); 7] = [
    (4, 0x04, 1),
    (6, 0x08, 1),
    (2, 0x04, -1),
    (3, 0x0c, 1),
    (7, 0x04, 1),
    (5, 0x08, -1),
    (1, 0x04, -1),
];

/// The Nash grid (`NashHash`): eight cells of `0x14` bytes (the node pointer last), and the hint
/// word after them (the test fixtures' offsets).
const CELLS: u32 = 8;
#[cfg(test)]
const CELL_SIZE: u32 = 0x14;
#[cfg(test)]
const CELL_NODE: u32 = 0x10;
#[cfg(test)]
const GRID_HINT: u32 = 0xa4;
/// A cell's key (four words), as the column walk reads it.
const KEY_BYTES: u32 = 0x10;
/// The probe position: x, y, z floats.
const POS_Z: u32 = 0x08;
/// The segment's range along z, and the height above `pos.z` the probe parameter is taken at.
const RANGE: FpuF32 = FpuF32(0x47c3_5000);
const PROBE_HEIGHT: FpuF32 = FpuF32(0x41a0_0000);
/// The Nash frame (the old body's): the `CollSegment` at `+0`, the query (it reuses the first
/// segment vector's place) at `+0xb0`, the second segment vector at `+0xc0`, the hit records
/// (`0x80` bytes, up to `MAX_HITS`), the hit count, the word the column walk reads `pos` from
/// and the flag bytes handed to the cells.
const NASH_FRAME: u32 = 0x2190;
const QUERY: u32 = 0xb0;
const VEC_B: u32 = 0xc0;
const HITS: u32 = 0xd0;
const HIT_COUNT: u32 = 0x20d0;
const HIT_CTX: u32 = 0x20d4;
const FLAGS: u32 = 0x20d8;
const MAX_HITS: u32 = 0x40;
/// A hit record: `p` and `n` quadwords, the z of the contact, two object pointers.
const HIT_SIZE_SHIFT: u32 = 7;
const HIT_NORMAL: u32 = 0x10;
const HIT_Z: u32 = 0x08;
const HIT_OBJECT_A: u32 = 0x50;
const HIT_OBJECT_B: u32 = 0x54;
/// The word of object A, and of object B, a tie between two hits is broken by.
const OBJECT_A_KEY: u32 = 0x78;
const OBJECT_B_KEY: u32 = 0x150;
/// The base class's vtable (`WorldObj`), written to `+0xc` of the object by `Boost_v01`.
const OBJECT_VTABLE: u32 = 0x0c;
const BASE_VTABLE: u32 = 0x0049_14e0;

// --- Helpers. --------------------------------------------------------------------------------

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

// --- Cell_CollideColumnRecursive. ------------------------------------------------------------

/// Where a coordinate of the point lies against the span of a cell coordinate `coord` at `scale`:
/// the span is `[(coord - 0.2) * scale, (coord + 1 + 0.2) * scale]`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Below,
    Inside,
    Above,
}

fn span(scale: FpuF32, coord: u32) -> (FpuF32, FpuF32) {
    let lo = (FpuF32::from_i32(coord as i32) - MARGIN) * scale;
    let hi = (FpuF32::from_i32(coord.wrapping_add(1) as i32) + MARGIN) * scale;
    (lo, hi)
}

fn side(scale: FpuF32, coord: u32, v: FpuF32) -> Side {
    let (lo, hi) = span(scale, coord);
    if v.lt(lo) {
        Side::Below
    } else if hi.lt(v) {
        Side::Above
    } else {
        Side::Inside
    }
}

/// Whether the point `**ctx` is inside the cell's x and y spans (y and its float are read only
/// when x passes).
fn touches(c: &mut Cpu, cell: u32, ctx: u32) -> bool {
    let x = rd32(c, plus(cell, CELL_X));
    let level = rd32(c, plus(cell, CELL_LEVEL));
    let point = rd32(c, ctx);
    let scale = FpuF32(level.wrapping_add(0x7f) << 23);
    if side(scale, x, FpuF32(rd32(c, point))) != Side::Inside {
        return false;
    }
    let y = rd32(c, plus(cell, CELL_Y));
    side(scale, y, FpuF32(rd32(c, plus(point, 4)))) == Side::Inside
}

/// The recursion into `child` with the sub-cell buffer `buf`.
fn recurse(c: &mut Cpu, buf: u32, child: u32, args: [u64; 4]) -> R<()> {
    c.g[T0][0] = sx(child);
    c.g[T1][0] = sx(buf);
    call_raw(c, COLLIDE_COLUMN, args)
}

/// `Cell_CollideColumnRecursive`.
pub fn cell_collide_column_recursive(
    c: &mut Cpu,
    flag: u64,
    q: u64,
    q2: u64,
    ctx: u64,
    node: u32,
    cell: u32,
) -> R<()> {
    if !touches(c, cell, ctx as u32) {
        return Ok(());
    }
    framed(c, COLUMN_FRAME, |c, buf| {
        let mut item = read_cell(c, node, |n| n.lists[LIST_INSTANCES]);
        while item != 0 {
            call_raw(c, COLLIDE_INSTANCE, [q, sx(item), 0, 0])?;
            item = rd32(c, item);
        }
        let mut item = read_cell(c, node, |n| n.lists[LIST_OBJECTS]);
        while item != 0 {
            call_raw(c, COLLIDE_OBJECT, [q, sx(item), 0, 0])?;
            item = rd32(c, item);
        }
        let level = rd32(c, plus(cell, CELL_LEVEL));
        if level == LEAF_LEVEL {
            return Ok(());
        }
        let z = rd32(c, plus(cell, CELL_Z));
        let x = rd32(c, plus(cell, CELL_X));
        let y = rd32(c, plus(cell, CELL_Y));
        let first = read_cell(c, node, |n| n.children[0]);
        wr32(c, buf, level.wrapping_sub(1));
        wr32(c, plus(buf, 4), x << 1);
        wr32(c, plus(buf, 8), y << 1);
        wr32(c, plus(buf, 12), z << 1);
        let args = [flag, q, q2, ctx];
        if first != 0 {
            recurse(c, buf, first, args)?;
        }
        for (slot, word, step) in STEPS {
            let v = rd32(c, plus(buf, word));
            let child = read_cell(c, node, |n| n.children[slot]);
            wr32(c, plus(buf, word), v.wrapping_add(step as u32));
            if child != 0 {
                recurse(c, buf, child, args)?;
            }
        }
        Ok(())
    })
}

// --- Nash_ProbeVertical. ---------------------------------------------------------------------

/// Whether the hit `cand`, at the same distance from `pos.z` as the best hit so far `best`, is
/// preferred: by the key of its object A when both have one (a hit without one loses to one with
/// one), else by the key of the object B of both (read through the pointers without a null
/// check).
fn prefers(c: &mut Cpu, cand: u32, best: u32) -> bool {
    let cand_a = rd32(c, plus(cand, HIT_OBJECT_A));
    if cand_a != 0 {
        let best_a = rd32(c, plus(best, HIT_OBJECT_A));
        if best_a == 0 {
            return true;
        }
        let cand_key = rd32(c, plus(cand_a, OBJECT_A_KEY));
        let best_key = rd32(c, plus(best_a, OBJECT_A_KEY));
        cand_key < best_key
    } else {
        if rd32(c, plus(best, HIT_OBJECT_A)) != 0 {
            return false;
        }
        let best_b = rd32(c, plus(best, HIT_OBJECT_B));
        let cand_b = rd32(c, plus(cand, HIT_OBJECT_B));
        let best_key = rd32(c, plus(best_b, OBJECT_B_KEY));
        let cand_key = rd32(c, plus(cand_b, OBJECT_B_KEY));
        cand_key < best_key
    }
}

/// `Nash_ProbeVertical`: whether a hit was found (then copied to `out_p` and `out_n`).
pub fn nash_probe_vertical(c: &mut Cpu, grid: u64, pos: u32, out_p: u32, out_n: u32) -> R<bool> {
    let grid32 = grid as u32;
    let z = FpuF32(rd32(c, plus(pos, POS_Z)));
    let lo = z - RANGE;
    let hi = z + RANGE;
    let t = ((z + PROBE_HEIGHT) - lo).div(hi - lo);
    let param = if FpuF32::ZERO.le(t) {
        t.min(FpuF32::ONE)
    } else {
        FpuF32::ZERO
    };
    framed(c, NASH_FRAME, |c, sp| {
        let x = rd32(c, pos);
        let y = rd32(c, plus(pos, 4));
        let query = plus(sp, QUERY);
        let top = plus(sp, VEC_B);
        for (vec, z) in [(query, lo), (top, hi)] {
            wr32(c, vec, x);
            wr32(c, plus(vec, 4), y);
            wr32(c, plus(vec, 8), z.0);
            wr32(c, plus(vec, 12), FpuF32::ONE.0);
        }
        c.f[12] = param.0;
        call_raw(c, SEGMENT_CTOR, [sx(sp), sx(query), sx(top), 2])?;

        // The query is built over the two vectors: the words it does not set (`+0x18`, `+0x1c`)
        // keep the second vector's z and w.
        let hint = read_hash(c, grid32, |h| h.fwd_diff_cache);
        let first = read_hash(c, grid32, |h| h.roots[0].cell);
        let hits = plus(sp, HITS);
        let count_at = plus(sp, HIT_COUNT);
        let ctx_at = plus(sp, HIT_CTX);
        wr32(c, plus(query, 4), hits);
        wr32(c, plus(query, 8), MAX_HITS);
        wr32(c, plus(query, 0xc), count_at);
        wr32(c, plus(query, 0x14), hint);
        wr32(c, query, sp);
        wr32(c, plus(query, 0x10), 0);
        wr32(c, count_at, 0);
        wr32(c, ctx_at, pos);
        for k in 0..CELLS {
            let cell = plus(grid32, NashHash::root_offset(k));
            let node = if k == 0 {
                first
            } else {
                read_hash(c, grid32, |h| h.roots[k as usize].cell)
            };
            if node == 0 {
                continue;
            }
            c.g[T0][0] = sx(node);
            c.g[T1][0] = if k == 0 { grid } else { sx(cell) };
            let flags = sx(plus(sp, FLAGS + k));
            // The column walk reads the cell's key (the hash's root) through `t1`.
            c.peek_span(cell, KEY_BYTES, |c| {
                call_raw(c, COLLIDE_COLUMN, [flags, sx(query), sx(query), sx(ctx_at)])
            })?;
        }

        let count = rd32(c, count_at) as i32;
        if count == 0 {
            return Ok(false);
        }
        let z = FpuF32(rd32(c, plus(pos, POS_Z)));
        let hit = |i: u32| plus(hits, i.wrapping_shl(HIT_SIZE_SHIFT));
        let mut best = 0u32;
        let mut best_diff = (FpuF32(rd32(c, plus(hit(0), HIT_Z))) - z).abs();
        let mut i = 1i32;
        while i < count {
            let cand = hit(i as u32);
            let diff = (FpuF32(rd32(c, plus(cand, HIT_Z))) - z).abs();
            if diff.lt(best_diff) {
                best_diff = diff;
                best = i as u32;
            } else if diff.eq_s(best_diff) && prefers(c, cand, hit(best)) {
                best = i as u32;
            }
            i += 1;
        }
        let src = hit(best);
        let p = c.bus.read128(src);
        let n = c.bus.read128(plus(src, HIT_NORMAL));
        c.bus.write128(out_p, p);
        c.bus.write128(out_n, n);
        Ok(true)
    })
}

// --- AIFwdDiffCacheEntry_ctor and Boost_v01. --------------------------------------------------

/// `AIFwdDiffCacheEntry_ctor`: the member arrays' element constructors do nothing.
pub fn ai_fwd_diff_cache_entry_ctor(this: u64) -> u64 {
    this
}

/// `Boost_v01`: the base class's vtable, then the base destructor with the caller's flags.
pub fn boost_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    wr32(c, plus(this as u32, OBJECT_VTABLE), BASE_VTABLE);
    call_raw(c, WORLD_OBJ_DTOR, [this, flags, 0, 0])
}

// --- The override-table adapters. -------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_cell_collide_column_recursive(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_collide_column_recursive(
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

fn a_nash_probe_vertical(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = nash_probe_vertical(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    if let Ok(hit) = r {
        set_ret(c, hit as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ai_fwd_diff_cache_entry_ctor(c: &mut Cpu) {
    let this = ai_fwd_diff_cache_entry_ctor(arg64(c, 0));
    c.g[V0][0] = this;
    ret(c);
}

fn a_boost_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        COLLIDE_COLUMN,
        a_cell_collide_column_recursive,
        "Cell_CollideColumnRecursive",
    ),
    (PROBE_VERTICAL, a_nash_probe_vertical, "Nash_ProbeVertical"),
    (
        CACHE_ENTRY_CTOR,
        a_ai_fwd_diff_cache_entry_ctor,
        "AIFwdDiffCacheEntry_ctor",
    ),
    (BOOST_V01, a_boost_v01, "Boost_v01"),
];

// --- Tests. ----------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8150;
    const MAGIC: u32 = 0x5e0a_0015;

    /// The call counter, the call index at which a fake unwinds (`u32::MAX`: none), the callback
    /// bits, the "a fake unwound" flag and which function is under test; the result word; then the
    /// fakes' log: one 0x80-byte slot per call (a tag at +0x00, the registers the callee takes,
    /// whole, from +0x08, then the words the callee reads through its pointers from +0x38).
    const COUNTER: u32 = DATA + 0x30000;
    const UNWIND_AT: u32 = DATA + 0x30004;
    const MASK: u32 = DATA + 0x30008;
    const UNWOUND: u32 = DATA + 0x3000c;
    const MODE: u32 = DATA + 0x30010;
    const RESULT: u32 = DATA + 0x30018;
    const LOG: u32 = DATA + 0x30100;
    const SLOT: u32 = 0x80;
    const SLOTS: u32 = 128;
    const REGS: u32 = 0x08;
    const EXTRA: u32 = 0x38;
    const TAG_INSTANCE: u64 = 1;
    const TAG_OBJECT: u64 = 2;
    const TAG_COLUMN: u64 = 3;
    const TAG_SEGMENT: u64 = 4;
    const TAG_DTOR: u64 = 5;
    const MODE_COLUMN: u32 = 0;
    const MODE_NASH: u32 = 1;

    /// The column walk's callback bits: the item callees change the `next` of the item (read after
    /// the call), the head of the object list (read after the instance loop), the cell's level (read
    /// again after both lists), its coordinates, or the first child slot (the last three read after
    /// the lists); the recursion callee changes a word of the sub-cell buffer (read back before
    /// the next step) or the next child slot (read right before it is used).
    const M_NEXT: u32 = 0x01;
    const M_OBJLIST: u32 = 0x02;
    const M_LEVEL: u32 = 0x04;
    const M_CELL: u32 = 0x08;
    const M_CHILD: u32 = 0x10;
    const M_BUF: u32 = 0x20;
    const M_COLUMN_ALL: u32 = 0x3f;
    /// The probe's: the column callee changes the next cell's node (read after the call) and
    /// `pos.z` (read again after all cells); the segment constructor changes the grid's hint and
    /// the first cell's node (both read after it).
    const N_NODE: u32 = 0x01;
    const N_POSZ: u32 = 0x02;
    const N_HINT: u32 = 0x04;
    const N_NODE0: u32 = 0x08;
    const N_ALL: u32 = 0x0f;

    /// The child slots in the order the old body visits them (child `j` sits at `ORDER[j]`), and
    /// the octant of each (the cell's `x`, `y`, `z` doubled plus this).
    const ORDER: [u32; 8] = [0x00, 0x10, 0x18, 0x08, 0x0c, 0x1c, 0x14, 0x04];
    const OCTANT: [[u32; 3]; 8] = [
        [0, 0, 0],
        [1, 0, 0],
        [1, 1, 0],
        [0, 1, 0],
        [0, 1, 1],
        [1, 1, 1],
        [1, 0, 1],
        [0, 0, 1],
    ];

    /// Column fixture (4-aligned, in `DATA + 0x35000 ..`): the node and its eight children (values
    /// only: the fakes never read through them), the item lists (only `next` is read), the point
    /// pointer, the point, the two queries and the cell.
    const ROOT: u32 = DATA + 0x35000;
    const CHILD: u32 = DATA + 0x35100;
    const CHILD_SIZE: u32 = 0x40;
    const ALT_CHILD: u32 = DATA + 0x35300;
    const INST: u32 = DATA + 0x35400;
    const ALT_INST: u32 = DATA + 0x35440;
    const OBJ: u32 = DATA + 0x35500;
    const ALT_OBJ: u32 = DATA + 0x35540;
    const ITEM_SIZE: u32 = 0x10;
    const CTX: u32 = DATA + 0x35600;
    const BOX: u32 = DATA + 0x35700;
    const Q: u32 = DATA + 0x35800;
    const Q2: u32 = DATA + 0x35820;
    const CELL: u32 = DATA + 0x35900;

    /// Probe fixture: the grid, the nodes handed out, the position, the two outputs, the number
    /// of hits each cell's column callee adds, the hits it adds (`0x400` bytes per cell, `0x80`
    /// per hit) and the objects the hits point at.
    const GRID: u32 = DATA + 0x36000;
    const NODES: u32 = DATA + 0x36100;
    const NODE_SIZE: u32 = 0x40;
    const POS: u32 = DATA + 0x36200;
    const OUTP: u32 = DATA + 0x36300;
    const OUTN: u32 = DATA + 0x36310;
    const SCRIPT: u32 = DATA + 0x36400;
    const HITSRC: u32 = DATA + 0x37000;
    const HITSRC_CELL: u32 = 0x400;
    const OBJS: u32 = DATA + 0x39000;
    const OBJ_SIZE: u32 = 0x200;
    const BOOST: u32 = DATA + 0x3b000;

    /// Levels (the realistic ones twice, then the strange: the exponent of the scale from the
    /// level's bits overflowing, zero or negative), coordinates and the kinds of point along an
    /// axis (0 the middle of the span, 1 and 2 far below and above it, 3 and 4 one ulp around
    /// its low and its high end, 5 an edge float, 6 enormous with a random sign).
    const LEVELS: [u32; 12] = [0xa, 9, 5, 0, 1, 0xa, 9, 5, 0x81, 0xffff_ffff, 0x82, 0x100];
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
    const KINDS: [u32; 7] = [0, 1, 2, 3, 4, 5, 6];
    /// `pos.z` of the probe, the distances of the hits from it, and the keys of the objects.
    const POS_ZS: [u32; 6] = [
        100.0f32.to_bits(),
        (-3.5f32).to_bits(),
        0,
        1e4f32.to_bits(),
        35184372088832.0f32.to_bits(),
        (-35184372088832.0f32).to_bits(),
    ];
    const DZ: [f32; 7] = [0.0, 1.0, -1.0, 2.0, -2.0, 0.5, 5.0];
    const KEYS: [u32; 6] = [0, 1, 2, 5, 0x8000_0000, 0xffff_ffff];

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

    /// Toggle the word at `at` between none and `alt`.
    fn toggle(c: &mut Cpu, at: u32, alt: u32) {
        let cur = get32(c, at);
        put32(c, at, if cur == 0 { alt } else { 0 });
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn slot_of(n: u32) -> u32 {
        LOG + SLOT * (n % SLOTS)
    }

    /// Count the call and log the tag and the registers the callee takes (whole); the slot's
    /// address.
    fn enter(c: &mut Cpu, tag: u64, regs: &[usize]) -> u32 {
        let n = get32(c, COUNTER);
        put32(c, COUNTER, n + 1);
        let at = slot_of(n);
        put64(c, at, tag);
        for (i, &reg) in regs.iter().enumerate() {
            let v = c.g[reg][0];
            put64(c, at + REGS + 8 * i as u32, v);
        }
        at
    }

    /// Whether this call (already counted) is the scripted unwind: `pc` is set to the unwind
    /// address and the flag is raised.
    fn unwinds(c: &mut Cpu) -> bool {
        let n = get32(c, COUNTER).wrapping_sub(1);
        if n != get32(c, UNWIND_AT) {
            return false;
        }
        put32(c, UNWOUND, 1);
        c.pc = 0xdead_0000 | (n << 4);
        true
    }

    /// Return to the caller with a junk `v0` (the callees are void as far as the callers go).
    fn leave(c: &mut Cpu) {
        c.g[V0][0] = 0x5eed_0000_dead_beef;
        c.pc = c.g[RA][0] as u32;
    }

    /// The index of the root child `node` is (the first slot in the visiting order that holds it).
    fn root_index(c: &mut Cpu, node: u32) -> Option<usize> {
        (0..8).find(|&j| get32(c, ROOT + ORDER[j]) == node)
    }

    /// `Cell_CollideInstance(q, item)` and `Cell_CollideObject(q, item)`: both read `a0` and `a1`
    /// only; by the bits they change what the walk reads after them.
    fn do_item(c: &mut Cpu, tag: u64) {
        enter(c, tag, &[A0, A1]);
        if unwinds(c) {
            return;
        }
        let item = c.g[A1][0] as u32;
        let mask = get32(c, MASK);
        if mask & M_NEXT != 0 {
            let alt = if tag == TAG_INSTANCE {
                ALT_INST
            } else {
                ALT_OBJ
            };
            if item != alt {
                toggle(c, item, alt);
            }
        }
        if mask & M_OBJLIST != 0 {
            toggle(c, ROOT + 0x20, ALT_OBJ);
        }
        if mask & M_LEVEL != 0 {
            let level = get32(c, CELL);
            put32(c, CELL, if level == LEAF_LEVEL { 0xa } else { LEAF_LEVEL });
        }
        if mask & M_CELL != 0 {
            for at in [CELL + 4, CELL + 8, CELL + 12] {
                let v = get32(c, at);
                put32(c, at, v.wrapping_add(1));
            }
        }
        if mask & M_CHILD != 0 {
            toggle(c, ROOT, ALT_CHILD);
        }
        leave(c);
    }

    fn do_instance(c: &mut Cpu) {
        do_item(c, TAG_INSTANCE);
    }

    fn do_object(c: &mut Cpu) {
        do_item(c, TAG_OBJECT);
    }

    /// What the column callee of cell `k` adds to the probe's query `q`: the scripted number of
    /// hits (from `HITSRC`), appended through the query's own list, capacity and count pointer.
    fn nash_hits(c: &mut Cpu, q: u32, cell: u32, mask: u32) {
        let k = cell.wrapping_sub(GRID) / CELL_SIZE;
        let list = get32(c, q + 4);
        let cap = get32(c, q + 8);
        let count_at = get32(c, q + 0xc);
        let mut n = get32(c, count_at);
        for j in 0..get32(c, SCRIPT + 4 * k) {
            if n >= cap {
                break;
            }
            let src = HITSRC + HITSRC_CELL * k + 0x80 * j;
            for w in 0..32 {
                let v = get32(c, src + 4 * w);
                put32(c, list + 0x80 * n + 4 * w, v);
            }
            n += 1;
        }
        put32(c, count_at, n);
        if mask & N_NODE != 0 && k + 1 < CELLS {
            toggle(
                c,
                GRID + CELL_SIZE * (k + 1) + CELL_NODE,
                NODES + NODE_SIZE * (k + 1),
            );
        }
        if mask & N_POSZ != 0 {
            let z = get32(c, POS + POS_Z);
            put32(c, POS + POS_Z, z ^ 0x0040_0000);
        }
    }

    /// `Cell_CollideColumnRecursive`: all six registers whole and the four words of the sub-cell
    /// buffer and the eight words of the query at `a1`; in the probe it adds the scripted hits,
    /// in the column walk it changes the buffer or the next child slot by the bits.
    fn do_column(c: &mut Cpu) {
        let at = enter(c, TAG_COLUMN, &[A0, A1, A2, A3, T0, T1]);
        let (q, node, cell) = (c.g[A1][0] as u32, c.g[T0][0] as u32, c.g[T1][0] as u32);
        for i in 0..4 {
            let w = get32(c, cell.wrapping_add(4 * i));
            put32(c, at + EXTRA + 4 * i, w);
        }
        for i in 0..8 {
            let w = get32(c, q.wrapping_add(4 * i));
            put32(c, at + EXTRA + 0x10 + 4 * i, w);
        }
        if unwinds(c) {
            return;
        }
        let mask = get32(c, MASK);
        if get32(c, MODE) == MODE_NASH {
            nash_hits(c, q, cell, mask);
        } else {
            if mask & M_BUF != 0 {
                let w = get32(c, cell + 4);
                put32(c, cell + 4, w.wrapping_add(3));
            }
            if mask & M_CHILD != 0 {
                if let Some(j) = root_index(c, node) {
                    if j + 1 < 8 {
                        toggle(c, ROOT + ORDER[j + 1], ALT_CHILD);
                    }
                }
            }
        }
        leave(c);
    }

    /// `CollSegment_ctor(this, p0, p1, state)` with the parameter in `f12`: the registers it
    /// reads, `f12`, and the two vectors; by the bits it changes the grid's hint and first node.
    fn do_segment(c: &mut Cpu) {
        let at = enter(c, TAG_SEGMENT, &[A0, A1, A2, A3]);
        let (a, b) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let f12 = c.f[12];
        put32(c, at + EXTRA, f12);
        for i in 0..4 {
            let w = get32(c, a.wrapping_add(4 * i));
            put32(c, at + EXTRA + 4 + 4 * i, w);
            let w = get32(c, b.wrapping_add(4 * i));
            put32(c, at + EXTRA + 0x14 + 4 * i, w);
        }
        if unwinds(c) {
            return;
        }
        let mask = get32(c, MASK);
        if mask & N_HINT != 0 {
            let h = get32(c, GRID + GRID_HINT);
            put32(c, GRID + GRID_HINT, h ^ 0x0000_5a40);
        }
        if mask & N_NODE0 != 0 {
            toggle(c, GRID + CELL_NODE, NODES);
        }
        leave(c);
    }

    /// `WorldObj_dtor(this, flags)`: the registers it reads and the vtable word it finds.
    fn do_dtor(c: &mut Cpu) {
        let at = enter(c, TAG_DTOR, &[A0, A1]);
        let this = c.g[A0][0] as u32;
        let vtable = get32(c, this.wrapping_add(OBJECT_VTABLE));
        put32(c, at + EXTRA, vtable);
        if unwinds(c) {
            return;
        }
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
        gate_instance do_instance s11 OVERRIDE_00335960 f_00335960__generated;
        gate_object do_object s11 OVERRIDE_00335B90 f_00335b90__generated;
        gate_column do_column s11 OVERRIDE_0033DBE8 f_0033dbe8__generated;
        gate_segment do_segment s11 OVERRIDE_0032E100 f_0032e100__generated;
        gate_dtor do_dtor s11 OVERRIDE_0034FBF0 f_0034fbf0__generated;
    }

    // --- The fixture. --------------------------------------------------------------------------

    /// What a test varies: the registers with random upper halves, the callbacks that may run
    /// (bits) and the callee unwinding at a call.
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

    /// A register whose low word is `v` when it is only passed on: any 64-bit value when wide.
    fn any64(wide: bool, r: &mut Rng) -> u64 {
        if wide {
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64
        } else {
            sx(r.next_u32())
        }
    }

    /// The machine every function starts from: scrambled registers, the fakes armed, the journal
    /// cleared, the function under test (`mode`), the bits and the unwind call chosen.
    fn begin(c: &mut Cpu, seed: u32, entry: u32, mode: u32, o: Opts, calls: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = entry;
        arm(c);
        put32(c, COUNTER, 0);
        put32(c, UNWOUND, 0);
        put32(c, MODE, mode);
        let at = r.next_u32() % calls;
        put32(c, UNWIND_AT, if o.unwind { at } else { u32::MAX });
        let bits = r.next_u32();
        put32(c, MASK, bits & o.mask);
        r
    }

    /// The value of the point along an axis of a cell of `coord` at `scale` (see `KINDS`).
    fn axis_value(r: &mut Rng, scale: FpuF32, coord: u32, kind: u32) -> u32 {
        let (lo, hi) = span(scale, coord);
        let near = |r: &mut Rng, v: FpuF32| v.0.wrapping_add(pick(r, &[0, 1, u32::MAX]));
        match kind {
            1 => (-1e30f32).to_bits(),
            2 => 1e30f32.to_bits(),
            3 => near(r, lo),
            4 => near(r, hi),
            5 => r.edge_f32(),
            6 => 1e30f32.to_bits() | ((r.next_u32() & 1) << 31),
            _ => ((lo + hi) * FpuF32::from_f32(0.5)).0,
        }
    }

    /// A linked list of `n` items (`next` first, `ITEM_SIZE` bytes each) from `base`: its head.
    fn list(c: &mut Cpu, r: &mut Rng, base: u32, n: u32) -> u32 {
        for m in 0..n {
            let at = base + ITEM_SIZE * m;
            fill(c, r, at, 4);
            put32(c, at, if m + 1 < n { at + ITEM_SIZE } else { 0 });
        }
        if n == 0 { 0 } else { base }
    }

    /// The column walk's machine: the cell (level, coordinates), the point around the span of
    /// the cell (per axis: inside, below, above, at the ends of the span), the node with its
    /// eight children (some null) and its item lists of none to three items, the margin
    /// constant and the registers.
    fn column_setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = begin(c, seed, COLLIDE_COLUMN, MODE_COLUMN, o, 14);
        // The image's read-only margin (`0.2f`): the test machine's RAM starts empty.
        put_words(c, GAME_GP - 0x2ce0, &[0x3e4c_cccd]);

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

        let scale = FpuF32(level.wrapping_add(0x7f) << 23);
        let kinds: [u32; 2] = match r.next_u32() % 10 {
            0 => [1, 0],
            1 => [2, 0],
            2 => [0, 1],
            3 => [0, 2],
            4..=6 => [0, 0],
            7 => [3, 4],
            _ => [pick(&mut r, &KINDS), pick(&mut r, &KINDS)],
        };
        for (i, kind) in kinds.into_iter().enumerate() {
            let v = axis_value(&mut r, scale, coords[i], kind);
            put32(c, BOX + 4 * i as u32, v);
        }
        put32(c, CTX, BOX);

        fill(c, &mut r, ROOT, 10);
        let full = r.next_u32() % 3 == 0;
        for (j, slot) in ORDER.into_iter().enumerate() {
            let present = full || r.next_u32() % 4 != 0;
            let child = CHILD + CHILD_SIZE * j as u32;
            put32(c, ROOT + slot, if present { child } else { 0 });
        }
        let n = pick(&mut r, &[0, 0, 1, 2, 3]);
        let head = list(c, &mut r, INST, n);
        put32(c, ROOT + 0x24, head);
        let n = pick(&mut r, &[0, 0, 1, 2, 3]);
        let head = list(c, &mut r, OBJ, n);
        put32(c, ROOT + 0x20, head);
        put32(c, ALT_INST, 0);
        put32(c, ALT_OBJ, 0);
        fill(c, &mut r, Q, 16);

        c.g[A0][0] = any64(o.wide, &mut r);
        c.g[A1][0] = reg(o.wide, &mut r, Q);
        c.g[A2][0] = reg(o.wide, &mut r, Q2);
        c.g[A3][0] = reg(o.wide, &mut r, CTX);
        c.g[T0][0] = reg(o.wide, &mut r, ROOT);
        c.g[T1][0] = reg(o.wide, &mut r, CELL);
    }

    /// An object a hit points at (or none).
    fn hit_object(r: &mut Rng) -> u32 {
        if r.next_u32() % 3 == 0 {
            0
        } else {
            OBJS + OBJ_SIZE * (r.next_u32() % 4)
        }
    }

    /// The probe's machine: a grid of eight cells (the node of each present or not, the hint
    /// word), the position (`z` from a few values, and an edge float some of the time), the
    /// scripted hits of each cell (distances from `pos.z` of a few sizes so there are ties, the
    /// two objects of each present or not, keys from a few values), the range constant and the
    /// registers.
    fn nash_setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = begin(c, seed, PROBE_VERTICAL, MODE_NASH, o, 9);
        // The image's read-only range (`100000.0f`).
        put_words(c, GAME_GP - 0x2d5c, &[0x47c3_5000]);

        let z = if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            pick(&mut r, &POS_ZS)
        };
        put32(c, POS, r.edge_f32());
        put32(c, POS + 4, r.edge_f32());
        put32(c, POS + POS_Z, z);
        fill(c, &mut r, OUTP, 4);
        fill(c, &mut r, OUTN, 4);

        fill(c, &mut r, GRID, 0x2a);
        let full = r.next_u32() % 3 == 0;
        for k in 0..CELLS {
            let present = full || r.next_u32() % 4 != 0;
            let node = if present { NODES + NODE_SIZE * k } else { 0 };
            put32(c, GRID + CELL_SIZE * k + CELL_NODE, node);
        }

        let mut counts = [0u32; 8];
        match r.next_u32() % 8 {
            0 => {}
            1 => counts[r.next_u32() as usize % 8] = 1,
            2 => counts = [8; 8],
            _ => {
                for v in &mut counts {
                    *v = pick(&mut r, &[0, 0, 1, 2, 3]);
                }
            }
        }
        for (k, n) in counts.into_iter().enumerate() {
            put32(c, SCRIPT + 4 * k as u32, n);
            for j in 0..8 {
                let at = HITSRC + HITSRC_CELL * k as u32 + 0x80 * j;
                fill(c, &mut r, at, 32);
                let dz = FpuF32::from_f32(DZ[r.next_u32() as usize % DZ.len()]);
                put32(c, at + HIT_Z, (FpuF32(z) + dz).0);
                let (a, b) = (hit_object(&mut r), hit_object(&mut r));
                put32(c, at + HIT_OBJECT_A, a);
                put32(c, at + HIT_OBJECT_B, b);
            }
        }
        fill(c, &mut r, OBJS, OBJ_SIZE);
        for m in 0..4 {
            let (a, b) = (pick(&mut r, &KEYS), pick(&mut r, &KEYS));
            put32(c, OBJS + OBJ_SIZE * m + OBJECT_A_KEY, a);
            put32(c, OBJS + OBJ_SIZE * m + OBJECT_B_KEY, b);
        }

        c.g[A0][0] = reg(o.wide, &mut r, GRID);
        c.g[A1][0] = reg(o.wide, &mut r, POS);
        c.g[A2][0] = reg(o.wide, &mut r, OUTP);
        c.g[A3][0] = reg(o.wide, &mut r, OUTN);
    }

    /// The object and flags of `Boost_v01`.
    fn boost_setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = begin(c, seed, BOOST_V01, MODE_COLUMN, o, 1);
        fill(c, &mut r, BOOST, 0x10);
        let flags = [0, 1, 3, 0x8000_0000, r.next_u32()];
        let flags = pick(&mut r, &flags);
        c.g[A0][0] = reg(o.wide, &mut r, BOOST);
        c.g[A1][0] = if o.wide {
            any64(true, &mut r)
        } else {
            sx(flags)
        };
    }

    /// The constructor's machine: `this` any 64-bit value (it is only handed back).
    fn ctor_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = CACHE_ENTRY_CTOR;
        c.g[A0][0] = match seed % 5 {
            0 => 0,
            1 => u64::MAX,
            2 => sx(DATA + 0x10 * (r.next_u32() & 0xfff)),
            3 => sx(r.next_u32()),
            _ => any64(true, &mut r),
        };
    }

    // The result goes to RAM (the oracle compares RAM, not registers): all of `v0`, when the
    // call came back.
    fn keep_result(c: &mut Cpu) {
        if get32(c, UNWOUND) == 0 {
            let v = c.g[V0][0];
            put64(c, RESULT, v);
        }
    }

    fn old_nash(c: &mut Cpu) {
        ssx3_ee::s11::f_003369d8__generated(c);
        keep_result(c);
    }

    fn new_nash(c: &mut Cpu) {
        a_nash_probe_vertical(c);
        keep_result(c);
    }

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s11::f_00340970__generated(c);
        keep_result(c);
    }

    fn new_ctor(c: &mut Cpu) {
        a_ai_fwd_diff_cache_entry_ctor(c);
        keep_result(c);
    }

    fn run_column(o: Opts) {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_0033dbe8__generated,
            a_cell_collide_column_recursive,
            SEEDS,
            &|c, seed| column_setup(c, seed, o),
            fakes::kernel_map,
            &[],
        );
    }

    fn run_nash(o: Opts) {
        fakes::boundary_mapped(
            old_nash,
            new_nash,
            SEEDS,
            &|c, seed| nash_setup(c, seed, o),
            fakes::kernel_map,
            &[],
        );
    }

    fn run_boost(o: Opts) {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_003415a8__generated,
            a_boost_v01,
            SEEDS,
            &|c, seed| boost_setup(c, seed, o),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: the point outside the cell on x (below or above, y never read) or on y (inside
    // on x; below or above): no call; a point inside: the instance list of the node (none to
    // three items), then the object list, each item called with `q` and the item; a leaf cell
    // (level 11) stops there; otherwise the sub-cell buffer written (`level - 1` and the doubled
    // coordinates, the cell's levels and coordinates strange: the scale from the level's bits
    // overflowing, negative, zero; the doubling and the `+1` wrapping; big integers rounding in
    // `cvt.s.w`), the first child, then the seven others in the Gray-code order (the buffer word
    // stepped before the slot is looked at: a null child still moves it), each with the four
    // registers whole and the buffer address in `t1`. The calls compare through the fakes' log
    // (every register the callee takes, the four buffer words, the eight query words) and
    // `f12`/`f13` through the oracle's call log (the machine scrambles them and the walk never
    // sets them).
    #[test]
    fn cell_collide_column_recursive_boundary() {
        run_column(BASIC);
    }

    // Branches: `a0..a3`, `t0` and `t1` with random upper halves (the cell, the point pointer
    // and the node addressed by their low words; `flag`, `q`, `q2` and `ctx` forwarded whole to
    // the recursion, `q` to the item callees).
    #[test]
    fn cell_collide_column_recursive_wide_boundary() {
        run_column(Opts {
            wide: true,
            ..BASIC
        });
    }

    // Branches: the callees changing what the old body reads again: the `next` of the item it
    // just called, the head of the object list (read after the instance loop), the cell's level
    // (read again after both lists: a leaf now, or not), its coordinates, the first child slot
    // (all three read after the lists), a word of the sub-cell buffer (read back before each
    // step) and the next child slot (read right before it is used), in random combinations.
    #[test]
    fn cell_collide_column_recursive_callbacks_boundary() {
        run_column(Opts {
            mask: M_COLUMN_ALL,
            ..BASIC
        });
    }

    // Branches: the callee that unwinds at call 0 to 13 (an item callee or a recursion): nothing
    // after it runs, the RAM written before stays and the frame is given back.
    #[test]
    fn cell_collide_column_recursive_unwind_boundary() {
        run_column(Opts {
            mask: M_COLUMN_ALL,
            unwind: true,
            ..BASIC
        });
    }

    // Everything at once.
    #[test]
    fn cell_collide_column_recursive_mixed_boundary() {
        run_column(Opts {
            wide: true,
            mask: M_COLUMN_ALL,
            unwind: true,
        });
    }

    // The fixture reaches what the tests above claim: over the seeds of the basic fixture the
    // point is below, inside and above on x, and (inside on x) on y; a point outside makes no
    // call and one inside calls the item callees and, below the leaf level, all eight octants
    // in the visiting order (the sub-cell is the doubled cell plus the octant, the level one
    // lower, `t1` the frame buffer under the walk's, `a1` and `a3` the walk's own).
    #[test]
    fn cell_collide_column_recursive_fixture_reaches_branches() {
        let mut x_sides = [0u32; 3];
        let mut y_sides = [0u32; 3];
        let mut octants = [false; 8];
        let (mut items, mut leaves, mut outside) = (0u32, 0u32, 0u32);
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            column_setup(&mut c, seed, BASIC);
            let level = get32(&mut c, CELL);
            let cell = [
                get32(&mut c, CELL + 4),
                get32(&mut c, CELL + 8),
                get32(&mut c, CELL + 12),
            ];
            let top = c.g[SP][0] as u32;
            let scale = FpuF32(level.wrapping_add(0x7f) << 23);
            let point = [get32(&mut c, BOX), get32(&mut c, BOX + 4)];
            let sx_side = side(scale, cell[0], FpuF32(point[0]));
            x_sides[sx_side as usize] += 1;
            let inside = sx_side == Side::Inside && {
                let s = side(scale, cell[1], FpuF32(point[1]));
                y_sides[s as usize] += 1;
                s == Side::Inside
            };
            a_cell_collide_column_recursive(&mut c);
            let calls = get32(&mut c, COUNTER);
            assert!(calls < SLOTS, "{calls} calls");
            if !inside {
                outside += 1;
                assert_eq!(calls, 0, "seed {seed}");
                continue;
            }
            if level == LEAF_LEVEL {
                leaves += 1;
            }
            let mut last: Option<u32> = None;
            for k in 0..calls {
                let at = slot_of(k);
                let tag = get32(&mut c, at) as u64;
                if tag != TAG_COLUMN {
                    items += 1;
                    assert!(last.is_none(), "an item call after a recursion");
                    continue;
                }
                assert_ne!(level, LEAF_LEVEL, "seed {seed}");
                let reg_at = |i: u32| at + REGS + 8 * i;
                assert_eq!(get32(&mut c, reg_at(1)), Q);
                assert_eq!(get32(&mut c, reg_at(2)), Q2);
                assert_eq!(get32(&mut c, reg_at(3)), CTX);
                assert_eq!(get32(&mut c, reg_at(5)), top - COLUMN_FRAME);
                let node = get32(&mut c, reg_at(4));
                let j = (node - CHILD) / CHILD_SIZE;
                assert!(
                    j < 8 && last.is_none_or(|l| l < j),
                    "child {j} after {last:?}"
                );
                last = Some(j);
                assert_eq!(get32(&mut c, at + EXTRA), level.wrapping_sub(1));
                for i in 0..3 {
                    let word = get32(&mut c, at + EXTRA + 4 + 4 * i as u32);
                    let want = (cell[i] << 1).wrapping_add(OCTANT[j as usize][i]);
                    assert_eq!(word, want, "seed {seed} child {j} word {i}");
                }
                octants[j as usize] = true;
            }
        }
        assert!(x_sides.iter().all(|&n| n > 0), "x {x_sides:?}");
        assert!(y_sides.iter().all(|&n| n > 0), "y {y_sides:?}");
        assert!(octants.iter().all(|&o| o), "octants {octants:?}");
        assert!(
            items > 0 && leaves > 0 && outside > 0,
            "{items} {leaves} {outside}"
        );
    }

    // Branches: each of the eight cells with and without a node (no call for a null node); the
    // segment made over the two vectors (x, y of the position, `pos.z` minus and plus the range,
    // 1.0) with the parameter in `f12` (about a half, or 1.0 where the range rounds away; the
    // clamp's other branches follow the same code); the column callee of each cell with the
    // flag byte address of the cell, the query twice, the grid whole as `t1` of cell 0 and the
    // cell address of the others; hits of 0 to 8 per cell (none, one, 64 in all) and the answer:
    // none (false), one (copied) or the nearest to `pos.z` with the ties by the keys of the two
    // objects (each hit with or without an object A, B; keys equal, lower, higher and wrapped);
    // the two quadwords copied to the outputs.
    #[test]
    fn nash_probe_vertical_boundary() {
        run_nash(BASIC);
    }

    // Branches: the grid with a random upper half (the cells and the position addressed by the
    // low words, `t1` of cell 0 whole), the outputs likewise.
    #[test]
    fn nash_probe_vertical_wide_boundary() {
        run_nash(Opts {
            wide: true,
            ..BASIC
        });
    }

    // Branches: the callees changing what the old body reads again: the hint and the first
    // cell's node (after the segment), the node of the next cell (after each call) and
    // `pos.z` (read again when the hits are weighed, so the nearest hit moves).
    #[test]
    fn nash_probe_vertical_callbacks_boundary() {
        run_nash(Opts {
            mask: N_ALL,
            ..BASIC
        });
    }

    // Branches: the callee that unwinds at the segment (call 0) or at a column call (1 to 8):
    // nothing after it runs, the RAM written before stays and the frame is given back.
    #[test]
    fn nash_probe_vertical_unwind_boundary() {
        run_nash(Opts {
            mask: N_ALL,
            unwind: true,
            ..BASIC
        });
    }

    // Everything at once.
    #[test]
    fn nash_probe_vertical_mixed_boundary() {
        run_nash(Opts {
            wide: true,
            mask: N_ALL,
            unwind: true,
        });
    }

    // The fixture reaches what the tests above claim: the answer is both false and true, the
    // hit count is 0, 1 and more, ties are decided by each of the four key paths, every cell's
    // column call is made, and the segment's parameter is both 1.0 and not.
    #[test]
    fn nash_probe_vertical_fixture_reaches_branches() {
        let mut answers = [0u32; 2];
        let mut counts = [0u32; 3];
        let mut paths = [false; 4];
        let mut cells = [false; 8];
        let (mut one, mut other) = (0u32, 0u32);
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            nash_setup(&mut c, seed, BASIC);
            let top = c.g[SP][0] as u32;
            a_nash_probe_vertical(&mut c);
            let hit = (c.g[V0][0] & 1) as usize;
            answers[hit] += 1;
            let calls = get32(&mut c, COUNTER);
            assert!(calls <= 9, "{calls} calls");
            let f12 = get32(&mut c, slot_of(0) + EXTRA);
            if f12 == FpuF32::ONE.0 {
                one += 1;
            } else {
                other += 1;
            }
            let frame = top - NASH_FRAME;
            for k in 1..calls {
                let flag = get32(&mut c, slot_of(k) + REGS);
                cells[(flag - (frame + FLAGS)) as usize] = true;
            }
            let count = get32(&mut c, frame + HIT_COUNT);
            counts[(count as usize).min(2)] += 1;
            assert_eq!(hit == 1, count > 0, "seed {seed}");
            if count == 0 {
                continue;
            }
            let z = FpuF32(get32(&mut c, POS + POS_Z));
            let at = |i: u32| frame + HITS + (i << HIT_SIZE_SHIFT);
            let mut best = 0;
            let mut best_diff = (FpuF32(get32(&mut c, at(0) + HIT_Z)) - z).abs();
            for i in 1..count {
                let diff = (FpuF32(get32(&mut c, at(i) + HIT_Z)) - z).abs();
                if diff.lt(best_diff) {
                    best_diff = diff;
                    best = i;
                } else if diff.eq_s(best_diff) {
                    let cand_a = get32(&mut c, at(i) + HIT_OBJECT_A) != 0;
                    let best_a = get32(&mut c, at(best) + HIT_OBJECT_A) != 0;
                    paths[2 * cand_a as usize + best_a as usize] = true;
                    if prefers(&mut c, at(i), at(best)) {
                        best = i;
                    }
                }
            }
            for w in 0..4 {
                let (p, n) = (
                    get32(&mut c, at(best) + 4 * w),
                    get32(&mut c, at(best) + HIT_NORMAL + 4 * w),
                );
                assert_eq!(get32(&mut c, OUTP + 4 * w), p, "seed {seed} p{w}");
                assert_eq!(get32(&mut c, OUTN + 4 * w), n, "seed {seed} n{w}");
            }
        }
        assert!(answers.iter().all(|&n| n > 0), "answers {answers:?}");
        assert!(counts.iter().all(|&n| n > 0), "counts {counts:?}");
        assert!(paths.iter().all(|&p| p), "paths {paths:?}");
        assert!(cells.iter().all(|&p| p), "cells {cells:?}");
        assert!(one > 0 && other > 0, "f12 {one} {other}");
    }

    // Branches: `this` (any 64-bit value, a pointer or not) comes back whole, and nothing is
    // written (the loops over the member arrays are empty).
    #[test]
    fn ai_fwd_diff_cache_entry_ctor_boundary() {
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            SEEDS,
            &|c, seed| ctor_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: the vtable word written (the old value random), then the destructor called with
    // `this` and `flags` (0, 1, 3, the top bit and random) in the registers, whole; the
    // destructor reads the vtable back through `this`, so the store happens before the call.
    #[test]
    fn boost_v01_boundary() {
        run_boost(BASIC);
    }

    // Branches: `this` and `flags` with random upper halves (the vtable at the low word of
    // `this`, both registers whole to the destructor).
    #[test]
    fn boost_v01_wide_boundary() {
        run_boost(Opts {
            wide: true,
            ..BASIC
        });
    }

    // Branches: the destructor unwinds (call 0): the vtable store stays and the call ends.
    #[test]
    fn boost_v01_unwind_boundary() {
        run_boost(Opts {
            unwind: true,
            ..BASIC
        });
    }
}
