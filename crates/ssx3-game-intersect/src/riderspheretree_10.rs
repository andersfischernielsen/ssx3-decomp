//! `src/intersect/riderspheretree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-riderspheretree-10`): the sphere's two-sided triangle test
//! (`CollSphere_CollideTriangle2Sided`), the negated dot product (`Vec3_NegDot`), the closest
//! point on a segment, the sphere tree's node recursion, child sorting and plane test
//! (`SphereTree_CollideTreeNode`, `_SortChildOrder`, `_CollidePlane`), the world line's
//! transform (`cWorldLine_Transform`) and the segment/sphere-tree test that always answers 0
//! (`CollSegment_CollideSphereTree`).
//!
//! The sphere tree, its info record, the world line and the sphere stay in guest RAM where the
//! register-level code still reads them, through the named offsets below. The collision
//! primitives these functions call (the plane distance, the triangle intersection and its edge
//! test, the sphere node and the plane collision, the bit tree allocator, the shell sort) are
//! still register-level: `gcall` by address, with the registers the old bodies set for them
//! (`t0`..`t2` of the node and plane calls, `f12` of the radius and of the triangle test's
//! literal) set the same way, so the call logs match the old bodies'.
//!
//! The VU0 macro code (plane scaling and subtraction, the four-lane dot product, `rsqrt`/`sqrt`
//! through `Q`, the matrix transform) goes through `VuF32` lane by lane in the old instruction
//! order; the FPU arithmetic that reaches RAM or a branch (the sign test, the radius minus the
//! distance, the scale of the transform, the `cvt.w.s` of the sort keys) goes through `FpuF32`.
//! The vector scratch is Rust values. The buffers a register-level callee reads or fills (the
//! distance slot, the node centre, the sort keys, the cleared plane) are guest memory lent below
//! `sp` (`scratch::lend`), only as much as the callee reads.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (all restored by
//! the old bodies), the dead scratch copies of the VU0 results the old bodies bounce through
//! their stack (including the unread `sq` in `CollideTriangle2Sided`), the VU0 registers,
//! accumulator and `Q`, the FPU leftovers and condition bit, `v0` of `Vec3_NegDot` and the void
//! functions, the stale argument registers the old bodies leave for callees that do not read
//! them (`a1`..`a3` of the allocator and the shell sort), and the callee-saved `f20` of the tree
//! node recursion (restored by the old body).
//!
//! Whole registers: `SphereTree_CollideTreeNode` takes `this`, `other`, the depth and the two
//! extra arguments as 64-bit registers: the old body compares the depth as one (signed, against
//! the info's sign-extended limit and 4) and passes the others on unchanged, with the low-word
//! arithmetic where its `mult`/`addiu`/`addu` have it. The other functions take their arguments
//! as the low words callers always pass sign-extended.

