//! `src/intersect/riderspheretree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-riderspheretree-4`): the hull and the sphere against a sphere tree
//! (`CollHull_CollideSphereTree`, `CollSphere_CollideSphereTree`), the sphere's constructor,
//! AABB overlap test and transform (`CollSphere_ctor`, `_OverlapsAABB`, `_Transform`,
//! `_ResetTransform`), its box test (`CollSphere_CollideAABB`), the triangle edge test
//! (`CollSphere_HitsTriangleEdges`) and the plane distance (`CollSphere_PlaneDistance`).
//!
//! The sphere (`cWorldSphere`), the hit record and the hull stay in guest RAM where the
//! register-level code still reads them, through the named offsets below. The sphere tree
//! tests, the box edge test, the closest point on a segment and the negated dot product are
//! called by address (`gcall` / `gcall64`), with the argument registers the old bodies set for
//! them (`t0`, `t1` and `f12` of the box test, `f12` of the sphere node test) set the same way,
//! so the call logs match the old bodies'.
//!
//! The VU0 macro code (the four-lane dot product, `sqrt` and `div` through `Q`, the vector
//! add/subtract/scale, the transform's `mula`/`madda`/`madd`) goes through `VuF32` lane by lane
//! in the old instruction order; the FPU arithmetic that reaches RAM or a branch (the sphere
//! constructor's bounds, the transform's scaled radius, the plane distance sum and the compares)
//! goes through `FpuF32`. The vertex copies and the closest point of the triangle edge test are
//! guest memory lent below `sp` (`scratch::lend`), because a register-level callee reads and
//! fills them.
//!
//! Whole registers: the tree tests forward `other` and `hit` to their callee as the registers
//! came (the callee decides on whole registers elsewhere) and test the callee's whole `v0` for
//! zero; the box test does the same and answers `0 < v0` as an unsigned 64-bit compare
//! (`sltu`), so a callee answering with a nonzero upper half and a zero low word still counts;
//! the constructor compares its flag register whole and returns `this` whole. Every other
//! argument is used as the low word the callers pass sign-extended.
//!
//! Guest input order is kept: the constructor stores the vtable, the three words and the radius
//! and centre before it reads the source point (and rereads the point's scalars after each of
//! its quad stores), the hull reads the tree pointer before its callee runs, the transform and
//! the reset read everything before their first store, and the plane distance stores the
//! distance before it reads the radius.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (all restored by
//! the old bodies), the dead scratch copies of the VU0 results the old bodies bounce through
//! their stack, the VU0 registers, accumulator and `Q`, the FPU leftovers and condition bit, the
//! stale argument registers the old bodies leave for callees that do not read them (`a2`/`a3`
//! of the negated dot product, `t2`/`t3` of the box test), and `v0` of the void functions.

use crate::abi::{ret, set_ret};
use crate::call::Unwound;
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

/// `RiderSphereTree_CollideSphereTree(other, tree, hit direction*, hit)`.
const TREE_COLLIDE_SPHERE_TREE: u32 = 0x0032_7f18;
/// `SphereTree_CollideSphere(other, centre*, hit direction*, hit; f12 = radius)`.
const SPHERE_TREE_COLLIDE_SPHERE: u32 = 0x0032_c898;
/// `Collide_SphereVsBoxEdges(a, b, centre*, box, box + 0x10, box + 0x40; f12 = radius)`.
const COLLIDE_SPHERE_VS_BOX_EDGES: u32 = 0x0032_9590;

// --- Guest layouts (`devvydont-ssx3/include/intersect/worldsphere.h`). -------------------------

/// `cWorldSphere`: the state word, the transformed flag, one more word, the bounds (maximum and
/// minimum corner), a copy of the centre, the vtable pointer, the current centre and radius, then
/// the untransformed ones.
const WS_STATE: u32 = 0x00;
const WS_TRANSFORMED: u32 = 0x04;
const WS_WORD8: u32 = 0x08;
const WS_MAX: u32 = 0x20;
const WS_MIN: u32 = 0x30;
const WS_CENTER_COPY: u32 = 0x40;
const WS_VTBL: u32 = 0x50;
const WS_CENTER: u32 = 0x60;
const WS_RADIUS: u32 = 0x70;
const WS_CENTER0: u32 = 0x80;
const WS_RADIUS0: u32 = 0x90;
/// The vtable the constructor installs.
const WS_VTABLE: u32 = 0x0048_e650;
/// `cWorldHull`: the pointer to the sphere tree.
const HULL_TREE: u32 = 0x60;
/// The hit record: the direction (a quad) and its length.
const HIT_DIR: u32 = 0x10;
const HIT_LEN: u32 = 0x40;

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

/// `vmulq`: every lane times a scalar.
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

