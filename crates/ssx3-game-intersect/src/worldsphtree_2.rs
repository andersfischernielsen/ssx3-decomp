//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-2`): the nash rider's forward-difference cache
//! (`Nash_CreateFwdDiffCache`, `Nash_DestroyFwdDiffCache`), the overlap list walk
//! (`OverlapList_CollideObjects`) and the rail's closest point search
//! (`Rail_FindNearestPoint`, with its value core `rail_find_nearest_point_at` taking the position
//! by value).
//!
//! The nash object, the overlap list's nodes and objects, the query, the rail segment and the
//! intersection info record stay in guest RAM where the register-level code still reads them,
//! through the named offsets below. The allocator, the cache constructor, destructor and filler,
//! the object vtable methods and the volume collision are called by address (`gcall`; `call_ptr`
//! where a whole register or `t0` is handed on), with exactly the registers the old bodies set
//! for them, so the call logs match the old bodies'. A callee that unwinds ends the function at
//! once, writing nothing more.
//!
//! Whole registers: `OverlapList_CollideObjects` hands its query register on as it got it (all 64
//! bits) and tests the `full` flag and the answer of the first vtable method whole; the cache
//! constructor's answer reaches `+0xa4` as a word but goes on to the filler whole. Addresses use
//! only their low words.
//!
//! The rail search is leaf code: the basis matrix times the `(x^3, x^2, x, 1)` vector goes through
//! `VuF32` lane by lane in the old instruction order (`mula`/`madda`/`madd`), the squared length
//! through `adda`/`madda`/`madd` into a `sqrt`, `x`, the clamps and the golden section steps
//! through `FpuF32`. The vectors the old body bounces through its frame are Rust values. Guest
//! reads and stores keep the old order, because the outputs may alias inputs: the basis rows and
//! the segment's parent word are read again after the info record's stores, the unit quadword
//! twice around the first quadword store.
//!
//! Not reproduced on purpose: cycle charges, event delivery on the loop back edges, stack frames
//! and saved registers, the stale argument registers the old bodies leave for callees that do not
//! read them, the evaluations whose results nothing reads (the curve at `x0` and its distance,
//! the distance at `x3`), the VU0 registers, accumulator and `Q`, the FPU leftovers and condition
//! bit, and the `v0` of the void functions. No kernel service is used.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use crate::worldsphtree::box_corners;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{read_hash, with_hash};
use ssx3_game_base::race::{OverlapKind, overlaps};

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `EA_MemAllocNamed(size, name, flags, 0)`.
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `AIFwdDiffCache_ctor(memory)`: the cache object in `memory`; its answer (the cache).
const AI_FWD_DIFF_CACHE_CTOR: u32 = 0x0032_7810;
/// `AIFwdDiffCache_Init(cache, entries)`.
const AI_FWD_DIFF_CACHE_INIT: u32 = 0x0032_7890;
/// `Collide_VolumeObject(query, node, out, room; t0 = mode)`: the contacts it wrote.
const COLLIDE_VOLUME_OBJECT: u32 = 0x0033_4888;

// --- Guest data. -----------------------------------------------------------------------------

/// The allocation name `D_0048E4F8` of the cache, its size, and the entry count it is
/// initialised with; the flags of the destructor call.
const CACHE_NAME: u32 = 0x0048_e4f8;
const CACHE_SIZE: u32 = 0x10;
const CACHE_ENTRIES: u32 = 0x28;
const CACHE_DELETE: u32 = 3;

/// The nash object: the cache pointer (`+0xa4`).
#[cfg(test)]
const NASH_CACHE: u32 = 0xa4;

/// An item: its flags (`+0x08`: `FLAG_BOX` has the node's own box, `FLAG_OBJECT` asks the
/// object), the object (`+0x0c`), and the box minimum (`+0x60`) and maximum (`+0x6c`).
const NODE_FLAGS: u32 = 0x08;
const NODE_OBJECT: u32 = 0x0c;
const NODE_BOX_MIN: u32 = 0x60;
const NODE_BOX_MAX: u32 = 0x6c;
const FLAG_BOX: u32 = 0x20;
const FLAG_OBJECT: u32 = 0x40;

/// An object: its vtable (`+0x0c`); the vtable slots `{ short delta; short; fn }` 44
/// (`hasBoundBox(this)`, `+0x160`) and 45 (`getBoundBox(this)`, `+0x168`; the answer is a
/// `tBoundBox`, read with [`box_corners`]). Both take `this + delta` in `a0` and nothing else.
const OBJ_VTABLE: u32 = 0x0c;
const SLOT_SHOULD_TEST: u32 = 0x160;
const SLOT_BOX: u32 = 0x168;
#[cfg(test)]
const BOX_MAX_BEHIND: u32 = 0x10;

/// The query: its box maximum (`+0x20`) and minimum (`+0x30`).
const QUERY_MAX: u32 = 0x20;
const QUERY_MIN: u32 = 0x30;

/// What a contact is written to per item (0x80 bytes each).
const CONTACT_SHIFT: u32 = 7;

/// `RailSegment`: the basis matrix (`+0x10`, four quadword rows: the cubic, quadratic and linear
/// coefficients and the origin), the parent (`+0x68`; its surface type at `+0x28`), and the
/// bounds (minimum `+0x6c`, maximum `+0x78`).
const SEG_BASIS: u32 = 0x10;
const SEG_PARENT: u32 = 0x68;
const SEG_MIN: u32 = 0x6c;
const SEG_MAX: u32 = 0x78;
const PARENT_SURFACE: u32 = 0x28;

/// The box of the query: minimum (`+0x00`) and maximum (`+0x10`).
const BOX_MIN: u32 = 0x00;
const BOX_MAX: u32 = 0x10;

