//! `riderspheretree`: native sphere tree scaling and box / triangle collision (cluster n10,
//! list `list-n10-intersect-riderspheretree-6`): `RiderSphereTree_Scale`,
//! `RiderSphereTree_CollideBox` and `RiderSphereTree_CollideTriangle2`.
//!
//! The trees keep their guest layout (a node: centre quad at `+0x10`, radius at `+0x20`, child
//! mask at `+0x28`, child count at `+0x2c`, the children from `+0x30`, 0x20 bytes each: position
//! quad, radius at `+0x10`), through the named offsets below. The two collision tests call
//! `Collide_SphereVsBoxEdges` and `VU0_TriangleIntersect` by address with the registers the old
//! bodies set; the callees' buffers (the box test's hit point, normal and distance, the triangle
//! test's contact point) are in a frame of the old size, so the callees see the same stack
//! pointer and the same addresses.
//!
//! Register widths follow the old bodies: pointers used as addresses are their low words; the
//! values the old bodies pass on or test as whole registers keep all 64 bits (the box's `min` and
//! `max`, the triangle's three vertex registers, the callees' answers).
//!
//! Memory is read and written in the old bodies' order, because the children, the mask and the
//! count live in the RAM the outputs are stored to: the child count and the mask are read again
//! after each iteration's stores; the box test's hit point, normal and distance are read from the
//! frame after each callee and the best distance is read back from the frame after the output
//! stores; the triangle test's centre, vertices and the child's position are read again after the
//! callee (the sphere-vs-triangle fallback), its root radius, normal and root centre before it
//! are not (the old body kept them in registers).
//!
//! The float work is the old bodies' own: `VuF32` for the VU0 macro code (the matrix transform,
//! the four-lane dot products, the vector scales, the squared length into `sqrt`), `FpuF32` for
//! the COP1 code (products, compares in the PS2 total order, `div`, `sqrt`, `neg`, `abs`).
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `ra`, the callee-saved registers
//! and floats, the old bodies' scratch quadwords in their frames, the VU0 registers (ACC, Q,
//! `vf2`..`vf12`), the FPU and condition-bit leftovers, the register garbage (`v1`, `at`, the
//! stale `a*`, `t*` and `f*`).

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::ps2f::{floats, lanes};
use ssx3_game_base::race::{read_sphere_tree, with_sphere_tree};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `Collide_SphereVsBoxEdges(min, max, centre, hit, normal, dist, f12 = radius)`: the answer is
/// the whole of `v0`; a hit writes the hit point (quad) at `a3`, the normal (quad) at `t0` and the
/// distance (word) at `t1`.
const COLLIDE_SPHERE_VS_BOX_EDGES: u32 = 0x0032_9590;
/// `VU0_TriangleIntersect(p1, p2, p3, contact, f12 = epsilon)`: reads `a0`..`a3` (pointers).
const VU0_TRIANGLE_INTERSECT: u32 = 0x0032_b6a8;

// --- Guest data. -------------------------------------------------------------------------------

/// A sphere tree node is a typed `RiderSphereTree` (centre, radius, mask of the children to
/// test, number of children, the children). The children past the declared 20 stay raw: from
/// `NODE_KIDS` on, `KID_STRIDE` bytes each (the position quad, the radius at `KID_RADIUS`).
const SPHERE_SLOTS: u32 = 20;
/// The centre's offset (the pointer handed to `Collide_SphereVsBoxEdges`).
const NODE_CENTER: u32 = 0x10;
const NODE_KIDS: u32 = 0x30;
const KID_CENTER: u32 = 0x00;
const KID_RADIUS: u32 = 0x10;
const KID_STRIDE: u32 = 0x20;

/// The frame of `RiderSphereTree_CollideBox` and the callee's buffers in it: the hit point and
/// the normal (quads), the distance (word).
const BOX_FRAME: u32 = 0x100;
const BOX_HIT: u32 = 0x00;
const BOX_NORMAL: u32 = 0x10;
const BOX_DIST: u32 = 0x40;

/// The frame of `RiderSphereTree_CollideTriangle2` and the contact point buffer in it (the
/// triangle test's `a3`).
const TRI_FRAME: u32 = 0x150;
const TRI_CONTACT: u32 = 0x10;

/// `.lit4` floats of `CollideTriangle2` (at `gp - offset`): the triangle test's epsilon for the
/// root and for a child, the distance the best child starts at (about 1e10), and the value the
/// best distance is compared with at the end.
const LIT_ROOT_EPS: u32 = 0x2dd0;
const LIT_KID_EPS: u32 = 0x2dc8;
const LIT_BEST_INIT: u32 = 0x2dcc;
const LIT_BEST_NONE: u32 = 0x2dc4;

/// `-1.0`: the flip factor of the normal and the box test's "no hit yet" distance.
const NEG_ONE: u32 = 0xbf80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

/// A sphere of the tree at `.0`: the root (`None`) or child `.1`.
#[derive(Clone, Copy)]
struct Sphere(u32, Option<u32>);

impl Sphere {
    /// The address of a child past the declared 20.
    fn raw(self) -> Option<u32> {
        let i = self.1?;
        (i >= SPHERE_SLOTS).then(|| {
            self.0
                .wrapping_add(NODE_KIDS)
                .wrapping_add(i.wrapping_mul(KID_STRIDE))
        })
    }

