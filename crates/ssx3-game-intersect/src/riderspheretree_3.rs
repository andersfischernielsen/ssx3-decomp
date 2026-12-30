//! `riderspheretree`: native sphere tree queries, the segment volume and the hull volume
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-intersect-riderspheretree-3`): the
//! tree against a box, a triangle and another tree, the descending key/value shell sort, the
//! `CollSegment` constructor, box overlap test, transform reset, triangle test and box clip, and
//! the `CollHull` constructor, destructor, diameter and two-sided triangle test.
//!
//! The trees, leaves, volumes and hit records keep their guest layout (register-level code still
//! reads them) through the named offsets below. The calls the old bodies make stay `gcall`s by
//! address (the leaf offset computation, the tree node walks, the child sort, the triangle
//! intersection, the rider sphere tree constructor, destructor, bounds and triangle test, and the
//! delete) with every register those callees read: `a0`..`a3`, and `t0`..`t3` and `f12` where the
//! callee takes them, as whole 64-bit words where the old bodies pass their own registers on.
//!
//! Register widths follow the old bodies: pointers used as addresses are their low words, but
//! the values the old bodies compare or pass on whole keep all 64 bits (the callees' answers, the
//! hull flag compared unsigned against one, the shell sort count compared signed, the tree
//! pointer the hull hands the rider sphere tree sign-extended).
//!
//! The float work is the old bodies' own: the FPU (`FpuF32`: compares through the PS2 total
//! order, `div`, `abs`) for the segment's slab clip and its box overlap, and the VU0 lane
//! functions (`VuF32`) for the dot products (`vmul`, then `adda`/`madda`/`madd` with `vf6.x = 1`),
//! the point along the segment, the box centre, the square root and the normalisation.
//!
//! Not reproduced on purpose: cycle charges, the saved `ra` and callee-saved registers and the
//! stack temporaries of the old bodies (a callee that reads the stack arguments or fills a buffer
//! gets guest memory lent below `sp`, `scratch::lend`, only as much as it reads), the leftover values in `v0`/`v1`/`at`/`t*`
//! and the float registers (`f0`..`f8`) and the VU0 registers (ACC, Q, `vf3`..`vf6`), the stale
//! `t3` of the tree node call of `SphereTree_CollideSphereTree` and the stale `a2`/`a3` of the
//! child sort call (neither callee reads them), the store order inside the box clip's two hit
//! records (their word stores are to distinct addresses), the `v0` of `CollHull_dtor`, and the
//! shell sort running off its gap table for a count above `i32::MAX` (the typed body halts the
//! machine with a message there).

use crate::abi::ret;
use crate::call::Unwound;
use crate::ps2f::{FpuF32, VuF32};
use crate::riderspheretree::vu0_triangle_intersect_value;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::read_sphere_tree;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ---------------------------------------------------

/// `SphereTree_ComputeOffset(leaf)`: reads only `a0`.
const COMPUTE_OFFSET: u32 = 0x0032_df28;
/// `SphereTree_CollideAABBNode(tree, a1, a2, box, t0 = 0, t1 = 0, t2 = a3, t3 = t0)`.
const COLLIDE_AABB_NODE: u32 = 0x0032_d028;
/// `SphereTree_CollideTriangleNode(tree, a1, a2, a3, t0, box, 0, 0)` with two stack words.
const COLLIDE_TRIANGLE_NODE: u32 = 0x0032_d470;
/// `SphereTree_CollideTreeNode(tree, other, box, 0, t0 = 0, t1 = a2, t2 = a3)`.
const COLLIDE_TREE_NODE: u32 = 0x0032_cbf8;
/// `SphereTree_SortChildOrder(tree, quad)`: reads only `a0` and `a1`.
const SORT_CHILD_ORDER: u32 = 0x0032_db40;
/// `VU0_TriangleIntersect(a0..a3, t0..t3, f12 = tolerance)`.
const TRIANGLE_INTERSECT: u32 = 0x0032_b6a8;
/// `RiderSphereTree_ctor(tree)`, `RiderSphereTree_dtor(tree, flags)`,
/// `RiderSphereTree_GetBounds(tree, min, max)` and
/// `RiderSphereTree_CollideTriangle2(tree, a1, a2, a3, t0, out, t2)`.
const RIDER_TREE_CTOR: u32 = 0x0032_9910;
const RIDER_TREE_DTOR: u32 = 0x0032_9970;
const RIDER_TREE_GET_BOUNDS: u32 = 0x0032_9dc8;
const RIDER_TREE_COLLIDE_TRIANGLE2: u32 = 0x0032_aa28;
/// `__builtin_delete(p)`.
const DELETE: u32 = 0x0031_7e50;

// --- Guest data. --------------------------------------------------------------------------------

/// The volume vtables written by the constructors and the destructor.
const SEGMENT_VTABLE: u32 = 0x0048_e6a8;
const HULL_VTABLE: u32 = 0x0048_e590;
/// The box clip's face normal table (six quadwords: `-x`, `+x`, `-y`, `+y`, `-z`, `+z`), built
/// on first use behind the flag word, and the quadword every hit record copies into its two
/// boxes; both are runtime-initialised `.bss`, so they are read from RAM.
const FACE_NORMALS: u32 = 0x004f_f260;
const FACE_NORMALS_READY: u32 = 0x004a_5978;
const RECORD_BOX: u32 = 0x004f_f120;

/// The sphere tree: the box the node walks start from (`+0x80`), the result float the triangle
/// walk leaves (`+0x94`) and the leaf the queries use (`+0x98`); the leaf: a flag word (`+0x08`,
/// nonzero: the node offset is stale) and the node offset (`+0x28`).
const TREE_BOX: u32 = 0x80;
const TREE_RESULT: u32 = 0x94;
const TREE_LEAF: u32 = 0x98;
const LEAF_STALE: u32 = 0x08;
const LEAF_OFFSET: u32 = 0x28;

/// The volume base shared by `CollSegment` and `CollHull`: the state (`+0x00`), two flag words,
/// the bounds maximum (`+0x20`), minimum (`+0x30`) and centre (`+0x40`) and the vtable (`+0x50`).
const VOL_STATE: u32 = 0x00;
const VOL_FLAG_A: u32 = 0x04;
const VOL_FLAG_B: u32 = 0x08;
const VOL_MAX: u32 = 0x20;
const VOL_MIN: u32 = 0x30;
const VOL_CENTER: u32 = 0x40;
const VOL_VTABLE: u32 = 0x50;

/// `CollSegment`: the segment start (`+0x60`) and direction (`+0x70`), the saved untransformed
/// copies of both (`+0x80`, `+0x90`) and the radius (`+0xa0`).
const SEG_P0: u32 = 0x60;
const SEG_DIR: u32 = 0x70;
const SEG_P0_REST: u32 = 0x80;
const SEG_DIR_REST: u32 = 0x90;
const SEG_RADIUS: u32 = 0xa0;

/// `CollHull`: the tree (`+0x60`, and a copy at `+0x64`) and the embedded rider sphere tree
/// (`+0x70`).
const HULL_TREE: u32 = 0x60;
const HULL_TREE_COPY: u32 = 0x64;
const HULL_RIDER_TREE: u32 = 0x70;

/// A hit record of the box clip (128 bytes): the point (`+0x00`), normal (`+0x10`), two boxes
/// (`+0x20`, `+0x30`), the time (`+0x40`), the kind (`+0x44`, 2) and the words around them.
const HIT_POINT: u32 = 0x00;
const HIT_NORMAL: u32 = 0x10;
const HIT_BOX_A: u32 = 0x20;
const HIT_BOX_B: u32 = 0x30;
const HIT_TIME: u32 = 0x40;
const HIT_KIND: u32 = 0x44;
const HIT_SIZE_SHIFT: u32 = 7;
/// The words of a hit record that are constants: (offset, value) before and after the boxes.
const HIT_WORDS_BEFORE: [(u32, u32); 7] = [
    (0x4c, !0),
    (0x54, 0),
    (0x50, 0),
    (0x58, 0),
    (0x5c, !0),
    (0x60, !0),
    (0x64, !0),
];
const HIT_WORDS_AFTER: [u32; 3] = [0x68, 0x6c, 0x70];

/// The gaps of the shell sort (`.data` at 0x0044af98): 3h + 1, then `i32::MAX`.
const GAPS: [u32; 14] = [
    1,
    4,
    13,
    40,
    121,
    364,
    1093,
    3280,
    9841,
    29524,
    88573,
    265720,
    797161,
    0x7fff_ffff,
];

/// The `.sdata` floats the old bodies read: the parallel limit (gp - 0x2d7c and gp - 0x2d74,
/// 1.5e-10) and the triangle tolerance (gp - 0x2d78).
const EPS: FpuF32 = FpuF32(0x2edb_e6ff);
const TOL: FpuF32 = FpuF32(0x38d1_b717);

// --- Helpers. -----------------------------------------------------------------------------------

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

fn vadd(a: V4, b: V4) -> V4 {
    std::array::from_fn(|i| a[i] + b[i])
}

fn vsub(a: V4, b: V4) -> V4 {
    std::array::from_fn(|i| a[i] - b[i])
}

/// Every lane times one scalar (`vmul` with a broadcast lane).
fn vscale(a: V4, s: VuF32) -> V4 {
    std::array::from_fn(|i| a[i] * s)
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// A guest call whose argument registers are whole 64-bit words (the old bodies pass some of
/// their own registers on as they got them); its `v0`, all 64 bits.
fn gcall64(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

/// As `gcall64`, with `t0`..`t3` set too (the callee takes the fifth to eighth arguments).
fn gcall_t(c: &mut Cpu, f: u32, a: [u64; 4], t: [u64; 4]) -> R<u64> {
    for (reg, v) in [T0, T1, T2, T3].into_iter().zip(t) {
        c.g[reg][0] = v;
    }
    gcall64(c, f, a)
}

/// Stop the machine with a diagnostic; the caller returns the `Unwound` this gives.
fn halt(c: &mut Cpu, msg: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, msg);
    Unwound
}

/// The leaf's node offset: when the leaf says it is stale, `ComputeOffset` on it, stored into
/// the leaf the tree points at after the call (the call may have switched it). The extra
/// arguments go on to the callee as they are (it reads only the leaf).
fn refresh_leaf(c: &mut Cpu, tree: u32, a: [u64; 3]) -> R<()> {
    let leaf = rd32(c, tree.wrapping_add(TREE_LEAF));
    if rd32(c, leaf.wrapping_add(LEAF_STALE)) != 0 {
        let offset = gcall64(c, COMPUTE_OFFSET, [sx(leaf), a[0], a[1], a[2]])? as u32;
        let leaf = rd32(c, tree.wrapping_add(TREE_LEAF));
        wr32(c, leaf.wrapping_add(LEAF_OFFSET), offset);
    }
    Ok(())
}

// --- SphereTree_CollideAABB. --------------------------------------------------------------------

/// `SphereTree_CollideAABB(tree, a1, a2, a3, t0)`: refresh the leaf's node offset, then the node
/// walk against the tree's own box; the registers go on as they came (all 64 bits), the walk's
/// `v0` is the answer, whole.
fn sphere_tree_collide_aabb(c: &mut Cpu, tree: u64, a1: u64, a2: u64, a3: u64, t0: u64) -> R<u64> {
    let at = tree as u32;
    refresh_leaf(c, at, [a1, a2, a3])?;
    gcall_t(
        c,
        COLLIDE_AABB_NODE,
        [tree, a1, a2, sx(at.wrapping_add(TREE_BOX))],
        [0, 0, a3, t0],
    )
}

// --- SphereTree_CollideTriangle. ----------------------------------------------------------------

/// `bool SphereTree_CollideTriangle(tree, a1, a2, a3, t0, t1, t2)`: refresh the leaf, sort the
/// children for the quad `t0`, clear the result float, then the triangle node walk (`t1` and
/// `t2` as the two stack words); true when the walk left a negative float.
fn sphere_tree_collide_triangle(
    c: &mut Cpu,
    tree: u64,
    a: [u64; 3],
    t0: u64,
    t1: u32,
    t2: u32,
) -> R<u32> {
    let at = tree as u32;
    refresh_leaf(c, at, a)?;
    gcall64(c, SORT_CHILD_ORDER, [tree, t0, 0, 0])?;
    wr32(c, at.wrapping_add(TREE_RESULT), 0);
    lend(c, 0x10, |c, args| {
        wr32(c, args, t1);
        wr32(c, args.wrapping_add(8), t2);
        gcall_t(
            c,
            COLLIDE_TRIANGLE_NODE,
            [tree, a[0], a[1], a[2]],
            [t0, sx(at.wrapping_add(TREE_BOX)), 0, 0],
        )
    })?;
    Ok(rdf(c, at.wrapping_add(TREE_RESULT)).lt(FpuF32::ZERO) as u32)
}

// --- SphereTree_CollideSphereTree. --------------------------------------------------------------

/// `SphereTree_CollideSphereTree(tree, other, a2, a3)`: refresh both trees' leaves (the other's
/// with the same extra registers: the callee reads only the leaf), then the tree node walk of
/// the two with `a2`/`a3` as its `t1`/`t2`; the walk's `v0` is the answer, whole.
fn sphere_tree_collide_sphere_tree(c: &mut Cpu, tree: u64, other: u64, a2: u64, a3: u64) -> R<u64> {
    let at = tree as u32;
    refresh_leaf(c, at, [other, a2, a3])?;
    refresh_leaf(c, other as u32, [other, a2, a3])?;
    gcall_t(
        c,
        COLLIDE_TREE_NODE,
        [tree, other, sx(at.wrapping_add(TREE_BOX)), 0],
        [0, a2, a3, 0],
    )
}

// --- ShellSortDesc_KeyVal. ----------------------------------------------------------------------

/// `ShellSortDesc_KeyVal(count, keys, vals)`: sort `count` signed keys in descending order, the
/// values moving with them (gaps 3h + 1 from the largest below the count down to one; the key
/// words are read and written as the old body does, so overlapping arrays behave the same).
/// The count is a whole register compared signed: a negative one sorts nothing; one above
/// `i32::MAX` would run the old body off its gap table, so it halts.
fn shell_sort_desc_key_val(c: &mut Cpu, count: u64, keys: u32, vals: u32) -> R<()> {
    let n = count as i64;
    let Some(first) = (1..GAPS.len()).find(|&i| GAPS[i] as i64 >= n) else {
        return Err(halt(
            c,
            "ShellSortDesc_KeyVal: count above i32::MAX runs off the gap table",
        ));
    };
    for &h in GAPS[..first].iter().rev() {
        if h as i64 >= n {
            continue;
        }
        let mut j = h;
        loop {
            let value = rd32(c, vals.wrapping_add(j << 2));
            let key = rd32(c, keys.wrapping_add(j << 2));
            let mut k = j.wrapping_sub(h);
            loop {
                let at = keys.wrapping_add(k << 2);
                let kv = rd32(c, at);
                if kv as i32 >= key as i32 {
                    break;
                }
                wr32(c, keys.wrapping_add(k.wrapping_add(h) << 2), kv);
                let vv = rd32(c, vals.wrapping_add(k << 2));
                wr32(c, vals.wrapping_add(k.wrapping_add(h) << 2), vv);
                k = k.wrapping_sub(h);
                if (k as i32) < 0 {
                    break;
                }
            }
            wr32(c, keys.wrapping_add(k.wrapping_add(h) << 2), key);
            wr32(c, vals.wrapping_add(k.wrapping_add(h) << 2), value);
            j = j.wrapping_add(1);
            if (j as i32 as i64) >= n {
                break;
            }
        }
    }
    Ok(())
}

// --- CollSegment_ctor. --------------------------------------------------------------------------

/// `CollSegment_ctor(this, p0, p1, state, radius)`: the state and vtable, the flags cleared, the
/// start copied into both start slots, the direction `p1 - p0` into both direction slots, the
/// radius, the bounds (the lane-wise `max`/`min` of the two points, `w = 1`; the minimum reads
/// the points again after the maximum is stored) and the centre (half their sum); answers `this`.
fn coll_segment_ctor(c: &mut Cpu, this: u64, p0: u32, p1: u32, state: u32, radius: FpuF32) -> u64 {
    let at = this as u32;
    wr32(c, at.wrapping_add(VOL_STATE), state);
    wr32(c, at.wrapping_add(VOL_VTABLE), SEGMENT_VTABLE);
    wr32(c, at.wrapping_add(VOL_FLAG_B), 0);
    wr32(c, at.wrapping_add(VOL_FLAG_A), 0);
    let q = c.bus.read128(p0);
    c.bus.write128(at.wrapping_add(SEG_P0), q);
    c.bus.write128(at.wrapping_add(SEG_P0_REST), q);
    let d = vsub(rdq(c, p1), rdq(c, p0));
    wrf(c, at.wrapping_add(SEG_RADIUS), radius);
    wrq(c, at.wrapping_add(SEG_DIR), d);
    wrq(c, at.wrapping_add(SEG_DIR_REST), d);
    let mut max = [VuF32::ONE; 4];
    for i in 0..3u32 {
        let a = rdf(c, p1.wrapping_add(4 * i));
        let b = rdf(c, p0.wrapping_add(4 * i));
        max[i as usize] = VuF32(if a.lt(b) { b.0 } else { a.0 });
    }
    wrq(c, at.wrapping_add(VOL_MAX), max);
    let mut min = [VuF32::ONE; 4];
    for i in 0..3u32 {
        let a = rdf(c, p1.wrapping_add(4 * i));
        let b = rdf(c, p0.wrapping_add(4 * i));
        min[i as usize] = VuF32(if b.lt(a) { b.0 } else { a.0 });
    }
    wrq(c, at.wrapping_add(VOL_MIN), min);
    let sum = vadd(
        rdq(c, at.wrapping_add(VOL_MIN)),
        rdq(c, at.wrapping_add(VOL_MAX)),
    );
    let half = VuF32::div(VuF32::ONE, VuF32(0x4000_0000));
    wrq(c, at.wrapping_add(VOL_CENTER), vscale(sum, half));
    this
}

// --- CollSegment_OverlapsAABB. ------------------------------------------------------------------

/// `bool CollSegment_OverlapsAABB(this, min, max)`: per axis, false when both ends of the segment
/// (the start, and start plus direction from the VU add) are below the box's minimum or both
/// above its maximum.
fn coll_segment_overlaps_aabb(c: &mut Cpu, this: u32, min: u32, max: u32) -> u32 {
    let sum = vadd(
        rdq(c, this.wrapping_add(SEG_P0)),
        rdq(c, this.wrapping_add(SEG_DIR)),
    );
    for i in 0..3u32 {
        let p = rdf(c, this.wrapping_add(SEG_P0 + 4 * i));
        let s = FpuF32(sum[i as usize].0);
        let mn = rdf(c, min.wrapping_add(4 * i));
        if p.lt(mn) && s.lt(mn) {
            return 0;
        }
        let mx = rdf(c, max.wrapping_add(4 * i));
        if mx.lt(p) && mx.lt(s) {
            return 0;
        }
    }
    1
}

// --- CollSegment_ResetTransform. ----------------------------------------------------------------

/// `CollSegment_ResetTransform(this)`: the saved start and direction back into the live slots,
/// and the first flag cleared.
fn coll_segment_reset_transform(c: &mut Cpu, this: u32) {
    let p0 = c.bus.read128(this.wrapping_add(SEG_P0_REST));
    let dir = c.bus.read128(this.wrapping_add(SEG_DIR_REST));
    c.bus.write128(this.wrapping_add(SEG_P0), p0);
    c.bus.write128(this.wrapping_add(SEG_DIR), dir);
    wr32(c, this.wrapping_add(VOL_FLAG_A), 0);
}

// --- CollSegment_CollideTriangle. ----------------------------------------------------------------

/// The arguments of `CollSegment_CollideTriangle` after `this`: the triangle's first vertex and
/// two more words (`a1`..`a3`), the plane normal quad (`t0`), the hit point output (`t1`), the
/// normal output (`t2`) and the time output (`t3`), all as whole registers: the triangle
/// intersection called at the end gets every one of them back.
struct SegTri {
    p: u64,
    a2: u64,
    a3: u64,
    n: u64,
    hit: u64,
    out_n: u64,
    out_t: u64,
}

/// `CollSegment_CollideTriangle(this, a, ...)`: the segment against the plane of the triangle
/// (`normal . dir` below the parallel limit: no hit); the time `t` is stored (always, once the
/// plane is not parallel) and must lie in `[0, 1]`; the hit point (`start + dir * t`) and the
/// plane normal are stored and the answer is the triangle intersection's `v0`, whole.
fn coll_segment_collide_triangle(c: &mut Cpu, this: u32, a: SegTri) -> R<u64> {
    let dir = rdq(c, this.wrapping_add(SEG_DIR));
    let denom = FpuF32(vdot(dir, rdq(c, a.n as u32)).0);
    if denom.abs().lt(EPS) {
        return Ok(0);
    }
    let d = vsub(rdq(c, a.p as u32), rdq(c, this.wrapping_add(SEG_P0)));
    let num = vdot(d, rdq(c, a.n as u32));
    let t = FpuF32(num.0).div(denom);
    wrf(c, a.out_t as u32, t);
    if t.lt(FpuF32::ZERO) || FpuF32::ONE.lt(t) {
        return Ok(0);
    }
    let dir = rdq(c, this.wrapping_add(SEG_DIR));
    let p0 = rdq(c, this.wrapping_add(SEG_P0));
    wrq(c, a.hit as u32, vadd(p0, vscale(dir, VuF32(t.0))));
    let normal = c.bus.read128(a.n as u32);
    c.bus.write128(a.out_n as u32, normal);
    c.f[12] = TOL.0;
    gcall_t(
        c,
        TRIANGLE_INTERSECT,
        [a.p, a.a2, a.a3, a.hit],
        [a.n, a.hit, a.out_n, a.out_t],
    )
}

/// [`coll_segment_collide_triangle`] with the vertices and the plane normal by value (a typed
/// caller holds them as values): `tri` the three vertex quads and `normal` the plane normal
/// quad, `hit`, `out_n` and `out_t` the output pointers. The same stores as the pointer form;
/// the answer is the triangle test (`VU0_TriangleIntersect` on values, with the hit point as a
/// value too). The segment's start and direction are read once. The old body read the inputs
/// and the segment again after its stores and the triangle test read the hit point back: that
/// differs only where an output overlaps an input, the segment or another output (a typed
/// caller's outputs never do).
pub(crate) fn coll_segment_collide_triangle_value(
    c: &mut Cpu,
    this: u32,
    tri: [V4; 3],
    normal: V4,
    hit: u32,
    out_n: u32,
    out_t: u32,
) -> bool {
    let dir = rdq(c, this.wrapping_add(SEG_DIR));
    let denom = FpuF32(vdot(dir, normal).0);
    if denom.abs().lt(EPS) {
        return false;
    }
    let p0 = rdq(c, this.wrapping_add(SEG_P0));
    let num = vdot(vsub(tri[0], p0), normal);
    let t = FpuF32(num.0).div(denom);
    wrf(c, out_t, t);
    if t.lt(FpuF32::ZERO) || FpuF32::ONE.lt(t) {
        return false;
    }
    let point = vadd(p0, vscale(dir, VuF32(t.0)));
    wrq(c, hit, point);
    wrq(c, out_n, normal);
    vu0_triangle_intersect_value(tri[0], tri[1], tri[2], point)
}

// --- CollSegment_CollideAABB. -------------------------------------------------------------------

/// One hit record of the box clip: the kind, the constant words, the two boxes (the quadword at
/// `RECORD_BOX`, read again after the first is stored), the face normal, the time and the point
/// `start + dir * t` (the segment is read after the record's other stores).
fn write_hit(c: &mut Cpu, this: u32, rec: u32, face: u32, t: FpuF32) {
    wr32(c, rec.wrapping_add(HIT_KIND), 2);
    for (off, v) in HIT_WORDS_BEFORE {
        wr32(c, rec.wrapping_add(off), v);
    }
    let q = c.bus.read128(RECORD_BOX);
    c.bus.write128(rec.wrapping_add(HIT_BOX_A), q);
    let q = c.bus.read128(RECORD_BOX);
    for off in HIT_WORDS_AFTER {
        wr32(c, rec.wrapping_add(off), 0);
    }
    c.bus.write128(rec.wrapping_add(HIT_BOX_B), q);
    let normal = c.bus.read128(FACE_NORMALS.wrapping_add(face << 4));
    c.bus.write128(rec.wrapping_add(HIT_NORMAL), normal);
    let dir = rdq(c, this.wrapping_add(SEG_DIR));
    let p0 = rdq(c, this.wrapping_add(SEG_P0));
    wrf(c, rec.wrapping_add(HIT_TIME), t);
    wrq(
        c,
        rec.wrapping_add(HIT_POINT),
        vadd(p0, vscale(dir, VuF32(t.0))),
    );
}

/// `int CollSegment_CollideAABB(this, min, max, out)`: the segment's slab clip against the box:
/// per axis whose direction is not parallel, the entry and exit times (swapped when the box is
/// entered from its high side, which also picks the face), narrowing the interval `[-1, 2]`
/// (no hit when it empties, ends before 0 or starts after 1). The face normal table is built on
/// first use. Answers the number of hit records written to `out`: one at the entry when it is
/// not before 0 and one at the exit when it is before 1.
fn coll_segment_collide_aabb(c: &mut Cpu, this: u32, min: u32, max: u32, out: u32) -> u32 {
    let mut tmin = FpuF32(0xbf80_0000);
    let mut tmax = FpuF32(0x4000_0000);
    let mut fmin = u32::MAX;
    let mut fmax = u32::MAX;
    for i in 0..3u32 {
        let d = rdf(c, this.wrapping_add(SEG_DIR + 4 * i));
        if !EPS.lt(d.abs()) {
            continue;
        }
        let o = rdf(c, this.wrapping_add(SEG_P0 + 4 * i));
        let mut t1 = (rdf(c, min.wrapping_add(4 * i)) - o).div(d);
        let mut t2 = (rdf(c, max.wrapping_add(4 * i)) - o).div(d);
        let mut face = i << 1;
        if t2.lt(t1) {
            std::mem::swap(&mut t1, &mut t2);
            face += 1;
        }
        if tmin.lt(t1) {
            tmin = t1;
            fmin = face;
        }
        if t2.lt(tmax) {
            tmax = t2;
            fmax = face ^ 1;
        }
        if tmax.lt(tmin) || tmax.lt(FpuF32::ZERO) || FpuF32::ONE.lt(tmin) {
            return 0;
        }
    }
    if rd32(c, FACE_NORMALS_READY) == 0 {
        for face in 0..6u32 {
            for lane in 0..4u32 {
                let v = match (lane == face >> 1, face & 1) {
                    (true, 0) => FpuF32(0xbf80_0000),
                    (true, _) => FpuF32::ONE,
                    _ => FpuF32::ZERO,
                };
                wrf(c, FACE_NORMALS + 16 * face + 4 * lane, v);
            }
        }
        wr32(c, FACE_NORMALS_READY, 1);
    }
    let mut n = 0u32;
    if FpuF32::ZERO.le(tmin) {
        write_hit(c, this, out, fmin, tmin);
        n = 1;
    }
    if tmax.lt(FpuF32::ONE) {
        write_hit(c, this, out.wrapping_add(n << HIT_SIZE_SHIFT), fmax, tmax);
        n += 1;
    }
    n
}

// --- CollHull_ctor. -----------------------------------------------------------------------------

/// `CollHull_ctor(this, tree, flag)`: the flags cleared and the vtable set, the embedded rider
/// sphere tree constructed, the tree (the whole register: it goes on sign-extended) stored twice,
/// the state `flag == 0` (unsigned, whole register), the tree's bounds fetched into the hull's
/// and the centre (half their sum); answers `this`.
fn coll_hull_ctor(c: &mut Cpu, this: u64, tree: u64, flag: u64) -> R<u64> {
    let at = this as u32;
    wr32(c, at.wrapping_add(VOL_FLAG_B), 0);
    wr32(c, at.wrapping_add(VOL_FLAG_A), 0);
    wr32(c, at.wrapping_add(VOL_VTABLE), HULL_VTABLE);
    gcall64(
        c,
        RIDER_TREE_CTOR,
        [sx(at.wrapping_add(HULL_RIDER_TREE)), 0, 0, 0],
    )?;
    wr32(c, at.wrapping_add(HULL_TREE_COPY), tree as u32);
    wr32(c, at.wrapping_add(HULL_TREE), tree as u32);
    wr32(c, at.wrapping_add(VOL_STATE), (flag == 0) as u32);
    gcall64(
        c,
        RIDER_TREE_GET_BOUNDS,
        [
            tree,
            sx(at.wrapping_add(VOL_MIN)),
            sx(at.wrapping_add(VOL_MAX)),
            0,
        ],
    )?;
    let sum = vadd(
        rdq(c, at.wrapping_add(VOL_MIN)),
        rdq(c, at.wrapping_add(VOL_MAX)),
    );
    wrq(
        c,
        at.wrapping_add(VOL_CENTER),
        vscale(sum, VuF32(0x3f00_0000)),
    );
    Ok(this)
}

// --- CollHull_dtor. -----------------------------------------------------------------------------

/// `CollHull_dtor(this, flags)`: the vtable back to the hull's, the embedded rider sphere tree
/// destroyed (flags 2), and the object deleted when bit 0 of the flags is set.
fn coll_hull_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let at = this as u32;
    wr32(c, at.wrapping_add(VOL_VTABLE), HULL_VTABLE);
    gcall64(
        c,
        RIDER_TREE_DTOR,
        [sx(at.wrapping_add(HULL_RIDER_TREE)), 2, 0, 0],
    )?;
    if flags & 1 != 0 {
        gcall64(c, DELETE, [this, 0, 0, 0])?;
    }
    Ok(())
}

// --- CollHull_GetDiameter. ----------------------------------------------------------------------

/// `float CollHull_GetDiameter(this)`: `-1` while the state is zero, else twice the tree's bound.
fn coll_hull_get_diameter(c: &mut Cpu, this: u32) -> FpuF32 {
    if rd32(c, this.wrapping_add(VOL_STATE)) == 0 {
        return FpuF32(0xbf80_0000);
    }
    let tree = rd32(c, this.wrapping_add(HULL_TREE));
    let x = FpuF32(read_sphere_tree(c, tree, |t| t.bound_rad.to_bits()));
    x + x
}

// --- CollHull_CollideTriangle2Sided. ------------------------------------------------------------

/// `CollHull_CollideTriangle2Sided(this, a1, a2, a3, t0, t1, out_dir, out_len)`: the rider sphere
/// tree's triangle test on the hull's tree (sign-extended) with a frame buffer for the normal
/// (and `t1` as its last argument); no hit answers its `v0` (0). A hit's normal is
/// normalised: the length stored to `out_len` (the VU square root of the normal's dot with
/// itself), the normal (read again after that store) times the VU reciprocal to `out_dir`;
/// answers the test's `v0`, whole.
fn coll_hull_collide_triangle2_sided(c: &mut Cpu, this: u32, a: [u64; 3], t: [u64; 4]) -> R<u64> {
    let tree = sx(rd32(c, this.wrapping_add(HULL_TREE)));
    lend(c, 0x10, |c, buf| {
        let v = gcall_t(
            c,
            RIDER_TREE_COLLIDE_TRIANGLE2,
            [tree, a[0], a[1], a[2]],
            [t[0], sx(buf), t[1], t[3]],
        )?;
        if v == 0 {
            return Ok(v);
        }
        let n = rdq(c, buf);
        let len = VuF32::sqrt(vdot(n, n));
        wr32(c, t[3] as u32, len.0);
        let inv = VuF32::div(VuF32::ONE, len);
        let n = rdq(c, buf);
        wrq(c, t[2] as u32, vscale(n, inv));
        Ok(v)
    })
}

// --- Adapters. ----------------------------------------------------------------------------------

/// As `done`, for a result that keeps all 64 bits of `v0`.
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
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

fn a_sphere_tree_collide_aabb(c: &mut Cpu) {
    adapt(c, e_sphere_tree_collide_aabb)
}

fn e_sphere_tree_collide_aabb(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(sphere_tree_collide_aabb(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_sphere_tree_collide_triangle(c: &mut Cpu) {
    adapt(c, e_sphere_tree_collide_triangle)
}

fn e_sphere_tree_collide_triangle(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sphere_tree_collide_triangle(
        c,
        a.d(0),
        [a.d(1), a.d(2), a.d(3)],
        a.d(4),
        a.w(5),
        a.w(6),
    )?))
}

fn a_sphere_tree_collide_sphere_tree(c: &mut Cpu) {
    adapt(c, e_sphere_tree_collide_sphere_tree)
}

fn e_sphere_tree_collide_sphere_tree(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(sphere_tree_collide_sphere_tree(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_shell_sort_desc_key_val(c: &mut Cpu) {
    adapt(c, e_shell_sort_desc_key_val)
}

fn e_shell_sort_desc_key_val(c: &mut Cpu, a: &Args) -> Done {
    shell_sort_desc_key_val(c, a.d(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_coll_segment_ctor(c: &mut Cpu) {
    adapt(c, e_coll_segment_ctor)
}

fn e_coll_segment_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(coll_segment_ctor(
        c,
        a.d(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.f(0),
    )))
}

fn a_coll_segment_overlaps_aabb(c: &mut Cpu) {
    adapt(c, e_coll_segment_overlaps_aabb)
}

fn e_coll_segment_overlaps_aabb(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(coll_segment_overlaps_aabb(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

fn a_coll_segment_reset_transform(c: &mut Cpu) {
    adapt(c, e_coll_segment_reset_transform)
}

fn e_coll_segment_reset_transform(c: &mut Cpu, a: &Args) -> Done {
    coll_segment_reset_transform(c, a.w(0));
    Ok(Out::VOID)
}

fn a_coll_segment_collide_triangle(c: &mut Cpu) {
    adapt(c, e_coll_segment_collide_triangle)
}

fn e_coll_segment_collide_triangle(c: &mut Cpu, args: &Args) -> Done {
    let a = SegTri {
        p: args.d(1),
        a2: args.d(2),
        a3: args.d(3),
        n: args.d(4),
        hit: args.d(5),
        out_n: args.d(6),
        out_t: args.d(7),
    };
    Ok(Out::raw(coll_segment_collide_triangle(c, args.w(0), a)?))
}

fn a_coll_segment_collide_aabb(c: &mut Cpu) {
    adapt(c, e_coll_segment_collide_aabb)
}

fn e_coll_segment_collide_aabb(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(coll_segment_collide_aabb(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )))
}

fn a_coll_hull_ctor(c: &mut Cpu) {
    adapt(c, e_coll_hull_ctor)
}

fn e_coll_hull_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(coll_hull_ctor(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_coll_hull_dtor(c: &mut Cpu) {
    adapt(c, e_coll_hull_dtor)
}

fn e_coll_hull_dtor(c: &mut Cpu, a: &Args) -> Done {
    coll_hull_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_coll_hull_get_diameter(c: &mut Cpu) {
    adapt(c, e_coll_hull_get_diameter)
}

fn e_coll_hull_get_diameter(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(coll_hull_get_diameter(c, a.w(0))))
}

fn a_coll_hull_collide_triangle2_sided(c: &mut Cpu) {
    adapt(c, e_coll_hull_collide_triangle2_sided)
}

fn e_coll_hull_collide_triangle2_sided(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(coll_hull_collide_triangle2_sided(
        c,
        a.w(0),
        [a.d(1), a.d(2), a.d(3)],
        [a.d(4), a.d(5), a.d(6), a.d(7)],
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// ShellSortDesc_KeyVal called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_shell_sort_desc_key_val(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0032da40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_shell_sort_desc_key_val)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = shell_sort_desc_key_val(c, ssx3_ee_rt::cpu::sx(x0), x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CollHull_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_coll_hull_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0032f650;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_coll_hull_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = coll_hull_ctor(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CollHull_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_coll_hull_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0032f708;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_coll_hull_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = coll_hull_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CollSegment_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_coll_segment_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0032e100;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_coll_segment_ctor)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            x1 as u64,
            x2 as u64,
            x3 as u64,
            0,
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let this = coll_segment_ctor(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            x1,
            x2,
            x3,
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        c.g[V0][0] = this;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0032_c928,
        a_sphere_tree_collide_aabb,
        "SphereTree_CollideAABB",
    ),
    (
        0x0032_ca78,
        a_sphere_tree_collide_triangle,
        "SphereTree_CollideTriangle",
    ),
    (
        0x0032_cb58,
        a_sphere_tree_collide_sphere_tree,
        "SphereTree_CollideSphereTree",
    ),
    (
        0x0032_da40,
        a_shell_sort_desc_key_val,
        "ShellSortDesc_KeyVal",
    ),
    (0x0032_e100, a_coll_segment_ctor, "CollSegment_ctor"),
    (
        0x0032_e288,
        a_coll_segment_overlaps_aabb,
        "CollSegment_OverlapsAABB",
    ),
    (
        0x0032_e4b8,
        a_coll_segment_reset_transform,
        "CollSegment_ResetTransform",
    ),
    (
        0x0032_e4d0,
        a_coll_segment_collide_triangle,
        "CollSegment_CollideTriangle",
    ),
    (
        0x0032_e690,
        a_coll_segment_collide_aabb,
        "CollSegment_CollideAABB",
    ),
    (0x0032_f650, a_coll_hull_ctor, "CollHull_ctor"),
    (0x0032_f708, a_coll_hull_dtor, "CollHull_dtor"),
    (
        0x0032_f8c0,
        a_coll_hull_get_diameter,
        "CollHull_GetDiameter",
    ),
    (
        0x0032_f990,
        a_coll_hull_collide_triangle2_sided,
        "CollHull_CollideTriangle2Sided",
    ),
];

// --- Tests. -------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image, fill, fresh};

    const SEEDS: u32 = 300;
    /// The tree's bound radius (the fixture writes the word the old body reads).
    const TREE_BOUND: u32 = 0x20;
    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x8090;
    const MAGIC: u32 = 0x5e0a_0009;
    const SALT: u64 = MAGIC as u64;

    // Fake bookkeeping (scratch `DATA + 0x10000..0x40000`): the journal count and the per-fake
    // call counters, the scripts (answers and effects, 16 entries each), the objects and the
    // journal of the calls the fakes got.
    const CNT: u32 = DATA + 0x1_0000;
    const CNT_OFFSET: u32 = DATA + 0x1_0004;
    const CNT_AABB: u32 = DATA + 0x1_0008;
    const CNT_TRI_NODE: u32 = DATA + 0x1_000c;
    const CNT_SORT: u32 = DATA + 0x1_0010;
    const CNT_TREE_NODE: u32 = DATA + 0x1_0014;
    const CNT_TRIANGLE: u32 = DATA + 0x1_0018;
    const CNT_TRI2: u32 = DATA + 0x1_001c;
    const COUNTERS: [u32; 8] = [
        CNT,
        CNT_OFFSET,
        CNT_AABB,
        CNT_TRI_NODE,
        CNT_SORT,
        CNT_TREE_NODE,
        CNT_TRIANGLE,
        CNT_TRI2,
    ];
    const RESULT: u32 = DATA + 0x1_0040;
    // Scripts: [word, mode] pairs, u64 answers, [float, mode] pairs, floats, quadwords.
    const OFF_ANS: u32 = DATA + 0x1_0100;
    const AABB_ANS: u32 = DATA + 0x1_0200;
    const TRI_NODE_F: u32 = DATA + 0x1_0300;
    const SORT_F: u32 = DATA + 0x1_0400;
    const TREE_ANS: u32 = DATA + 0x1_0500;
    const TRIANGLE_ANS: u32 = DATA + 0x1_0600;
    const TRI2_ANS: u32 = DATA + 0x1_0700;
    const TRI2_Q: u32 = DATA + 0x1_0800;
    const CTOR_W: u32 = DATA + 0x1_0900;
    const DTOR_W: u32 = DATA + 0x1_0a00;
    const BOUNDS_Q: u32 = DATA + 0x1_0b00;
    // Objects: two trees and four leaves (the fakes may switch a tree between them), an opaque
    // area for words that are only passed on, the segment and its operands, the triangle record,
    // the hull and its tree.
    const TREE_A: u32 = DATA + 0x1_1200;
    const TREE_B: u32 = DATA + 0x1_1600;
    const LEAF_A: u32 = DATA + 0x1_1a00;
    const LEAF_B: u32 = DATA + 0x1_1b00;
    const LEAF_C: u32 = DATA + 0x1_1c00;
    const LEAF_D: u32 = DATA + 0x1_1d00;
    const OPAQUE: u32 = DATA + 0x1_2000;
    const SEG: u32 = DATA + 0x1_3000;
    const P0_Q: u32 = DATA + 0x1_3400;
    const P1_Q: u32 = DATA + 0x1_3410;
    const MIN_Q: u32 = DATA + 0x1_3500;
    const MAX_Q: u32 = DATA + 0x1_3510;
    const OUT: u32 = DATA + 0x1_3600;
    const TRI: u32 = DATA + 0x1_3800;
    const HULL_OBJ: u32 = DATA + 0x1_4000;
    const HULL_TREE_OBJ: u32 = DATA + 0x1_4400;
    // The shell sort's arrays (512 words each, margins around them) and the journal.
    const KEYS: u32 = DATA + 0x2_0000;
    const VALS: u32 = DATA + 0x2_2000;
    const JOURNAL: u32 = DATA + 0x3_0000;

    /// The counts the sort tries (around its gaps).
    const COUNTS: [u32; 20] = [
        0, 1, 2, 3, 4, 5, 6, 13, 14, 15, 40, 41, 42, 121, 122, 123, 364, 365, 366, 400,
    ];

    fn put_f(c: &mut Cpu, a: u32, x: f32) {
        c.bus.write32(a, x.to_bits());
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

    // A float from a small pool (so that comparisons against each other come out equal and
    // either way), an edge float one time in six.
    fn small_f(r: &mut Rng) -> u32 {
        let edge = r.edge_f32();
        if r.next_u32() % 6 == 0 {
            edge
        } else {
            pick(r, &[-3.0f32, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 4.0]).to_bits()
        }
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

    // A register the callees only get passed (nothing reads through it): an address of the
    // opaque area with noise above, or any 64-bit word.
    fn ptr64(r: &mut Rng) -> u64 {
        if r.next_u32() % 4 == 0 {
            word64(r)
        } else {
            (OPAQUE + 0x10 * (r.next_u32() % 64)) as u64 | high(r)
        }
    }

    // A scripted 64-bit answer: zero, one, a high word only, minus one, a sign-extended word or
    // random 64 bits (all of `v0` is the result).
    fn ans64(r: &mut Rng) -> u64 {
        let word = r.next_u32();
        match r.next_u32() % 6 {
            0 => 0,
            1 => 1,
            2 => 1 << 32,
            3 => u64::MAX,
            4 => sx(word),
            _ => word64(r),
        }
    }

    // A float word the walks leave in the tree's result cell: negative, minus zero, positive,
    // zero or an edge float.
    fn result_f(r: &mut Rng) -> u32 {
        let edge = r.edge_f32();
        pick(r, &[0xbf80_0000, 0x8000_0000, 0x3f80_0000, 0, edge])
    }

    // The registers a call gets: `a0`..`a3`, `t0`..`t3`.
    fn call_args(c: &mut Cpu, a: [u64; 8]) {
        for (reg, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(a) {
            c.g[reg][0] = v;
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
    // are not recorded: a stale register the callee never reads may differ), `f12` when it is
    // read. The two sides must write the same record. Further words (`+0x50..`) are the fake's own.
    /// A register value, or one token for a pointer into the frames below the fixture's `sp`
    /// (the two sides lay them out differently), as [`fakes::boundary`] counts them.
    fn token(v: u64) -> u64 {
        let top = crate::difftest::SP;
        crate::difftest::vectors::value_or_stack(v, &(top - 0x4000..top))
    }

    fn journal(c: &mut Cpu, id: u64, a: usize, t: usize, f12: bool) -> u32 {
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
            let v = if read { token(c.g[reg][0]) } else { 0 };
            c.bus.write64(at + 8 + 8 * i as u32, v);
        }
        let f = if f12 { c.f[12] as u64 } else { 0 };
        c.bus.write64(at + 0x48, f);
        at
    }

    // The leaf offset of the tree at `tree` (its leaf pointer, then the leaf's `+0x28`).
    fn leaf_offset(c: &mut Cpu, tree: u32) -> u32 {
        let leaf = c.bus.read32(tree.wrapping_add(TREE_LEAF));
        c.bus.read32(leaf.wrapping_add(LEAF_OFFSET))
    }

    // The leaf offset computation (reads `a0`): a scripted word, and (mode bits) the trees
    // pointed at other leaves (the caller reads the leaf again for its store).
    fn body_offset(c: &mut Cpu) {
        journal(c, 1, 1, 0, false);
        let n = next(c, CNT_OFFSET);
        let word = c.bus.read32(OFF_ANS + 8 * n);
        let mode = c.bus.read32(OFF_ANS + 8 * n + 4);
        if mode & 1 != 0 {
            c.bus.write32(TREE_A + TREE_LEAF, LEAF_B);
        }
        if mode & 2 != 0 {
            c.bus.write32(TREE_B + TREE_LEAF, LEAF_D);
        }
        answer(c, sx(word))
    }

    // The box node walk (reads `a0`..`a3`, `t0`..`t3`): logs the tree's leaf offset (the store
    // must have happened), a scripted 64-bit answer.
    fn body_aabb(c: &mut Cpu) {
        let at = journal(c, 2, 4, 4, false);
        let tree = c.g[A0][0] as u32;
        let off = leaf_offset(c, tree);
        c.bus.write32(at + 0x50, off);
        let n = next(c, CNT_AABB);
        let v = c.bus.read64(AABB_ANS + 8 * n);
        answer(c, v)
    }

    // The triangle node walk (reads `a0`..`a3`, `t0`..`t3` and the two stack words): logs the
    // stack words and the leaf offset; may leave a float in the tree's result cell.
    fn body_tri_node(c: &mut Cpu) {
        let at = journal(c, 3, 4, 4, false);
        let tree = c.g[A0][0] as u32;
        let sp = c.g[SP][0] as u32;
        let w0 = c.bus.read32(sp);
        let w8 = c.bus.read32(sp.wrapping_add(8));
        c.bus.write64(at + 0x50, w0 as u64 | (w8 as u64) << 32);
        let off = leaf_offset(c, tree);
        c.bus.write32(at + 0x58, off);
        let n = next(c, CNT_TRI_NODE);
        let f = c.bus.read32(TRI_NODE_F + 8 * n);
        let mode = c.bus.read32(TRI_NODE_F + 8 * n + 4);
        if mode & 1 != 0 {
            c.bus.write32(tree.wrapping_add(TREE_RESULT), f);
        }
        answer(c, 0)
    }

    // The child sort (reads `a0`, `a1`): leaves a scripted float in the tree's result cell (the
    // caller clears it afterwards).
    fn body_sort(c: &mut Cpu) {
        journal(c, 4, 2, 0, false);
        let tree = c.g[A0][0] as u32;
        let n = next(c, CNT_SORT);
        let f = c.bus.read32(SORT_F + 4 * n);
        c.bus.write32(tree.wrapping_add(TREE_RESULT), f);
        answer(c, 0)
    }

    // The tree node walk (reads `a0`..`a3`, `t0`..`t2`): logs both trees' leaf offsets, a
    // scripted 64-bit answer.
    fn body_tree_node(c: &mut Cpu) {
        let at = journal(c, 5, 4, 3, false);
        let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let off = leaf_offset(c, a0);
        c.bus.write32(at + 0x50, off);
        let off = leaf_offset(c, a1);
        c.bus.write32(at + 0x58, off);
        let n = next(c, CNT_TREE_NODE);
        let v = c.bus.read64(TREE_ANS + 8 * n);
        answer(c, v)
    }

    // The triangle intersection (reads `a0`..`a3`, `t0`..`t3`, `f12`): logs the quadword at the
    // hit point (`a3`), the one at the normal output (`t2`) and the time at `t3`; a scripted
    // 64-bit answer.
    fn body_triangle(c: &mut Cpu) {
        let at = journal(c, 6, 4, 4, true);
        let (a3, t2, t3) = (c.g[A3][0] as u32, c.g[T2][0] as u32, c.g[T3][0] as u32);
        let q = c.bus.read128(a3);
        c.bus.write128(at + 0x50, q);
        let q = c.bus.read128(t2);
        c.bus.write128(at + 0x60, q);
        let w = c.bus.read32(t3);
        c.bus.write32(at + 0x70, w);
        let n = next(c, CNT_TRIANGLE);
        let v = c.bus.read64(TRIANGLE_ANS + 8 * n);
        answer(c, v)
    }

    // The rider sphere tree constructor (reads `a0`): writes six scripted words over the hull's
    // state, flags, vtable and tree words (`a0` is `this + 0x70`), so the order of the
    // constructor's own stores around the call shows.
    fn body_rider_ctor(c: &mut Cpu) {
        journal(c, 7, 1, 0, false);
        let a0 = c.g[A0][0] as u32;
        for (i, off) in [0x70u32, 0x6c, 0x68, 0x20, 0x10, 0xc]
            .into_iter()
            .enumerate()
        {
            let w = c.bus.read32(CTOR_W + 4 * i as u32);
            c.bus.write32(a0.wrapping_sub(off), w);
        }
        answer(c, 0)
    }

    // The rider sphere tree destructor (reads `a0`, `a1`): a scripted word over the hull's
    // vtable.
    fn body_rider_dtor(c: &mut Cpu) {
        journal(c, 8, 2, 0, false);
        let a0 = c.g[A0][0] as u32;
        let w = c.bus.read32(DTOR_W);
        c.bus.write32(a0.wrapping_sub(0x20), w);
        answer(c, 0)
    }

    // The tree's bounds (reads `a0`..`a2`): two scripted quadwords into the minimum (`a1`) and
    // maximum (`a2`).
    fn body_bounds(c: &mut Cpu) {
        journal(c, 9, 3, 0, false);
        let (a1, a2) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let max = c.bus.read128(BOUNDS_Q);
        let min = c.bus.read128(BOUNDS_Q + 0x10);
        c.bus.write128(a2, max);
        c.bus.write128(a1, min);
        answer(c, 0)
    }

    // The rider sphere tree's triangle test (reads `a0`..`a3`, `t0`..`t2`): a scripted normal
    // quadword into the buffer (`t1`), a scripted 64-bit answer.
    fn body_tri2(c: &mut Cpu) {
        journal(c, 10, 4, 3, false);
        let buf = c.g[T1][0] as u32;
        let n = next(c, CNT_TRI2);
        let q = c.bus.read128(TRI2_Q + 0x10 * n);
        c.bus.write128(buf, q);
        let v = c.bus.read64(TRI2_ANS + 8 * n);
        answer(c, v)
    }

    // `__builtin_delete` (reads `a0`).
    fn body_delete(c: &mut Cpu) {
        journal(c, 11, 1, 0, false);
        answer(c, 0)
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    $body(c)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_offset body_offset s11 OVERRIDE_0032DF28 f_0032df28__generated;
        fake_aabb body_aabb s11 OVERRIDE_0032D028 f_0032d028__generated;
        fake_tri_node body_tri_node s11 OVERRIDE_0032D470 f_0032d470__generated;
        fake_sort body_sort s11 OVERRIDE_0032DB40 f_0032db40__generated;
        fake_tree_node body_tree_node s10 OVERRIDE_0032CBF8 f_0032cbf8__generated;
        fake_triangle body_triangle s10 OVERRIDE_0032B6A8 f_0032b6a8__generated;
        fake_rider_ctor body_rider_ctor s10 OVERRIDE_00329910 f_00329910__generated;
        fake_rider_dtor body_rider_dtor s10 OVERRIDE_00329970 f_00329970__generated;
        fake_bounds body_bounds s10 OVERRIDE_00329DC8 f_00329dc8__generated;
        fake_tri2 body_tri2 s10 OVERRIDE_0032AA28 f_0032aa28__generated;
        fake_delete body_delete s10 OVERRIDE_00317E50 f_00317e50__generated;
    }

    // A scrambled machine at `entry` (the game image for the `.sdata` floats, the gap table and
    // the box clip's tables), the fakes armed, the counters cleared, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        run_mapped(typed, entry, fakes::kernel_map, fix)
    }

    /// [`run`] with a map of the old body's calls.
    fn run_mapped(
        typed: fn(&mut Cpu),
        entry: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng),
    ) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
                c.pc = entry;
                elf_image(c);
                if entry == 0x0032_e4d0 {
                    crate::difftest::put_words(c, 0x004a_0374, &[EPS.0, TOL.0]);
                }
                arm(c);
                for cell in COUNTERS {
                    c.bus.write32(cell, 0);
                }
                fix(c, &mut r);
            },
            map,
            &[],
        );
    }

    // The result goes to RAM (the oracle compares RAM, not registers): all of `v0`, or `f0`.
    macro_rules! wrapped_v0 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! wrapped_f0 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    wrapped_v0!(new_aabb, a_sphere_tree_collide_aabb);
    wrapped_v0!(new_triangle, a_sphere_tree_collide_triangle);
    wrapped_v0!(new_sphere, a_sphere_tree_collide_sphere_tree);
    wrapped_v0!(new_seg_ctor, a_coll_segment_ctor);
    wrapped_v0!(new_overlaps, a_coll_segment_overlaps_aabb);
    wrapped_v0!(new_seg_tri, a_coll_segment_collide_triangle);
    wrapped_v0!(new_seg_aabb, a_coll_segment_collide_aabb);
    wrapped_v0!(new_hull_ctor, a_coll_hull_ctor);
    wrapped_v0!(new_tri2, a_coll_hull_collide_triangle2_sided);
    wrapped_f0!(new_diameter, a_coll_hull_get_diameter);

    // --- The scripts and the tree scene. -------------------------------------------------------------

    // The scripts of every fake (16 entries each). `safe`: the offset answers are pointers that can
    // be read through (a leaf lies on its tree, so the answer lands in the tree's own leaf
    // pointer and the fakes read through it); else any word (it only lands in a leaf's offset).
    fn build_scripts(c: &mut Cpu, r: &mut Rng, safe: bool) {
        for i in 0..16u32 {
            let any = r.next_u32();
            let word = if safe {
                pick(
                    r,
                    &[
                        0,
                        LEAF_A,
                        LEAF_B,
                        LEAF_C,
                        LEAF_D,
                        OPAQUE,
                        TREE_A + 0x70,
                        TREE_B + 0x70,
                    ],
                )
            } else {
                pick(r, &[0, 1, 0x8000_0000, 0xffff_ffff, any])
            };
            let mode = pick(r, &[0, 1, 2, 3, 0]);
            c.bus.write32(OFF_ANS + 8 * i, word);
            c.bus.write32(OFF_ANS + 8 * i + 4, mode);
            let v = ans64(r);
            c.bus.write64(AABB_ANS + 8 * i, v);
            let v = ans64(r);
            c.bus.write64(TREE_ANS + 8 * i, v);
            let v = ans64(r);
            c.bus.write64(TRIANGLE_ANS + 8 * i, v);
            let v = ans64(r);
            c.bus.write64(TRI2_ANS + 8 * i, v);
            let f = result_f(r);
            c.bus.write32(TRI_NODE_F + 8 * i, f);
            let mode = pick(r, &[0, 1, 1]);
            c.bus.write32(TRI_NODE_F + 8 * i + 4, mode);
            let f = result_f(r);
            c.bus.write32(SORT_F + 4 * i, f);
            let zero = r.next_u32() % 8 == 0;
            for lane in 0..4u32 {
                let v = if zero { 0 } else { small_f(r) };
                c.bus.write32(TRI2_Q + 0x10 * i + 4 * lane, v);
            }
        }
        for i in 0..6u32 {
            let w = r.next_u32();
            c.bus.write32(CTOR_W + 4 * i, w);
        }
        let w = r.next_u32();
        c.bus.write32(DTOR_W, w);
        for i in 0..8u32 {
            let v = r.edge_f32();
            c.bus.write32(BOUNDS_Q + 4 * i, v);
        }
    }

    // A stale flag: clear, one, the top bit or odd.
    fn stale(r: &mut Rng) -> u32 {
        let odd = r.next_u32() | 1;
        pick(r, &[0, 1, 0x8000_0000, odd])
    }

    // Two trees with four leaves and the scripts. A tree's leaf is one of its own leaves or (one
    // seed in eight) lies on the tree, so that its offset word is the tree's own leaf pointer;
    // the flags of all four leaves are random.
    fn tree_scene(c: &mut Cpu, r: &mut Rng) {
        for tree in [TREE_A, TREE_B] {
            fill(c, r, tree - 0x40, 0x80);
        }
        for leaf in [LEAF_A, LEAF_B, LEAF_C, LEAF_D] {
            fill(c, r, leaf, 0x40);
        }
        let mut safe = false;
        for (tree, leaf) in [(TREE_A, LEAF_A), (TREE_B, LEAF_C)] {
            let on_tree = r.next_u32() % 8 == 0;
            safe |= on_tree;
            let at = if on_tree {
                tree + TREE_LEAF - LEAF_OFFSET
            } else {
                leaf
            };
            c.bus.write32(tree + TREE_LEAF, at);
            let flag = stale(r);
            c.bus.write32(at + LEAF_STALE, flag);
        }
        for leaf in [LEAF_B, LEAF_D] {
            let flag = stale(r);
            c.bus.write32(leaf + LEAF_STALE, flag);
        }
        build_scripts(c, r, safe);
    }

    // --- SphereTree_CollideAABB. -----------------------------------------------------------------

    // Branches: the leaf's flag clear (the node walk only) or set (the offset computation first,
    // its answer stored into the leaf the tree points at afterwards: the fake may switch the tree
    // to another leaf); the leaf lying on the tree (the store lands on the tree's leaf pointer and
    // the walk reads the offset through it); the walk answering 0, a word, a high word only, minus
    // one or random 64 bits (all of `v0` is the result); `a0`..`a3` and `t0` with random upper
    // halves (the journal holds all 64 bits of the walk's `a0`..`a3` and `t0`..`t3`).
    #[test]
    fn sphere_tree_collide_aabb_boundary() {
        run(new_aabb, 0x0032_c928, &|c, r| {
            tree_scene(c, r);
            let regs = [
                TREE_A as u64 | high(r),
                ptr64(r),
                ptr64(r),
                ptr64(r),
                ptr64(r),
                0,
                0,
                0,
            ];
            call_args(c, regs);
        });
    }

    // --- SphereTree_CollideTriangle. -------------------------------------------------------------

    // Branches: the offset refresh as above; the sort leaving a float in the result cell that the
    // body clears afterwards (the node walk then leaves nothing, a negative float, minus zero, a
    // positive float or an edge float: the answer is 1 only for a float below zero); the two stack
    // words (`t1`, `t2`: whole random words, the low halves stored) in the frame the walk sees
    // (journalled with the leaf offset); `t0` and the others as whole 64-bit words.
    #[test]
    fn sphere_tree_collide_triangle_boundary() {
        run(new_triangle, 0x0032_ca78, &|c, r| {
            tree_scene(c, r);
            let regs = [
                TREE_A as u64 | high(r),
                ptr64(r),
                ptr64(r),
                ptr64(r),
                ptr64(r),
                word64(r),
                word64(r),
                0,
            ];
            call_args(c, regs);
        });
    }

    // --- SphereTree_CollideSphereTree. -----------------------------------------------------------

    // Branches: both trees' leaves refreshed (the other's with the same extra registers); the other
    // tree the same tree on one seed in six (the second refresh then reads what the first stored,
    // through the leaf the fake may have switched); the walk answering as above (all of `v0`);
    // `a0`..`a3` with random upper halves (journalled whole: `a0`..`a3` and `t0`..`t2`).
    #[test]
    fn sphere_tree_collide_sphere_tree_boundary() {
        run(new_sphere, 0x0032_cb58, &|c, r| {
            tree_scene(c, r);
            let other = if r.next_u32() % 6 == 0 {
                TREE_A
            } else {
                TREE_B
            };
            let regs = [
                TREE_A as u64 | high(r),
                other as u64 | high(r),
                ptr64(r),
                ptr64(r),
                0,
                0,
                0,
                0,
            ];
            call_args(c, regs);
        });
    }

    // --- ShellSortDesc_KeyVal. -------------------------------------------------------------------

    // Branches: every gap length (counts around the gaps: 0, 1 and 2 sort nothing; each gap
    // below the count runs); keys with many duplicates and the extreme words (signed compare);
    // values separate or overlapping the keys (`vals` a few words before or after `keys`: the loads
    // and stores go in the old body's order and the second array sees the first's stores); a
    // count with a negative upper half and a small lower one (a whole-register signed compare: no
    // work); the upper halves of both pointers random.
    #[test]
    fn shell_sort_desc_key_val_boundary() {
        run(a_shell_sort_desc_key_val, 0x0032_da40, &|c, r| {
            // The gap table the old body walks (`.data`, 0x44af98): the synthetic image holds
            // hash words there, on which its search for the first gap never ends.
            crate::difftest::put_words(c, 0x0044_af98, &GAPS);
            fill(c, r, KEYS - 0x40, 0x220);
            fill(c, r, VALS - 0x40, 0x220);
            for i in 0..512u32 {
                let dup = (r.next_u32() % 8).wrapping_sub(4);
                let any = r.next_u32();
                let v = pick(
                    r,
                    &[dup, dup, dup, any, 0x8000_0000, 0x7fff_ffff, 0xffff_ffff],
                );
                c.bus.write32(KEYS + 4 * i, v);
            }
            let small = (r.next_u32() % 300) as u64;
            let negative = 0xffff_fff0_0000_0000 | (2 + r.next_u32() % 60) as u64;
            let listed = pick(r, &COUNTS) as u64;
            let count = pick(r, &[listed, listed, small, small, negative]);
            let d = pick(r, &[-8i32, -3, -2, -1, 0, 1, 2, 3, 8]);
            let vals = if r.next_u32() % 3 == 0 {
                KEYS.wrapping_add((d * 4) as u32)
            } else {
                VALS
            };
            c.g[A0][0] = count;
            c.g[A1][0] = KEYS as u64 | high(r);
            c.g[A2][0] = vals as u64 | high(r);
        });
    }

    // A count above `i32::MAX` (a positive 64-bit one, or one with only its low word's top bit)
    // would run the old body off its gap table: the typed one halts the machine with a message.
    #[test]
    fn shell_sort_desc_key_val_huge_count_halts() {
        for count in [0x8000_0000u64, 0x1_0000_0000, 0x1_0000_0005] {
            let mut c = fresh();
            c.hooks.fatal = |c, _, _| c.cop0[0] = 0xdead;
            assert!(shell_sort_desc_key_val(&mut c, count, KEYS, VALS).is_err());
            assert_eq!(c.cop0[0], 0xdead);
        }
    }

    // --- CollSegment_ctor. -----------------------------------------------------------------------

    // The offsets into the segment where its own slots lie (a quadword operand there is
    // overwritten by the constructor's stores before it is read again).
    const SEG_SLOTS: [u32; 7] = [0x20, 0x30, 0x40, 0x60, 0x70, 0x80, 0x90];

    // Branches: none (a straight-line body). The two points are edge floats, with lanes equal or
    // sign-flipped between them (the `max`/`min` selects meet equal operands, `-0` and `+0`); at
    // addresses `+4`..`+12` (the quadword loads ignore the low bits, the lane loads do not); the
    // same point twice; one or both points inside the segment object itself (the constructor's
    // quadword stores change what the later loads see: the direction is read after the start is
    // stored, the box lanes after the maximum is stored); `this` unaligned one seed in three; the
    // upper halves of `this` and the pointers random.
    #[test]
    fn coll_segment_ctor_boundary() {
        run(new_seg_ctor, 0x0032_e100, &|c, r| {
            fill(c, r, SEG - 0x40, 0x80);
            fill(c, r, P0_Q - 0x40, 0x40);
            for i in 0..8u32 {
                let v = r.edge_f32();
                c.bus.write32(P0_Q + 4 * i, v);
            }
            let (k0, k1) = (4 * (r.next_u32() % 4), 4 * (r.next_u32() % 4));
            let (s0, s1) = (pick(r, &SEG_SLOTS), pick(r, &SEG_SLOTS));
            let (p0, p1) = match r.next_u32() % 6 {
                1 => (P0_Q + k0, P0_Q + k0),
                2 => (SEG + s0 + k0, P1_Q + k1),
                3 => (P0_Q + k0, SEG + s1 + k1),
                4 => (SEG + s0 + k0, SEG + s1 + k1),
                _ => (P0_Q + k0, P1_Q + k1),
            };
            for i in 0..3u32 {
                let a = c.bus.read32(p0 + 4 * i);
                match r.next_u32() % 3 {
                    0 => c.bus.write32(p1 + 4 * i, a),
                    1 => c.bus.write32(p1 + 4 * i, a ^ 0x8000_0000),
                    _ => {}
                }
            }
            let this = SEG
                + if r.next_u32() % 3 == 0 {
                    4 * (r.next_u32() % 4)
                } else {
                    0
                };
            c.f[12] = r.edge_f32();
            let state = r.next_u32() as u64 | high(r);
            let regs = [
                this as u64 | high(r),
                p0 as u64 | high(r),
                p1 as u64 | high(r),
                state,
                0,
                0,
                0,
                0,
            ];
            call_args(c, regs);
        });
    }

    // --- CollSegment_OverlapsAABB. ---------------------------------------------------------------

    // Branches: each axis failing on the low side (the start and the sum below the minimum) or the
    // high side (the maximum below both), passing when only one end is outside or both are
    // inside; all three axes passing (one seed in three has the box forced around the pool's
    // range); lanes from a small pool (so that comparisons come out equal and either way) with
    // edge floats one time in six; the start read as a lane (unmasked) and the sum as a quadword
    // (masked): `this` unaligned one seed in three; the box pointers unaligned one seed in four.
    #[test]
    fn coll_segment_overlaps_aabb_boundary() {
        run(new_overlaps, 0x0032_e288, &|c, r| {
            fill(c, r, SEG - 0x40, 0x80);
            fill(c, r, MIN_Q - 0x40, 0x40);
            let force = r.next_u32() % 3 == 0;
            for i in 0..4u32 {
                let (p, d, mn, mx) = (small_f(r), small_f(r), small_f(r), small_f(r));
                let (mn, mx) = if force {
                    (0xc040_0000, 0x4080_0000)
                } else {
                    (mn, mx)
                };
                c.bus.write32(SEG + SEG_P0 + 4 * i, p);
                c.bus.write32(SEG + SEG_DIR + 4 * i, d);
                c.bus.write32(MIN_Q + 4 * i, mn);
                c.bus.write32(MAX_Q + 4 * i, mx);
            }
            let this = SEG
                + if r.next_u32() % 3 == 0 {
                    4 * (r.next_u32() % 4)
                } else {
                    0
                };
            let k = if r.next_u32() % 4 == 0 { 4 } else { 0 };
            let regs = [
                this as u64 | high(r),
                (MIN_Q + k) as u64 | high(r),
                (MAX_Q + k) as u64 | high(r),
                0,
                0,
                0,
                0,
                0,
            ];
            call_args(c, regs);
        });
    }

    // --- CollSegment_ResetTransform. -------------------------------------------------------------

    // Branches: none (a straight-line leaf). Noise everywhere; `this` at `+4`..`+12` (the
    // quadword accesses ignore the low bits, the flag store at `+4` does not); the upper half of
    // `a0` random.
    #[test]
    fn coll_segment_reset_transform_boundary() {
        run(a_coll_segment_reset_transform, 0x0032_e4b8, &|c, r| {
            fill(c, r, SEG - 0x40, 0x80);
            let this = SEG + 4 * (r.next_u32() % 4);
            c.g[A0][0] = this as u64 | high(r);
        });
    }

    // --- CollSegment_CollideTriangle. ------------------------------------------------------------

    // Branches: the segment parallel to the plane (a zero direction or normal, or a tiny
    // `normal . dir`: nothing stored, 0); the time outside `[0, 1]` (stored, then 0); the time
    // inside (the hit point and the normal stored, `f12` the tolerance, the triangle
    // intersection called with `a0`..`a3`, `t0`..`t3` as the registers came and its whole `v0` as
    // the answer); outputs overlapping inputs the old body reads after storing them (the time over
    // the start, direction, normal, point or the hit/normal outputs: the start and direction are
    // read again for the hit point; the hit point over the start, direction, normal or point; the
    // normal output over any of those or the hit point: the normal is read again for the copy);
    // the intersection's journal holds the stored quadwords; upper halves of every register random.
    #[test]
    fn coll_segment_collide_triangle_boundary() {
        run(new_seg_tri, 0x0032_e4d0, &seg_tri_fixture);
    }

    // The value core on the quads the pointers name, against the old body with the real triangle
    // test (every fake answers with the real body): the same stores, the same answer. The
    // fixture's alias seeds (an output over an input) and the upper halves of the registers are
    // left out: the value form reads each input once, and its callers hand it values and the low
    // words of the output pointers.
    fn new_seg_tri_value(c: &mut Cpu) {
        let (this, p) = (arg(c, 0), arg(c, 1));
        let (n, hit, out_n, out_t) = (arg(c, 4), arg(c, 5), arg(c, 6), arg(c, 7));
        let tri = [p, arg(c, 2), arg(c, 3)].map(|a| rdq(c, a));
        let normal = rdq(c, n);
        let v = coll_segment_collide_triangle_value(c, this, tri, normal, hit, out_n, out_t);
        c.g[V0][0] = u64::from(v);
        c.bus.write64(RESULT, u64::from(v));
        ret(c);
    }

    /// The old body's triangle intersection by address (the value form tests on values): not
    /// compared.
    fn seg_tri_value_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == TRIANGLE_INTERSECT {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    #[test]
    fn coll_segment_collide_triangle_value_boundary() {
        run_mapped(
            new_seg_tri_value,
            0x0032_e4d0,
            seg_tri_value_map,
            &|c, r| {
                ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                    .hw
                    .vu0
                    .fallback = Some(ssx3_ps2::vu::vu0lib::run);
                c.bus.write32(GATE, 0);
                seg_tri_fixture(c, r);
                // Plain pointers: no output over an input, no upper halves.
                let (n, hit, out_n, out_t) = (TRI, TRI + 0x20, TRI + 0x30, TRI + 0x40);
                let regs = [
                    SEG,
                    TRI + 0x10,
                    TRI + 0x50,
                    TRI + 0x60,
                    n,
                    hit,
                    out_n,
                    out_t,
                ];
                call_args(c, regs.map(sx));
            },
        );
    }

    fn seg_tri_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SEG - 0x40, 0x80);
        fill(c, r, TRI - 0x40, 0x40);
        build_scripts(c, r, false);
        let p0 = [rnd(r, -3.0, 3.0), rnd(r, -3.0, 3.0), rnd(r, -3.0, 3.0), 1.0];
        let mut dir = [
            rnd(r, -4.0, 4.0),
            rnd(r, -4.0, 4.0),
            rnd(r, -4.0, 4.0),
            rnd(r, -1.0, 1.0),
        ];
        let mut n = [
            rnd(r, -1.0, 1.0),
            rnd(r, -1.0, 1.0),
            rnd(r, -1.0, 1.0),
            rnd(r, -1.0, 1.0),
        ];
        if r.next_u32() % 12 == 0 {
            dir = [0.0; 4];
        }
        if r.next_u32() % 12 == 0 {
            n = [0.0; 4];
        }
        let t = pick(r, &[-0.5f32, 0.25, 0.5, 0.75, 1.5, 0.0, 1.0, 0.999]);
        let p = [
            p0[0] + dir[0] * t,
            p0[1] + dir[1] * t,
            p0[2] + dir[2] * t,
            rnd(r, -1.0, 1.0),
        ];
        put_v(c, SEG + SEG_P0, p0);
        put_v(c, SEG + SEG_DIR, dir);
        put_v(c, TRI, n);
        put_v(c, TRI + 0x10, p);
        let (n_at, p_at) = (TRI, TRI + 0x10);
        let (mut hit, mut out_n, mut out_t) = (TRI + 0x20, TRI + 0x30, TRI + 0x40);
        let k = 4 * (r.next_u32() % 4);
        if r.next_u32() % 3 == 0 {
            out_t = pick(r, &[SEG + SEG_P0, SEG + SEG_DIR, n_at, p_at, hit, out_n]) + k;
        }
        let k = 4 * (r.next_u32() % 4);
        if r.next_u32() % 3 == 0 {
            hit = pick(r, &[SEG + SEG_P0, SEG + SEG_DIR, n_at, p_at]) + k;
        }
        let k = 4 * (r.next_u32() % 4);
        if r.next_u32() % 3 == 0 {
            out_n = pick(r, &[SEG + SEG_P0, SEG + SEG_DIR, n_at, p_at, hit]) + k;
        }
        let regs = [
            SEG as u64 | high(r),
            p_at as u64 | high(r),
            ptr64(r),
            ptr64(r),
            n_at as u64 | high(r),
            hit as u64 | high(r),
            out_n as u64 | high(r),
            out_t as u64 | high(r),
        ];
        call_args(c, regs);
    }

    // --- CollSegment_CollideAABB. ----------------------------------------------------------------

    // The offsets of the words in a hit record that the clip stores (it writes 0x80 bytes).
    const HIT_FIELDS: [u32; 16] = [
        0x00, 0x10, 0x20, 0x30, 0x40, 0x44, 0x4c, 0x50, 0x54, 0x58, 0x5c, 0x60, 0x64, 0x68, 0x6c,
        0x70,
    ];

    // Branches: every axis parallel (skipped, tiny directions included), inside the slab or not,
    // the entry and exit swapped (the box entered from its high side: the face index +1) or not,
    // the interval narrowed from either end or not, the early misses (empty interval, ends
    // before 0, starts after 1); the entry record only (the segment starts inside), the exit
    // record only, both (written 0x80 apart), neither; the face table built (flag zero) or read as
    // it is (flag one, two, the top bit) with noise in the table and the record quadword; edge
    // floats for everything; a third of the seeds put one of the records' words on another
    // operand (the box-record quadword, a face normal, the segment's start or direction: the
    // later stores and reads follow the old order, the second record included); `this` and the
    // pointers with random upper halves.
    #[test]
    fn coll_segment_collide_aabb_boundary() {
        run(new_seg_aabb, 0x0032_e690, &|c, r| {
            fill(c, r, SEG - 0x40, 0x80);
            fill(c, r, OUT - 0x40, 0x60);
            fill(c, r, FACE_NORMALS, 24);
            fill(c, r, RECORD_BOX, 4);
            let flag = pick(r, &[0, 1, 2, 0x8000_0000]);
            c.bus.write32(FACE_NORMALS_READY, flag);
            let half: [f32; 3] = std::array::from_fn(|_| rnd(r, 0.5, 3.0));
            let axis = (r.next_u32() % 3) as usize;
            let sign = pick(r, &[-1.0f32, 1.0]);
            let mut p0: [f32; 4] = std::array::from_fn(|i| {
                if i < 3 {
                    rnd(r, -half[i], half[i])
                } else {
                    1.0
                }
            });
            let mut dir: [f32; 4] = std::array::from_fn(|i| {
                if i < 3 {
                    rnd(r, -6.0, 6.0)
                } else {
                    rnd(r, -1.0, 1.0)
                }
            });
            match r.next_u32() % 6 {
                0 => {
                    dir = std::array::from_fn(|i| {
                        if i < 3 {
                            pick(r, &[0.0f32, 1e-12, -1e-12])
                        } else {
                            0.0
                        }
                    })
                }
                2 => {
                    p0[axis] = -sign * (half[axis] + 3.0);
                    dir = std::array::from_fn(|i| {
                        if i == axis {
                            sign * (2.0 * half[axis] + 8.0)
                        } else if i < 3 {
                            rnd(r, -0.5, 0.5)
                        } else {
                            0.0
                        }
                    });
                }
                3 => {
                    p0 = [10.0, 10.0, 10.0, 1.0];
                    dir = [1.0, 0.5, 0.0, 0.0];
                }
                5 => {
                    for d in dir.iter_mut().take(3) {
                        if r.next_u32() % 3 == 0 {
                            *d = 0.0;
                        }
                    }
                }
                _ => {}
            }
            put_v(c, SEG + SEG_P0, p0);
            put_v(c, SEG + SEG_DIR, dir);
            put_v(c, MIN_Q, [-half[0], -half[1], -half[2], 1.0]);
            put_v(c, MAX_Q, [half[0], half[1], half[2], 1.0]);
            if r.next_u32() % 6 == 4 {
                for a in [SEG + SEG_P0, SEG + SEG_DIR, MIN_Q, MAX_Q] {
                    for i in 0..4u32 {
                        let v = r.edge_f32();
                        c.bus.write32(a + 4 * i, v);
                    }
                }
            }
            let mut out = OUT;
            if r.next_u32() % 3 == 0 {
                let face = 16 * (r.next_u32() % 6);
                let target = pick(
                    r,
                    &[RECORD_BOX, FACE_NORMALS + face, SEG + SEG_P0, SEG + SEG_DIR],
                );
                let second = pick(r, &[0, 0x80]);
                let field = pick(r, &HIT_FIELDS);
                out = target
                    .wrapping_sub(second)
                    .wrapping_sub(field)
                    .wrapping_add(4 * (r.next_u32() % 4));
            }
            let regs = [
                SEG as u64 | high(r),
                MIN_Q as u64 | high(r),
                MAX_Q as u64 | high(r),
                out as u64 | high(r),
                0,
                0,
                0,
                0,
            ];
            call_args(c, regs);
        });
    }

    // --- CollHull_ctor. --------------------------------------------------------------------------

    // Branches: none apart from the flag: zero (state 1) or not (state 0), tested on all 64 bits
    // (`1 << 32` has a zero low word); the tree as an address, as any 64-bit word, as a negative
    // word (passed on sign-extended), as minus one; the rider sphere tree constructor and the
    // bounds as fakes (the constructor writes the state, flags, vtable and tree words after
    // the old body's earlier stores and before its later ones: the order of the stores shows;
    // the bounds write the two quadwords the centre is made from); `this` unaligned one seed in
    // three; answers `this` whole.
    #[test]
    fn coll_hull_ctor_boundary() {
        run(new_hull_ctor, 0x0032_f650, &|c, r| {
            build_scripts(c, r, false);
            fill(c, r, HULL_OBJ - 0x40, 0x80);
            fill(c, r, HULL_TREE_OBJ - 0x40, 0x80);
            let k = if r.next_u32() % 3 == 0 {
                4 * (r.next_u32() % 4)
            } else {
                0
            };
            let any = word64(r);
            let flag = pick(r, &[0, 1, 2, 1 << 32, 0x8000_0000, u64::MAX, any]);
            let low = HULL_TREE_OBJ as u64 | high(r);
            let junk = word64(r);
            let tree = pick(r, &[low, junk, sx(0x8000_1230), u64::MAX]);
            call_args(
                c,
                [(HULL_OBJ + k) as u64 | high(r), tree, flag, 0, 0, 0, 0, 0],
            );
        });
    }

    // --- CollHull_dtor. --------------------------------------------------------------------------

    // Branches: bit 0 of the flags clear (no delete) or set (the object deleted, with `a0` the
    // whole register it came as); the flags 0, 1, 2, 3 or a random 64-bit word; the vtable store
    // before the rider sphere tree destructor (which overwrites it with a scripted word: the
    // order shows); upper half of `a0` random.
    #[test]
    fn coll_hull_dtor_boundary() {
        run(a_coll_hull_dtor, 0x0032_f708, &|c, r| {
            build_scripts(c, r, false);
            fill(c, r, HULL_OBJ - 0x40, 0x80);
            let any = word64(r);
            let flags = pick(r, &[0, 1, 2, 3, any]);
            c.g[A0][0] = HULL_OBJ as u64 | high(r);
            c.g[A1][0] = flags;
        });
    }

    // --- CollHull_GetDiameter. -------------------------------------------------------------------

    // Branches: the state zero (minus one), nonzero or the top bit only (the tree's bound doubled,
    // an edge float: zero, denormals, exponent 255, ones, integers); upper half of `a0` random.
    #[test]
    fn coll_hull_get_diameter_boundary() {
        run(new_diameter, 0x0032_f8c0, &|c, r| {
            fill(c, r, HULL_OBJ - 0x40, 0x80);
            fill(c, r, HULL_TREE_OBJ - 0x40, 0x80);
            let any = r.next_u32();
            let state = pick(r, &[0, 1, 0x8000_0000, any]);
            c.bus.write32(HULL_OBJ + VOL_STATE, state);
            c.bus.write32(HULL_OBJ + HULL_TREE, HULL_TREE_OBJ);
            let v = r.edge_f32();
            c.bus.write32(HULL_TREE_OBJ + TREE_BOUND, v);
            c.g[A0][0] = HULL_OBJ as u64 | high(r);
        });
    }

    // --- CollHull_CollideTriangle2Sided. ---------------------------------------------------------

    // Branches: the triangle test answering 0 (nothing more: 0), or any other 64-bit value (a
    // high word only included: the zero test is on all of `v0`) and then the normal from the
    // frame buffer normalised (a zero normal included: the VU divide of one by zero); the tree word
    // an address, an opaque pointer, a word with the top bit or minus one (passed on
    // sign-extended); the extra registers passed on whole (`t0`, `t1` to the buffer's slot, `t3`);
    // the length output overlapping the output direction (`+4`..`+12`; the normal is read again
    // after the length is stored); upper halves of `a0`, the
    // outputs random.
    #[test]
    fn coll_hull_collide_triangle2_sided_boundary() {
        run(new_tri2, 0x0032_f990, &|c, r| {
            build_scripts(c, r, false);
            fill(c, r, HULL_OBJ - 0x40, 0x80);
            fill(c, r, TRI - 0x40, 0x40);
            let low = 0x8000_0000 | (r.next_u32() & 0xfff0);
            let tree = pick(r, &[HULL_TREE_OBJ, OPAQUE, low, 0xffff_ffff]);
            c.bus.write32(HULL_OBJ + HULL_TREE, tree);
            let k = 4 * (r.next_u32() % 4);
            let out_len = match r.next_u32() % 6 {
                0 | 1 => TRI + k,
                _ => TRI + 0x40,
            };
            let regs = [
                HULL_OBJ as u64 | high(r),
                ptr64(r),
                ptr64(r),
                ptr64(r),
                ptr64(r),
                word64(r),
                TRI as u64 | high(r),
                out_len as u64 | high(r),
            ];
            call_args(c, regs);
        });
    }
}
