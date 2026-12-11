//! `src/intersect/riderspheretree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-riderspheretree-8`): the tree's axis transform (`SphereTree_SetTransform`,
//! `_ApplyTransform`), the sphere, box and plane node recursions
//! (`SphereTree_CollideSphereNode`, `_CollideAABBNode`, `_CollidePlaneNode`) and the point in
//! triangle test (`SphereTree_PointInTriangle`).
//!
//! The sphere tree and its info record stay in guest RAM where the register-level code still
//! reads them, through the named offsets below. The primitives the node tests call (the sphere
//! against box edges, the triangle intersection) and the recursion itself are called by address
//! (`call_ptr`) with the registers the old bodies set for them: the whole `a0`..`a3`, the
//! consumed `t0`..`t3` and the `f12` they read, so the call logs match the old bodies'. A callee
//! that unwinds makes the node return at once.
//!
//! The VU0 macro code (the matrix times a vector through `mula`/`madda`/`madd`, the scaled axes,
//! the four-lane dot product, `rsqrt` through `Q`) goes through `VuF32` lane by lane in the old
//! instruction order; the FPU arithmetic that reaches RAM or a branch (the radius sums, the
//! distances, the centre and radius scales, `sqrt`) goes through `FpuF32`. The vectors the old
//! bodies bounce through their frames are Rust values. The buffers a register-level callee
//! reads or fills (the box test's hit, direction and distance, the child centre) live in a
//! scratch frame below `sp`, at the old offsets.
//!
//! Guest reads and stores keep the old order, because the outputs may alias inputs: the matrix
//! rows, the direction table and the info record are read again where the old body reads them
//! again (every matrix product re-reads its rows, the node tests re-read the info, the level
//! table, the position and the child sort order for every child), and an output is stored
//! before the input the old body reads after it (`out_a` before the sphere centre, the normal
//! before the direction, the push before the plane position).
//!
//! Whole registers: the node bodies take `this`, the other pointers they hand on and the depth
//! as 64-bit registers. The depth is compared whole (signed, against the info's sign-extended
//! limit); its low word alone makes the level offset (`12 * depth`) and the children's depth
//! (`depth + 1`, sign-extended from 32 bits). Addresses use only their low words; the registers
//! the old bodies pass on unchanged (`this`, the other tests' pointers, the output pointers of
//! the sphere and box tests) are passed on whole. `SphereTree_PointInTriangle` passes its
//! arguments on whole and answers the callee's whole `v0`.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (all restored by
//! the old bodies), the dead scratch copies of the VU0 results the old bodies bounce through
//! their stack (and the identity re-reads of a quad they just stored), the stack slots of the
//! extra arguments and of the level offset (Rust locals), the VU0 registers, accumulator and
//! `Q`, the FPU leftovers and condition bit, the `v0` of the void functions, and the stale
//! `t2`/`t3` the old bodies leave for the callees that do not read them.