/// The intersection info record: the closest point and normal, the unit quadwords a reset puts
/// at `+0x20` and `+0x30`, and the scalar fields (named after the C++ record).
const INFO_POS: u32 = 0x00;
const INFO_NORMAL: u32 = 0x10;
const INFO_UNIT_A: u32 = 0x20;
const INFO_UNIT_B: u32 = 0x30;
const INFO_KIND: u32 = 0x44;
const INFO_STYPE: u32 = 0x4c;
const INFO_INST: u32 = 0x50;
const INFO_PATCH: u32 = 0x54;
const INFO_SPLINE: u32 = 0x58;
const INFO_MESH: u32 = 0x5c;
const INFO_RESET_60: u32 = 0x60;
const INFO_SEG: u32 = 0x64;
const INFO_T: u32 = 0x68;
const INFO_ZERO_6C: u32 = 0x6c;
const INFO_ZERO_70: u32 = 0x70;

/// The quadword the reset copies into the info (`0x500000 - 0xee0`, runtime-initialised `.bss`).
const UNIT_QUAD: u32 = 0x004f_f120;

/// The two five-entry tables of the segment ends the search starts from (`x0`, `x3` by the best
/// chord), and the `.sdata` floats at `gp - off`: the golden section split `0.381966`, its
/// complement `0.618034` and the interval tolerance `0.0005`.
const TABLE_X0: u32 = 0x0048_e560;
const TABLE_X3: u32 = 0x0048_e578;
const GP_BASE: u32 = 0x004a_30f0;
const SPLIT_BOTTOM: u32 = 0x2d68;
const SPLIT_TOP: u32 = 0x2d64;
const TOLERANCE: u32 = 0x2d60;

/// Chords of the first pass, the iteration limit of the second.
const CHORDS: i32 = 4;
const MAX_ITERATIONS: u32 = 24;

/// `0.25` (the chord step), `3.0` (the slope's quadratic term).
const QUARTER: FpuF32 = FpuF32(0x3e80_0000);
const THREE: FpuF32 = FpuF32(0x4040_0000);

// --- Helpers. ----------------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A quadword (`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// A VU result as an FPU value (the bits move through `qmfc2` / `cfc2` and `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `a - b` per lane (`vsub`).
fn vsub(a: V4, b: V4) -> V4 {
    std::array::from_fn(|l| a[l] - b[l])
}

/// The length of `d`: the dot product into `sqrt`.
fn length(d: V4) -> FpuF32 {
    fp(VuF32::sqrt(vdot(d, d)))
}