    fn centre(self, c: &mut Cpu) -> V4 {
        match (self.1, self.raw()) {
            (_, Some(at)) => rdq(c, at.wrapping_add(KID_CENTER)),
            (Some(i), None) => lanes(read_sphere_tree(c, self.0, |t| t.sph_list[i as usize].cen)),
            (None, None) => lanes(read_sphere_tree(c, self.0, |t| t.bound_cen)),
        }
    }

    fn radius(self, c: &mut Cpu) -> FpuF32 {
        match (self.1, self.raw()) {
            (_, Some(at)) => rdf(c, at.wrapping_add(KID_RADIUS)),
            (Some(i), None) => FpuF32(read_sphere_tree(c, self.0, |t| {
                t.sph_list[i as usize].rad.to_bits()
            })),
            (None, None) => FpuF32(read_sphere_tree(c, self.0, |t| t.bound_rad.to_bits())),
        }
    }

    fn set_centre(self, c: &mut Cpu, v: V4) {
        match (self.1, self.raw()) {
            (_, Some(at)) => wrq(c, at.wrapping_add(KID_CENTER), v),
            (Some(i), None) => with_sphere_tree(c, self.0, |t| {
                t.sph_list[i as usize].cen = floats(v);
            }),
            (None, None) => with_sphere_tree(c, self.0, |t| t.bound_cen = floats(v)),
        }
    }

    fn set_radius(self, c: &mut Cpu, v: FpuF32) {
        match (self.1, self.raw()) {
            (_, Some(at)) => wrf(c, at.wrapping_add(KID_RADIUS), v),
            (Some(i), None) => with_sphere_tree(c, self.0, |t| {
                t.sph_list[i as usize].rad = f32::from_bits(v.0);
            }),
            (None, None) => with_sphere_tree(c, self.0, |t| t.bound_rad = f32::from_bits(v.0)),
        }
    }
}

fn tree_mask(c: &mut Cpu, tree: u32) -> u32 {
    read_sphere_tree(c, tree, |t| t.sph_mask)
}

fn tree_count(c: &mut Cpu, tree: u32) -> i32 {
    read_sphere_tree(c, tree, |t| t.list_len)
}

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

/// A `.lit4` float at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_sub(off))
}

/// A quadword load (`lqc2`: the low four address bits are ignored).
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

fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// `vsub` on all four lanes.
fn vsub(a: V4, b: V4) -> V4 {
    std::array::from_fn(|l| a[l] - b[l])
}

/// `vmul` by a broadcast value on all four lanes.
fn vscale(v: V4, s: VuF32) -> V4 {
    std::array::from_fn(|l| v[l] * s)
}

/// The four-lane dot product the old bodies build in `x`: `vmul`, then `adda` (lane x plus lane
/// y), `madda` and `madd` with 1.0 (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p: V4 = std::array::from_fn(|l| a[l] * b[l]);
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame: the callees see
/// the same stack pointer and the buffers have the old addresses); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- RiderSphereTree_Scale. --------------------------------------------------------------------

/// A point through the matrix (rows at `mat`, `+0x10`, `+0x20`, `+0x30`, read at every call: the
/// stores of the nodes before may have overwritten them): `mula`/`madda`/`madda`/`madd` per lane,
/// then the FPU product with the scale (1.0 in w).
fn transform(c: &mut Cpu, mat: u32, p: V4, factor: [FpuF32; 4]) -> V4 {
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
        vu(fp(acc) * factor[l])
    })
}

/// `RiderSphereTree_Scale(tree, matrix, scale)`: the root and every child (the first `count`) get
/// their position moved through the matrix and scaled (x, y, z by `scale`, w by 1.0) and their
/// radius scaled. The root's count is read before the root's stores and again after each child's
/// (a store can overwrite it); a count of 0 or less leaves the children alone, a count of 1 or
/// more does at least the first child.
fn rider_sphere_tree_scale(c: &mut Cpu, tree: u32, mat: u32, scale: FpuF32) {
    let factor = [scale, scale, scale, FpuF32::ONE];
    let root = Sphere(tree, None);
    let p = root.centre(c);
    let centre = transform(c, mat, p, factor);
    let radius = root.radius(c) * scale;
    let count = tree_count(c, tree);
    root.set_radius(c, radius);
    root.set_centre(c, centre);
    if count <= 0 {
        return;
    }
    let mut i = 0i32;
    loop {
        let kid = Sphere(tree, Some(i as u32));
        let p = kid.centre(c);
        let centre = transform(c, mat, p, factor);
        let radius = kid.radius(c) * scale;
        kid.set_radius(c, radius);
        kid.set_centre(c, centre);
        let count = tree_count(c, tree);
        i = i.wrapping_add(1);
        if i >= count {
            break;
        }
    }
}

// --- RiderSphereTree_CollideBox. ---------------------------------------------------------------

/// The `Collide_SphereVsBoxEdges` query of `CollideBox`: the box (`min`, `max` registers) against
/// the node's sphere, the callee's answers in the frame at `buf`.
struct BoxQuery {
    tree: u32,
    min: u64,
    max: u64,
    buf: u32,
}