use crate::abi::{arg, arg64, farg, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `SphereTree_CollideSphereNode(this, centre*, pos*, depth, node offset, out a*, out b*; f12 =
/// radius)`: the recursion of the sphere node test.
const COLLIDE_SPHERE_NODE: u32 = 0x0032_cdb0;
/// `SphereTree_CollideAABBNode(this, a1, a2, pos*, depth, node offset, out pos*, out normal*)`.
const COLLIDE_AABB_NODE: u32 = 0x0032_d028;
/// `SphereTree_CollidePlaneNode(this, plane*, pos*, depth, node offset, push, contact)`.
const COLLIDE_PLANE_NODE: u32 = 0x0032_d208;
/// `CollideSphereVsBoxEdges(min*, max*, pos*, out hit*, out dir*, out dist*; f12 = margin)`.
const SPHERE_VS_BOX_EDGES: u32 = 0x0032_9590;
/// `VU0_TriangleIntersect(a, b, c, p)`, with a `f12` tolerance.
const TRIANGLE_INTERSECT: u32 = 0x0032_b6a8;

/// The four axis directions the tree's axes are built from (four quads).
const DIRECTIONS: u32 = 0x004f_f640;

/// The game's `gp`: the `.lit4` constants are read at `gp - off`.
const GP_BASE: u32 = 0x004a_30f0;
/// The literal at `gp - 0x2d80`, passed to the triangle test in `f12`.
const LIT_TOLERANCE: u32 = 0x2d80;

// --- Guest layouts (`devvydont-ssx3/include/intersect/spheretree.h`). -----------------------

/// `SphereTree`: eight axis quads from 0, the transformed centre, the scale, the worst case
/// distance of the last plane test (the plane node's radius), the info record and the child
/// sort order (eight words).
const ST_CENTER: u32 = 0x80;
const ST_SCALE: u32 = 0x90;
const ST_WORST_CASE: u32 = 0x94;
const ST_TREE_INFO: u32 = 0x98;
const ST_SORT_ORDER: u32 = 0x9c;
/// `tSphTreeInfo`: the untransformed centre (three floats), the depth limit, the level table
/// and the bit tree.
const TI_CENTRE: u32 = 0x14;
const TI_DEPTH: u32 = 0xc;
const TI_LEVELS: u32 = 0x20;
const TI_BIT_TREE: u32 = 0x28;
/// One level of the table is 12 bytes: the radius, the child centre step and the index stride.
const LEVEL_SIZE: u32 = 12;
const LV_RADIUS: u32 = 0x0;
const LV_STRIDE: u32 = 0x8;
/// The centre step of the children of level `d` sits in the entry of level `d + 1` (+4 + 12).
const LV_CHILD_STEP: u32 = 0x10;

/// The integer argument registers `a0`..`a3`, `t0`..`t3`.
const ARG_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

/// `-1.0` as the VU lanes see it.
const NEG_ONE: VuF32 = VuF32(0xbf80_0000);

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

/// A VU result as an FPU value (the bits move through `qmfc2` / `mtc1`) and back.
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

/// The matrix (four rows at `mat`, `+0x10`, `+0x20`, `+0x30`) times the vector `v`: `mula` of
/// row 0 by `v.x`, `madda` of rows 1 and 2 by `v.y` and `v.z`, `madd` of row 3 by `v.w`, per
/// lane. The rows are read here, after the vector, every time.
fn mat_mul(c: &mut Cpu, mat: u32, v: V4) -> V4 {
    let rows = [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(0x10)),
        rdq(c, mat.wrapping_add(0x20)),
        rdq(c, mat.wrapping_add(0x30)),
    ];
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads and fills, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Call the guest function at `f` with the whole argument registers `a` (`a0`..`a3`, then
/// `t0`.. for the ones the callee reads; the others keep what they hold); its whole `v0`.
fn gcall_regs(c: &mut Cpu, f: u32, a: &[u64]) -> R<u64> {
    for (reg, v) in ARG_REGS.into_iter().zip(a) {
        c.g[reg][0] = *v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- The functions. ----------------------------------------------------------------------------

/// `SphereTree_SetTransform(this, matrix*, scale)` (0x32c648): the tree's eight axes and centre
/// for a matrix and a scale. Axis `i` (0..4) is the matrix times the scaled direction `i`; axis
/// `7 - i` is its negation; the centre is the matrix times the info's centre, scaled (w = 1).
/// The direction table, the matrix rows and the info are read from guest RAM where the old body
/// reads them (after the stores of the earlier axes, if they alias); the scale is stored
/// before the centre.
pub fn sphere_tree_set_transform(c: &mut Cpu, this: u32, mat: u32, scale: FpuF32) {
    for i in 0..4u32 {
        let dir = rdq(c, DIRECTIONS.wrapping_add(16 * i));
        let axis = mat_mul(c, mat, vscale(dir, vu(scale)));
        wrq(c, this.wrapping_add(16 * i), axis);
        wrq(c, this.wrapping_add(0x70 - 16 * i), vscale(axis, NEG_ONE));
    }
    let info = rd32(c, this.wrapping_add(ST_TREE_INFO));
    let x = rdf(c, info.wrapping_add(TI_CENTRE));
    let y = rdf(c, info.wrapping_add(TI_CENTRE + 4));
    let z = rdf(c, info.wrapping_add(TI_CENTRE + 8));
    let p = [vu(x * scale), vu(y * scale), vu(z * scale), VuF32::ONE];
    let centre = mat_mul(c, mat, p);
    wrf(c, this.wrapping_add(ST_SCALE), scale);
    wrq(c, this.wrapping_add(ST_CENTER), centre);
}

/// `SphereTree_ApplyTransform(this, matrix*, scale)` (0x32c770): the tree's current axes and
/// centre through a matrix. Each axis (0..4) is the matrix times it, scaled (all four lanes), its
/// negation going to axis `7 - i`; the centre is the matrix times it, with x, y and z scaled by
/// the FPU (w as it is); the scale is multiplied by `scale` and stored before the centre.
pub fn sphere_tree_apply_transform(c: &mut Cpu, this: u32, mat: u32, scale: FpuF32) {
    for i in 0..4u32 {
        let v = rdq(c, this.wrapping_add(16 * i));
        let moved = vscale(mat_mul(c, mat, v), vu(scale));
        wrq(c, this.wrapping_add(16 * i), moved);
        wrq(c, this.wrapping_add(0x70 - 16 * i), vscale(moved, NEG_ONE));
    }
    let v = rdq(c, this.wrapping_add(ST_CENTER));
    let t = mat_mul(c, mat, v);
    let radius = rdf(c, this.wrapping_add(ST_SCALE)) * scale;
    let centre = [
        vu(fp(t[0]) * scale),
        vu(fp(t[1]) * scale),
        vu(fp(t[2]) * scale),
        t[3],
    ];
    wrf(c, this.wrapping_add(ST_SCALE), radius);
    wrq(c, this.wrapping_add(ST_CENTER), centre);
}

/// `SphereTree_CollideSphereNode(this, centre*, pos*, depth, node offset, out a*, out b*; f12 =
/// radius)` (0x32cdb0): does the sphere (`centre`, `r`) touch the node whose centre is `*pos`?
/// The node's sphere has the radius `levels[depth].radius * scale`; it is missed when the
/// squared distance is not below the squared sum of the radii. Otherwise, if the depth is below
/// the info's limit and the node's mask byte has bits, the children (the set bits, each at
/// `*pos + axis[i] * step(depth)`) are tried in order with a recursion at `depth + 1`, answering
/// 1 as soon as one answers nonzero (the whole `v0`); none: 0. A node with nothing to walk is a
/// hit: `out a` gets the unit direction times the penetration `sum - distance`, `out b` the
/// centre minus the direction times the radius minus that penetration.
///
/// `this`, `centre`, the depth and the output pointers are whole registers (see the module
/// doc); the info, the level table and the position are read again for every child.
#[allow(clippy::too_many_arguments)]
pub fn sphere_tree_collide_sphere_node(
    c: &mut Cpu,
    this: u64,
    centre: u64,
    pos: u32,
    depth: u64,
    base: u32,
    out_a: u64,
    out_b: u64,
    r: FpuF32,
) -> R<bool> {
    let (this_at, centre_at) = (this as u32, centre as u32);
    let level = (depth as u32).wrapping_mul(LEVEL_SIZE);
    let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
    let scale = rdf(c, this_at.wrapping_add(ST_SCALE));
    let levels = rd32(c, info.wrapping_add(TI_LEVELS));
    let node_radius = rdf(c, levels.wrapping_add(level).wrapping_add(LV_RADIUS));
    let d = vsub(rdq(c, centre_at), rdq(c, pos));
    let sum = r + node_radius * scale;
    let dist2 = fp(vdot(d, d));
    if !dist2.lt(sum * sum) {
        return Ok(false);
    }
    let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
    let bits = rd32(c, info.wrapping_add(TI_BIT_TREE));
    let limit = rd32(c, info.wrapping_add(TI_DEPTH)) as i32 as i64;
    let mask = c.lbu(bits.wrapping_add(base)) as u32;
    if (depth as i64) < limit && mask != 0 {
        let levels = rd32(c, info.wrapping_add(TI_LEVELS));
        let step = rdf(c, levels.wrapping_add(level).wrapping_add(LV_CHILD_STEP));
        let next = sx((depth as u32).wrapping_add(1));
        return framed(c, 0x110, |c, buf| {
            let at = buf.wrapping_add(0x10);
            for i in 0..8u32 {
                if (mask >> i) & 1 == 0 {
                    continue;
                }
                let axis = rdq(c, this_at.wrapping_add(16 * i));
                let child_centre = vadd(rdq(c, pos), vscale(axis, vu(step)));
                wrq(c, at, child_centre);
                let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
                let levels = rd32(c, info.wrapping_add(TI_LEVELS));
                let stride = rd32(c, levels.wrapping_add(level).wrapping_add(LV_STRIDE));
                let child = (i + 1).wrapping_mul(stride).wrapping_add(base);
                c.f[12] = r.0;
                let args = [this, centre, sx(at), next, sx(child), out_a, out_b];
                if gcall_regs(c, COLLIDE_SPHERE_NODE, &args)? != 0 {
                    return Ok(true);
                }
            }
            Ok(false)
        });
    }
    let n = vscale(d, VuF32::rsqrt(VuF32::ONE, vdot(d, d)));
    let depth_in = sum - dist2.sqrt();
    wrq(c, out_a as u32, vscale(n, vu(depth_in)));
    let rest = r - depth_in;
    let centre_q = rdq(c, centre_at);
    wrq(c, out_b as u32, vsub(centre_q, vscale(n, vu(rest))));
    Ok(true)
}

/// `SphereTree_CollideAABBNode(this, a1, a2, pos*, depth, node offset, out pos*, out normal*)`
/// (0x32d028): the box test of the node with the tree's level radius times the scale as the
/// margin; a miss (the callee answers 0 in its whole `v0`) is a miss. Otherwise the walk is
/// that of the sphere node's: the children at `*pos + axis[i] * step(depth)`, answering 1 as
/// soon as a recursion answers nonzero. A node with nothing to walk is a hit: `out normal` gets
/// the box test's hit vector, then `out pos` the box test's direction times its distance.
///
/// `a1`, `a2` and `pos` go to the box test whole; `out normal` is a whole register handed on;
/// `out pos` goes through a stack word (its low word, sign-extended).
#[allow(clippy::too_many_arguments)]
pub fn sphere_tree_collide_aabb_node(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    pos: u64,
    depth: u64,
    base: u32,
    out_pos: u32,
    out_normal: u64,
) -> R<bool> {
    let (this_at, pos_at) = (this as u32, pos as u32);
    let level = (depth as u32).wrapping_mul(LEVEL_SIZE);
    framed(c, 0x110, |c, buf| {
        let (hit, dir, dist) = (buf, buf.wrapping_add(0x10), buf.wrapping_add(0x50));
        let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
        let scale = rdf(c, this_at.wrapping_add(ST_SCALE));
        let levels = rd32(c, info.wrapping_add(TI_LEVELS));
        let margin = rdf(c, levels.wrapping_add(level).wrapping_add(LV_RADIUS)) * scale;
        c.f[12] = margin.0;
        let args = [a1, a2, pos, sx(hit), sx(dir), sx(dist)];
        if gcall_regs(c, SPHERE_VS_BOX_EDGES, &args)? == 0 {
            return Ok(false);
        }
        let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
        let bits = rd32(c, info.wrapping_add(TI_BIT_TREE));
        let limit = rd32(c, info.wrapping_add(TI_DEPTH)) as i32 as i64;
        let mask = c.lbu(bits.wrapping_add(base)) as u32;
        if (depth as i64) < limit && mask != 0 {
            let levels = rd32(c, info.wrapping_add(TI_LEVELS));
            let step = rdf(c, levels.wrapping_add(level).wrapping_add(LV_CHILD_STEP));
            let at = buf.wrapping_add(0x20);
            let next = sx((depth as u32).wrapping_add(1));
            for i in 0..8u32 {
                if (mask >> i) & 1 == 0 {
                    continue;
                }
                let axis = rdq(c, this_at.wrapping_add(16 * i));
                let child_centre = vadd(rdq(c, pos_at), vscale(axis, vu(step)));
                wrq(c, at, child_centre);
                let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
                let levels = rd32(c, info.wrapping_add(TI_LEVELS));
                let stride = rd32(c, levels.wrapping_add(level).wrapping_add(LV_STRIDE));
                let child = (i + 1).wrapping_mul(stride).wrapping_add(base);
                let args = [
                    this,
                    a1,
                    a2,
                    sx(at),
                    next,
                    sx(child),
                    sx(out_pos),
                    out_normal,
                ];
                if gcall_regs(c, COLLIDE_AABB_NODE, &args)? != 0 {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        let normal = rdq(c, hit);
        let t = rdf(c, dist);
        wrq(c, out_normal as u32, normal);
        let direction = rdq(c, dir);
        wrq(c, out_pos, vscale(direction, vu(t)));
        Ok(true)
    })
}

/// `SphereTree_CollidePlaneNode(this, plane*, pos*, depth, node offset, push*, contact*)`
/// (0x32d208): the plane against the node. `dot` is the four-lane dot product of the plane and
/// the node centre; the node is missed unless `dot < levels[depth].radius * scale + worst`
/// (`worst` is the tree's worst case word). If the depth is below the info's limit and the
/// node's mask byte has bits, the children are walked in the tree's sort order (the eight words
/// at `this + 0x9c`, read again for every child; a child whose index has no bit in the mask is
/// skipped), each at `*pos + axis[index] * step(depth)`, with a recursion at `depth + 1` and the
/// index `(index + 1) * stride + node offset`. A node with nothing to walk records the contact
/// when `dot - levels[depth].radius * scale` is below `worst`: the push is the plane (w
/// cleared) times that distance, the contact the position minus the plane times `dot`, and the
/// worst case word becomes the distance.
///
/// `this`, `plane` and the depth are whole registers, the plane and the push handed on whole;
/// the contact pointer goes through a stack word (its low word, sign-extended).
#[allow(clippy::too_many_arguments)]
pub fn sphere_tree_collide_plane_node(
    c: &mut Cpu,
    this: u64,
    plane: u64,
    pos: u32,
    depth: u64,
    base: u32,
    push: u64,
    contact: u32,
) -> R<()> {
    let (this_at, plane_at) = (this as u32, plane as u32);
    let plane_q = rdq(c, plane_at);
    let pos_q = rdq(c, pos);
    let dot = fp(vdot(plane_q, pos_q));
    let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
    let scale = rdf(c, this_at.wrapping_add(ST_SCALE));
    let levels = rd32(c, info.wrapping_add(TI_LEVELS));
    let worst = rdf(c, this_at.wrapping_add(ST_WORST_CASE));
    let lv = (depth as u32).wrapping_mul(LEVEL_SIZE);
    let entry = levels.wrapping_add(lv);
    let edge = rdf(c, entry.wrapping_add(LV_RADIUS)) * scale;
    if !dot.lt(edge + worst) {
        return Ok(());
    }
    let bits = rd32(c, info.wrapping_add(TI_BIT_TREE));
    let limit = rd32(c, info.wrapping_add(TI_DEPTH)) as i32 as i64;
    let mask = c.lbu(bits.wrapping_add(base)) as u32;
    if (depth as i64) < limit && mask != 0 {
        let step = rdf(c, entry.wrapping_add(LV_CHILD_STEP));
        let next = sx((depth as u32).wrapping_add(1));
        return framed(c, 0x100, |c, buf| {
            for k in 0..8u32 {
                let index = rd32(c, this_at.wrapping_add(ST_SORT_ORDER + 4 * k));
                if ((mask as i32) >> (index & 31)) & 1 == 0 {
                    continue;
                }
                let axis = rdq(c, this_at.wrapping_add(index << 4));
                let child_centre = vadd(rdq(c, pos), vscale(axis, vu(step)));
                wrq(c, buf, child_centre);
                let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
                let levels = rd32(c, info.wrapping_add(TI_LEVELS));
                let stride = rd32(c, levels.wrapping_add(lv).wrapping_add(LV_STRIDE));
                let child = index
                    .wrapping_add(1)
                    .wrapping_mul(stride)
                    .wrapping_add(base);
                let args = [this, plane, sx(buf), next, sx(child), push, sx(contact)];
                gcall_regs(c, COLLIDE_PLANE_NODE, &args)?;
            }
            Ok(())
        });
    }
    let distance = dot - edge;
    if !distance.lt(worst) {
        return Ok(());
    }
    let mut normal = plane_q;
    normal[3] = VuF32::ZERO;
    wrq(c, push as u32, vscale(normal, vu(distance)));
    let pos_q = rdq(c, pos);
    wrq(c, contact, vsub(pos_q, vscale(normal, vu(dot))));
    wrf(c, this_at.wrapping_add(ST_WORST_CASE), distance);
    Ok(())
}

/// `SphereTree_PointInTriangle(this, a, b, c, p)` (0x32d440): `VU0_TriangleIntersect(a, b, c, p)`
/// with the tolerance literal in `f12`; the callee's whole `v0` is the answer. `this` is not
/// used.
pub fn sphere_tree_point_in_triangle(c: &mut Cpu, a: u64, b: u64, tc: u64, p: u64) -> R<u64> {
    c.f[12] = lit(c, LIT_TOLERANCE).0;
    gcall_regs(c, TRIANGLE_INTERSECT, &[a, b, tc, p])
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_sphere_tree_set_transform(c: &mut Cpu) {
    sphere_tree_set_transform(c, arg(c, 0), arg(c, 1), farg(c, 0));
    ret(c);
}

fn a_sphere_tree_apply_transform(c: &mut Cpu) {
    sphere_tree_apply_transform(c, arg(c, 0), arg(c, 1), farg(c, 0));
    ret(c);
}

fn a_sphere_tree_collide_sphere_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sphere_tree_collide_sphere_node(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg(c, 2),
        arg64(c, 3),
        arg(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        farg(c, 0),
    );
    done(c, ra, r.map(u64::from));
}

fn a_sphere_tree_collide_aabb_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sphere_tree_collide_aabb_node(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg(c, 5),
        arg(c, 6),
        arg64(c, 7),
    );
    done(c, ra, r.map(u64::from));
}

fn a_sphere_tree_collide_plane_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sphere_tree_collide_plane_node(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg(c, 2),
        arg64(c, 3),
        arg(c, 4),
        arg64(c, 5),
        arg(c, 6),
    );
    done_void(c, ra, r);
}

fn a_sphere_tree_point_in_triangle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sphere_tree_point_in_triangle(c, arg64(c, 1), arg64(c, 2), arg64(c, 3), arg64(c, 4));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0032_c648,
        a_sphere_tree_set_transform,
        "SphereTree_SetTransform",
    ),
    (
        0x0032_c770,
        a_sphere_tree_apply_transform,
        "SphereTree_ApplyTransform",
    ),
    (
        0x0032_cdb0,
        a_sphere_tree_collide_sphere_node,
        "SphereTree_CollideSphereNode",
    ),
    (
        0x0032_d028,
        a_sphere_tree_collide_aabb_node,
        "SphereTree_CollideAABBNode",
    ),
    (
        0x0032_d208,
        a_sphere_tree_collide_plane_node,
        "SphereTree_CollidePlaneNode",
    ),
    (
        0x0032_d440,
        a_sphere_tree_point_in_triangle,
        "SphereTree_PointInTriangle",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, put_vec, Rng, DATA};

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x80e0;
    const MAGIC: u32 = 0x5e0a_000e;
    /// The call counter, the mutation mode the node fakes apply after logging, the script of
    /// answers the node fakes read (eight words of 64 bits, by call number), the box test's
    /// answer and the hit, direction and distance it fills in, the word the wrappers store the
    /// whole `v0` in, and the fakes' log: one 0x100-byte slot per call (see `log_call`).
    const COUNTER: u32 = DATA + 0x10f00;
    const MUTATE: u32 = DATA + 0x10f10;
    const SCRIPT: u32 = DATA + 0x10f40;
    const BOX: u32 = DATA + 0x10f80;
    const RESULT: u32 = DATA + 0x10ff0;
    const FAKE_LOG: u32 = DATA + 0x11000;
    const SLOT: u32 = 0x100;
    /// The fixture's initial stack pointer.
    const STACK_TOP: u32 = crate::difftest::SP;
    /// Fixture data (all 16-aligned). The level tables sit in the middle of filled spans, so the
    /// depths -2 .. 6 all read defined entries.
    const SELF: u32 = DATA + 0x20000;
    const ALT_INFO: u32 = DATA + 0x20100;
    const INFO: u32 = DATA + 0x20200;
    const LEVELS: u32 = DATA + 0x20300;
    const BITS: u32 = DATA + 0x20400;
    const ALT_LEVELS: u32 = DATA + 0x20600;
    const A1Q: u32 = DATA + 0x20800;
    const POS: u32 = DATA + 0x20900;
    const AQ: u32 = DATA + 0x20a00;
    const OUT1: u32 = DATA + 0x20c00;
    const OUT2: u32 = DATA + 0x20c10;
    const BOX_MIN: u32 = DATA + 0x20d00;
    const BOX_MAX: u32 = DATA + 0x20d10;
    const PTS: u32 = DATA + 0x20e00;
    const MAT: u32 = DATA + 0x21000;

    /// The answers the node fakes give: zero, small, and values whose low word alone says the
    /// opposite (zero with the upper half set, nonzero with the upper half clear).
    const ANSWERS: [u64; 10] = [
        0,
        0,
        0,
        0,
        1,
        2,
        0x8000_0000,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        0xffff_ffff_ffff_ffff,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A 64-bit word in guest RAM (little endian).
    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write32(at, v as u32);
        c.bus.write32(at + 4, (v >> 32) as u32);
    }

    fn get64(c: &mut Cpu, at: u32) -> u64 {
        let lo = c.bus.read32(at) as u64;
        let hi = c.bus.read32(at + 4) as u64;
        lo | hi << 32
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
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

    /// A register with a random upper half over the low word `v`.
    fn noncanonical(r: &mut Rng, v: u32) -> u64 {
        ((r.next_u32() as u64) << 32) | v as u64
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

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    /// The call number and the log slot of this call.
    fn next_slot(c: &mut Cpu) -> (u32, u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        (n, FAKE_LOG + SLOT * (n % 32))
    }

    /// The scripted answer of call `n`.
    fn script(c: &mut Cpu, n: u32) -> u64 {
        get64(c, SCRIPT + 8 * (n % 8))
    }

    /// A whole register for the log. The node bodies pass buffers of their own frames, which sit
    /// at different stack addresses in the old and the typed body: a low word in the stack window
    /// is logged as 1 (the upper half is kept).
    fn reg64(c: &mut Cpu, reg: usize) -> u64 {
        let v = c.g[reg][0];
        if (STACK_TOP - 0x1000..STACK_TOP).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    /// One call: the whole registers `regs` at `at + 8 i`, `f12` at `at + 0x40` (only for the
    /// callees that read it: the others find stale floats there), and the quads at the low words
    /// of the registers `quads` at `at + 0x50 + 0x10 i`.
    fn log_call(c: &mut Cpu, at: u32, regs: &[usize], f12: bool, quads: &[usize]) {
        for (i, &reg) in regs.iter().enumerate() {
            let v = reg64(c, reg);
            put64(c, at + 8 * i as u32, v);
        }
        if f12 {
            let v = c.f[12];
            put32(c, at + 0x40, v);
        }
        for (i, &reg) in quads.iter().enumerate() {
            let from = c.g[reg][0] as u32;
            let q = c.bus.read128(from);
            c.bus.write128(at + 0x50 + 0x10 * i as u32, q);
        }
    }

    /// What a callee that runs real code would change in the tree, as the mode word says: the
    /// tree's info (bit 0), the position quad (bit 1), the child sort order (bit 2), the axes
    /// (bit 3). The node bodies must read these again where the old bodies do.
    fn mutate(c: &mut Cpu) {
        let mode = c.bus.read32(MUTATE);
        let this = c.g[A0][0] as u32;
        let n = c.bus.read32(COUNTER);
        if mode & 1 != 0 {
            put32(c, this.wrapping_add(ST_TREE_INFO), ALT_INFO);
        }
        if mode & 2 != 0 {
            let f = |k: u32| (1.0f32 + 0.25f32 * (n + k) as f32).to_bits();
            put_vec(c, POS, [f(0), f(1), f(2), f(3)]);
        }
        if mode & 4 != 0 {
            let at = this.wrapping_add(ST_SORT_ORDER);
            let order: [u32; 8] = std::array::from_fn(|k| c.bus.read32(at + 4 * k as u32));
            for k in 0..8 {
                put32(c, at + 4 * k as u32, order[(k + 1) % 8]);
            }
        }
        if mode & 8 != 0 {
            for i in 0..8 {
                let at = this.wrapping_add(16 * i);
                let w = c.bus.read32(at);
                put32(c, at, w ^ 0x8000_0000);
            }
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) -> u64 = $ans;
                    let v = f(c);
                    c.g[V0][0] = v;
                    c.pc = c.g[RA][0] as u32;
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
        // Logs a0..a3 and t0..t2 whole, f12 and the quads at a1 and a2, then applies the
        // mutation; answers the script (whole).
        fake_sphere_node s10 OVERRIDE_0032CDB0 f_0032cdb0__generated |c| {
            let (n, at) = next_slot(c);
            log_call(c, at, &[A0, A1, A2, A3, T0, T1, T2], true, &[A1, A2]);
            mutate(c);
            script(c, n)
        };
        // Logs a0..a3 and t0..t3 whole and the quad at a3.
        fake_aabb_node s11 OVERRIDE_0032D028 f_0032d028__generated |c| {
            let (n, at) = next_slot(c);
            log_call(c, at, &[A0, A1, A2, A3, T0, T1, T2, T3], false, &[A3]);
            mutate(c);
            script(c, n)
        };
        // Logs a0..a3 and t0..t2 whole and the quads at a1 and a2; answers 0 (nothing reads it).
        fake_plane_node s11 OVERRIDE_0032D208 f_0032d208__generated |c| {
            let (_, at) = next_slot(c);
            log_call(c, at, &[A0, A1, A2, A3, T0, T1, T2], false, &[A1, A2]);
            mutate(c);
            0
        };
        // The box test: logs a0..a3, t0, t1 whole, f12 and the quads at a0, a1 and a2; fills the
        // hit (a3), direction (t0) and distance (t1) buffers from `BOX`; answers `BOX` (whole).
        fake_box_edges s10 OVERRIDE_00329590 f_00329590__generated |c| {
            let (_, at) = next_slot(c);
            log_call(c, at, &[A0, A1, A2, A3, T0, T1], true, &[A0, A1, A2]);
            let (hit, dir, dist) = (c.g[A3][0] as u32, c.g[T0][0] as u32, c.g[T1][0] as u32);
            let q = c.bus.read128(BOX + 0x10);
            c.bus.write128(hit, q);
            let q = c.bus.read128(BOX + 0x20);
            c.bus.write128(dir, q);
            let d = c.bus.read32(BOX + 0x30);
            c.bus.write32(dist, d);
            get64(c, BOX)
        };
        // The triangle test: logs a0..a3 whole, f12 and the quads at a0..a3; answers the script.
        fake_triangle s10 OVERRIDE_0032B6A8 f_0032b6a8__generated |c| {
            let (n, at) = next_slot(c);
            log_call(c, at, &[A0, A1, A2, A3], true, &[A0, A1, A2, A3]);
            script(c, n)
        };
    }

    /// A scrambled machine at `entry`, the fakes armed, the image loaded (the `.lit4` pool and
    /// the direction table), the stack window zeroed, the call counter and the mutation mode
    /// reset, then `fix` (with the seed).
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                elf_image(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK_TOP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                put32(c, MUTATE, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Wrappers that store the whole `v0` the oracle compares.
    macro_rules! wrapped64 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// The level table at `base` for the depths -2 ..= 6: the radius (+0), the child step (+4,
    /// read at the next level's entry) and the index stride (+8); the span round it is random.
    fn levels_table(c: &mut Cpu, r: &mut Rng, base: u32, strides: &[u32]) {
        fill(c, r, base - 0x80, 0x60);
        for d in -2i32..=6 {
            let entry = base.wrapping_add((d * LEVEL_SIZE as i32) as u32);
            let radius = fpick(r, &[0.5, 1.0, 2.0, 0.25, -1.0, 0.0]);
            let step = fpick(r, &[0.5, 1.0, 2.0, 0.25, -1.0, 0.0]);
            let stride = pick(r, strides);
            put32(c, entry + LV_RADIUS, radius);
            put32(c, entry + 4, step);
            put32(c, entry + LV_STRIDE, stride);
        }
    }

    /// Every level's radius `v`.
    fn set_radii(c: &mut Cpu, base: u32, v: f32) {
        for d in -2i32..=6 {
            let entry = base.wrapping_add((d * LEVEL_SIZE as i32) as u32);
            put32(c, entry + LV_RADIUS, v.to_bits());
        }
    }

    /// An info record: the depth limit, the level table and the bit tree.
    fn info_record(c: &mut Cpu, r: &mut Rng, info: u32, levels: u32, limit: u32, strides: &[u32]) {
        fill(c, r, info, 0x10);
        put32(c, info + TI_DEPTH, limit);
        put32(c, info + TI_LEVELS, levels);
        put32(c, info + TI_BIT_TREE, BITS);
        levels_table(c, r, levels, strides);
    }

    /// The tree (axes, scale, the sort order a permutation of 0..8, the info with a depth limit
    /// from `limits`, a second info with other strides for the fakes to swap in, the bit tree with
    /// the node's mask byte) and the position; the node offset and the position.
    fn tree_fixture(c: &mut Cpu, r: &mut Rng, limits: &[u32], offsets: &[u32]) -> (u32, [u32; 4]) {
        let units = [1.0f32, -1.0, 0.5, -0.5, 0.0, 0.25];
        fill(c, r, SELF, 0x30);
        for i in 0..8 {
            let axis = vec_of(r, &units);
            put_vec(c, SELF + 16 * i, axis);
        }
        let scale = fpick(r, &[1.0, 0.5, 2.0, 0.25, -1.0, 0.0]);
        put32(c, SELF + ST_SCALE, scale);
        let mut order: [u32; 8] = std::array::from_fn(|i| i as u32);
        for i in (1..8).rev() {
            let j = r.next_u32() as usize % (i + 1);
            order.swap(i, j);
        }
        for (k, v) in order.into_iter().enumerate() {
            put32(c, SELF + ST_SORT_ORDER + 4 * k as u32, v);
        }
        put32(c, SELF + ST_TREE_INFO, INFO);
        let limit = pick(r, limits);
        info_record(c, r, INFO, LEVELS, limit, &[1, 2, 3, 8, 0x10, 0x40, 0x100]);
        info_record(c, r, ALT_INFO, ALT_LEVELS, limit, &[5, 7, 0x20, 0x80]);
        fill(c, r, BITS, 0x20);
        let node_off = pick(r, offsets);
        let any = r.next_u32() & 0xff;
        let mask = pick(r, &[0, 1, 0x80, 0xff, 0x55, 0xaa, 0x0f, 0x24, any]);
        c.bus.write8(BITS + node_off, mask as u8);
        let pos = vec_of(r, &units);
        put_vec(c, POS, pos);
        (node_off, pos)
    }

    /// The script of the node fakes' answers: eight words from `ANSWERS`.
    fn script_fill(c: &mut Cpu, r: &mut Rng) {
        for k in 0..8 {
            let v = pick64(r, &ANSWERS);
            put64(c, SCRIPT + 8 * k, v);
        }
    }

    /// Every lane of `p` plus `d`.
    fn shifted(p: [u32; 4], d: f32) -> [u32; 4] {
        std::array::from_fn(|i| (f32::from_bits(p[i]) + d).to_bits())
    }

    /// The sphere node's fixture: the tree, the other centre far from the node (`seed % 3 ==
    /// 0`), near it (1) or random (2), the output pointers (distinct, `out a` or `out b` on the
    /// other centre, or both the same), the script and a mutation mode; the node offset and the
    /// output pointers.
    fn sphere_fixture(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        limits: &[u32],
        offsets: &[u32],
    ) -> (u32, u32, u32) {
        let (node_off, pos) = tree_fixture(c, r, limits, offsets);
        let a1 = match seed % 3 {
            0 => shifted(pos, 10.0),
            1 => shifted(pos, 0.05),
            _ => vec_of(r, &[1.0, -1.0, 0.5, 0.0, 0.25]),
        };
        put_vec(c, A1Q, a1);
        fill(c, r, OUT1, 8);
        let (out_a, out_b) = match (seed / 3) % 6 {
            3 => (A1Q, OUT2),
            4 => (OUT1, A1Q),
            5 => (OUT1, OUT1),
            _ => (OUT1, OUT2),
        };
        script_fill(c, r);
        let mode = pick(r, &[0, 0, 1, 2, 3, 8, 10, 15]);
        put32(c, MUTATE, mode);
        (node_off, out_a, out_b)
    }

    /// The box node's fixture: the tree, the box, the box test's answer, hit, direction and
    /// distance, the output pointers (distinct; both the same, `seed % 4 == 2`; or the normal on
    /// the stack slot of the direction the box test filled, 3), the script and a mutation mode;
    /// the node offset, `out pos` and `out normal`.
    fn aabb_fixture(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        limits: &[u32],
        offsets: &[u32],
    ) -> (u32, u32, u32) {
        let (node_off, _) = tree_fixture(c, r, limits, offsets);
        let vals = [1.0f32, -1.0, 0.5, 2.0, 0.0, 0.25, -3.0];
        for at in [BOX_MIN, BOX_MAX] {
            let q = vec_of(r, &vals);
            put_vec(c, at, q);
        }
        let answers = [
            0,
            1,
            1,
            1,
            2,
            0x1_0000_0000,
            0xffff_ffff_0000_0000,
            0x8000_0000,
        ];
        let answer = pick64(r, &answers);
        put64(c, BOX, answer);
        let hit = vec_of(r, &vals);
        put_vec(c, BOX + 0x10, hit);
        let dir = vec_of(r, &vals);
        put_vec(c, BOX + 0x20, dir);
        let dist = fpick(r, &[0.5, 1.0, 2.0, 0.25, 0.0, -1.0]);
        put32(c, BOX + 0x30, dist);
        fill(c, r, OUT1, 8);
        script_fill(c, r);
        let mode = pick(r, &[0, 0, 1, 2, 3, 8, 10, 15]);
        put32(c, MUTATE, mode);
        match seed % 4 {
            2 => (node_off, OUT1, OUT1),
            3 => (node_off, OUT1, STACK_TOP - 0x100),
            _ => (node_off, OUT1, OUT2),
        }
    }

    /// The plane node's fixture, by `seed % 4`: the node far from the plane (0), the plane (1,
    /// 0, 0, 0) near it with unit radii (1), random plane and position (2), or the position
    /// whose distance to the plane rounds to the stored worst case, so that the hit test fails
    /// at the leaf (3); the output pointers, which may alias the position or the plane
    /// (`seed / 4`), and a mutation mode; the node offset, `push` and `contact`.
    fn plane_fixture(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        limits: &[u32],
        offsets: &[u32],
    ) -> (u32, u32, u32) {
        let (node_off, _) = tree_fixture(c, r, limits, offsets);
        let vals = [1.0f32, -1.0, 0.5, 0.0, 3.0, 0.25];
        let unit_x = [1.0f32.to_bits(), 0, 0, 0];
        let (plane, pos) = match seed % 4 {
            0 => (unit_x, [100.0f32.to_bits(), 0, 0, 0]),
            1 => (unit_x, [0.1f32.to_bits(), 0, 0, 0]),
            2 => (vec_of(r, &vals), vec_of(r, &vals)),
            _ => (unit_x, [0xbf00_0001, 0, 0, 0]),
        };
        put_vec(c, AQ, plane);
        put_vec(c, POS, pos);
        let worst = match seed % 4 {
            1 => {
                put32(c, SELF + ST_SCALE, 1.0f32.to_bits());
                set_radii(c, LEVELS, 1.0);
                0.5f32.to_bits()
            }
            3 => {
                put32(c, SELF + ST_SCALE, 1.0f32.to_bits());
                set_radii(c, LEVELS, 0.5);
                c.bus.write8(BITS + node_off, 0);
                (-1.0f32).to_bits()
            }
            _ => fpick(r, &[0.5, 1.0, -1.0, 0.0, 2.0, -0.25]),
        };
        put32(c, SELF + ST_WORST_CASE, worst);
        fill(c, r, OUT1, 8);
        let (push, contact) = match (seed / 4) % 5 {
            1 => (POS, OUT2),
            2 => (OUT1, POS),
            3 => (AQ, OUT1),
            4 => (OUT1, OUT1),
            _ => (OUT1, OUT2),
        };
        let mode = pick(r, &[0, 0, 1, 2, 4, 5, 6, 8, 15]);
        put32(c, MUTATE, mode);
        (node_off, push, contact)
    }

    /// Whole-register depths: the low word and the upper half of each disagree in sign or
    /// magnitude with the sign-extended low word the callers normally pass.
    const WIDE_DEPTHS: [u64; 16] = [
        // The low word 0 with a positive upper half: far above every limit.
        0x0000_0001_0000_0000,
        // The low word 0 with a negative upper half: far below every limit (the walk runs).
        0xffff_ffff_0000_0000,
        // The low word negative (-1, -2, `i32::MIN`) with a zero upper half: positive, so
        // the leaf runs where a sign-extended word would run the walk.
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
        // Low words 2 and 3 with a positive upper half (the leaf) and with the top bit of the
        // upper half set: 0x7fff_ffff gives the leaf, 0x8000_0000 lets the walk run.
        0x0000_0001_0000_0002,
        0x7fff_ffff_0000_0003,
        0x8000_0000_0000_0003,
        // The canonical values around the limits.
        0x0000_0000_0000_0002,
        0xffff_ffff_ffff_ffff,
        0x0000_0000_0000_0004,
        0x0000_0000_0000_0000,
    ];

    const WIDE_LIMITS: [u32; 6] = [0, 3, 5, 0x7fff_ffff, 0x8000_0000, u32::MAX];

    // --- The functions. ------------------------------------------------------------------------

    // Leaf. The direction table at its address (the real constants) or overlapped by the tree
    // (`this` 0x40 or 0x20 below it: the stored negations are the table quads 3 and 2 / 3 that
    // later axes read, so each axis reads the table again); the matrix separate or overlapped by
    // the tree (its rows are axes that the loop has just stored: every product reads the rows
    // again); the info separate or inside the tree (its centre is read after the axes were
    // stored); random and edge lanes; the scale in `f12` (negative, zero, one, edge). The tree's
    // axes, the scale (stored before the centre) and the centre are compared in RAM.
    #[test]
    fn sphere_tree_set_transform_boundary() {
        run(
            ssx3_ee::s10::f_0032c648__generated,
            a_sphere_tree_set_transform,
            0x0032_c648,
            &|c, r, _| {
                let vals = [1.0f32, -1.0, 0.5, 2.0, 0.0, 0.25, -3.0];
                let this = pick(r, &[SELF, SELF, DIRECTIONS - 0x40, DIRECTIONS - 0x20]);
                fill(c, r, this, 0x30);
                for row in 0..4 {
                    let v = vec_of(r, &vals);
                    put_vec(c, MAT + 16 * row, v);
                }
                let mat = pick(r, &[MAT, MAT, this, this + 0x10, this + 0x40]);
                fill(c, r, INFO, 0x10);
                for k in 0..3 {
                    let v = fpick(r, &vals);
                    put32(c, INFO + TI_CENTRE + 4 * k, v);
                }
                let info = pick(r, &[INFO, INFO, this + 0x5c, this + 0x2c]);
                put32(c, this + ST_TREE_INFO, info);
                c.f[12] = fpick(r, &[1.0, 2.0, 0.5, -1.0, 0.0, 3.0, 0.1]);
                args(c, &[this, mat]);
            },
        );
    }

    // Leaf. The tree's axes (all four lanes count), centre and scale random and edge; the
    // matrix separate or overlapped by the tree's axes (read again for every product); the
    // scale in `f12`. The axes (scaled by the VU, all four lanes), their negations, the
    // scale (FPU, stored before the centre) and the centre (scaled by the FPU, w as it is) are
    // compared in RAM.
    #[test]
    fn sphere_tree_apply_transform_boundary() {
        run(
            ssx3_ee::s10::f_0032c770__generated,
            a_sphere_tree_apply_transform,
            0x0032_c770,
            &|c, r, _| {
                let vals = [1.0f32, -1.0, 0.5, 2.0, 0.0, 0.25, -3.0];
                fill(c, r, SELF, 0x30);
                for i in 0..9 {
                    let q = vec_of(r, &vals);
                    put_vec(c, SELF + 16 * i, q);
                }
                let scale = fpick(r, &[1.0, 0.5, 2.0, -1.0, 0.0]);
                put32(c, SELF + ST_SCALE, scale);
                for row in 0..4 {
                    let v = vec_of(r, &vals);
                    put_vec(c, MAT + 16 * row, v);
                }
                let mat = pick(r, &[MAT, MAT, SELF, SELF + 0x10, SELF + 0x40]);
                c.f[12] = fpick(r, &[1.0, 2.0, 0.5, -1.0, 0.0, 3.0, 0.1]);
                args(c, &[SELF, mat]);
            },
        );
    }

    wrapped64!(old_sphere_node, ssx3_ee::s10::f_0032cdb0__generated);
    wrapped64!(typed_sphere_node, a_sphere_tree_collide_sphere_node);

    // Branches (canonical registers): the other centre far (miss), near or random (hit or
    // miss by the radii: the sum may be zero or negative); the depth under or at the info's
    // limit (0 .. 4, 6, `i32::MAX`, -1) or above, negative; the node's mask byte empty (the
    // leaf) or with bits (each child in order, clear bits skipped, with the recursion's
    // arguments logged by the fake: whole `a0`..`a3`, `t0`..`t2`, `f12`, the quads at `a1` and
    // `a2`); the recursion answering zero (next child), nonzero in the low word, or nonzero only
    // in the upper half (answer 1); every child missing (answer 0); the info swapped by the
    // fake (the level table and the strides read again), the position and the axes changed
    // (read again for every child); the leaf's outputs distinct, `out a` or `out b` on the
    // other centre (the penetration stored before the centre is read, the second output
    // last) or both the same.
    #[test]
    fn sphere_tree_collide_sphere_node_boundary() {
        run(
            old_sphere_node,
            typed_sphere_node,
            0x0032_cdb0,
            &|c, r, seed| {
                let limits = [0, 1, 2, 3, 4, 6, 0x7fff_ffff, u32::MAX];
                let offsets = [0, 1, 3, 0x10, 0x40, 0x7f];
                let (node_off, out_a, out_b) = sphere_fixture(c, r, seed, &limits, &offsets);
                let depth = pick(r, &[0, 0, 1, 2, 3, 5, u32::MAX]);
                c.f[12] = fpick(r, &[0.5, 1.0, 2.0, 0.1, 0.0, -1.0]);
                args(c, &[SELF, A1Q, POS, depth, node_off, out_a, out_b]);
            },
        );
    }

    // Branches (whole registers): every depth of `WIDE_DEPTHS` against the limits 0, 3, 5,
    // `i32::MAX`, `i32::MIN` and -1 (the 64-bit comparison against the sign-extended limit,
    // where the low word alone would decide the other way); the level offset and the children's
    // depth from the low word only; `this`, the other centre, the output pointers (handed on
    // whole) and the node offset and position (low words only) with random upper halves.
    #[test]
    fn sphere_tree_collide_sphere_node_wide_registers_boundary() {
        run(
            old_sphere_node,
            typed_sphere_node,
            0x0032_cdb0,
            &|c, r, seed| {
                let (node_off, out_a, out_b) =
                    sphere_fixture(c, r, seed, &WIDE_LIMITS, &[0, 1, 0x10]);
                let depth = WIDE_DEPTHS[r.next_u32() as usize % WIDE_DEPTHS.len()];
                c.f[12] = fpick(r, &[0.5, 1.0, 2.0, 0.1, 0.0, -1.0]);
                let regs = [
                    noncanonical(r, SELF),
                    noncanonical(r, A1Q),
                    noncanonical(r, POS),
                    depth,
                    noncanonical(r, node_off),
                    noncanonical(r, out_a),
                    noncanonical(r, out_b),
                ];
                args64(c, &regs);
            },
        );
    }

    wrapped64!(old_aabb_node, ssx3_ee::s11::f_0032d028__generated);
    wrapped64!(typed_aabb_node, a_sphere_tree_collide_aabb_node);

    // Branches (canonical registers): the box test answering zero (answer 0, nothing else
    // runs), nonzero in the low word, only in the upper half or with the sign bit (the
    // answer is the whole `v0`); the depth under or at the info's limit or above, negative;
    // the node's mask byte empty (the leaf: the hit quad to `out normal`, then the direction
    // times the distance to `out pos`) or with bits (each child in order, with the recursion's
    // whole `a0`..`a3`, `t0`..`t3` and the child centre logged by the fake); the recursion
    // answering zero, nonzero or nonzero only in the upper half (answer 1); every child
    // missing (answer 0); the info swapped by the fake, the position and the axes changed
    // (read again for every child); the outputs distinct, the same word, or `out normal` on the
    // stack slot of the direction the box test filled (the direction is read after the normal
    // is stored). The box test's margin in `f12` and its quads are logged.
    #[test]
    fn sphere_tree_collide_aabb_node_boundary() {
        run(
            old_aabb_node,
            typed_aabb_node,
            0x0032_d028,
            &|c, r, seed| {
                let limits = [0, 1, 2, 3, 4, 6, 0x7fff_ffff, u32::MAX];
                let offsets = [0, 1, 3, 0x10, 0x40, 0x7f];
                let (node_off, out_pos, out_normal) = aabb_fixture(c, r, seed, &limits, &offsets);
                let depth = pick(r, &[0, 0, 1, 2, 3, 5, u32::MAX]);
                args(
                    c,
                    &[
                        SELF, BOX_MIN, BOX_MAX, POS, depth, node_off, out_pos, out_normal,
                    ],
                );
            },
        );
    }

    // Branches (whole registers): `WIDE_DEPTHS` against the wide limits as for the sphere
    // node; `this`, the box pointers, the position, the node offset, `out pos` (through a
    // stack word: its low word, sign-extended, goes on) and `out normal` (whole) with random
    // upper halves.
    #[test]
    fn sphere_tree_collide_aabb_node_wide_registers_boundary() {
        run(
            old_aabb_node,
            typed_aabb_node,
            0x0032_d028,
            &|c, r, seed| {
                let (node_off, out_pos, out_normal) =
                    aabb_fixture(c, r, seed, &WIDE_LIMITS, &[0, 1, 0x10]);
                let depth = WIDE_DEPTHS[r.next_u32() as usize % WIDE_DEPTHS.len()];
                let regs = [
                    noncanonical(r, SELF),
                    noncanonical(r, BOX_MIN),
                    noncanonical(r, BOX_MAX),
                    noncanonical(r, POS),
                    depth,
                    noncanonical(r, node_off),
                    noncanonical(r, out_pos),
                    noncanonical(r, out_normal),
                ];
                args64(c, &regs);
            },
        );
    }

    // Branches (canonical registers): the node far from the plane (nothing happens), near it
    // or random (the miss test `dot < radius * scale + worst` taken or not, edge floats); the
    // depth under or at the limit or above, negative; the node's mask byte empty (the leaf) or
    // with bits (the children in the tree's sort order, read again for every child, those
    // whose index is clear in the mask skipped, with the recursion's whole `a0`..`a3`,
    // `t0`..`t2` and the quads at `a1` and `a2` logged by the fake); the info swapped, the
    // position, the sort order and the axes changed by the fake (read again for every child);
    // the leaf recording the contact (the push, the plane times the distance, stored first, then
    // the position read, then the contact, then the worst case) or not (the distance not below
    // the worst case, reachable through rounding: scenario 3); the outputs distinct, on the
    // position or the plane, or the same.
    #[test]
    fn sphere_tree_collide_plane_node_boundary() {
        run(
            ssx3_ee::s11::f_0032d208__generated,
            a_sphere_tree_collide_plane_node,
            0x0032_d208,
            &|c, r, seed| {
                let limits = [0, 1, 2, 3, 4, 6, 0x7fff_ffff, u32::MAX];
                let offsets = [0, 1, 3, 0x10, 0x40, 0x7f];
                let (node_off, push, contact) = plane_fixture(c, r, seed, &limits, &offsets);
                let depth = pick(r, &[0, 0, 1, 2, 3, 5, u32::MAX]);
                args(c, &[SELF, AQ, POS, depth, node_off, push, contact]);
            },
        );
    }

    // Branches (whole registers): `WIDE_DEPTHS` against the wide limits as for the sphere
    // node; `this`, the plane, the position, the node offset and the contact pointer (through
    // a stack word: its low word, sign-extended, goes on) and `push` (whole) with random upper
    // halves.
    #[test]
    fn sphere_tree_collide_plane_node_wide_registers_boundary() {
        run(
            ssx3_ee::s11::f_0032d208__generated,
            a_sphere_tree_collide_plane_node,
            0x0032_d208,
            &|c, r, seed| {
                let (node_off, push, contact) =
                    plane_fixture(c, r, seed, &WIDE_LIMITS, &[0, 1, 0x10]);
                let depth = WIDE_DEPTHS[r.next_u32() as usize % WIDE_DEPTHS.len()];
                let regs = [
                    noncanonical(r, SELF),
                    noncanonical(r, AQ),
                    noncanonical(r, POS),
                    depth,
                    noncanonical(r, node_off),
                    noncanonical(r, push),
                    noncanonical(r, contact),
                ];
                args64(c, &regs);
            },
        );
    }

    wrapped64!(old_point_in_triangle, ssx3_ee::s11::f_0032d440__generated);
    wrapped64!(typed_point_in_triangle, a_sphere_tree_point_in_triangle);

    // The only branches are the callee's: its answers (zero, nonzero in the low word, only in
    // the upper half, the sign bit) come back whole; the four points' whole registers
    // (canonical or with random upper halves) go on as they are, `a0` (unused) random, and the
    // literal tolerance is in `f12`. The fake logs the registers, `f12` and the four quads.
    #[test]
    fn sphere_tree_point_in_triangle_boundary() {
        run(
            old_point_in_triangle,
            typed_point_in_triangle,
            0x0032_d440,
            &|c, r, seed| {
                let vals = [1.0f32, -1.0, 0.5, 0.0, 2.0, 0.25];
                for i in 0..4 {
                    let q = vec_of(r, &vals);
                    put_vec(c, PTS + 0x10 * i, q);
                }
                script_fill(c, r);
                let a0 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                let pts: [u64; 4] = std::array::from_fn(|i| {
                    let at = PTS + 0x10 * i as u32;
                    if seed % 2 == 0 {
                        sx(at)
                    } else {
                        noncanonical(r, at)
                    }
                });
                args64(c, &[a0, pts[0], pts[1], pts[2], pts[3]]);
            },
        );
    }
}