/// `gcall` with whole 64-bit argument registers (the tree tests hand `other` and `hit` on as
/// they got them) and the whole `v0`.
fn gcall64(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

// --- The functions. ----------------------------------------------------------------------------

/// The tail both tree tests share, after a hit: the length of the direction at `hit + 0x10`
/// (the four-lane `sqrt`) is stored at `hit + 0x40`, then the direction is reread and scaled by
/// `1 / length` through `Q` (every lane, w included; a zero length gives the VU's division
/// result).
fn normalize_hit(c: &mut Cpu, hit: u32) {
    let dir = rdq(c, hit.wrapping_add(HIT_DIR));
    let len = VuF32::sqrt(vdot(dir, dir));
    wr32(c, hit.wrapping_add(HIT_LEN), len.0);
    let q = VuF32::div(VuF32::ONE, len);
    let dir = rdq(c, hit.wrapping_add(HIT_DIR));
    wrq(c, hit.wrapping_add(HIT_DIR), vscale(dir, q));
}

/// `CollHull_CollideSphereTree(this, other, hit*)` (0x32fa30): the sphere tree at `this + 0x60`
/// (read before the call) against `other`; on a hit the direction in the record is normalised
/// and its length stored. The callee's whole `v0` decides.
pub fn coll_hull_collide_sphere_tree(c: &mut Cpu, this: u32, other: u64, hit: u64) -> R<bool> {
    let tree = c.lw(this.wrapping_add(HULL_TREE));
    let hit_at = hit as u32;
    let args = [other, tree, sx(hit_at.wrapping_add(HIT_DIR)), hit];
    if gcall64(c, TREE_COLLIDE_SPHERE_TREE, args)? == 0 {
        return Ok(false);
    }
    normalize_hit(c, hit_at);
    Ok(true)
}

/// `CollSphere_ctor(this, centre*, flag, radius)` (0x32fb48): installs the vtable and clears
/// the two words, sets the state to `flag == 0` (the whole register), then reads the centre
/// (after those stores) into the current and untransformed centres, stores the radii and builds
/// the bounds: the maximum corner `centre + radius`, the minimum corner `centre - radius` (w
/// 1.0 in both; the scalars are reread after the preceding quad store) and a copy of the centre.
/// Returns `this` (the whole register).
pub fn coll_sphere_ctor(c: &mut Cpu, this: u64, centre: u32, flag: u64, radius: FpuF32) -> u64 {
    let at = this as u32;
    wr32(c, at.wrapping_add(WS_VTBL), WS_VTABLE);
    wr32(c, at.wrapping_add(WS_WORD8), 0);
    wr32(c, at.wrapping_add(WS_TRANSFORMED), 0);
    wr32(c, at.wrapping_add(WS_STATE), (flag == 0) as u32);
    let q = rdq(c, centre);
    wrf(c, at.wrapping_add(WS_RADIUS), radius);
    wrq(c, at.wrapping_add(WS_CENTER), q);
    wrq(c, at.wrapping_add(WS_CENTER0), q);
    wrf(c, at.wrapping_add(WS_RADIUS0), radius);
    let y = rdf(c, centre.wrapping_add(4));
    let z = rdf(c, centre.wrapping_add(8));
    let x = rdf(c, centre);
    let max = [vu(x + radius), vu(y + radius), vu(z + radius), VuF32::ONE];
    wrq(c, at.wrapping_add(WS_MAX), max);
    let y = rdf(c, centre.wrapping_add(4));
    let z = rdf(c, centre.wrapping_add(8));
    let x = rdf(c, centre);
    let min = [vu(x - radius), vu(y - radius), vu(z - radius), VuF32::ONE];
    wrq(c, at.wrapping_add(WS_MIN), min);
    let q = rdq(c, centre);
    wrq(c, at.wrapping_add(WS_CENTER_COPY), q);
    this
}

/// `CollSphere_OverlapsAABB(this, min*, max*)` (0x32fc08): the sphere's bounding box (centre plus
/// and minus the radius in x, y and z) against the box. Per axis, in x, y, z order: both bounds
/// below the box minimum, then both above the box maximum, answer 0 (the radius may be negative,
/// so each bound is tested). Otherwise 1.
pub fn coll_sphere_overlaps_aabb(c: &mut Cpu, this: u32, min: u32, max: u32) -> bool {
    let r = vu(rdf(c, this.wrapping_add(WS_RADIUS)));
    let centre = rdq(c, this.wrapping_add(WS_CENTER));
    let rv = [r, r, r, VuF32::ZERO];
    let hi = vadd(centre, rv);
    let lo = vsub(centre, rv);
    for i in 0..3usize {
        let lower = rdf(c, min.wrapping_add(4 * i as u32));
        if fp(hi[i]).lt(lower) && fp(lo[i]).lt(lower) {
            return false;
        }
        let upper = rdf(c, max.wrapping_add(4 * i as u32));
        if upper.lt(fp(hi[i])) && upper.lt(fp(lo[i])) {
            return false;
        }
    }
    true
}

/// `CollSphere_Transform(this, matrix*, scale)` (0x32fd40): the untransformed centre through the
/// matrix (rows at `matrix`, `+0x10`, `+0x20`, `+0x30`: `mula`/`madda`/`madda`/`madd` per lane)
/// and the untransformed radius times `scale` (the FPU product). Everything is read before the
/// "transformed" flag, the centre and the radius are stored.
pub fn coll_sphere_transform(c: &mut Cpu, this: u32, mat: u32, scale: FpuF32) {
    let p = rdq(c, this.wrapping_add(WS_CENTER0));
    let rows = [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(0x10)),
        rdq(c, mat.wrapping_add(0x20)),
        rdq(c, mat.wrapping_add(0x30)),
    ];
    let radius0 = rdf(c, this.wrapping_add(WS_RADIUS0));
    let centre: V4 = std::array::from_fn(|l| {
        let acc = rows[0][l] * p[0];
        let acc = VuF32::madd(acc, rows[1][l], p[1]);
        let acc = VuF32::madd(acc, rows[2][l], p[2]);
        VuF32::madd(acc, rows[3][l], p[3])
    });
    wr32(c, this.wrapping_add(WS_TRANSFORMED), 1);
    wrq(c, this.wrapping_add(WS_CENTER), centre);
    wrf(c, this.wrapping_add(WS_RADIUS), scale * radius0);
}

/// `CollSphere_ResetTransform(this)` (0x32fd98): the untransformed centre and radius back as
/// the current ones, the "transformed" flag cleared.
pub fn coll_sphere_reset_transform(c: &mut Cpu, this: u32) {
    let q = rdq(c, this.wrapping_add(WS_CENTER0));
    let r = rd32(c, this.wrapping_add(WS_RADIUS0));
    wrq(c, this.wrapping_add(WS_CENTER), q);
    wr32(c, this.wrapping_add(WS_RADIUS), r);
    wr32(c, this.wrapping_add(WS_TRANSFORMED), 0);
}