use crate::abi::{ret, set_fret, set_reg, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `SphereTree_CollideSphereNode(other, centre quad, other + 0x80, 0, t0 = 0, t1, t2; f12 = radius)`.
const COLLIDE_SPHERE_NODE: u32 = 0x0032_cdb0;
/// `SphereTree_CollideTreeNode`: the recursion.
const COLLIDE_TREE_NODE: u32 = 0x0032_cbf8;
/// `SphereTree_CheckPlaneCollision(tree, plane, tree + 0x80, 0, t0 = 0, t1 = push, t2 = contact)`.
const CHECK_PLANE_COLLISION: u32 = 0x0032_d208;

/// The game's `gp`: the `.lit4` constants are read at `gp - off`.
const GP_BASE: u32 = 0x004a_30f0;
/// The literal at `gp - 0x2d6c`, passed to the triangle test in `f12`.
const LIT_TOLERANCE: u32 = 0x2d6c;

// --- Guest layouts (`devvydont-ssx3/include/intersect/spheretree.h`, `worldsphere.h`). --------

/// `SphereTree`: eight axis quads from 0, the transformed centre, the scale, the worst case
/// distance of the last plane test, the info record and the child sort order (eight words).
const ST_CENTER: u32 = 0x80;
const ST_SCALE: u32 = 0x90;
const ST_WORST_CASE: u32 = 0x94;
const ST_TREE_INFO: u32 = 0x98;
const ST_SORT_ORDER: u32 = 0x9c;
/// `tSphTreeInfo`: the compressed flag, the depth limit, the level table and the bit tree.
const TI_IS_COMPRESSED: u32 = 0x8;
const TI_DEPTH: u32 = 0xc;
const TI_LEVELS: u32 = 0x20;
const TI_BIT_TREE: u32 = 0x28;
/// One level of the table is 12 bytes: the radius, the child centre step and the index stride.
const LEVEL_SIZE: u32 = 12;
const LV_RADIUS: u32 = 0x0;
const LV_STRIDE: u32 = 0x8;
/// The centre step of the children of level `d` sits in the entry of level `d + 1` (+4 + 12).
const LV_CHILD_STEP: u32 = 0x10;
/// The deepest level the node recursion visits (exclusive); compared against the whole register.
const MAX_DEPTH: i64 = 4;

/// `cWorldSphere`: the centre and radius, then the untransformed ones.
const WS_CENTER: u32 = 0x60;
const WS_RADIUS: u32 = 0x70;
/// `cWorldLine`: the end points, the "transformed" flag, the untransformed end points.
const WL_START: u32 = 0x60;
const WL_END: u32 = 0x70;
const WL_TRANSFORMED: u32 = 0x4;
const WL_ORIG_START: u32 = 0x80;
const WL_ORIG_END: u32 = 0x90;
/// `CollideSphereNode`'s other-sphere centre.
const OTHER_CENTER: u32 = 0x80;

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

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`) and back.
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw` (or `vmulq`): every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `gcall` with whole 64-bit argument registers (the tree node hands `this`, `other` and its
/// extras on as it got them) and the whole `v0`.
fn gcall64(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

// --- The functions. ----------------------------------------------------------------------------

/// `CollSphere_CollideTriangle2Sided(this, a, b, c, plane*, out pos*, out dir*, out dist*)`
/// (0x32ffa0): the signed distance of the sphere centre to the plane (the plane distance
/// callee fills it); the plane is flipped to face the centre, the contact point on the plane
/// is stored first, then it is tested against the triangle and, if outside, against its edges.
/// On a hit the contact direction (the flipped plane) and the penetration depth (radius minus
/// the distance) are stored and 1 is returned.
#[allow(clippy::too_many_arguments)]
pub fn coll_sphere_collide_triangle_2sided(
    c: &mut Cpu,
    this: u32,
    p0: u32,
    p1: u32,
    p2: u32,
    plane: u32,
    out_pos: u32,
    out_dir: u32,
    out_dist: u32,
) -> R<bool> {
    let mut dir = rdq(c, plane);
    lend(c, 0x10, |c, slot| {
        if crate::riderspheretree_4::call_coll_sphere_plane_distance(c, this, plane, p0, slot)? == 0
        {
            return Ok(false);
        }
        let mut dist = rdf(c, slot);
        if dist.lt(FpuF32::ZERO) {
            dist = -dist;
            dir = vscale(dir, VuF32(0xbf80_0000));
        }
        let offset = vscale(dir, vu(dist));
        let center = rdq(c, this.wrapping_add(WS_CENTER));
        wrq(c, out_pos, vsub(center, offset));
        c.f[12] = lit(c, LIT_TOLERANCE).0;
        let hit = crate::riderspheretree::call_vu0_triangle_intersect(c, p0, p1, p2, out_pos)? != 0
            || crate::riderspheretree_4::call_coll_sphere_hits_triangle_edges(c, this, p0, p1, p2)?
                != 0;
        if !hit {
            return Ok(false);
        }
        wrq(c, out_dir, dir);
        let radius = rdf(c, this.wrapping_add(WS_RADIUS));
        wrf(c, out_dist, radius - dist);
        Ok(true)
    })
}

/// `Vec3_NegDot(a, b)` (0x3300f8): minus the four-lane dot product, in `f0`.
pub fn vec3_neg_dot(c: &mut Cpu, a: u32, b: u32) -> FpuF32 {
    let (qa, qb) = (rdq(c, a), rdq(c, b));
    -fp(vdot(qa, qb))
}

/// `ClosestPointOnSegment(out, a, b, p)` (0x330128): the point of the segment `a`..`b` nearest
/// to `p`: `a` when the projection is at or before it, `b` when at or past the segment length,
/// `a + dir * t` between. `out` may alias an input (every input is read before it is written).
/// Returns `out` as it came: the old body answers `move v0, a0`, the whole register, while only
/// its low word addresses memory.
pub fn closest_point_on_segment(c: &mut Cpu, out: u64, a: u32, b: u32, p: u32) -> u64 {
    let qp = rdq(c, p);
    let qa = rdq(c, a);
    let to_p = vsub(qp, qa);
    let qb = rdq(c, b);
    let seg = vsub(qb, qa);
    let q = VuF32::rsqrt(VuF32::ONE, vdot(seg, seg));
    let dir = vscale(seg, q);
    let t = fp(vdot(dir, to_p));
    let len = fp(VuF32::sqrt(vdot(seg, seg)));
    let point = if t.le(FpuF32::ZERO) {
        qa
    } else if len.le(t) {
        qb
    } else {
        vadd(qa, vscale(dir, vu(t)))
    };
    wrq(c, out as u32, point);
    out
}

/// `SphereTree_CollideTreeNode(this, other, pos*, depth, node offset, a5, a6)` (0x32cbf8): walks
/// the eight children of a node whose bit in the node's mask byte is set, down to depth 4 or the
/// info's depth limit. Each child's centre is `*pos + axis[i] * step(depth)`; the sphere node
/// test runs on it with the radius scaled by the tree's scale, and a hit recurses into the
/// child's node. Answers 1 as soon as a child's recursion does, or when there is nothing to
/// walk (depth at the limit or 4, an empty mask); 0 when no child hits.
///
/// `this`, `other`, `depth` and the two extras are whole registers, as the old body gets them:
/// `depth` is compared as a signed 64-bit value (against the sign-extended limit and 4), so a
/// caller's upper half counts; the level offset and the child's depth (`depth + 1`, sign-extended
/// from 32 bits) only use its low word, and the addresses only the low words of `this`, `other`
/// and the offset. `this`, `other` and the extras are handed on to the callees unchanged.
#[allow(clippy::too_many_arguments)]
pub fn sphere_tree_collide_tree_node(
    c: &mut Cpu,
    this: u64,
    other: u64,
    pos: u32,
    depth: u64,
    node_off: u32,
    extra0: u64,
    extra1: u64,
) -> R<bool> {
    let (this_at, other_at) = (this as u32, other as u32);
    let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
    let node = rd32(c, info.wrapping_add(TI_BIT_TREE)).wrapping_add(node_off);
    let limit = rd32(c, info.wrapping_add(TI_DEPTH)) as i32 as i64;
    let mask = c.lbu(node) as u32;
    if (depth as i64) >= limit || (depth as i64) >= MAX_DEPTH || mask == 0 {
        return Ok(true);
    }
    let level = (depth as u32).wrapping_mul(LEVEL_SIZE);
    let levels = rd32(c, info.wrapping_add(TI_LEVELS));
    let step = rdf(c, levels.wrapping_add(level).wrapping_add(LV_CHILD_STEP));
    lend(c, 0x20, |c, buf| {
        for i in 0..8u32 {
            if (mask >> i) & 1 == 0 {
                continue;
            }
            let axis = rdq(c, this_at.wrapping_add(16 * i));
            let centre = vadd(rdq(c, pos), vscale(axis, vu(step)));
            wrq(c, buf, centre);
            wrq(c, buf.wrapping_add(0x10), centre);
            let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
            let levels = rd32(c, info.wrapping_add(TI_LEVELS));
            let radius = rdf(c, levels.wrapping_add(level).wrapping_add(LV_RADIUS));
            let scale = rdf(c, this_at.wrapping_add(ST_SCALE));
            c.f[12] = (radius * scale).0;
            c.g[T0][0] = 0;
            c.g[T1][0] = extra0;
            c.g[T2][0] = extra1;
            let args = [other, sx(buf), sx(other_at.wrapping_add(OTHER_CENTER)), 0];
            if gcall64(c, COLLIDE_SPHERE_NODE, args)? == 0 {
                continue;
            }
            let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
            let levels = rd32(c, info.wrapping_add(TI_LEVELS));
            let stride = rd32(c, levels.wrapping_add(level).wrapping_add(LV_STRIDE));
            let child = (i + 1).wrapping_mul(stride).wrapping_add(node_off);
            c.g[T0][0] = sx(child);
            c.g[T1][0] = extra0;
            c.g[T2][0] = extra1;
            let next = sx((depth as u32).wrapping_add(1));
            if gcall64(c, COLLIDE_TREE_NODE, [this, other, sx(buf), next])? != 0 {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

/// `SphereTree_SortChildOrder(this, dir*)` (0x32db40): the child order along the direction. The
/// keys of the first four axes are the truncated dot products with the direction times -1000,
/// the last four their negations; the order array is `0..8` and the shell sort puts it in
/// descending key order.
pub fn sphere_tree_sort_child_order(c: &mut Cpu, this: u32, dir: u32) -> R<()> {
    let scaled = vscale(rdq(c, dir), VuF32(0xc47a_0000));
    let order = this.wrapping_add(ST_SORT_ORDER);
    let mut keys = [0u32; 8];
    for i in 0..4u32 {
        let axis = rdq(c, this.wrapping_add(16 * i));
        let key = fp(vdot(axis, scaled)).to_i32();
        keys[i as usize] = key as u32;
        keys[7 - i as usize] = key.wrapping_neg() as u32;
        wr32(c, order.wrapping_add(4 * i), i);
        wr32(c, order.wrapping_add(4 * (7 - i)), 7 - i);
    }
    lend(c, 0x20, |c, buf| {
        for (i, key) in keys.into_iter().enumerate() {
            wr32(c, buf.wrapping_add(4 * i as u32), key);
        }
        crate::riderspheretree_3::call_shell_sort_desc_key_val(c, 8, buf, order)?;
        Ok(())
    })
}

/// `SphereTree_CollidePlane(this, plane*, out push, out contact)` (0x32c9b8): unpacks the bit
/// tree of a compressed tree, sorts the children along the plane normal (w cleared), clears the
/// worst case distance, runs the plane collision and answers whether the worst case came out
/// negative.
pub fn sphere_tree_collide_plane(
    c: &mut Cpu,
    this: u32,
    plane: u32,
    out_push: u32,
    out_contact: u32,
) -> R<bool> {
    let info = rd32(c, this.wrapping_add(ST_TREE_INFO));
    if rd32(c, info.wrapping_add(TI_IS_COMPRESSED)) != 0 {
        let bits = crate::riderspheretree_9::call_sphere_tree_cache_get_masks(c, info)?;
        let info = rd32(c, this.wrapping_add(ST_TREE_INFO));
        wr32(c, info.wrapping_add(TI_BIT_TREE), bits);
    }
    let mut normal = rdq(c, plane);
    normal[3] = VuF32::ZERO;
    lend(c, 0x10, |c, buf| -> R<()> {
        wrq(c, buf, normal);
        call_sphere_tree_sort_child_order(c, this, buf)?;
        Ok(())
    })?;
    wr32(c, this.wrapping_add(ST_WORST_CASE), 0);
    c.g[T0][0] = 0;
    c.g[T1][0] = sx(out_push);
    c.g[T2][0] = sx(out_contact);
    let args = [this, plane, this.wrapping_add(ST_CENTER), 0];
    gcall(c, CHECK_PLANE_COLLISION, args)?;
    Ok(rdf(c, this.wrapping_add(ST_WORST_CASE)).lt(FpuF32::ZERO))
}

/// One end point of the world line through the matrix (rows at `mat`, `+0x10`, `+0x20`,
/// `+0x30`): `mula`/`madda`/`madda`/`madd` per lane, then the FPU product with the scale (1.0
/// in w).
fn transform_point(c: &mut Cpu, mat: u32, p: V4, scale: [FpuF32; 4]) -> V4 {
    let rows = [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(0x10)),
        rdq(c, mat.wrapping_add(0x20)),
        rdq(c, mat.wrapping_add(0x30)),
    ];
    std::array::from_fn(|l| {
        let acc = rows[0][l] * p[0];
        let acc = VuF32::madd(acc, rows[1][l], p[1]);
        let acc = VuF32::madd(acc, rows[2][l], p[2]);
        let acc = VuF32::madd(acc, rows[3][l], p[3]);
        vu(fp(acc) * scale[l])
    })
}

/// `cWorldLine_Transform(this, matrix*, scale)` (0x32e398): the line's untransformed end points
/// through the matrix, scaled (x, y and z by `scale`, w by 1.0), into the current end points;
/// the "transformed" flag is set before the second one is stored.
pub fn cworldline_transform(c: &mut Cpu, this: u32, mat: u32, scale: FpuF32) {
    let scale = [scale, scale, scale, FpuF32::ONE];
    let p = rdq(c, this.wrapping_add(WL_ORIG_START));
    let start = transform_point(c, mat, p, scale);
    wrq(c, this.wrapping_add(WL_START), start);
    let p = rdq(c, this.wrapping_add(WL_ORIG_END));
    let end = transform_point(c, mat, p, scale);
    wr32(c, this.wrapping_add(WL_TRANSFORMED), 1);
    wrq(c, this.wrapping_add(WL_END), end);
}

/// `CollSegment_CollideSphereTree` (0x32e688): never collides.
pub fn coll_segment_collide_sphere_tree() -> u32 {
    0
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_coll_sphere_collide_triangle_2sided(c: &mut Cpu) {
    adapt(c, e_coll_sphere_collide_triangle_2sided)
}

fn e_coll_sphere_collide_triangle_2sided(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        coll_sphere_collide_triangle_2sided(
            c,
            a.w(0),
            a.w(1),
            a.w(2),
            a.w(3),
            a.w(4),
            a.w(5),
            a.w(6),
            a.w(7),
        )
        .map(u32::from)?,
    ))
}

fn a_vec3_neg_dot(c: &mut Cpu) {
    adapt(c, e_vec3_neg_dot)
}

fn e_vec3_neg_dot(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(vec3_neg_dot(c, a.w(0), a.w(1))))
}

fn a_closest_point_on_segment(c: &mut Cpu) {
    adapt(c, e_closest_point_on_segment)
}

fn e_closest_point_on_segment(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(closest_point_on_segment(
        c,
        a.d(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )))
}

fn a_sphere_tree_collide_tree_node(c: &mut Cpu) {
    adapt(c, e_sphere_tree_collide_tree_node)
}

fn e_sphere_tree_collide_tree_node(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        sphere_tree_collide_tree_node(c, a.d(0), a.d(1), a.w(2), a.d(3), a.w(4), a.d(5), a.d(6))
            .map(u32::from)?,
    ))
}

fn a_sphere_tree_sort_child_order(c: &mut Cpu) {
    adapt(c, e_sphere_tree_sort_child_order)
}

fn e_sphere_tree_sort_child_order(c: &mut Cpu, a: &Args) -> Done {
    sphere_tree_sort_child_order(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_sphere_tree_collide_plane(c: &mut Cpu) {
    adapt(c, e_sphere_tree_collide_plane)
}

fn e_sphere_tree_collide_plane(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        sphere_tree_collide_plane(c, a.w(0), a.w(1), a.w(2), a.w(3)).map(u32::from)?,
    ))
}

fn a_cworldline_transform(c: &mut Cpu) {
    adapt(c, e_cworldline_transform)
}

fn e_cworldline_transform(c: &mut Cpu, a: &Args) -> Done {
    cworldline_transform(c, a.w(0), a.w(1), a.f(0));
    Ok(Out::VOID)
}

fn a_coll_segment_collide_sphere_tree(c: &mut Cpu) {
    adapt(c, e_coll_segment_collide_sphere_tree)
}

fn e_coll_segment_collide_sphere_tree(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, coll_segment_collide_sphere_tree());
    Ok(Out::VOID)
}

/// SphereTree_SortChildOrder called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sphere_tree_sort_child_order(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0032db40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sphere_tree_sort_child_order)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = sphere_tree_sort_child_order(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Vec3_NegDot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vec3_neg_dot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003300f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vec3_neg_dot)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = vec3_neg_dot(c, x0, x1);
        set_fret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ClosestPointOnSegment called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_closest_point_on_segment(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00330128;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_closest_point_on_segment)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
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
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = closest_point_on_segment(c, ssx3_ee_rt::cpu::sx(x0), x1, x2, x3);
        set_reg(c, V0, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0032_ffa0,
        a_coll_sphere_collide_triangle_2sided,
        "CollSphere_CollideTriangle2Sided",
    ),
    (0x0033_00f8, a_vec3_neg_dot, "Vec3_NegDot"),
    (
        0x0033_0128,
        a_closest_point_on_segment,
        "ClosestPointOnSegment",
    ),
    (
        0x0032_cbf8,
        a_sphere_tree_collide_tree_node,
        "SphereTree_CollideTreeNode",
    ),
    (
        0x0032_db40,
        a_sphere_tree_sort_child_order,
        "SphereTree_SortChildOrder",
    ),
    (
        0x0032_c9b8,
        a_sphere_tree_collide_plane,
        "SphereTree_CollidePlane",
    ),
    (0x0032_e398, a_cworldline_transform, "cWorldLine_Transform"),
    (
        0x0032_e688,
        a_coll_segment_collide_sphere_tree,
        "CollSegment_CollideSphereTree",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, fall_back_from, hook};
    use crate::difftest::{DATA, Rng, elf_image, fill, put_vec};

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8050;
    const MAGIC: u32 = 0x5e0a_0005;
    /// The call counter, the script of answers the fakes read (the plane test reads the first
    /// four words by name), the word the wrappers store the result in, and the fakes' log: one
    /// 0x80-byte slot per call (see `node_call` for the layout).
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    const RESULT: u32 = DATA + 0x10ff0;
    const FAKE_LOG: u32 = DATA + 0x11000;
    const SLOT: u32 = 0x80;
    /// The integer argument registers `a0`..`a3`, `t0`..`t3`.
    const ARG_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    /// Fixture data (all 16-aligned).
    const SELF: u32 = DATA + 0x20000;
    const INFO: u32 = DATA + 0x20200;
    /// The level table: `LEVELS` sits in the middle of a filled span, so the depths -2 .. 6 all
    /// read defined entries.
    const LEVELS: u32 = DATA + 0x20300;
    const BITS: u32 = DATA + 0x20400;
    const OTHER: u32 = DATA + 0x20800;
    const POS: u32 = DATA + 0x20900;
    const PLANE: u32 = DATA + 0x20a00;
    const DIR: u32 = DATA + 0x20a10;
    const P0: u32 = DATA + 0x20b00;
    const P1: u32 = DATA + 0x20b10;
    const P2: u32 = DATA + 0x20b20;
    const OUT_POS: u32 = DATA + 0x20c00;
    const OUT_DIR: u32 = DATA + 0x20c10;
    const OUT_DIST: u32 = DATA + 0x20c20;
    const V_A: u32 = DATA + 0x20d00;
    const V_B: u32 = DATA + 0x20d10;
    const V_P: u32 = DATA + 0x20d20;
    const V_OUT: u32 = DATA + 0x20d30;
    const MAT: u32 = DATA + 0x21000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    fn vec_of(r: &mut Rng, of: &[f32]) -> [u32; 4] {
        std::array::from_fn(|_| fpick(r, of))
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The call number and the log slot of this call.
    fn next_slot(c: &mut Cpu) -> (u32, u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        (n, FAKE_LOG + SLOT * (n % 32))
    }

    /// A 64-bit word in guest RAM (little endian).
    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write32(at, v as u32);
        c.bus.write32(at + 4, (v >> 32) as u32);
    }

    /// A whole register for the log. The tree-node bodies pass buffers of their own frames,
    /// which sit at different stack addresses in the old and the typed body: a low word in the
    /// stack window is logged as 1 (the upper half is kept).
    fn reg64(c: &mut Cpu, reg: usize) -> u64 {
        let v = c.g[reg][0];
        let sp = crate::difftest::SP;
        if (sp - 0x1000..sp).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    /// The extra argument registers `t0`..`t2`, which the call log does not compare, whole, at
    /// `at`, `at + 8` and `at + 0x10`.
    fn log_extra(c: &mut Cpu, at: u32) {
        for (i, reg) in [T0, T1, T2].into_iter().enumerate() {
            let v = reg64(c, reg);
            put64(c, at + 8 * i as u32, v);
        }
    }

    /// A node test (the sphere node or the tree node): logs `t0`..`t2` (+0x00), `a0`..`a3`
    /// whole (+0x18, the call log only compares the low words of canonical ones), `f12`
    /// (+0x38) and the quads at `a1` (+0x40), `a1 + 0x10` (+0x50) and `a2` (+0x60), then answers
    /// the script word of this call.
    fn node_call(c: &mut Cpu) -> u32 {
        let (n, at) = next_slot(c);
        log_extra(c, at);
        for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
            let v = reg64(c, reg);
            put64(c, at + 0x18 + 8 * i as u32, v);
        }
        let f12 = c.f[12];
        c.bus.write32(at + 0x38, f12);
        let (a1, a2) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        for (off, from) in [(0x40, a1), (0x50, a1 + 0x10), (0x60, a2)] {
            let q = c.bus.read128(from);
            c.bus.write128(at + off, q);
        }
        c.bus.read32(SCRIPT + 4 * (n % 16))
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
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
        fake_plane_distance s11 OVERRIDE_00330360 f_00330360__generated |c| {
            // The scripted distance through the out pointer (the stack slot), the scripted answer.
            let out = c.g[A3][0] as u32;
            let dist = c.bus.read32(SCRIPT + 4);
            c.bus.write32(out, dist);
            c.bus.read32(SCRIPT)
        };
        fake_triangle_intersect s10 OVERRIDE_0032B6A8 f_0032b6a8__generated |c| {
            c.bus.read32(SCRIPT + 8)
        };
        fake_hits_edges s11 OVERRIDE_00330250 f_00330250__generated |c| {
            c.bus.read32(SCRIPT + 12)
        };
        fake_sphere_node s10 OVERRIDE_0032CDB0 f_0032cdb0__generated |c| node_call(c);
        fake_tree_node s10 OVERRIDE_0032CBF8 f_0032cbf8__generated |c| node_call(c);
        fake_alloc_buf s11 OVERRIDE_0032DF28 f_0032df28__generated |c| {
            (c.g[A0][0] as u32).wrapping_mul(5).wrapping_add(0x0100_0000)
        };
        fake_sort_child_order s11 OVERRIDE_0032DB40 f_0032db40__generated |c| {
            // The tree and the direction quad (the plane normal with its w cleared).
            let (_, at) = next_slot(c);
            let (this, dir) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            c.bus.write32(at, this);
            let q = c.bus.read128(dir);
            c.bus.write128(at + 0x10, q);
            0
        };
        fake_check_plane s11 OVERRIDE_0032D208 f_0032d208__generated |c| {
            // The extra registers and the worst case distance it is called with (cleared), then
            // the scripted worst case.
            let (_, at) = next_slot(c);
            log_extra(c, at);
            let this = c.g[A0][0] as u32;
            let before = c.bus.read32(this + ST_WORST_CASE);
            c.bus.write32(at + 0x38, before);
            let worst = c.bus.read32(SCRIPT + 4);
            c.bus.write32(this + ST_WORST_CASE, worst);
            0
        };
        fake_shell_sort s11 OVERRIDE_0032DA40 f_0032da40__generated |c| {
            // The keys it is given, then the real sort: the port in the slot (the generated body
            // is not present in a replay, and it walks the image's gap table).
            let (_, at) = next_slot(c);
            let (count, keys) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            c.bus.write32(at, count);
            for i in 0..8 {
                let key = c.bus.read32(keys + 4 * i);
                c.bus.write32(at + 0x10 + 4 * i, key);
            }
            fall_back_from(c, fake_shell_sort);
            c.g[V0][0] as u32
        };
    }

    /// A scrambled machine at `entry`, the fakes armed, the image loaded (the `.lit4` pool), the
    /// stack window zeroed, the call counter reset, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e0a_0005 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                elf_image(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Wrappers that store the answer the oracle compares (`v0`, or `f0` for the dot product).
    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    /// The same, storing all 64 bits of `v0` (at `RESULT` and `RESULT + 4`): for the functions
    /// that hand a pointer argument back whole.
    macro_rules! wrapped64 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    macro_rules! wrapped_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    /// The integer argument registers `a0`..`a3`, `t0`..`t3`, canonical (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[ARG_REGS[i]][0] = sx(*v);
        }
    }

    /// The same with whole 64-bit registers.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[ARG_REGS[i]][0] = *v;
        }
    }

    wrapped!(typed_triangle, a_coll_sphere_collide_triangle_2sided);

    // Branches: the plane distance callee answering 0 (nothing else runs, the outputs stay) or
    // nonzero; the distance positive, negative (the plane flipped and the distance negated),
    // zero or minus zero (not flipped) or an edge float; the triangle test hitting (the edge
    // test is skipped) or missing, then the edge test hitting or missing (nothing stored); on a
    // hit the flipped direction and the radius minus the distance stored. The calls (with the
    // literal in `f12`) and the contact point are compared through the call log and the RAM.
    #[test]
    fn coll_sphere_collide_triangle_2sided_boundary() {
        run(typed_triangle, 0x0032_ffa0, &|c, r| {
            let vals = [1.0f32, -1.0, 0.5, 0.0, 2.0, -0.25, 3.0];
            fill(c, r, SELF, 0x30);
            let center = vec_of(r, &vals);
            put_vec(c, SELF + WS_CENTER, center);
            let radius = fpick(r, &[0.5, 1.0, 2.0, 0.1, 0.0, 4.0]);
            put32(c, SELF + WS_RADIUS, radius);
            let plane = vec_of(r, &vals);
            put_vec(c, PLANE, plane);
            fill(c, r, OUT_POS, 0x10);
            let pd = pick(r, &[0, 1, 1, 1, 2, u32::MAX]);
            let dist = fpick(
                r,
                &[1.0, -1.0, 0.5, -0.25, 0.0, -0.0, 2.0, -2.0, 1e-30, -1e-30],
            );
            let tri = pick(r, &[0, 1, 1, 2]);
            let edges = pick(r, &[0, 1, 1, 2]);
            for (i, v) in [pd, dist, tri, edges].into_iter().enumerate() {
                put32(c, SCRIPT + 4 * i as u32, v);
            }
            args(c, &[SELF, P0, P1, P2, PLANE, OUT_POS, OUT_DIR, OUT_DIST]);
        });
    }

    wrapped_f0!(typed_neg_dot, a_vec3_neg_dot);

    // Leaf. Random and edge vectors (all four lanes count), the two vectors sometimes equal;
    // the result in `f0` is compared.
    #[test]
    fn vec3_neg_dot_boundary() {
        run(typed_neg_dot, 0x0033_00f8, &|c, r| {
            let vals = [1.0f32, -1.0, 0.5, 2.0, 0.0, 1e10, 1e-10, 1e30, 3.0, -7.0];
            let a = vec_of(r, &vals);
            let b = if r.next_u32() % 8 == 0 {
                a
            } else {
                vec_of(r, &vals)
            };
            put_vec(c, V_A, a);
            put_vec(c, V_B, b);
            args(c, &[V_A, V_B]);
        });
    }

    wrapped64!(typed_closest, a_closest_point_on_segment);

    /// A register holding the address `v` with an upper half that is canonical (0), a
    /// noncanonical constant or random: only the low word addresses memory.
    fn with_high(r: &mut Rng, v: u32) -> u64 {
        let random = r.next_u32();
        let hi = pick(r, &[0, 0x1234_5678, 0xffff_ffff, 0x8000_0000, random]);
        ((hi as u64) << 32) | v as u64
    }

    // Leaf. The projection of the point before the segment (`a`), at it (`a` again), inside
    // (`a + dir * t`), at or past the far end (`b`); a zero-length segment (`a == b`); random
    // and edge lanes; the output a fresh quad or aliasing `a`, `b` or `p`. All four address
    // registers get canonical or noncanonical upper halves (only their low words address
    // memory); the old body answers `a0` whole (`move v0, a0`), so all 64 bits of the answer
    // are compared along with the stored point.
    #[test]
    fn closest_point_on_segment_boundary() {
        run(typed_closest, 0x0033_0128, &|c, r| {
            let vals = [1.0f32, -1.0, 0.5, 2.0, 0.0, 3.0, -0.25];
            let from = f32::from_bits;
            let a = vec_of(r, &vals);
            let mut d = vec_of(r, &vals);
            if r.next_u32() % 8 == 0 {
                d = [0; 4];
            }
            let s = from(fpick(r, &[-0.5, 0.0, 0.25, 0.5, 0.99, 1.0, 1.5]));
            let noise = from(r.f32(0.5));
            let canon = crate::difftest::canon;
            let b: [u32; 4] = std::array::from_fn(|i| canon(from(a[i]) + from(d[i])));
            let p: [u32; 4] = std::array::from_fn(|i| {
                let n = if i < 3 { noise } else { 0.0 };
                canon(from(a[i]) + from(d[i]) * s + n)
            });
            let (a, b, p) = match r.next_u32() % 8 {
                0 => (vec_of(r, &vals), vec_of(r, &vals), vec_of(r, &vals)),
                _ => (a, b, p),
            };
            put_vec(c, V_A, a);
            put_vec(c, V_B, b);
            put_vec(c, V_P, p);
            put_vec(c, V_OUT, [0x1111_1111; 4]);
            let out = pick(r, &[V_OUT, V_OUT, V_OUT, V_A, V_B, V_P]);
            let regs = [out, V_A, V_B, V_P].map(|v| with_high(r, v));
            args64(c, &regs);
        });
    }
    wrapped!(typed_tree_node, a_sphere_tree_collide_tree_node);

    /// The tree (axes, scale, info with the given depth limits to pick from, level table, bit
    /// tree with the node's mask byte), the other sphere, the position and the script of node
    /// answers; the node offset.
    fn tree_fixture(c: &mut Cpu, r: &mut Rng, limits: &[u32], offsets: &[u32]) -> u32 {
        let units = [1.0f32, -1.0, 0.5, -0.5, 0.0, 0.25];
        fill(c, r, SELF, 0x30);
        for i in 0..8 {
            let axis = vec_of(r, &units);
            put_vec(c, SELF + 16 * i, axis);
        }
        let scale = fpick(r, &[1.0, 0.5, 2.0, 0.25, -1.0, 0.0]);
        put32(c, SELF + ST_SCALE, scale);
        put32(c, SELF + ST_TREE_INFO, INFO);
        fill(c, r, INFO, 0x10);
        let limit = pick(r, limits);
        put32(c, INFO + TI_DEPTH, limit);
        put32(c, INFO + TI_LEVELS, LEVELS);
        put32(c, INFO + TI_BIT_TREE, BITS);
        fill(c, r, LEVELS - 0x80, 0x60);
        for d in -2i32..=6 {
            let entry = LEVELS.wrapping_add((d * LEVEL_SIZE as i32) as u32);
            // The radius of this level, the child step (read at `depth + 1`'s entry + 4) and
            // the index stride.
            let radius = fpick(r, &[0.5, 1.0, 2.0, 0.25, -1.0, 0.0]);
            let step = fpick(r, &[0.5, 1.0, 2.0, 0.25, -1.0, 0.0]);
            let stride = pick(r, &[1, 2, 3, 8, 0x10, 0x40, 0x100]);
            put32(c, entry + LV_RADIUS, radius);
            put32(c, entry + 4, step);
            put32(c, entry + LV_STRIDE, stride);
        }
        fill(c, r, BITS, 0x20);
        let node_off = pick(r, offsets);
        let any = r.next_u32() & 0xff;
        let mask = pick(r, &[0, 1, 0x80, 0xff, 0x55, 0xaa, 0x0f, 0x24, any]);
        c.bus.write8(BITS + node_off, mask as u8);
        fill(c, r, OTHER, 0x24);
        let pos = vec_of(r, &units);
        put_vec(c, POS, pos);
        for i in 0..16 {
            let v = pick(r, &[0, 1, 1, 2, 0, 0x8000_0000]);
            put32(c, SCRIPT + 4 * i, v);
        }
        node_off
    }

    // Branches (canonical registers): the depth under or at the info's limit, at 4 or above
    // (answer 1, nothing else), negative; the node's mask byte empty (answer 1) or with any
    // bits set (each child tested in order, clear bits skipped); the sphere node test missing
    // (next child) or hitting; on a hit the child node offset (`(i + 1) * stride + node
    // offset`) and the recursion answering zero (next child) or nonzero (answer 1); all
    // children missing (answer 0). The whole extra registers `t0`..`t2`, the other argument
    // registers, `f12` and the centre quads of every call are logged by the fakes.
    #[test]
    fn sphere_tree_collide_tree_node_boundary() {
        run(typed_tree_node, 0x0032_cbf8, &|c, r| {
            let limits = [0, 1, 2, 3, 4, 4, 5, 6, u32::MAX];
            let node_off = tree_fixture(c, r, &limits, &[0, 1, 3, 0x10, 0x40, 0x7f]);
            let depth = pick(r, &[0, 0, 1, 2, 3, 4, 5, u32::MAX]);
            let (extra0, extra1) = (r.next_u32(), r.next_u32());
            args(c, &[SELF, OTHER, POS, depth, node_off, extra0, extra1]);
        });
    }

    /// Whole-register depths: the low word and the upper half of each disagree in sign or
    /// magnitude with the sign-extended low word the callers normally pass.
    const WIDE_DEPTHS: [u64; 16] = [
        // The low word 0 with a positive upper half: far above every limit (answer 1).
        0x0000_0001_0000_0000,
        // The low word 0 with a negative upper half: far below every limit (the walk runs).
        0xffff_ffff_0000_0000,
        // The low word negative (-1, -2, `i32::MIN`) with a zero upper half: positive, so
        // answer 1 where a sign-extended word would run the walk.
        0x0000_0000_ffff_ffff,
        0x0000_0000_ffff_fffe,
        0x0000_0000_8000_0000,
        // The canonical `i32::MIN`: the walk runs.
        0xffff_ffff_8000_0000,
        // Small positive low words (2, 3) with a negative upper half: the walk runs at the
        // levels of depths 2 and 3, and the children's depth is 3 and 4.
        0xffff_ffff_0000_0002,
        0xffff_ffff_0000_0003,
        // The low word `i32::MAX` with a negative upper half: the walk runs, the level
        // offset (`12 * low word`) wraps to that of depth -1, the children's depth is
        // `i32::MIN` sign-extended.
        0xffff_ffff_7fff_ffff,
        // Low words 2 and 3 with a positive upper half (answer 1) and with the top bit of the
        // upper half set: 0x7fff_ffff gives answer 1, 0x8000_0000 lets the walk run.
        0x0000_0001_0000_0002,
        0x7fff_ffff_0000_0003,
        0x8000_0000_0000_0003,
        // The canonical values around the early exits.
        0x0000_0000_0000_0002,
        0xffff_ffff_ffff_ffff,
        0x0000_0000_0000_0004,
        0x0000_0000_0000_0000,
    ];

    /// A register with a random upper half over the low word `v`.
    fn noncanonical(r: &mut Rng, v: u32) -> u64 {
        ((r.next_u32() as u64) << 32) | v as u64
    }

    // Branches (whole registers): every depth of `WIDE_DEPTHS` against the limits 0, 3, 5,
    // `i32::MAX`, `i32::MIN` and -1 (each early exit taken or not by the 64-bit comparison,
    // against the limit and against 4, where the low word alone would decide the other way:
    // low word negative or zero with an upper half of the opposite sign, and `i32::MIN` against
    // a depth below it); the walk's level offset and the children's depth from the low word
    // only; `this`, `other`, `t1` and `t2` with random upper halves, handed on to the callees
    // as they came (the fakes log all of `a0`, `a1`, `a2`, `a3` and `t0`..`t2` whole); the node
    // offset and the position with random upper halves (only their low words count).
    #[test]
    fn sphere_tree_collide_tree_node_wide_registers_boundary() {
        run(typed_tree_node, 0x0032_cbf8, &|c, r| {
            let limits = [0, 3, 5, 0x7fff_ffff, 0x8000_0000, u32::MAX];
            let node_off = tree_fixture(c, r, &limits, &[0, 1, 0x10]);
            let depth = WIDE_DEPTHS[r.next_u32() as usize % WIDE_DEPTHS.len()];
            let this = noncanonical(r, SELF);
            let other = noncanonical(r, OTHER);
            let pos = noncanonical(r, POS);
            let off = noncanonical(r, node_off);
            let (lo0, lo1) = (r.next_u32(), r.next_u32());
            let (extra0, extra1) = (noncanonical(r, lo0), noncanonical(r, lo1));
            args64(c, &[this, other, pos, depth, off, extra0, extra1]);
        });
    }

    // Branches: axes with ties, equal and opposite (the key and its negation), the first four
    // axes read only; the direction zero (every key zero), small or large (the keys saturate);
    // edge floats. The keys the shell sort is given are logged, the sorted order is compared in
    // the tree's RAM (the real sort runs).
    #[test]
    fn sphere_tree_sort_child_order_boundary() {
        run(a_sphere_tree_sort_child_order, 0x0032_db40, &|c, r| {
            let units = [1.0f32, -1.0, 0.5, -0.5, 0.0, 0.25, 0.3];
            fill(c, r, SELF, 0x30);
            for i in 0..8 {
                let axis = vec_of(r, &units);
                put_vec(c, SELF + 16 * i, axis);
            }
            let dir = match r.next_u32() % 6 {
                0 => [0; 4],
                _ => vec_of(r, &[1.0, -1.0, 0.5, 0.0, 0.001, 100.0, 1e8]),
            };
            put_vec(c, DIR, dir);
            args(c, &[SELF, DIR]);
        });
    }

    wrapped!(typed_collide_plane, a_sphere_tree_collide_plane);

    // Branches: the info compressed (the bit tree allocated and stored in the info) or not;
    // the plane normal handed to the child sort with its w cleared; the worst case cleared
    // before the plane collision and read back after it: negative (answer 1), zero, minus
    // zero, positive or an edge float (answer 0). The extra registers `t0`..`t2` of the
    // plane collision are logged by the fake.
    #[test]
    fn sphere_tree_collide_plane_boundary() {
        run(typed_collide_plane, 0x0032_c9b8, &|c, r| {
            fill(c, r, SELF, 0x30);
            put32(c, SELF + ST_TREE_INFO, INFO);
            fill(c, r, INFO, 0x10);
            let compressed = pick(r, &[0, 1, 1, 7]);
            put32(c, INFO + TI_IS_COMPRESSED, compressed);
            let plane = vec_of(r, &[1.0, -1.0, 0.5, 0.0, 3.0]);
            put_vec(c, PLANE, plane);
            let worst = fpick(r, &[-1.0, -0.5, 0.0, -0.0, 0.5, 2.0]);
            put32(c, SCRIPT + 4, worst);
            fill(c, r, OUT_POS, 0x10);
            args(c, &[SELF, PLANE, OUT_POS, OUT_DIR]);
        });
    }

    // Leaf. Random and edge matrix and end points (all four lanes count), the scale in `f12`
    // (negative, zero, one, edge); the flag word prefilled; the current end points and the
    // flag are compared in RAM.
    #[test]
    fn cworldline_transform_boundary() {
        run(a_cworldline_transform, 0x0032_e398, &|c, r| {
            let vals = [1.0f32, -1.0, 0.5, 2.0, 0.0, 0.25, -3.0, 100.0];
            fill(c, r, SELF, 0x30);
            for off in [WL_ORIG_START, WL_ORIG_END] {
                let p = vec_of(r, &vals);
                put_vec(c, SELF + off, p);
            }
            for row in 0..4 {
                let v = vec_of(r, &vals);
                put_vec(c, MAT + 16 * row, v);
            }
            c.f[12] = fpick(r, &[1.0, 2.0, 0.5, -1.0, 0.0, 3.0, 0.1]);
            args(c, &[SELF, MAT]);
        });
    }

    wrapped!(typed_segment, a_coll_segment_collide_sphere_tree);

    // The only branch: the answer is always 0, whatever the arguments.
    #[test]
    fn coll_segment_collide_sphere_tree_boundary() {
        run(typed_segment, 0x0032_e688, &|c, r| {
            fill(c, r, SELF, 0x30);
            args(c, &[SELF, OTHER, POS, 0]);
        });
    }
}