impl BoxQuery {
    /// The call (the same registers every time, the first included): the whole of `v0` nonzero is
    /// a hit.
    fn collide(&self, c: &mut Cpu) -> R<bool> {
        let radius = Sphere(self.tree, None).radius(c).0;
        c.g[A0][0] = self.min;
        c.g[A1][0] = self.max;
        // The callee reads the centre through this pointer into the tree.
        c.g[A2][0] = sx(self.tree.wrapping_add(NODE_CENTER));
        c.g[A3][0] = sx(self.buf.wrapping_add(BOX_HIT));
        c.g[T0][0] = sx(self.buf.wrapping_add(BOX_NORMAL));
        c.g[T1][0] = sx(self.buf.wrapping_add(BOX_DIST));
        c.f[12] = radius;
        call_ptr(c, COLLIDE_SPHERE_VS_BOX_EDGES, JOB_RA)?;
        Ok(c.g[V0][0] != 0)
    }

    /// The hit's distance (from the frame).
    fn dist(&self, c: &mut Cpu) -> FpuF32 {
        rdf(c, self.buf.wrapping_add(BOX_DIST))
    }

    /// The hit's push (the normal scaled by `t`) and its point, from the frame, to the outputs;
    /// both are read before the first store.
    fn publish(&self, c: &mut Cpu, t: FpuF32, out_push: u32, out_point: u32) {
        let normal = rdq(c, self.buf.wrapping_add(BOX_NORMAL));
        let hit = rdq(c, self.buf.wrapping_add(BOX_HIT));
        wrq(c, out_push, vscale(normal, vu(t)));
        wrq(c, out_point, hit);
    }
}

/// `bool RiderSphereTree_CollideBox(tree, min, max, out_push, out_point)`: the box against the
/// tree's root sphere; with a child mask, once the root hits, against the children whose mask bit
/// is set, the one with the greatest distance wins. A node with no mask reports the root's hit.
/// `out_push` gets the normal times the distance, `out_point` the hit point; with children the
/// answer is whether the best distance moved from `-1.0`.
fn rider_sphere_tree_collide_box(
    c: &mut Cpu,
    tree: u32,
    min: u64,
    max: u64,
    out_push: u32,
    out_point: u32,
) -> R<bool> {
    framed(c, BOX_FRAME, |c, buf| {
        let q = BoxQuery {
            tree,
            min,
            max,
            buf,
        };
        if !q.collide(c)? {
            return Ok(false);
        }
        if tree_mask(c, tree) == 0 {
            let t = q.dist(c);
            q.publish(c, t, out_push, out_point);
            return Ok(true);
        }
        let count = tree_count(c, tree);
        let none = FpuF32(NEG_ONE);
        let mut best = none;
        if count > 0 {
            let mut i = 0i32;
            loop {
                let mask = tree_mask(c, tree);
                if mask & (1u32 << (i as u32 & 31)) != 0 && q.collide(c)? {
                    let t = q.dist(c);
                    if best.lt(t) {
                        q.publish(c, t, out_push, out_point);
                        best = q.dist(c);
                    }
                }
                let count = tree_count(c, tree);
                i = i.wrapping_add(1);
                if i >= count {
                    break;
                }
            }
        }
        Ok(!best.eq_s(none))
    })
}

// --- RiderSphereTree_CollideTriangle2. ---------------------------------------------------------

/// The sphere-vs-edge test of the fallback: the edge `e` from a vertex, `v` the sphere centre
/// minus that vertex and `d2` its squared length. The projection of `v` on the edge must not be
/// behind the vertex, the sphere must reach the edge's line, and its near hit must not be past
/// the edge's end.
fn edge_touches(v: V4, d2: FpuF32, e: V4, rr: FpuF32) -> bool {
    let len = fp(VuF32::sqrt(vdot(e, e)));
    let t = fp(vdot(v, e)).div(len);
    if t.lt(FpuF32::ZERO) {
        return false;
    }
    let h = d2 - t * t;
    if rr.lt(h) {
        return false;
    }
    !len.lt(t - (rr - h).sqrt())
}

/// What `CollideTriangle2` tests a node with.
struct Probe {
    /// The vertex registers (whole 64-bit words; their low words are the addresses).
    p: [u64; 3],
    /// The normal, flipped to face the sphere.
    n: V4,
    /// The contact point buffer in the frame (the triangle test's `a3`).
    contact_at: u32,
    out_push: u32,
    out_point: u32,
}

impl Probe {
    /// A sphere (centre read as `centre`; radius `r`; `d` along the normal from
    /// the plane): its contact point on the plane goes to the buffer and the triangle test (the
    /// epsilon at `eps`); when that says no, the sphere against the vertices and edges.
    fn test(
        &self,
        c: &mut Cpu,
        sphere: Sphere,
        centre: V4,
        d: FpuF32,
        r: FpuF32,
        eps: u32,
    ) -> R<bool> {
        let contact = vsub(centre, vscale(self.n, vu(d)));
        wrq(c, self.contact_at, contact);
        let f12 = lit(c, eps);
        c.g[A0][0] = self.p[0];
        c.g[A1][0] = self.p[1];
        c.g[A2][0] = self.p[2];
        c.g[A3][0] = sx(self.contact_at);
        c.f[12] = f12;
        call_ptr(c, VU0_TRIANGLE_INTERSECT, JOB_RA)?;
        if c.g[V0][0] != 0 {
            return Ok(true);
        }
        Ok(self.sphere_touches(c, sphere, r * r))
    }