/// `CollSphere_CollideSphereTree(this, other, hit*)` (0x32fdb0): the sphere (its centre's
/// address, its radius in `f12`) against the sphere tree `other`; the hit record is normalised
/// as in the hull's test. The callee's whole `v0` decides.
pub fn coll_sphere_collide_sphere_tree(c: &mut Cpu, this: u32, other: u64, hit: u64) -> R<bool> {
    let hit_at = hit as u32;
    c.f[12] = rd32(c, this.wrapping_add(WS_RADIUS));
    let args = [
        other,
        sx(this.wrapping_add(WS_CENTER)),
        sx(hit_at.wrapping_add(HIT_DIR)),
        hit,
    ];
    if gcall64(c, SPHERE_TREE_COLLIDE_SPHERE, args)? == 0 {
        return Ok(false);
    }
    normalize_hit(c, hit_at);
    Ok(true)
}

/// `CollSphere_CollideAABB(this, a, b, box*)` (0x32fe40): the box edge test with `a` and `b` as
/// they came, the sphere's centre, the box and its two sub-records (`box + 0x10`, `box + 0x40`
/// in `t0` and `t1`) and the radius in `f12`; the answer is `0 < v0` as an unsigned 64-bit
/// compare.
pub fn coll_sphere_collide_aabb(c: &mut Cpu, this: u32, a: u64, b: u64, boxp: u64) -> R<bool> {
    let box_at = boxp as u32;
    c.g[T0][0] = sx(box_at.wrapping_add(0x10));
    c.f[12] = rd32(c, this.wrapping_add(WS_RADIUS));
    c.g[T1][0] = sx(box_at.wrapping_add(0x40));
    let args = [a, b, sx(this.wrapping_add(WS_CENTER)), boxp];
    Ok(gcall64(c, COLLIDE_SPHERE_VS_BOX_EDGES, args)? != 0)
}

/// `CollSphere_HitsTriangleEdges(this, a*, b*, c*)` (0x330250): the three vertices are copied
/// into guest memory lent to the callee (`+0x00`, `+0x10`, `+0x20`); for each edge (0-1, 1-2,
/// 2-0) the closest point of the edge to the sphere centre is found (the callee fills `+0x30`) and the sphere
/// hits if the distance from it to the centre (the four-lane `sqrt`) is below the radius, which
/// is read after the call. No edge close enough: no hit.
pub fn coll_sphere_hits_triangle_edges(c: &mut Cpu, this: u32, a: u32, b: u32, v: u32) -> R<bool> {
    lend(c, 0x40, |c, verts| {
        let out = verts.wrapping_add(0x30);
        for (i, p) in [a, b, v].into_iter().enumerate() {
            let q = rdq(c, p);
            wrq(c, verts.wrapping_add(16 * i as u32), q);
        }
        let centre_at = this.wrapping_add(WS_CENTER);
        for i in 0..3u32 {
            let from = verts.wrapping_add(16 * i);
            let to = verts.wrapping_add(16 * ((i + 1) % 3));
            crate::riderspheretree_10::call_closest_point_on_segment(c, out, from, to, centre_at)?;
            let closest = rdq(c, out);
            let centre = rdq(c, centre_at);
            let d = vsub(centre, closest);
            let radius = rdf(c, this.wrapping_add(WS_RADIUS));
            let dist = fp(VuF32::sqrt(vdot(d, d)));
            if dist.lt(radius) {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

/// `CollSphere_PlaneDistance(this, plane*, point*, out float*)` (0x330360): the signed distance
/// of the centre to the plane: the plane's four-lane dot product with the centre plus the
/// negated dot product of the plane and the point (the callee's `f0`). It is stored first, then
/// the radius is read (an output aliasing the radius is read back as the distance); the answer
/// is whether the distance's magnitude is below the radius.
pub fn coll_sphere_plane_distance(
    c: &mut Cpu,
    this: u32,
    plane: u32,
    point: u32,
    out: u32,
) -> R<bool> {
    crate::riderspheretree_10::call_vec3_neg_dot(c, plane, point)?;
    let neg = FpuF32(c.f[0]);
    let n = rdq(c, plane);
    let centre = rdq(c, this.wrapping_add(WS_CENTER));
    let d = fp(vdot(n, centre)) + neg;
    wrf(c, out, d);
    let radius = rdf(c, this.wrapping_add(WS_RADIUS));
    Ok(d.abs().lt(radius))
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_coll_hull_collide_sphere_tree(c: &mut Cpu) {
    adapt(c, e_coll_hull_collide_sphere_tree)
}

fn e_coll_hull_collide_sphere_tree(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        coll_hull_collide_sphere_tree(c, a.w(0), a.d(1), a.d(2)).map(u32::from)?,
    ))
}

fn a_coll_sphere_ctor(c: &mut Cpu) {
    adapt(c, e_coll_sphere_ctor)
}

fn e_coll_sphere_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(coll_sphere_ctor(
        c,
        a.d(0),
        a.w(1),
        a.d(2),
        a.f(0),
    )))
}

fn a_coll_sphere_overlaps_aabb(c: &mut Cpu) {
    adapt(c, e_coll_sphere_overlaps_aabb)
}

fn e_coll_sphere_overlaps_aabb(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        coll_sphere_overlaps_aabb(c, a.w(0), a.w(1), a.w(2)) as u32,
    ))
}

fn a_coll_sphere_transform(c: &mut Cpu) {
    adapt(c, e_coll_sphere_transform)
}

fn e_coll_sphere_transform(c: &mut Cpu, a: &Args) -> Done {
    coll_sphere_transform(c, a.w(0), a.w(1), a.f(0));
    Ok(Out::VOID)
}