/// A guest call whose argument registers are whole 64-bit words (the old bodies pass some of
/// their own registers on as they got them); its `v0`, all 64 bits. The registers beyond `a`
/// are not set.
fn gcall64(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Nash_DestroyFwdDiffCache. ---------------------------------------------------------------------

/// `void Nash_DestroyFwdDiffCache(this)`: destroy the cache at `+0xa4`, if there is one (the
/// pointer's low word is not zero), and clear the field.
fn nash_destroy_fwd_diff_cache(c: &mut Cpu, this: u32) -> R<()> {
    let cache = read_hash(c, this, |h| h.fwd_diff_cache);
    if cache != 0 {
        ssx3_game_input::inputparse::call_ai_fwd_diff_cache_dtor(c, cache, CACHE_DELETE)?;
    }
    with_hash(c, this, |h| h.fwd_diff_cache = 0);
    Ok(())
}

// --- Nash_CreateFwdDiffCache. ----------------------------------------------------------------------

/// `void Nash_CreateFwdDiffCache(this)`: allocate the cache, construct it, keep its pointer at
/// `+0xa4` and initialise it with its entries. The allocation and the constructor's answers go
/// on whole.
fn nash_create_fwd_diff_cache(c: &mut Cpu, this: u32) -> R<()> {
    let memory = gcall64(
        c,
        EA_MEM_ALLOC_NAMED,
        [CACHE_SIZE as u64, CACHE_NAME as u64, 0, 0],
    )?;
    let cache = gcall64(c, AI_FWD_DIFF_CACHE_CTOR, [memory, 0, 0, 0])?;
    with_hash(c, this, |h| h.fwd_diff_cache = cache as u32);
    gcall64(
        c,
        AI_FWD_DIFF_CACHE_INIT,
        [cache, CACHE_ENTRIES as u64, 0, 0],
    )?;
    Ok(())
}

// --- OverlapList_CollideObjects. -------------------------------------------------------------------

/// The query's box against the box `lo`..`hi` (three floats each): per axis, `lo < query max`,
/// then `query min < hi`, stopping at the first that fails.
fn boxes_overlap(c: &mut Cpu, query: u32, lo: u32, hi: u32) -> bool {
    for axis in 0..3 {
        let o = 4 * axis;
        let (l, qmax) = (
            rdf(c, lo.wrapping_add(o)),
            rdf(c, query.wrapping_add(QUERY_MAX + o)),
        );
        if !l.lt(qmax) {
            return false;
        }
        let (qmin, h) = (
            rdf(c, query.wrapping_add(QUERY_MIN + o)),
            rdf(c, hi.wrapping_add(o)),
        );
        if !qmin.lt(h) {
            return false;
        }
    }
    true
}

/// [`boxes_overlap`] with the item's box held as values (`(min, max)`, an object's `tBoundBox`):
/// the same compares and loads of the query's box, in the same order.
fn corners_overlap(c: &mut Cpu, query: u32, (lo, hi): ([FpuF32; 3], [FpuF32; 3])) -> bool {
    for axis in 0..3usize {
        let o = 4 * axis as u32;
        let qmax = rdf(c, query.wrapping_add(QUERY_MAX + o));
        if !lo[axis].lt(qmax) {
            return false;
        }
        let qmin = rdf(c, query.wrapping_add(QUERY_MIN + o));
        if !qmin.lt(hi[axis]) {
            return false;
        }
    }
    true
}

/// The item's object's vtable method in `slot`, called with the object plus the slot's delta;
/// the object and its vtable are read for this call (an earlier method may have changed them).
/// Its `v0`, all 64 bits.
fn object_method(c: &mut Cpu, node: u32, slot: u32) -> R<u64> {
    let obj = rd32(c, node.wrapping_add(NODE_OBJECT));
    let vt = rd32(c, obj.wrapping_add(OBJ_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let f = rd32(c, vt.wrapping_add(slot).wrapping_add(4));
    gcall64(c, f, [sx(obj.wrapping_add(delta)), 0, 0, 0])
}

/// `int OverlapList_CollideObjects(list, query, buf, cap, full)`: collide every item of the list
/// whose broad-phase box overlaps the query's box, each into `buf` (0x80 bytes per contact
/// written so far) with `cap` minus the contacts written as the room; answers the number of
/// contacts written. An item with `FLAG_BOX` uses its own box, one with `FLAG_OBJECT` asks its
/// object (a zero answer skips the item) for the box. `full` selects the mode (2, else 1) of the
/// collision.
fn overlap_list_collide_objects(
    c: &mut Cpu,
    list: u32,
    query: u64,
    buf: u32,
    cap: u32,
    full: u64,
) -> R<u32> {
    let mode: u64 = if full != 0 { 2 } else { 1 };
    let q = query as u32;
    let mut written = 0u32;
    for node in overlaps(
        c,
        list,
        OverlapKind::Instances,
        "OverlapList_CollideObjects",
    )? {
        let flags = rd32(c, node.wrapping_add(NODE_FLAGS));
        let overlaps = if flags & FLAG_BOX != 0 {
            boxes_overlap(
                c,
                q,
                node.wrapping_add(NODE_BOX_MIN),
                node.wrapping_add(NODE_BOX_MAX),
            )
        } else if flags & FLAG_OBJECT != 0 {
            if object_method(c, node, SLOT_SHOULD_TEST)? == 0 {
                false
            } else {
                let bx = object_method(c, node, SLOT_BOX)? as u32;
                let corners = box_corners(c, bx);
                corners_overlap(c, q, corners)
            }
        } else {
            false
        };
        if overlaps {
            c.g[A0][0] = query;
            c.g[A1][0] = sx(node);
            c.g[A2][0] = sx(buf.wrapping_add(written << CONTACT_SHIFT));
            c.g[A3][0] = sx(cap.wrapping_sub(written));
            c.g[T0][0] = mode;
            call_ptr(c, COLLIDE_VOLUME_OBJECT, JOB_RA)?;
            written = written.wrapping_add(c.g[V0][0] as u32);
        }
    }
    Ok(written)
}

// --- Rail_FindNearestPoint. ------------------------------------------------------------------------

/// The basis matrix: four quadword rows at `mat`.
fn basis(c: &mut Cpu, mat: u32) -> [V4; 4] {
    [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(0x10)),
        rdq(c, mat.wrapping_add(0x20)),
        rdq(c, mat.wrapping_add(0x30)),
    ]
}

/// The matrix times the vector `v`: `mula` of row 0 by `v.x`, `madda` of rows 1 and 2 by `v.y` and
/// `v.z`, `madd` of row 3 by `v.w`, per lane.
fn mat_vec(rows: &[V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// The curve at `x`: the matrix times `(x^3, x^2, x, 1)`, the powers made on the FPU.
fn curve(rows: &[V4; 4], x: FpuF32) -> V4 {
    let x2 = x * x;
    let x3 = x * x2;
    mat_vec(rows, [VuF32(x3.0), VuF32(x2.0), VuF32(x.0), VuF32::ONE])
}

/// `void Rail_FindNearestPoint(seg, box, pos*, hit*, dist*, info*)`: [`rail_find_nearest_point_at`]
/// with the position read from `pos_at` (one quadword load, as the old body's).
fn rail_find_nearest_point(
    c: &mut Cpu,
    seg: u32,
    query: u32,
    pos_at: u32,
    hit: u32,
    dist: u32,
    info: u32,
) {
    let pos = rdq(c, pos_at);
    rail_find_nearest_point_at(c, seg, query, pos, hit, dist, info);
}

/// The value core of `Rail_FindNearestPoint` (0x335128), the position `pos` by value: the point
/// of the rail segment's cubic closest to `pos`, if the query's box meets the segment's bounds.
/// The first pass picks the chord (of four, from the curve's samples) closest to the position;
/// the second is a golden section search for the closest point on its `x` interval. A closer
/// point than `*dist` (or any, if `*hit` is zero) is recorded: `*hit`, `*dist`, the info's point,
/// normal (the normalised slope), surface type, segment and parameter.
pub fn rail_find_nearest_point_at(
    c: &mut Cpu,
    seg: u32,
    query: u32,
    pos: V4,
    hit: u32,
    dist: u32,
    info: u32,
) {
    let (qmax, qmin) = (query.wrapping_add(BOX_MAX), query.wrapping_add(BOX_MIN));
    let (smin, smax) = (seg.wrapping_add(SEG_MIN), seg.wrapping_add(SEG_MAX));
    for axis in 0..3 {
        let o = 4 * axis;
        let (below, above) = (
            rdf(c, qmax.wrapping_add(o)).lt(rdf(c, smin.wrapping_add(o))),
            rdf(c, smax.wrapping_add(o)).lt(rdf(c, qmin.wrapping_add(o))),
        );
        if below || above {
            return;
        }
    }

    let mat = seg.wrapping_add(SEG_BASIS);
    let rows = basis(c, mat);

    // The chord of the curve's samples closest to the position.
    let mut last = curve(&rows, FpuF32::ZERO);
    let mut best = length(vsub(pos, last));
    let mut chord_at = 0u32;
    for i in 1..=CHORDS {
        let next = curve(&rows, FpuF32::from_i32(i) * QUARTER);
        let chord = vsub(next, last);
        let to = vsub(pos, last);
        let frac = fp(vdot(to, chord)).div(fp(vdot(chord, chord)));
        let t = if FpuF32::ZERO.le(frac) {
            frac.min(FpuF32::ONE)
        } else {
            FpuF32::ZERO
        };
        let along = VuF32(t.0);
        let proj: V4 = std::array::from_fn(|l| last[l] + chord[l] * along);
        let d = length(vsub(pos, proj));
        if d.lt(best) {
            best = d;
            chord_at = i as u32;
        }
        last = next;
    }

    // Golden section search on that chord's interval.
    let gp = |off: u32| GP_BASE.wrapping_sub(off);
    let bottom = rdf(c, gp(SPLIT_BOTTOM));
    let top = rdf(c, gp(SPLIT_TOP));
    let tolerance = rdf(c, gp(TOLERANCE));
    let mut x0 = rdf(c, TABLE_X0.wrapping_add(4 * chord_at));
    let mut x3 = rdf(c, TABLE_X3.wrapping_add(4 * chord_at));
    let span = x3 - x0;
    let mut x1 = x0 + span * bottom;
    let mut x2 = x0 + span * top;
    let mut d1 = length(vsub(curve(&rows, x1), pos));
    let mut d2 = length(vsub(curve(&rows, x2), pos));
    last = curve(&rows, x3);
    let mut last_d = d2;
    let mut last_t = x2;
    let mut iteration = 0;
    while iteration < MAX_ITERATIONS && !(x3 - x0).abs().le(tolerance) {
        if d2.lt(d1) {
            x0 = x1;
            let a = x3 * bottom;
            x1 = x2;
            let b = x1 * top;
            d1 = d2;
            x2 = b + a;
            last = curve(&rows, x2);
            d2 = length(vsub(last, pos));
            last_t = x2;
            last_d = d2;
        } else {
            x3 = x2;
            let a = x0 * bottom;
            x2 = x1;
            let b = x2 * top;
            d2 = d1;
            x1 = b + a;
            last = curve(&rows, x1);
            d1 = length(vsub(last, pos));
            last_t = x1;
            last_d = d1;
        }
        iteration += 1;
    }

    if rd32(c, hit) != 0 && !last_d.lt(rdf(c, dist)) {
        return;
    }
    wr32(c, hit, 1);
    wrf(c, dist, last_d);
    wr32(c, info.wrapping_add(INFO_KIND), 2);
    wr32(c, info.wrapping_add(INFO_PATCH), 0);
    wr32(c, info.wrapping_add(INFO_INST), 0);
    wr32(c, info.wrapping_add(INFO_SPLINE), 0);
    wr32(c, info.wrapping_add(INFO_MESH), u32::MAX);
    wr32(c, info.wrapping_add(INFO_RESET_60), u32::MAX);
    wr32(c, info.wrapping_add(INFO_SEG), u32::MAX);
    wr32(c, info.wrapping_add(INFO_STYPE), u32::MAX);
    let unit = c.bus.read128(UNIT_QUAD);
    c.bus.write128(info.wrapping_add(INFO_UNIT_A), unit);
    let unit = c.bus.read128(UNIT_QUAD);
    wrq(c, info.wrapping_add(INFO_POS), last);
    c.bus.write128(info.wrapping_add(INFO_UNIT_B), unit);
    wr32(c, info.wrapping_add(INFO_T), 0);
    wr32(c, info.wrapping_add(INFO_ZERO_6C), 0);
    wr32(c, info.wrapping_add(INFO_ZERO_70), 0);

    // The slope at `last_t` (`(3t^2, 2t, 1, 0)` through the matrix, which is read again: the
    // info may overlap it), normalised.
    let slope = [
        VuF32((last_t * (last_t * THREE)).0),
        VuF32((last_t + last_t).0),
        VuF32::ONE,
        VuF32::ZERO,
    ];
    let rows = basis(c, mat);
    let p = mat_vec(&rows, slope);
    let q = VuF32::rsqrt(VuF32::ONE, vdot(p, p));
    wrq(c, info.wrapping_add(INFO_NORMAL), p.map(|x| x * q));

    let parent = rd32(c, seg.wrapping_add(SEG_PARENT));
    let surface = rd32(c, parent.wrapping_add(PARENT_SURFACE));
    wr32(c, info.wrapping_add(INFO_INST), 0);
    wr32(c, info.wrapping_add(INFO_STYPE), surface);
    wr32(c, info.wrapping_add(INFO_MESH), u32::MAX);
    let parent = rd32(c, seg.wrapping_add(SEG_PARENT));
    wrf(c, info.wrapping_add(INFO_T), last_t);
    wr32(c, info.wrapping_add(INFO_SPLINE), parent);
    wr32(c, info.wrapping_add(INFO_SEG), u32::MAX);
    wr32(c, info.wrapping_add(INFO_PATCH), 0);
}

// --- Adapters. ---------------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As `done`, for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_nash_destroy_fwd_diff_cache(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = nash_destroy_fwd_diff_cache(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_nash_create_fwd_diff_cache(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = nash_create_fwd_diff_cache(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_overlap_list_collide_objects(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        overlap_list_collide_objects(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3), arg64(c, 4));
    done(c, ra, r);
}

fn a_rail_find_nearest_point(c: &mut Cpu) {
    rail_find_nearest_point(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// Nash_CreateFwdDiffCache called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_nash_create_fwd_diff_cache(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00334800;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_nash_create_fwd_diff_cache)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = nash_create_fwd_diff_cache(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Nash_DestroyFwdDiffCache called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_nash_destroy_fwd_diff_cache(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00334850;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_nash_destroy_fwd_diff_cache)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = nash_destroy_fwd_diff_cache(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0033_4458,
        a_overlap_list_collide_objects,
        "OverlapList_CollideObjects",
    ),
    (
        0x0033_4800,
        a_nash_create_fwd_diff_cache,
        "Nash_CreateFwdDiffCache",
    ),
    (
        0x0033_4850,
        a_nash_destroy_fwd_diff_cache,
        "Nash_DestroyFwdDiffCache",
    ),
    (
        0x0033_5128,
        a_rail_find_nearest_point,
        "Rail_FindNearestPoint",
    ),
];

// --- Tests. --------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image, fill, hold_live};
    use ssx3_game_base::obj_node::BoundBox;
    use ssx3_game_base::race::OverlapList;

    const SEEDS: u32 = 300;
    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x81b0;
    const MAGIC: u32 = 0x5e0a_001b;
    const SALT: u64 = MAGIC as u64;

    // Fake bookkeeping (scratch `DATA + 0x10000..0x40000`): the journal count and the per-kind
    // call counters, the scripts (answers and effects, 16 entries each), the allocation answers
    // (`ANS`: the allocator, the constructor, and whether the destructor changes the field), the
    // list with its nodes, objects, vtables and boxes, and the journal of the calls the fakes got.
    const CNT: u32 = DATA + 0x1_0000;
    const CNT_COLLIDE: u32 = DATA + 0x1_0004;
    const CNT_TEST: u32 = DATA + 0x1_0008;
    const CNT_BOX: u32 = DATA + 0x1_000c;
    const RESULT: u32 = DATA + 0x1_0020;
    const ANS: u32 = DATA + 0x1_0030;
    const COLLIDE_ANS: u32 = DATA + 0x1_0100;
    const TEST_ANS: u32 = DATA + 0x1_0300;
    const TEST_MUT: u32 = DATA + 0x1_0400;
    const BOX_ANS: u32 = DATA + 0x1_0500;
    const LIST: u32 = DATA + 0x1_8000;
    const QUERY: u32 = DATA + 0x1_1100;
    const VT_A: u32 = DATA + 0x1_1400;
    const VT_B: u32 = DATA + 0x1_1600;
    const OBJ_A: u32 = DATA + 0x1_1800;
    const OBJ_B: u32 = DATA + 0x1_1900;
    const NODES: u32 = DATA + 0x1_2000;
    const BOXES: u32 = DATA + 0x1_3000;
    const BUF: u32 = DATA + 0x1_4000;
    const SELF: u32 = DATA + 0x1_5000;
    const RAIL: u32 = DATA + 0x2_0000;
    const SEG: u32 = RAIL + 0x100;
    const RBOX: u32 = RAIL + 0x300;
    const POS: u32 = RAIL + 0x340;
    const HIT: u32 = RAIL + 0x380;
    const DIST: u32 = RAIL + 0x384;
    const INFO: u32 = RAIL + 0x400;
    const PARENT: u32 = RAIL + 0x500;
    const JOURNAL: u32 = DATA + 0x3_0000;

    /// The vtable targets of slots 44 and 45: `cFlexBridgeNode::hasBoundBox` (returns 1) and
    /// `::getBoundBox` (returns `this + 0x90`); neither reads an argument register but `a0`.
    const SHOULD_TEST_FN: u32 = 0x0036_1568;
    const BOX_FN: u32 = 0x0036_1570;

    fn put_f(c: &mut Cpu, a: u32, x: f32) {
        c.bus.write32(a, x.to_bits());
    }

    fn put_v3(c: &mut Cpu, a: u32, v: [f32; 3]) {
        for (i, x) in v.into_iter().enumerate() {
            put_f(c, a + 4 * i as u32, x);
        }
    }

    fn put_v(c: &mut Cpu, a: u32, v: [f32; 4]) {
        for (i, x) in v.into_iter().enumerate() {
            put_f(c, a + 4 * i as u32, x);
        }
    }

    fn rnd(r: &mut Rng, lo: f32, hi: f32) -> f32 {
        lo + (r.next_u32() % 10_000) as f32 / 10_000.0 * (hi - lo)
    }

    fn word64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    // The upper half of a register word: random on one seed in four (a word the old body only
    // uses as an address, a `lw` result or an `addu` operand has no upper half to carry), else 0.
    fn high(r: &mut Rng) -> u64 {
        if r.next_u32() % 4 == 0 {
            (r.next_u32() as u64) << 32
        } else {
            0
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ------------------------

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // The next index of a script (16 entries) from its counter cell.
    fn next(c: &mut Cpu, cell: u32) -> u32 {
        let n = c.bus.read32(cell);
        c.bus.write32(cell, n.wrapping_add(1));
        n % 16
    }

    // One journal record (128 bytes): the fake's id and the argument registers its real callee
    // reads (the first `a` of `a0`..`a3`, the first `t` of `t0`..`t3`, whole 64 bits; the others
    // are not recorded: a stale register the callee never reads may differ). The two sides must
    // write the same record.
    fn journal(c: &mut Cpu, id: u64, a: usize, t: usize) {
        let n = c.bus.read32(CNT);
        c.bus.write32(CNT, n.wrapping_add(1));
        let at = JOURNAL + 0x80 * (n % 256);
        c.bus.write64(at, id);
        for i in 0..8 {
            let (reg, read) = if i < 4 {
                (A0 + i, i < a)
            } else {
                (T0 + i - 4, i - 4 < t)
            };
            let v = if read { c.g[reg][0] } else { 0 };
            c.bus.write64(at + 8 + 8 * i as u32, v);
        }
    }

    // The allocator (reads `a0`..`a3`): a scripted whole `v0`.
    fn body_alloc(c: &mut Cpu) {
        journal(c, 4, 4, 0);
        let v = c.bus.read64(ANS);
        answer(c, v)
    }

    // The cache constructor (reads `a0`): a scripted whole `v0`.
    fn body_ctor(c: &mut Cpu) {
        journal(c, 5, 1, 0);
        let v = c.bus.read64(ANS + 8);
        answer(c, v)
    }

    // The cache filler (reads `a0`, `a1`).
    fn body_fill(c: &mut Cpu) {
        journal(c, 6, 2, 0);
        answer(c, 0x55)
    }

    // The cache destructor (reads `a0`, `a1`): it may write the field the caller clears after.
    fn body_dtor(c: &mut Cpu) {
        journal(c, 7, 2, 0);
        if c.bus.read32(ANS + 0x10) != 0 {
            c.bus.write32(SELF + NASH_CACHE, 0x7777_7777);
        }
        answer(c, 0x66)
    }

    // The volume collision (reads `a0`..`a3`, `t0`): a scripted whole `v0`.
    fn body_collide(c: &mut Cpu) {
        journal(c, 1, 4, 1);
        let n = next(c, CNT_COLLIDE);
        let v = c.bus.read64(COLLIDE_ANS + 8 * n);
        answer(c, v)
    }

    // The object's `hasBoundBox` (the real body reads no register, the journal keeps `a0`: the
    // `this + delta` the old body computed): a scripted whole `v0`, and effects for the re-read
    // checks: object A's vtable becomes `VT_B`, every item's object becomes `OBJ_B`.
    fn body_should_test(c: &mut Cpu) {
        journal(c, 2, 1, 0);
        let n = next(c, CNT_TEST);
        let mode = c.bus.read32(TEST_MUT + 4 * n);
        if mode & 1 != 0 {
            c.bus.write32(OBJ_A + OBJ_VTABLE, VT_B);
        }
        if mode & 2 != 0 {
            for k in 0..16 {
                c.bus.write32(NODES + 0x100 * k + NODE_OBJECT, OBJ_B);
            }
        }
        let v = c.bus.read64(TEST_ANS + 8 * n);
        answer(c, v)
    }

    // The object's `getBoundBox` (the real body reads `a0` only): a scripted box pointer, whole
    // `v0`.
    fn body_box(c: &mut Cpu) {
        journal(c, 3, 1, 0);
        let n = next(c, CNT_BOX);
        let v = c.bus.read64(BOX_ANS + 8 * n);
        answer(c, v)
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name));
                    }
                    $body(c)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_alloc body_alloc s10 OVERRIDE_00317D70 f_00317d70__generated;
        fake_ctor body_ctor s10 OVERRIDE_00327810 f_00327810__generated;
        fake_dtor body_dtor s10 OVERRIDE_00327828 f_00327828__generated;
        fake_fill body_fill s10 OVERRIDE_00327890 f_00327890__generated;
        fake_collide body_collide s11 OVERRIDE_00334888 f_00334888__generated;
        fake_should_test body_should_test s12 OVERRIDE_00361568 f_00361568__generated;
        fake_box body_box s12 OVERRIDE_00361570 f_00361570__generated;
    }

    // A scrambled machine at `entry` (the game image for the `.sdata` floats and the tables), the
    // fakes armed, the counters cleared, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
                c.pc = entry;
                elf_image(c);
                arm(c);
                for cell in [CNT, CNT_COLLIDE, CNT_TEST, CNT_BOX] {
                    c.bus.write32(cell, 0);
                }
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The result goes to RAM (the oracle compares RAM, not registers): all of `v0`.
    macro_rules! wrapped_v0 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    wrapped_v0!(new_overlap, a_overlap_list_collide_objects);

    // --- Nash_DestroyFwdDiffCache. -------------------------------------------------------------------

    // The cache pointer: none, small, with the top bit, all ones, the object itself or random; the
    // destructor (when called) rewrites the field half the time. `a0` carries a random high word.
    #[test]
    fn destroy_fwd_diff_cache() {
        run(a_nash_destroy_fwd_diff_cache, 0x0033_4850, &|c, r| {
            fill(c, r, SELF, 0x80);
            let junk = r.next_u32();
            let cache = pick(r, &[0, 0, 1, 0x8000_0000, 0xffff_ffff, SELF, junk]);
            c.bus.write32(SELF + NASH_CACHE, cache);
            c.bus.write32(ANS + 0x10, r.next_u32() % 2);
            c.g[A0][0] = SELF as u64 | high(r);
        });
    }

    // --- Nash_CreateFwdDiffCache. --------------------------------------------------------------------

    // The allocator's and the constructor's answers are whole random words (the constructor's low
    // word reaches the field, both go on whole to the next call), sometimes canonical addresses.
    #[test]
    fn create_fwd_diff_cache() {
        run(a_nash_create_fwd_diff_cache, 0x0033_4800, &|c, r| {
            fill(c, r, SELF, 0x80);
            let (alloc, ctor) = (word64(r), word64(r));
            let canonical = sx(r.next_u32());
            c.bus.write64(ANS, pick(r, &[alloc, canonical]));
            c.bus.write64(ANS + 8, pick(r, &[ctor, canonical ^ 0x10]));
            c.g[A0][0] = SELF as u64 | high(r);
        });
    }

    // --- OverlapList_CollideObjects. -----------------------------------------------------------------

    // A box's floats: `lo < query max (1.0)` and `query min (-1.0) < hi` on every axis, except the
    // compare `fail` (0..6: x lo, x hi, y lo, y hi, z lo, z hi), which fails by a tie or by far.
    fn box_floats(r: &mut Rng, fail: Option<usize>) -> ([f32; 3], [f32; 3]) {
        let mut lo = [0f32; 3];
        let mut hi = [0f32; 3];
        for (l, h) in lo.iter_mut().zip(hi.iter_mut()) {
            *l = rnd(r, -3.0, 0.9);
            *h = rnd(r, -0.9, 3.0);
        }
        if let Some(k) = fail {
            let axis = k / 2;
            if k % 2 == 0 {
                lo[axis] = pick(r, &[1.0, 2.0, 5.0]);
            } else {
                hi[axis] = pick(r, &[-1.0, -2.0, -5.0]);
            }
        }
        (lo, hi)
    }

    // Sixteen items of random flags (the box path, the object path, both, neither, other bits), two
    // objects with their own vtables (random method deltas, some negative: the object plus delta is
    // the callee's `a0`), boxes of the items and of the object answers that overlap the query or
    // fail one of the six compares. The scripts: whole answers (zero, small, negative, junk high
    // words; the box pointers with high words), and the effects (the object and vtable switches)
    // the old body must read again. `full` and the registers carry high words.
    #[test]
    fn overlap_list_collide_objects() {
        run(new_overlap, 0x0033_4458, &|c, r| {
            fill(c, r, LIST, 0x2c0);
            fill(c, r, QUERY, 0x40);
            fill(c, r, NODES, 0x400);
            fill(c, r, BOXES, 0x80);
            for (obj, vt) in [(OBJ_A, VT_A), (OBJ_B, VT_B)] {
                c.bus.write32(obj + OBJ_VTABLE, vt);
                for (slot, f) in [(SLOT_SHOULD_TEST, SHOULD_TEST_FN), (SLOT_BOX, BOX_FN)] {
                    let delta = pick(r, &[0i32, 8, -8, 0x40, -0x40, -0x7ff0]);
                    c.bus.write16(vt + slot, delta as u16);
                    c.bus.write32(vt + slot + 4, f);
                }
            }
            for k in 0..16u32 {
                let node = NODES + 0x100 * k;
                let flags = pick(
                    r,
                    &[
                        0x20,
                        0x20,
                        0x40,
                        0x40,
                        0x60,
                        0,
                        0x01,
                        0x80,
                        0x21,
                        0xffff_ffff,
                        0x41,
                    ],
                );
                c.bus.write32(node + NODE_FLAGS, flags);
                c.bus.write32(node + NODE_OBJECT, pick(r, &[OBJ_A, OBJ_B]));
                let fail = if r.next_u32() % 2 == 0 {
                    None
                } else {
                    Some(r.next_u32() as usize % 6)
                };
                let (lo, hi) = box_floats(r, fail);
                put_v3(c, node + NODE_BOX_MIN, lo);
                put_v3(c, node + NODE_BOX_MAX, hi);
                c.object::<OverlapList>(LIST).instances[k as usize] = node;

                let fail = if r.next_u32() % 2 == 0 {
                    None
                } else {
                    Some(r.next_u32() as usize % 6)
                };
                let (lo, hi) = box_floats(r, fail);
                let bx = BOXES + 0x20 * k;
                put_v3(c, bx, lo);
                put_v3(c, bx + BOX_MAX_BEHIND, hi);
                c.bus.write64(BOX_ANS + 8 * k, bx as u64 | high(r));

                let junk = word64(r);
                let ans = pick(
                    r,
                    &[
                        0u64,
                        1,
                        1,
                        2,
                        3,
                        5,
                        0xffff_ffff,
                        0x1_0000_0003,
                        0x8000_0000,
                        junk,
                    ],
                );
                c.bus.write64(COLLIDE_ANS + 8 * k, ans);
                let junk = word64(r);
                let ans = pick(r, &[0u64, 1, 1, 2, 0x1_0000_0000, 0x1_0000_0001, junk]);
                c.bus.write64(TEST_ANS + 8 * k, ans);
                let mode = pick(r, &[0u32, 0, 0, 0, 1, 2, 3]);
                c.bus.write32(TEST_MUT + 4 * k, mode);
            }
            let count = if r.next_u32() % 8 == 0 {
                0
            } else {
                2 + r.next_u32() % 15
            };
            c.object::<OverlapList>(LIST).instance_count = count;
            put_v3(c, QUERY + QUERY_MAX, [1.0; 3]);
            put_v3(c, QUERY + QUERY_MIN, [-1.0; 3]);

            let cap = pick(r, &[0u32, 1, 3, 16, 100, 0xffff_ffff, 0x8000_0000]);
            let full = pick(r, &[0u64, 1, 2, 1 << 32, u64::MAX, 0x8000_0000]);
            c.g[A0][0] = LIST as u64 | high(r);
            c.g[A1][0] = QUERY as u64 | high(r);
            c.g[A2][0] = BUF as u64 | high(r);
            c.g[A3][0] = cap as u64 | high(r);
            c.g[T0][0] = full;
            // Half the seeds: the boxes the objects answer are typed (`tBoundBox`, as the
            // modifiers' constructors adopt them).
            if r.next_u32() % 2 == 0 {
                for k in 0..16u32 {
                    hold_live::<BoundBox>(c, BOXES + 0x20 * k);
                }
            }
        });
    }

    // --- Rail_FindNearestPoint. ----------------------------------------------------------------------

    // A cubic of random rows (one seed in eight edge-case floats) with bounds of +-4 and a box that
    // overlaps them, misses by one of the six compares, or touches (a tie: no reject); a random
    // position; `hit` zero, set or random with `dist` random, huge or zero (the record commits or
    // not); a random unit quadword (or the zero `.bss`); the golden section constants and the
    // tables sometimes changed (zero iterations, all 24 iterations, intervals that are reversed or
    // empty); the info record separate, overlapping the matrix (`seg + 0x10`, `seg - 0x10`, `seg`)
    // or holding `hit` and `dist`. The pointers carry high words.
    #[test]
    fn rail_find_nearest_point() {
        run(a_rail_find_nearest_point, 0x0033_5128, &rail_fixture);
    }

    /// The typed side of the value core's boundary: the position read here (a quadword, as the
    /// entry reads it) and handed to `rail_find_nearest_point_at` by value.
    fn core_rail_find_nearest_point(c: &mut Cpu) {
        let pos = rdq(c, arg(c, 2));
        let (seg, query) = (arg(c, 0), arg(c, 1));
        let (hit, dist, info) = (arg(c, 3), arg(c, 4), arg(c, 5));
        rail_find_nearest_point_at(c, seg, query, pos, hit, dist, info);
        ret(c);
    }

    #[test]
    fn rail_find_nearest_point_at_boundary() {
        run(core_rail_find_nearest_point, 0x0033_5128, &rail_fixture);
    }

    fn rail_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, RAIL, 0x200);
        let odd = r.next_u32() % 8 == 0;
        for row in 0..4u32 {
            let at = SEG + SEG_BASIS + 0x10 * row;
            if odd {
                for lane in 0..4 {
                    let bits = r.edge_f32();
                    c.bus.write32(at + 4 * lane, bits);
                }
            } else {
                let w = if row == 3 { 1.0 } else { 0.0 };
                let v = [rnd(r, -3.0, 3.0), rnd(r, -3.0, 3.0), rnd(r, -3.0, 3.0), w];
                put_v(c, at, v);
            }
        }
        put_v3(c, SEG + SEG_MIN, [-4.0; 3]);
        put_v3(c, SEG + SEG_MAX, [4.0; 3]);
        c.bus.write32(SEG + SEG_PARENT, PARENT);

        let mut bmin = [rnd(r, -3.0, 1.0), rnd(r, -3.0, 1.0), rnd(r, -3.0, 1.0)];
        let mut bmax = [
            bmin[0] + rnd(r, 0.0, 3.0),
            bmin[1] + rnd(r, 0.0, 3.0),
            bmin[2] + rnd(r, 0.0, 3.0),
        ];
        let case = r.next_u32() % 16;
        match case {
            0..=5 => {
                let axis = case as usize / 2;
                let by = rnd(r, 0.1, 1.0);
                if case % 2 == 0 {
                    bmax[axis] = -4.0 - by;
                } else {
                    bmin[axis] = 4.0 + by;
                }
            }
            6 => bmax[r.next_u32() as usize % 3] = -4.0,
            7 => bmin[r.next_u32() as usize % 3] = 4.0,
            _ => {}
        }
        put_v3(c, RBOX + BOX_MIN, bmin);
        put_v3(c, RBOX + BOX_MAX, bmax);
        put_v(
            c,
            POS,
            [rnd(r, -3.0, 3.0), rnd(r, -3.0, 3.0), rnd(r, -3.0, 3.0), 1.0],
        );
        if r.next_u32() % 4 != 0 {
            let unit = [rnd(r, -2.0, 2.0), rnd(r, -2.0, 2.0), rnd(r, -2.0, 2.0), 1.0];
            put_v(c, UNIT_QUAD, unit);
        }

        match r.next_u32() % 8 {
            0 => c.bus.write32(GP_BASE.wrapping_sub(TOLERANCE), 0x7149_f2ca),
            1 => c.bus.write32(GP_BASE.wrapping_sub(TOLERANCE), 0),
            2 => {
                let (a, b) = (rnd(r, 0.1, 0.9), rnd(r, 0.1, 0.9));
                put_f(c, GP_BASE.wrapping_sub(SPLIT_BOTTOM), a);
                put_f(c, GP_BASE.wrapping_sub(SPLIT_TOP), b);
            }
            3 => {
                for i in 0..5 {
                    put_f(c, TABLE_X0 + 4 * i, rnd(r, 0.0, 0.5));
                    put_f(c, TABLE_X3 + 4 * i, rnd(r, 0.5, 1.0));
                }
            }
            4 => {
                for i in 0..5 {
                    put_f(c, TABLE_X0 + 4 * i, rnd(r, 0.0, 1.0));
                    put_f(c, TABLE_X3 + 4 * i, rnd(r, 0.0, 1.0));
                }
            }
            _ => {}
        }

        let (mut hit, mut dist, mut info) = (HIT, DIST, INFO);
        match r.next_u32() % 8 {
            4 => info = SEG + SEG_BASIS,
            5 => info = SEG - SEG_BASIS,
            6 => info = SEG,
            7 => {
                hit = INFO + INFO_KIND;
                dist = INFO + INFO_PATCH;
            }
            _ => {}
        }
        let hit_value = pick(r, &[0u32, 0, 1, 7, 0x8000_0000]);
        c.bus.write32(hit, hit_value);
        let (near, far) = (rnd(r, 0.0, 10.0), rnd(r, 0.0, 10.0));
        let dist_value = pick(r, &[1000.0f32, 0.0, -1.0, near, far]);
        put_f(c, dist, dist_value);

        c.g[A0][0] = SEG as u64 | high(r);
        c.g[A1][0] = RBOX as u64 | high(r);
        c.g[A2][0] = POS as u64 | high(r);
        c.g[A3][0] = hit as u64 | high(r);
        c.g[T0][0] = dist as u64 | high(r);
        c.g[T1][0] = info as u64 | high(r);
    }
}