    /// The sphere (squared radius `rr`) against the triangle's vertex 1,
    /// edges 1-2 and 1-3, then edge 2-3 (everything read again from guest memory).
    fn sphere_touches(&self, c: &mut Cpu, sphere: Sphere, rr: FpuF32) -> bool {
        let centre = sphere.centre(c);
        let a = rdq(c, self.p[0] as u32);
        let b = rdq(c, self.p[1] as u32);
        let d = rdq(c, self.p[2] as u32);
        let v = vsub(centre, a);
        let d2 = fp(vdot(v, v));
        if d2.lt(rr) {
            return true;
        }
        if edge_touches(v, d2, vsub(b, a), rr) || edge_touches(v, d2, vsub(d, a), rr) {
            return true;
        }
        let v = vsub(centre, b);
        let d2 = fp(vdot(v, v));
        edge_touches(v, d2, vsub(d, b), rr)
    }

    /// A touching node's push (the normal times `depth`) and its contact point (from the buffer)
    /// to the outputs; both are read before the first store.
    fn publish(&self, c: &mut Cpu, depth: FpuF32) {
        let push = vscale(self.n, vu(depth));
        let point = rdq(c, self.contact_at);
        wrq(c, self.out_push, push);
        wrq(c, self.out_point, point);
    }
}