fn a_coll_sphere_reset_transform(c: &mut Cpu) {
    adapt(c, e_coll_sphere_reset_transform)
}

fn e_coll_sphere_reset_transform(c: &mut Cpu, a: &Args) -> Done {
    coll_sphere_reset_transform(c, a.w(0));
    Ok(Out::VOID)
}

fn a_coll_sphere_collide_sphere_tree(c: &mut Cpu) {
    adapt(c, e_coll_sphere_collide_sphere_tree)
}

fn e_coll_sphere_collide_sphere_tree(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        coll_sphere_collide_sphere_tree(c, a.w(0), a.d(1), a.d(2)).map(u32::from)?,
    ))
}

fn a_coll_sphere_collide_aabb(c: &mut Cpu) {
    adapt(c, e_coll_sphere_collide_aabb)
}

fn e_coll_sphere_collide_aabb(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        coll_sphere_collide_aabb(c, a.w(0), a.d(1), a.d(2), a.d(3)).map(u32::from)?,
    ))
}

fn a_coll_sphere_hits_triangle_edges(c: &mut Cpu) {
    adapt(c, e_coll_sphere_hits_triangle_edges)
}

fn e_coll_sphere_hits_triangle_edges(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        coll_sphere_hits_triangle_edges(c, a.w(0), a.w(1), a.w(2), a.w(3)).map(u32::from)?,
    ))
}

fn a_coll_sphere_plane_distance(c: &mut Cpu) {
    adapt(c, e_coll_sphere_plane_distance)
}

fn e_coll_sphere_plane_distance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        coll_sphere_plane_distance(c, a.w(0), a.w(1), a.w(2), a.w(3)).map(u32::from)?,
    ))
}