/// `bool RiderSphereTree_CollideTriangle2(tree, p1, p2, p3, normal, out_push, out_point)`: a
/// sphere tree against a triangle (vertex registers `p`, plane `normal`). The root sphere must
/// reach the plane; its contact point on the plane is tested against the triangle (the VU0 test,
/// else the sphere against the vertices and edges). A node with no child mask reports the root's
/// push (the normal times the penetration) and contact; otherwise the children in the mask that
/// are nearer the plane than their radius and than the best so far are tested the same way and
/// the nearest touching one wins. The answer is whether the best distance moved from its end
/// value (the root's contact alone does not count when there are children).
fn rider_sphere_tree_collide_triangle2(
    c: &mut Cpu,
    tree: u32,
    p: [u64; 3],
    normal: u32,
    out_push: u32,
    out_point: u32,
) -> R<bool> {
    framed(c, TRI_FRAME, |c, buf| {
        let n = rdq(c, normal);
        let root = Sphere(tree, None);
        let centre = root.centre(c);
        let a = rdq(c, p[0] as u32);
        let radius = root.radius(c);
        let mut dist = fp(vdot(n, vsub(centre, a)));
        if radius.lt(dist.abs()) {
            return Ok(false);
        }
        let mut n = n;
        if dist.lt(FpuF32::ZERO) {
            dist = -dist;
            n = vscale(n, VuF32(NEG_ONE));
        }
        let probe = Probe {
            p,
            n,
            contact_at: buf.wrapping_add(TRI_CONTACT),
            out_push,
            out_point,
        };
        if !probe.test(c, root, centre, dist, radius, LIT_ROOT_EPS)? {
            return Ok(false);
        }
        if tree_mask(c, tree) == 0 {
            probe.publish(c, radius - dist);
            return Ok(true);
        }
        let count = tree_count(c, tree);
        let mut best = FpuF32(lit(c, LIT_BEST_INIT));
        if count > 0 {
            let mut i = 0i32;
            loop {
                let mask = tree_mask(c, tree);
                if mask & (1u32 << (i as u32 & 31)) != 0 {
                    let kid = Sphere(tree, Some(i as u32));
                    let centre = kid.centre(c);
                    let a = rdq(c, p[0] as u32);
                    let r = kid.radius(c);
                    let d = fp(vdot(probe.n, vsub(centre, a)));
                    if d.lt(r) && d.lt(best) && probe.test(c, kid, centre, d, r, LIT_KID_EPS)? {
                        probe.publish(c, r - d);
                        best = d;
                    }
                }
                let count = tree_count(c, tree);
                i = i.wrapping_add(1);
                if i >= count {
                    break;
                }
            }
        }
        Ok(!best.eq_s(FpuF32(lit(c, LIT_BEST_NONE))))
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<bool>) {
    if let Ok(v) = r {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_sphere_tree_collide_triangle2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let p = [arg64(c, 1), arg64(c, 2), arg64(c, 3)];
    let r = rider_sphere_tree_collide_triangle2(c, arg(c, 0), p, arg(c, 4), arg(c, 5), arg(c, 6));
    done(c, ra, r);
}

fn a_rider_sphere_tree_scale(c: &mut Cpu) {
    rider_sphere_tree_scale(c, arg(c, 0), arg(c, 1), farg(c, 0));
    ret(c);
}

fn a_rider_sphere_tree_collide_box(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        rider_sphere_tree_collide_box(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg(c, 3), arg(c, 4));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0032_aa28,
        a_rider_sphere_tree_collide_triangle2,
        "RiderSphereTree_CollideTriangle2",
    ),
    (
        0x0032_9b90,
        a_rider_sphere_tree_scale,
        "RiderSphereTree_Scale",
    ),
    (
        0x0032_b2b8,
        a_rider_sphere_tree_collide_box,
        "RiderSphereTree_CollideBox",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, put_vec};

    const SEEDS: u32 = 300;
    /// The node's raw offsets (the fixtures write the bytes the old body reads).
    const NODE_RADIUS: u32 = 0x20;
    const NODE_MASK: u32 = 0x28;
    const NODE_COUNT: u32 = 0x2c;
    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x80c0;
    const MAGIC: u32 = 0x5e0a_000c;
    const SALT: u64 = MAGIC as u64;

    // Fake bookkeeping (scratch `DATA + 0x10000..0x40000`): the journal count and the per-callee
    // call counters, the scripts (16 entries of 0x40 bytes each), the triangle, the outputs, the
    // matrix, the tree and the journal.
    const CNT: u32 = DATA + 0x1_0000;
    const CNT_TRI: u32 = DATA + 0x1_0004;
    const CNT_EDGE: u32 = DATA + 0x1_0008;
    const RESULT: u32 = DATA + 0x1_0020;
    const TRI_ANS: u32 = DATA + 0x1_1000;
    const EDGE_ANS: u32 = DATA + 0x1_1400;
    const P1: u32 = DATA + 0x1_2000;
    const P2: u32 = DATA + 0x1_2010;
    const P3: u32 = DATA + 0x1_2020;
    const NORMAL: u32 = DATA + 0x1_2030;
    const OUT_PUSH: u32 = DATA + 0x1_2100;
    const OUT_POINT: u32 = DATA + 0x1_2110;
    const MAT: u32 = DATA + 0x1_2200;
    const TREE: u32 = DATA + 0x1_3000;
    const JOURNAL: u32 = DATA + 0x3_0000;

    fn put_f(c: &mut Cpu, a: u32, x: f32) {
        c.bus.write32(a, x.to_bits());
    }

    fn put_v(c: &mut Cpu, a: u32, v: [f32; 4]) {
        put_vec(c, a, v.map(f32::to_bits));
    }

    fn rnd(r: &mut Rng, lo: f32, hi: f32) -> f32 {
        lo + (r.next_u32() % 10_000) as f32 / 10_000.0 * (hi - lo)
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    // The upper half of a register word: random on one seed in four (a word the old bodies use
    // as an address has no upper half to carry; the ones they pass on keep it), else 0.
    fn high(r: &mut Rng) -> u64 {
        if r.next_u32() % 4 == 0 {
            (r.next_u32() as u64) << 32
        } else {
            0
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ---------------------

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
    // are not recorded: a stale register the callee never reads may differ), and `f12` (the
    // triangle test's `f12` is not read by the real callee: it pins the literals). The two sides
    // must write the same record.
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
        let f12 = c.f[12] as u64;
        c.bus.write64(at + 0x48, f12);
    }

    // What a script entry does to the tree and the vertices before it answers (a callee that
    // writes memory the caller reads again): bit 0 the mask, 1 the count, 2 vertex 1, 3 the root
    // radius, 4 the root centre, 5 the first child's position.
    fn mutate(c: &mut Cpu, e: u32) {
        let mode = c.bus.read32(e + 8);
        let scalar = c.bus.read32(e + 0xc);
        let a = c.bus.read128(e + 0x10);
        let b = c.bus.read128(e + 0x20);
        let mask = c.bus.read32(e + 0x30);
        let count = c.bus.read32(e + 0x34);
        if mode & 0x01 != 0 {
            c.bus.write32(TREE + NODE_MASK, mask);
        }
        if mode & 0x02 != 0 {
            c.bus.write32(TREE + NODE_COUNT, count);
        }
        if mode & 0x04 != 0 {
            c.bus.write128(P1, a);
        }
        if mode & 0x08 != 0 {
            c.bus.write32(TREE + NODE_RADIUS, scalar);
        }
        if mode & 0x10 != 0 {
            c.bus.write128(TREE + NODE_CENTER, b);
        }
        if mode & 0x20 != 0 {
            c.bus.write128(TREE + NODE_KIDS, a);
        }
    }

    // `VU0_TriangleIntersect` (reads `a0`..`a3`): a scripted 64-bit answer.
    fn body_tri(c: &mut Cpu) {
        journal(c, 1, 4, 0);
        let n = next(c, CNT_TRI);
        let e = TRI_ANS + 0x40 * n;
        mutate(c, e);
        let v = c.bus.read64(e);
        answer(c, v);
    }

    // `Collide_SphereVsBoxEdges` (reads `a0`..`a3`, `t0`, `t1` and `f12`): writes the hit point at
    // `a3`, the normal at `t0` and the distance at `t1` from the script, and answers a scripted
    // 64-bit value.
    fn body_edges(c: &mut Cpu) {
        journal(c, 2, 4, 2);
        let n = next(c, CNT_EDGE);
        let e = EDGE_ANS + 0x40 * n;
        let hit_at = c.g[A3][0] as u32;
        let normal_at = c.g[T0][0] as u32;
        let dist_at = c.g[T1][0] as u32;
        let t = c.bus.read32(e + 0xc);
        let hit = c.bus.read128(e + 0x10);
        let normal = c.bus.read128(e + 0x20);
        c.bus.write128(hit_at, hit);
        c.bus.write128(normal_at, normal);
        c.bus.write32(dist_at, t);
        mutate(c, e);
        let v = c.bus.read64(e);
        answer(c, v);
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
        fake_tri body_tri s10 OVERRIDE_0032B6A8 f_0032b6a8__generated;
        fake_edges body_edges s10 OVERRIDE_00329590 f_00329590__generated;
    }

    // A scrambled machine at `entry` (the game image for the `.lit4` floats), the fakes armed,
    // the counters cleared, then `fix`.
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
                let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
                c.pc = entry;
                elf_image(c);
                arm(c);
                for cell in [CNT, CNT_TRI, CNT_EDGE] {
                    c.bus.write32(cell, 0);
                }
                fix(c, &mut r, seed);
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

    wrapped_v0!(old_tri, ssx3_ee::s10::f_0032aa28__generated);
    wrapped_v0!(new_tri, a_rider_sphere_tree_collide_triangle2);
    wrapped_v0!(old_box, ssx3_ee::s10::f_0032b2b8__generated);
    wrapped_v0!(new_box, a_rider_sphere_tree_collide_box);

    // --- Scripts. ----------------------------------------------------------------------------

    // The answers of a fake callee (16 entries of 0x40 bytes: `v0` at `+0`, the mutation mode at
    // `+8`, a float at `+0xc`, two quads at `+0x10` and `+0x20`, a mask and a count at `+0x30`).
    // `v0` is a whole register: nonzero ones with a zero low word catch a narrowed test. With
    // `forced`, every call hits, nothing is mutated and the floats are positive (the alias
    // fixtures need the first call to hit and improve); `w0` zeroes the w of the quads (a store
    // of one over the tree's count word then ends the loop); `modes` selects the mutations.
    fn script(c: &mut Cpu, r: &mut Rng, base: u32, forced: bool, w0: bool, modes: u32) {
        const ANSWERS: [u64; 8] = [
            0,
            0,
            0,
            1,
            1,
            0x1_0000_0000,
            0xdead_beef_0000_0000,
            0xffff_ffff,
        ];
        const HITS: [u64; 4] = [1, 0x1_0000_0000, 0xffff_ffff, 0xdead_beef_0000_0000];
        for n in 0..16 {
            let e = base + 0x40 * n;
            let v0 = if forced {
                pick(r, &HITS)
            } else {
                pick(r, &ANSWERS)
            };
            c.bus.write64(e, v0);
            let mode = if !forced && r.next_u32() % 4 == 0 {
                r.next_u32() & modes
            } else {
                0
            };
            c.bus.write32(e + 8, mode);
            let scalar = if forced {
                rnd(r, 0.5, 3.0).to_bits()
            } else {
                match r.next_u32() % 8 {
                    0 => 0xbf80_0000,
                    1 => 0,
                    2 => 0x8000_0000,
                    3 => r.edge_f32(),
                    _ => rnd(r, -2.0, 5.0).to_bits(),
                }
            };
            c.bus.write32(e + 0xc, scalar);
            for q in 0..2 {
                let mut v = [
                    rnd(r, -3.0, 3.0),
                    rnd(r, -3.0, 3.0),
                    rnd(r, -3.0, 3.0),
                    rnd(r, -3.0, 3.0),
                ];
                if w0 {
                    v[3] = 0.0;
                }
                put_v(c, e + 0x10 + 0x10 * q, v);
            }
            c.bus.write32(e + 0x30, r.next_u32());
            c.bus.write32(e + 0x34, pick(r, &[0u32, 1, 2, 3, u32::MAX]));
        }
    }

    // --- RiderSphereTree_CollideBox. ---------------------------------------------------------

    // Alias fixtures (one seed in five): 1 the two outputs are the same quad, 2 the push is the
    // callee's distance word in the frame (the best distance is read back after the stores), 3
    // the outputs are the callee's normal and hit buffers, 4 the point is the tree's radius, mask
    // and count quad (the store ends the loop: its w is 0), 5 the push is that quad. The other
    // seeds have the box's registers with random upper halves.
    fn box_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let alias = if seed % 5 == 0 { 1 + (seed / 5) % 5 } else { 0 };
        let sp = c.g[SP][0] as u32;
        let frame = sp - BOX_FRAME;
        let centre = [rnd(r, -3.0, 3.0), rnd(r, -3.0, 3.0), rnd(r, -3.0, 3.0), 0.0];
        put_v(c, TREE + NODE_CENTER, centre);
        put_f(c, TREE + NODE_RADIUS, rnd(r, 0.5, 3.0));
        let (mask, count) = if alias >= 4 {
            (7, 3)
        } else {
            let mask = if r.next_u32() % 5 == 0 {
                0
            } else {
                r.next_u32()
            };
            (mask, pick(r, &[-1i32, 0, 1, 2, 3, 5]))
        };
        c.bus.write32(TREE + NODE_MASK, mask);
        c.bus.write32(TREE + NODE_COUNT, count as u32);
        script(c, r, EDGE_ANS, alias != 0, alias >= 4, 0x0b);
        let (out_push, out_point) = match alias {
            1 => (OUT_PUSH, OUT_PUSH),
            2 => (frame + BOX_DIST, OUT_POINT),
            3 => (frame + BOX_NORMAL, frame + BOX_HIT),
            4 => (OUT_PUSH, TREE + NODE_RADIUS),
            5 => (TREE + NODE_RADIUS, OUT_POINT),
            _ => (OUT_PUSH, OUT_POINT),
        };
        c.g[A0][0] = TREE as u64 | high(r);
        c.g[A1][0] = P1 as u64 | high(r);
        c.g[A2][0] = P2 as u64 | high(r);
        c.g[A3][0] = out_push as u64 | high(r);
        c.g[T0][0] = out_point as u64 | high(r);
    }

    #[test]
    fn collide_box() {
        run(old_box, new_box, 0x0032_b2b8, &box_fix);
    }

    // --- RiderSphereTree_CollideTriangle2. ---------------------------------------------------

    type V3 = [f32; 3];

    fn add3(a: V3, b: V3) -> V3 {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
    }

    fn sub3(a: V3, b: V3) -> V3 {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    fn mul3(a: V3, k: f32) -> V3 {
        [a[0] * k, a[1] * k, a[2] * k]
    }

    fn dot3(a: V3, b: V3) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    fn cross3(a: V3, b: V3) -> V3 {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    fn unit3(a: V3) -> V3 {
        let l = dot3(a, a).sqrt();
        if l < 1e-4 {
            [0.0, 1.0, 0.0]
        } else {
            mul3(a, 1.0 / l)
        }
    }

    fn rv3(r: &mut Rng, range: f32) -> V3 {
        [
            rnd(r, -range, range),
            rnd(r, -range, range),
            rnd(r, -range, range),
        ]
    }

    struct Tri {
        p: [V3; 3],
        n: V3,
    }

    // A triangle with edges of at least 2.6 and a normal facing either way.
    fn triangle(r: &mut Rng) -> Tri {
        let p1 = rv3(r, 3.0);
        let dir = unit3(rv3(r, 1.0));
        let e = mul3(dir, rnd(r, 2.6, 4.0));
        let off = rv3(r, 1.0);
        let u = unit3(cross3(e, off));
        let p2 = add3(p1, e);
        let along = rnd(r, 0.2, 0.8);
        let out = rnd(r, 2.6, 4.0);
        let p3 = add3(add3(p1, mul3(e, along)), mul3(u, out));
        let mut n = unit3(cross3(sub3(p2, p1), sub3(p3, p1)));
        if r.next_u32() & 1 == 0 {
            n = mul3(n, -1.0);
        }
        Tri { p: [p1, p2, p3], n }
    }

    // A sphere (centre, radius) placed against the triangle by kind: 0 far from the plane, 1 over
    // the inside, 2 inside the sphere of vertex 1, 3..5 reaching the edge 1-2, 1-3, 2-3 only,
    // 6 near the plane but far in it, 7 anywhere.
    fn sphere(r: &mut Rng, t: &Tri, kind: u32) -> (V3, f32) {
        let [p1, p2, p3] = t.p;
        let n = t.n;
        let side = if r.next_u32() & 1 == 0 { 0.1 } else { -0.1 };
        let centroid = mul3(add3(add3(p1, p2), p3), 1.0 / 3.0);
        match kind {
            0 => {
                let away = if r.next_u32() & 1 == 0 { 1.0 } else { -1.0 };
                let h = away * rnd(r, 1.5, 3.0);
                (add3(p1, mul3(n, h)), rnd(r, 0.4, 1.2))
            }
            1 => {
                let h = rnd(r, -0.5, 0.5);
                (add3(centroid, mul3(n, h)), rnd(r, 0.8, 2.0))
            }
            2 => (add3(add3(p1, mul3(sub3(p2, p1), 0.1)), mul3(n, side)), 1.0),
            3..=5 => {
                let (a, b, o) = match kind {
                    3 => (p1, p2, p3),
                    4 => (p1, p3, p2),
                    _ => (p2, p3, p1),
                };
                let mut w = unit3(cross3(n, sub3(b, a)));
                if dot3(w, sub3(o, a)) > 0.0 {
                    w = mul3(w, -1.0);
                }
                let mid = mul3(add3(a, b), 0.5);
                (add3(add3(mid, mul3(w, 0.5)), mul3(n, side)), 1.0)
            }
            6 => {
                let far = mul3(unit3(sub3(p2, p1)), 20.0);
                (add3(add3(centroid, far), mul3(n, side)), 1.0)
            }
            _ => (rv3(r, 6.0), rnd(r, 0.5, 5.0)),
        }
    }

    // Alias fixtures (one seed in four): 1 the two outputs are the same quad; 2 the point and 3
    // the push are the tree's radius, mask and count quad (every w is 0, so the store ends the
    // loop); 4 the outputs are the second child's position and radius quads (read by a later
    // iteration); 5 the push is the normal; 6 the point is vertex 1 and 7 the push vertex 3 (read
    // again by every later test). The root and the first child are placed over the triangle and
    // every call hits, so the first child always stores. The other seeds have random geometry,
    // scripts with mutations of what the callee's caller reads again, and random `.lit4` floats.
    fn tri_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let alias = if seed % 4 == 0 { 1 + (seed / 4) % 7 } else { 0 };
        let w0 = alias == 2 || alias == 3;
        let wild = alias == 0 && r.next_u32() % 3 == 0;
        let lane = |r: &mut Rng| if wild { rnd(r, -0.5, 0.5) } else { 0.0 };
        let tri = triangle(r);
        for (i, p) in tri.p.iter().enumerate() {
            let w = lane(r);
            put_v(c, P1 + 0x10 * i as u32, [p[0], p[1], p[2], w]);
        }
        let w = lane(r);
        put_v(c, NORMAL, [tri.n[0], tri.n[1], tri.n[2], w]);

        let kind = if alias != 0 { 1 } else { r.next_u32() % 8 };
        let (centre, radius) = sphere(r, &tri, kind);
        let w = lane(r);
        put_v(c, TREE + NODE_CENTER, [centre[0], centre[1], centre[2], w]);
        put_f(c, TREE + NODE_RADIUS, radius);
        for k in 0..6u32 {
            let kid = TREE + NODE_KIDS + KID_STRIDE * k;
            let kind = if alias != 0 && k == 0 {
                1
            } else {
                r.next_u32() % 8
            };
            let (kc, kr) = sphere(r, &tri, kind);
            let w = lane(r);
            put_v(c, kid, [kc[0], kc[1], kc[2], w]);
            put_f(c, kid + KID_RADIUS, kr);
            for pad in 1..4 {
                let v = r.next_u32();
                c.bus.write32(kid + KID_RADIUS + 4 * pad, v);
            }
        }
        let (mask, count) = if alias != 0 {
            (7, 3)
        } else {
            let mask = if r.next_u32() % 5 == 0 {
                0
            } else {
                r.next_u32()
            };
            (mask, pick(r, &[-1i32, 0, 1, 2, 3, 4, 6]))
        };
        c.bus.write32(TREE + NODE_MASK, mask);
        c.bus.write32(TREE + NODE_COUNT, count as u32);
        script(c, r, TRI_ANS, alias != 0, w0, 0x3f);

        // The `.lit4` floats: the epsilons differ, the best distance starts at a value the first
        // child may or may not be below and the end test's value is equal to it, or its negation,
        // or something else.
        let init = if alias != 0 {
            0x5015_02f9
        } else {
            pick(
                r,
                &[0x5015_02f9u32, 0x3e99_999a, 0xbf00_0000, 0, 0x8000_0000],
            )
        };
        let none = match r.next_u32() % 5 {
            0 => r.edge_f32(),
            1 => init ^ 0x8000_0000,
            _ => init,
        };
        let eps = r.edge_f32();
        let eps_kid = r.f32(2.0);
        c.bus.write32(GAME_GP - LIT_ROOT_EPS, eps);
        c.bus.write32(GAME_GP - LIT_KID_EPS, eps_kid);
        c.bus.write32(GAME_GP - LIT_BEST_INIT, init);
        c.bus.write32(GAME_GP - LIT_BEST_NONE, none);

        let (out_push, out_point) = match alias {
            1 => (OUT_PUSH, OUT_PUSH),
            2 => (OUT_PUSH, TREE + NODE_RADIUS),
            3 => (TREE + NODE_RADIUS, OUT_POINT),
            4 => (
                TREE + NODE_KIDS + KID_STRIDE,
                TREE + NODE_KIDS + KID_STRIDE + KID_RADIUS,
            ),
            5 => (NORMAL, OUT_POINT),
            6 => (OUT_PUSH, P1),
            7 => (P3, OUT_POINT),
            _ => (OUT_PUSH, OUT_POINT),
        };
        c.g[A0][0] = TREE as u64 | high(r);
        c.g[A1][0] = P1 as u64 | high(r);
        c.g[A2][0] = P2 as u64 | high(r);
        c.g[A3][0] = P3 as u64 | high(r);
        c.g[T0][0] = NORMAL as u64 | high(r);
        c.g[T1][0] = out_push as u64 | high(r);
        c.g[T2][0] = out_point as u64 | high(r);
    }

    #[test]
    fn collide_triangle2() {
        run(old_tri, new_tri, 0x0032_aa28, &tri_fix);
    }

    // --- RiderSphereTree_Scale. --------------------------------------------------------------

    // The tree and the matrix are random floats (moderate ones on even seeds, edge cases on odd
    // ones) with a chosen count. Aliases (seed % 6): 1 the tree at an address 4 past a quadword
    // (the first child's position quad covers the count word: the matrix turns its x into a
    // negative number, so the count turns negative and the loop stops after one child), 2 the
    // matrix is the tree from `+0x10`, 3 from `+0x30` (the stores overwrite the rows later
    // children are moved through), 4 thirty-three children.
    fn scale_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let alias = seed % 6;
        let moderate = (seed / 6) % 2 == 0;
        let float = |r: &mut Rng| if moderate { r.f32(8.0) } else { r.edge_f32() };
        for i in 0..0x180 {
            let v = float(r);
            c.bus.write32(TREE + 4 * i, v);
        }
        for i in 0..16 {
            let v = float(r);
            c.bus.write32(MAT + 4 * i, v);
        }
        let mut tree = TREE;
        let mut mat = MAT;
        let mut scale = float(r);
        let count: i32 = match alias {
            1 => {
                // The typed tree sits on a quadword (was 4 bytes past one, so that the first
                // child's position covered the count).
                tree = TREE + 0x10;
                scale = rnd(r, 0.25, 4.0).to_bits();
                3
            }
            2 => {
                mat = TREE + 0x10;
                3
            }
            3 => {
                mat = TREE + 0x30;
                3
            }
            4 => 33,
            _ => pick(r, &[0, 1, 2, 3, 5, -1, i32::MIN]),
        };
        c.bus.write32(tree + NODE_COUNT, count as u32);
        c.g[A0][0] = tree as u64 | high(r);
        c.g[A1][0] = mat as u64 | high(r);
        c.f[12] = scale;
    }

    #[test]
    fn scale() {
        fakes::boundary_mapped(
            ssx3_ee::s10::f_00329b90__generated,
            a_rider_sphere_tree_scale,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ 0x0032_9b90, 0);
                c.pc = 0x0032_9b90;
                scale_fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