/// CollSphere_HitsTriangleEdges called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_coll_sphere_hits_triangle_edges(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00330250;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_coll_sphere_hits_triangle_edges)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let r = coll_sphere_hits_triangle_edges(c, x0, x1, x2, x3);
        done(c, ra, r.map(u32::from));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CollSphere_PlaneDistance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_coll_sphere_plane_distance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00330360;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_coll_sphere_plane_distance)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let r = coll_sphere_plane_distance(c, x0, x1, x2, x3);
        done(c, ra, r.map(u32::from));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CollSphere_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_coll_sphere_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0032fb48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_coll_sphere_ctor)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            x1 as u64,
            ssx3_ee_rt::cpu::sx(x2),
            0,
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
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = coll_sphere_ctor(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            x1,
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        c.g[V0][0] = v;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0032_fa30,
        a_coll_hull_collide_sphere_tree,
        "CollHull_CollideSphereTree",
    ),
    (0x0032_fb48, a_coll_sphere_ctor, "CollSphere_ctor"),
    (
        0x0032_fc08,
        a_coll_sphere_overlaps_aabb,
        "CollSphere_OverlapsAABB",
    ),
    (0x0032_fd40, a_coll_sphere_transform, "CollSphere_Transform"),
    (
        0x0032_fd98,
        a_coll_sphere_reset_transform,
        "CollSphere_ResetTransform",
    ),
    (
        0x0032_fdb0,
        a_coll_sphere_collide_sphere_tree,
        "CollSphere_CollideSphereTree",
    ),
    (
        0x0032_fe40,
        a_coll_sphere_collide_aabb,
        "CollSphere_CollideAABB",
    ),
    (
        0x0033_0250,
        a_coll_sphere_hits_triangle_edges,
        "CollSphere_HitsTriangleEdges",
    ),
    (
        0x0033_0360,
        a_coll_sphere_plane_distance,
        "CollSphere_PlaneDistance",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, fall_back_from, hook};
    use crate::difftest::{DATA, Rng, fill, put_vec};

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x80a0;
    const MAGIC: u32 = 0x5e0a_000a;
    /// The call counter, the call index at which a fake unwinds (`u32::MAX`: none), the script
    /// of whole-register answers (`SCRIPT`, one 64-bit word per call), the direction the tree
    /// fakes write into the hit record, the word the wrappers store the result in and the
    /// fakes' log: one 0x80-byte slot per call (the registers the callee reads, whole, from
    /// +0x00; `f12` at +0x40).
    const COUNTER: u32 = DATA + 0x10f00;
    const UNWIND_AT: u32 = DATA + 0x10f04;
    const SCRIPT: u32 = DATA + 0x10f40;
    const SCRIPT_DIR: u32 = DATA + 0x10f80;
    const RESULT: u32 = DATA + 0x10ff0;
    const FAKE_LOG: u32 = DATA + 0x11000;
    const SLOT: u32 = 0x80;
    /// The integer argument registers `a0`..`a3`.
    const ARG_REGS: [usize; 4] = [A0, A1, A2, A3];
    /// Fixture data (all 16-aligned, with room for pointer skews up to 12).
    const SELF: u32 = DATA + 0x20000;
    const HIT: u32 = DATA + 0x20200;
    const PLANE: u32 = DATA + 0x20400;
    const POINT: u32 = DATA + 0x20410;
    const OUT: u32 = DATA + 0x20500;
    const BOX: u32 = DATA + 0x20600;
    const MN: u32 = DATA + 0x20700;
    const MX: u32 = DATA + 0x20720;
    const MAT: u32 = DATA + 0x20800;
    /// The three triangle vertices, one quad each.
    const TRI_A: u32 = DATA + 0x20900;
    const SRC: u32 = DATA + 0x20a00;
    /// Plain floats the fixtures draw from (one in eight draws is an edge float instead).
    const VALS: [f32; 9] = [1.0, -1.0, 0.5, 2.0, 0.0, 3.0, -0.25, 100.0, 1e-3];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, at: u32, v: u64) {
        put32(c, at, v as u32);
        put32(c, at + 4, (v >> 32) as u32);
    }

    fn get64(c: &mut Cpu, at: u32) -> u64 {
        c.bus.read32(at) as u64 | (c.bus.read32(at + 4) as u64) << 32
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

    /// A register with two random halves.
    fn wide(r: &mut Rng) -> u64 {
        let lo = r.next_u32();
        noncanonical(r, lo)
    }

    /// A pointer skew: the low address bits the quad accesses ignore and the word accesses keep.
    fn skew(k: u32) -> u32 {
        [0, 4, 8, 12][(k % 4) as usize]
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    /// A whole register for the log. The buffers of `HitsTriangleEdges` sit at different stack
    /// addresses in the old and the typed body: a low word in the stack window is logged as 1
    /// (the upper half is kept).
    fn reg64(c: &mut Cpu, reg: usize) -> u64 {
        let v = c.g[reg][0];
        let sp = crate::difftest::SP;
        if (sp - 0x1000..sp).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    /// Count the call and log the registers the callee reads (whole, at the call's slot) and
    /// `f12`; `None` when this call is the scripted unwind (`pc` is set to the unwind address).
    fn enter(c: &mut Cpu, regs: &[usize]) -> Option<u32> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let at = FAKE_LOG + SLOT * (n % 32);
        for (i, &reg) in regs.iter().enumerate() {
            let v = reg64(c, reg);
            put64(c, at + 8 * i as u32, v);
        }
        let f12 = c.f[12];
        put32(c, at + 0x40, f12);
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
            return None;
        }
        Some(n)
    }

    /// Return to the caller with the scripted whole `v0` of call `n`.
    fn answer_script(c: &mut Cpu, n: u32) {
        c.g[V0][0] = get64(c, SCRIPT + 8 * (n % 8));
        c.pc = c.g[RA][0] as u32;
    }

    /// The sphere tree tests: the scripted direction goes into the hit record (the third
    /// argument), then the scripted answer.
    fn fake_tree(c: &mut Cpu) {
        let Some(n) = enter(c, &[A0, A1, A2, A3]) else {
            return;
        };
        let dir_at = c.g[A2][0] as u32;
        let q = c.bus.read128(SCRIPT_DIR);
        c.bus.write128(dir_at, q);
        answer_script(c, n);
    }

    /// The box edge test: its `t0`, `t1` too, then the scripted answer.
    fn fake_box(c: &mut Cpu) {
        let Some(n) = enter(c, &[A0, A1, A2, A3, T0, T1]) else {
            return;
        };
        answer_script(c, n);
    }

    /// The closest point on a segment: the arguments, then the real body (its port, the slot's
    /// previous occupant: both sides call the same one, and a replay has no generated body).
    fn fake_closest(c: &mut Cpu) {
        if enter(c, &[A0, A1, A2, A3]).is_some() {
            fall_back_from(c, gate_closest);
        }
    }

    /// The negated dot product: its two arguments (`a2`/`a3` are stale), then the real body
    /// (its port, as above).
    fn fake_neg_dot(c: &mut Cpu) {
        if enter(c, &[A0, A1]).is_some() {
            fall_back_from(c, gate_neg_dot);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $body:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let f: fn(&mut Cpu) = $body;
                    f(c)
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
        gate_tree_hull s10 OVERRIDE_00327F18 f_00327f18__generated fake_tree;
        gate_tree_sphere s10 OVERRIDE_0032C898 f_0032c898__generated fake_tree;
        gate_box s10 OVERRIDE_00329590 f_00329590__generated fake_box;
        gate_closest s11 OVERRIDE_00330128 f_00330128__generated fake_closest;
        gate_neg_dot s11 OVERRIDE_003300F8 f_003300f8__generated fake_neg_dot;
    }

    /// A scrambled machine at `entry`, the fakes armed, the stack window zeroed, the call
    /// counter reset and no unwind scripted, then `fix` (with the seed, which the fixtures use
    /// to cycle their cases deterministically).
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e0a_000a ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                put32(c, UNWIND_AT, u32::MAX);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Wrappers that store the answer the oracle compares (`v0`), unless the body unwound (its
    /// `v0` is then whatever the callee left).
    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                if c.pc == ra {
                    let v = c.g[V0][0] as u32;
                    put32(c, RESULT, v);
                }
            }
        };
    }

    /// The same with the whole `v0`.
    macro_rules! wrapped64 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                if c.pc == ra {
                    let v = c.g[V0][0];
                    put64(c, RESULT, v);
                }
            }
        };
    }

    /// The argument registers `a0`..`a3`, whole.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[ARG_REGS[i]][0] = *v;
        }
    }

    /// The tree tests' fixture: the object and the hit record filled with random words, the
    /// hit record sometimes overlaying the object (`alias_hit`: the offset in the object at
    /// which the hit record starts, so its direction quad covers the word the test reads
    /// before the call), the scripted callee answer (whole-register values whose low word is 0
    /// or whose upper half is 0 or all ones) and direction (zero: the division by zero; the
    /// sphere's own w lane; large and tiny lanes; edge floats), `this` and `hit` sometimes with
    /// random upper halves, `other` random. The unwind is scripted for the (only) call. Returns
    /// the registers `a0`, `a1`, `a2`.
    fn tree_fixture(c: &mut Cpu, r: &mut Rng, k: u32, alias_hit: u32) -> [u64; 3] {
        fill(c, r, SELF, 0x30);
        fill(c, r, HIT, 0x20);
        let this_lo = SELF + skew(k / 3);
        let hit_base = if k % 7 == 3 { SELF + alias_hit } else { HIT };
        let hit_lo = hit_base + skew(k / 5);
        let answers = [
            0u64,
            1,
            0x1_0000_0000,
            0xffff_ffff_0000_0000,
            0x8000_0000,
            u64::MAX,
            0x1234_5678_0000_0000,
            0x7fff_ffff_ffff_ffff,
        ];
        put64(c, SCRIPT, answers[(k % 8) as usize]);
        let dir: [u32; 4] = match k / 8 % 6 {
            0 => [0; 4],
            1 => [1.0f32, 2.0, 2.0, 0.0].map(f32::to_bits),
            2 => [0.0f32, 0.0, 0.0, 1.0].map(f32::to_bits),
            3 => vec_of(r, &VALS),
            4 => std::array::from_fn(|_| r.edge_f32()),
            _ => [1e20f32, 1e20, 0.0, 1e-30].map(f32::to_bits),
        };
        put_vec(c, SCRIPT_DIR, dir);
        if k % 5 == 4 {
            put32(c, UNWIND_AT, 0);
        }
        let this = if k % 6 == 2 {
            noncanonical(r, this_lo)
        } else {
            this_lo as u64
        };
        let other = if k % 3 == 1 {
            wide(r)
        } else {
            sx(r.next_u32())
        };
        let hit = if k % 4 == 1 {
            noncanonical(r, hit_lo)
        } else {
            hit_lo as u64
        };
        [this, other, hit]
    }

    wrapped!(typed_hull_tree, a_coll_hull_collide_sphere_tree);

    // Branches: the callee answering 0, nonzero, or nonzero with a zero low word (the whole
    // register decides); nothing stored on a miss; on a hit the direction's length stored and
    // the direction scaled (every lane) by the reciprocal: unit, zero (the VU's division
    // result), w-only, large and tiny lanes, edge floats; the callee's unwind (nothing runs
    // after it). The tree pointer is read before the call (the hit record overlays it on some
    // seeds: the fake overwrites it); `other` and `hit` are forwarded whole (random upper
    // halves), the callee's arguments and the hit record's alignment skews are compared through
    // the call log and the fake's register log.
    #[test]
    fn coll_hull_collide_sphere_tree_boundary() {
        run(typed_hull_tree, 0x0032_fa30, &|c, r, k| {
            let a = tree_fixture(c, r, k, 0x50);
            args64(c, &a);
        });
    }

    wrapped64!(typed_ctor, a_coll_sphere_ctor);

    // Branches: the flag (the whole register) zero (state 1) or nonzero (state 0, including
    // low word 0 with an upper half); the source point a fresh quad (skewed by 0, 4, 8, 12: the
    // quad loads ignore it, the scalar loads keep it) or one of the object's own quads
    // (`SELF + 0x10 * j`, j = 0..=9: the stores before the point is read and the stores between
    // the scalar rereads change what is read; the state, flag and word at +0, +4, +8 are
    // cleared before the point is read); `this` skewed and with a random upper half (returned
    // whole); the radius negative, zero or large (the bounds' corners cross); random and edge
    // lanes. The returned `this` is compared whole.
    #[test]
    fn coll_sphere_ctor_boundary() {
        run(typed_ctor, 0x0032_fb48, &|c, r, k| {
            fill(c, r, SELF, 0x30);
            fill(c, r, SRC, 0x10);
            if k % 2 == 0 {
                let q = vec_of(r, &VALS);
                put_vec(c, SRC, q);
            }
            let this_lo = SELF + skew(k);
            let this = if k % 5 == 2 {
                noncanonical(r, this_lo)
            } else {
                this_lo as u64
            };
            let src = match k / 4 % 14 {
                j @ 0..=9 => SELF + 0x10 * j,
                10 => SRC,
                j => SRC + 4 * (j - 10),
            };
            let flags = [
                0u64,
                1,
                7,
                0x1_0000_0000,
                0xffff_ffff_0000_0000,
                0x8000_0000,
            ];
            let flag = flags[(k / 3 % 6) as usize];
            c.f[12] = fpick(r, &[0.5, 1.0, -1.0, 0.0, 2.0, 100.0]);
            args64(c, &[this, src as u64, flag]);
        });
    }

    wrapped!(typed_overlaps, a_coll_sphere_overlaps_aabb);

    // Branches (no calls, no stores): per axis x, y, z and chosen independently by the seed
    // (its base 5 digits: all 5^3 combinations in the first 125 seeds), the box far above the
    // sphere (both bounds below the box minimum:
    // answer 0), far below (both above the box maximum: answer 0), enclosing (continue), the
    // box minimum and maximum at the centre (one bound of each pair beyond it: continue, the
    // partial conditions), and ties (minimum equal to the upper bound, maximum equal to the
    // lower bound: strict compares, continue); the radius positive, negative (the "upper" bound
    // is below the "lower") and zero; on some seeds edge floats in the box. Reaching a later
    // axis needs the earlier ones to pass.
    #[test]
    fn coll_sphere_overlaps_aabb_boundary() {
        run(typed_overlaps, 0x0032_fc08, &|c, r, k| {
            fill(c, r, SELF, 0x30);
            fill(c, r, MN, 0x10);
            let rad = [1.0f32, -0.5, 0.0][(k / 7 % 3) as usize];
            let big = rad.abs() + 1.0;
            let mut centre = [0u32; 4];
            let (mut mn, mut mx) = ([0u32; 3], [0u32; 3]);
            for i in 0..3usize {
                let ci = [0.0f32, 1.0, -1.0, 2.5, -3.0][r.next_u32() as usize % 5];
                centre[i] = ci.to_bits();
                let (lo, hi) = (ci - rad, ci + rad);
                let (lower, upper) = match k / 5u32.pow(i as u32) % 5 {
                    0 => (ci - big, ci + big),
                    1 => (ci + big, ci + big + 1.0),
                    2 => (ci - big - 1.0, ci - big),
                    3 => (ci, ci),
                    _ => (hi, lo),
                };
                mn[i] = lower.to_bits();
                mx[i] = upper.to_bits();
            }
            centre[3] = fpick(r, &VALS);
            if k % 11 == 0 {
                for i in 0..3 {
                    if r.next_u32() % 2 == 0 {
                        mn[i] = r.edge_f32();
                    } else {
                        mx[i] = r.edge_f32();
                    }
                }
            }
            put_vec(c, SELF + WS_CENTER, centre);
            put32(c, SELF + WS_RADIUS, rad.to_bits());
            for i in 0..3 {
                put32(c, MN + 4 * i as u32, mn[i]);
                put32(c, MX + 4 * i as u32, mx[i]);
            }
            args64(c, &[SELF as u64, MN as u64, MX as u64]);
        });
    }

    // Leaf. Random and edge matrix, untransformed centre and radius (all four lanes count), the
    // scale in `f12` (negative, zero, one, edge); `this` skewed by 0, 4, 8, 12 (the quads
    // ignore it, the flag and the radius words keep it); the matrix the fresh one or the rows
    // overlaying the object (`SELF + 0x10 * j`, j = 0..=6: the rows cover the centre and radius
    // being stored and the untransformed ones, so everything must be read before the first
    // store); the flag, centre and radius are compared in RAM.
    #[test]
    fn coll_sphere_transform_boundary() {
        run(a_coll_sphere_transform, 0x0032_fd40, &|c, r, k| {
            fill(c, r, SELF, 0x30);
            let this_lo = SELF + skew(k / 3);
            if k % 4 != 0 {
                let q = vec_of(r, &VALS);
                put_vec(c, SELF + WS_CENTER0, q);
                let rad0 = fpick(r, &[1.0, 0.5, 2.0, 0.0, -1.0]);
                put32(c, this_lo + WS_RADIUS0, rad0);
            }
            let mat = if k % 5 == 2 {
                SELF + 0x10 * (k / 5 % 7)
            } else {
                if k % 4 == 0 {
                    fill(c, r, MAT, 0x10);
                } else {
                    for row in 0..4 {
                        let v = vec_of(r, &VALS);
                        put_vec(c, MAT + 16 * row, v);
                    }
                }
                MAT
            };
            c.f[12] = fpick(r, &[1.0, 2.0, 0.5, -1.0, 0.0, 3.0]);
            args64(c, &[this_lo as u64, mat as u64]);
        });
    }

    // Leaf. Random untransformed centre and radius, `this` skewed; the centre and radius
    // copied and the flag cleared (previously random) are compared in RAM.
    #[test]
    fn coll_sphere_reset_transform_boundary() {
        run(a_coll_sphere_reset_transform, 0x0032_fd98, &|c, r, k| {
            fill(c, r, SELF, 0x30);
            args64(c, &[(SELF + skew(k)) as u64]);
        });
    }

    wrapped!(typed_sphere_tree, a_coll_sphere_collide_sphere_tree);

    // The hull's branches (callee answering 0, nonzero, nonzero with a zero low word; the
    // direction normalised and its length stored; the unwind) with the radius word loaded into
    // `f12` before the call (the hit record overlays it on some seeds: the fake overwrites the
    // word; the call log compares `f12`) and the centre's address, not a load, in `a1`.
    #[test]
    fn coll_sphere_collide_sphere_tree_boundary() {
        run(typed_sphere_tree, 0x0032_fdb0, &|c, r, k| {
            let a = tree_fixture(c, r, k, 0x60);
            let radius = fpick(r, &[0.5, 1.0, 2.0, 0.0, -1.0, 100.0]);
            put32(c, a[0] as u32 + WS_RADIUS, radius);
            args64(c, &a);
        });
    }

    wrapped!(typed_aabb, a_coll_sphere_collide_aabb);

    // Branches: the callee's whole `v0` zero (answer 0) or nonzero (answer 1), including 1, 2,
    // a zero low word with a nonzero upper half and values with the top bit set (the unsigned
    // `0 < v0` is true for all of them, which a signed compare would not be); `a`, `b` and the
    // box with random upper halves (forwarded whole); `this` and the box skewed (the callee is
    // handed the sums, `t0` and `t1` among them); the radius in `f12`. The arguments, `t0`,
    // `t1` and `f12` are compared through the fake's log.
    #[test]
    fn coll_sphere_collide_aabb_boundary() {
        run(typed_aabb, 0x0032_fe40, &|c, r, k| {
            fill(c, r, SELF, 0x30);
            fill(c, r, BOX, 0x20);
            let this_lo = SELF + skew(k / 3);
            let radius = fpick(r, &[0.5, 1.0, 2.0, 0.0, -1.0, 100.0]);
            put32(c, this_lo + WS_RADIUS, radius);
            let answers = [
                0u64,
                1,
                2,
                0x1_0000_0000,
                0xffff_ffff_0000_0000,
                0x8000_0000,
                0xffff_ffff_8000_0000,
                u64::MAX,
                0x7fff_ffff_ffff_ffff,
            ];
            put64(c, SCRIPT, answers[(k % 9) as usize]);
            let a = if k % 2 == 0 {
                sx(r.next_u32())
            } else {
                wide(r)
            };
            let b = if k % 3 == 0 {
                wide(r)
            } else {
                sx(r.next_u32())
            };
            let box_lo = BOX + skew(k / 5);
            let boxp = if k % 4 == 1 {
                noncanonical(r, box_lo)
            } else {
                box_lo as u64
            };
            args64(c, &[this_lo as u64, a, b, boxp]);
        });
    }

    wrapped!(typed_edges, a_coll_sphere_hits_triangle_edges);

    // Branches: triangle (0,0,0), (4,0,0), (0,4,0) and a sphere hitting only edge 0 (the first
    // call), only edge 1, only edge 2, the vertex (0,0,0) through edge 0, none (inside the
    // triangle or far away), exactly touching (distance equal to the radius: strict compare,
    // continue), with radius zero or negative, a radius large enough to hit at once, w lanes
    // that make the four-lane distance longer, and random (degenerate) geometry; the vertex
    // pointers permuted and aliasing each other (including all three equal: zero-length
    // segments), with arbitrary low address bits (the quad loads ignore them) and random upper
    // halves; `this` skewed with the radius word at the actual `this + 0x70`; the closest
    // point callee unwinding at each of its three calls. The callee's four arguments (the
    // frame's buffers in the stack window, the centre address) are compared through the fake's
    // log; the radius is read after each call.
    #[test]
    fn coll_sphere_hits_triangle_edges_boundary() {
        run(typed_edges, 0x0033_0250, &|c, r, k| {
            fill(c, r, SELF, 0x30);
            let tri: [[f32; 4]; 3] = [
                [0.0, 0.0, 0.0, 1.0],
                [4.0, 0.0, 0.0, 1.0],
                [0.0, 4.0, 0.0, 1.0],
            ];
            for (i, v) in tri.iter().enumerate() {
                put_vec(c, TRI_A + 16 * i as u32, v.map(f32::to_bits));
            }
            let cases: [([f32; 3], f32); 10] = [
                ([2.0, -0.3, 0.0], 0.5),
                ([2.3, 2.3, 0.0], 0.5),
                ([-0.3, 2.0, 0.0], 0.5),
                ([1.0, 1.0, 0.0], 0.5),
                ([5.0, 5.0, 5.0], 1.0),
                ([-0.2, -0.2, 0.1], 0.5),
                ([2.0, -0.5, 0.0], 0.5),
                ([2.0, -0.3, 0.0], 0.0),
                ([2.0, -0.3, 0.0], -1.0),
                ([1.0, 1.0, 0.0], 3.0),
            ];
            let case = (k % 11) as usize;
            let (centre, radius) = if case < 10 {
                let (p, rad) = cases[case];
                let w = if k % 6 == 5 { 2.0f32 } else { 1.0 };
                (
                    [p[0].to_bits(), p[1].to_bits(), p[2].to_bits(), w.to_bits()],
                    rad.to_bits(),
                )
            } else {
                (vec_of(r, &VALS), fpick(r, &VALS))
            };
            put_vec(c, SELF + WS_CENTER, centre);
            let this_lo = SELF + skew(k / 3);
            put32(c, this_lo + WS_RADIUS, radius);
            let perms: [[u32; 3]; 7] = [
                [0, 1, 2],
                [1, 2, 0],
                [2, 1, 0],
                [0, 0, 0],
                [0, 1, 1],
                [2, 2, 0],
                [1, 0, 1],
            ];
            let perm = perms[(k / 11 % 7) as usize];
            let this = if k % 7 == 2 {
                noncanonical(r, this_lo)
            } else {
                this_lo as u64
            };
            let mut regs = [this, 0, 0, 0];
            for j in 0..3u32 {
                let lo = TRI_A + 0x10 * perm[j as usize] + skew(k / 7 + j);
                regs[1 + j as usize] = if k % 3 == 1 {
                    noncanonical(r, lo)
                } else {
                    lo as u64
                };
            }
            if k % 5 == 4 {
                put32(c, UNWIND_AT, k / 5 % 3);
            }
            args64(c, &regs);
        });
    }

    wrapped!(typed_plane, a_coll_sphere_plane_distance);

    // Branches: the distance's magnitude below the radius (answer 1) or not (answer 0: larger,
    // equal, zero or negative radius, a huge radius, an edge radius); the distance stored to a
    // fresh quad, to the sphere's radius word (the radius is then read after the store, so the
    // answer is always 0 and a body reading the radius first would differ on the seeds whose
    // radius is larger), to the centre's x word or over the plane; `this` skewed with the
    // radius word at the actual `this + 0x70`; random and edge lanes (all four lanes count in
    // both dot products); the negated dot product's unwind. The callee's two arguments are
    // compared through the fake's log (its stale `a2` and `a3` are not reproduced).
    #[test]
    fn coll_sphere_plane_distance_boundary() {
        run(typed_plane, 0x0033_0360, &|c, r, k| {
            fill(c, r, SELF, 0x30);
            fill(c, r, OUT, 0x10);
            let this_lo = SELF + skew(k / 3);
            let n = vec_of(r, &VALS);
            let pt = vec_of(r, &VALS);
            let ce = vec_of(r, &VALS);
            put_vec(c, PLANE, n);
            put_vec(c, POINT, pt);
            put_vec(c, SELF + WS_CENTER, ce);
            let f = |b: u32| f32::from_bits(b) as f64;
            let dot = |a: [u32; 4], b: [u32; 4]| (0..4).map(|i| f(a[i]) * f(b[i])).sum::<f64>();
            let mut d = (dot(n, ce) - dot(n, pt)).abs();
            if !d.is_finite() {
                d = 1.0;
            }
            let factors = [0.5f32, 0.999, 1.0, 1.001, 2.0, 0.0, -1.0, 1e30];
            let radius = if k % 13 == 0 {
                r.edge_f32()
            } else {
                (d as f32 * factors[(k / 7 % 8) as usize]).to_bits()
            };
            put32(c, this_lo + WS_RADIUS, radius);
            let out = [OUT, this_lo + WS_RADIUS, this_lo + WS_CENTER, PLANE][(k / 5 % 4) as usize];
            if k % 6 == 5 {
                put32(c, UNWIND_AT, 0);
            }
            args64(c, &[this_lo as u64, PLANE as u64, POINT as u64, out as u64]);
        });
    }
}
