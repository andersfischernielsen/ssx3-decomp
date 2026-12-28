//! `src/intersect/riderspheretree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-riderspheretree-5`): the sphere tree's sphere/triangle test
//! (`RiderSphereTree_CollideTriangle`).
//!
//! The tree node is a typed `RiderSphereTree` (centre, radius, child mask, child count and the
//! children; children past the declared 20 stay raw); the triangle's three vertices, the plane
//! normal and the two output quads stay in guest RAM where register-level code still reads and
//! writes them, through the named offsets below.
//! Every guest read is made where the old body made it and from RAM again each time (the old
//! body reloads its inputs from the argument pointers, so a callback or an output store that
//! lands on an input is seen by the next read), and the outputs are stored in the old order
//! (push vector, then contact point).
//!
//! `VU0_TriangleIntersect` (0x32b6a8) is still called by address from the register entry: `a0`..`a2`
//! are the three vertex pointers as the whole 64-bit registers the old body got, `a3` a quad below
//! `sp` holding the contact point, `f12` the tolerance literal; the callee reads nothing else. Its
//! answer is the whole `v0` (non-zero is a hit), as the old body tests it.
//!
//! [`rider_sphere_tree_collide_triangle_value`] takes the vertices and the normal as values (for
//! the forward-difference cache's cell scan, which holds them typed) and tests the triangle on
//! values. The register entry and the value form share one body; the triangle's vertices and
//! normal are a pointer (read where the old body read them) or a value (`Verts`, `Norm`).
//!
//! The VU0 macro code (the plane scaling and subtraction, the four-lane dot product, `sqrt` through
//! `Q`) goes through `VuF32` lane by lane in the old instruction order; the FPU arithmetic and
//! compares go through `FpuF32`.
//!
//! Not reproduced on purpose: cycle charges and the event check at the loop back edge, the
//! 0x150-byte frame and the saved registers (restored by the old body), the dead scratch copies of
//! the vector results the old body bounces through its stack, the VU0 registers, accumulator and
//! `Q`, the FPU leftovers and condition bit, and the stale argument, `v1` and `t0` registers.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use crate::riderspheretree::vu0_triangle_intersect_value;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::ps2f::lanes;
use ssx3_game_base::race::read_sphere_tree;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

/// `VU0_TriangleIntersect(a, b, c, point)`, with a `f12` tolerance.
const TRIANGLE_INTERSECT: u32 = 0x0032_b6a8;

/// The game's `gp`: the `.lit4` constants are read at `gp - off`.
const GP_BASE: u32 = 0x004a_30f0;
/// The tolerance passed to the triangle test for the root node and for a child, the "no child
/// hit yet" depth the children start from, and the value that depth is compared with at the end.
const LIT_ROOT_TOLERANCE: u32 = 0x2de0;
const LIT_FAR: u32 = 0x2ddc;
const LIT_CHILD_TOLERANCE: u32 = 0x2dd8;
const LIT_NONE: u32 = 0x2dd4;

/// The children past the declared 20 of a `RiderSphereTree` stay raw: from +0x30, 0x20 bytes
/// each (the centre quad, the radius at +0x10).
const SPHERE_SLOTS: u32 = 20;
const ST_CHILDREN: u32 = 0x30;
const CHILD_STRIDE: u32 = 0x20;
const CHILD_RADIUS: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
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

/// `vsub.xyzw`.
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the quad the triangle test reads);
/// `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// A sphere of the tree at `.0`: the root (`None`) or child `.1`.
#[derive(Clone, Copy)]
struct Sphere(u32, Option<u32>);

impl Sphere {
    fn raw(self) -> Option<u32> {
        let i = self.1?;
        (i >= SPHERE_SLOTS).then(|| {
            self.0
                .wrapping_add(ST_CHILDREN)
                .wrapping_add(i.wrapping_mul(CHILD_STRIDE))
        })
    }

    fn centre(self, c: &mut Cpu) -> V4 {
        match (self.1, self.raw()) {
            (_, Some(at)) => rdq(c, at),
            (Some(i), None) => lanes(read_sphere_tree(c, self.0, |t| t.sph_list[i as usize].cen)),
            (None, None) => lanes(read_sphere_tree(c, self.0, |t| t.bound_cen)),
        }
    }

    fn radius(self, c: &mut Cpu) -> FpuF32 {
        match (self.1, self.raw()) {
            (_, Some(at)) => rdf(c, at.wrapping_add(CHILD_RADIUS)),
            (Some(i), None) => FpuF32(read_sphere_tree(c, self.0, |t| {
                t.sph_list[i as usize].rad.to_bits()
            })),
            (None, None) => FpuF32(read_sphere_tree(c, self.0, |t| t.bound_rad.to_bits())),
        }
    }
}

// --- The function. -----------------------------------------------------------------------------

/// Whether a sphere of squared radius `r2` touches the segment `e` (its start `d` away from the
/// centre, `d2` the squared length of `d`): the projection of the centre is not before the
/// start, its squared distance to the line is within `r2`, and the point where the sphere
/// enters the segment is not past the end.
fn edge_touches(d: V4, d2: FpuF32, e: V4, r2: FpuF32) -> bool {
    let len = fp(VuF32::sqrt(vdot(e, e)));
    let t = fp(vdot(d, e)).div(len);
    if t.lt(FpuF32::ZERO) {
        return false;
    }
    let x = d2 - t * t;
    if r2.lt(x) {
        return false;
    }
    let s = (r2 - x).sqrt();
    !len.lt(t - s)
}

/// The sphere against the vertex `p[0]` and the edges (a-b, a-c, b-c), after
/// the triangle test said the plane contact point is outside. Each vector is read from RAM where
/// the old body read it.
fn sphere_touches_triangle(c: &mut Cpu, sphere: Sphere, p: &Verts, radius: FpuF32) -> bool {
    let r2 = radius * radius;
    let centre = sphere.centre(c);
    let first = p.q(c, 0);
    let d = vsub(centre, first);
    let d2 = fp(vdot(d, d));
    if d2.lt(r2) {
        return true;
    }
    let e = vsub(p.q(c, 1), p.q(c, 0));
    if edge_touches(d, d2, e, r2) {
        return true;
    }
    let e = vsub(p.q(c, 2), p.q(c, 0));
    if edge_touches(d, d2, e, r2) {
        return true;
    }
    let centre = sphere.centre(c);
    let second = p.q(c, 1);
    let d = vsub(centre, second);
    let d2 = fp(vdot(d, d));
    let e = vsub(p.q(c, 2), p.q(c, 1));
    edge_touches(d, d2, e, r2)
}

/// The sphere against the triangle: the point of the plane nearest to the centre
/// (`centre - normal * dist`) goes to the triangle test (with the tolerance `f12`); if it is
/// outside, the sphere is tested against the vertex and the edges. The contact point on a hit.
fn touches_triangle(
    c: &mut Cpu,
    sphere: Sphere,
    normal: Norm,
    dist: FpuF32,
    radius: FpuF32,
    tolerance: u32,
    p: &Verts,
) -> R<Option<V4>> {
    let offset = vscale(normal.q(c), vu(dist));
    let contact = vsub(sphere.centre(c), offset);
    let on_triangle = match p {
        Verts::At(at) => framed(c, 0x10, |c, scratch| {
            c.f[12] = lit(c, tolerance).0;
            wrq(c, scratch, contact);
            c.g[A0][0] = at[0];
            c.g[A1][0] = at[1];
            c.g[A2][0] = at[2];
            c.g[A3][0] = sx(scratch);
            call_ptr(c, TRIANGLE_INTERSECT, JOB_RA)?;
            Ok(c.g[V0][0] != 0)
        })?,
        Verts::Val(v) => vu0_triangle_intersect_value(v[0], v[1], v[2], contact),
    };
    let touches = on_triangle || sphere_touches_triangle(c, sphere, p, radius);
    Ok(touches.then_some(contact))
}

/// `RiderSphereTree_CollideTriangle(tree, a, b, c, normal*, out push*, out point*)` (0x32a1c0):
/// does the sphere tree touch the triangle `a`, `b`, `c` with plane `normal`? The root's signed
/// distance to the plane (`normal . (centre - a)`) must be within the radius, and the root must
/// touch the triangle (`touches_triangle`). A leaf (child mask 0) answers 1 with the push vector
/// `normal * (radius - dist)` and the contact point stored. Otherwise the children whose mask
/// bit is set and that are nearer than the best so far (`dist` within the child's radius and
/// below `best`, which starts at a huge literal) are tested the same way; every hit stores its
/// push vector and contact point and becomes the best. The answer is 1 unless `best` still equals
/// the final literal.
///
/// `a`, `b` and `c` are whole registers, as the old body hands them to the triangle test;
/// addresses use the low words. The mask and the count are read again on every iteration and
/// every vector from its pointer each time it is used, as the old body does (a callee or an
/// output store may have changed them).
#[allow(clippy::too_many_arguments)]
pub fn rider_sphere_tree_collide_triangle(
    c: &mut Cpu,
    tree: u32,
    a: u64,
    b: u64,
    cc: u64,
    normal: u32,
    out_push: u32,
    out_point: u32,
) -> R<bool> {
    collide_triangle(
        c,
        tree,
        &Verts::At([a, b, cc]),
        Norm::At(normal),
        out_push,
        out_point,
    )
}

/// [`rider_sphere_tree_collide_triangle`] with the triangle's vertices and the plane normal by
/// value (a typed caller holds them as values and lends no guest words). The triangle test is
/// the value form of `VU0_TriangleIntersect`. The values are those the old body read from its
/// pointers; they differ only if an output pointer aliased an input (a typed caller's outputs
/// never do).
pub(crate) fn rider_sphere_tree_collide_triangle_value(
    c: &mut Cpu,
    tree: u32,
    tri: [V4; 3],
    normal: V4,
    out_push: u32,
    out_point: u32,
) -> R<bool> {
    collide_triangle(
        c,
        tree,
        &Verts::Val(tri),
        Norm::Val(normal),
        out_push,
        out_point,
    )
}

/// The triangle's vertices: as pointers (read where the old body read them) or by value.
enum Verts {
    At([u64; 3]),
    Val([V4; 3]),
}

impl Verts {
    fn q(&self, c: &mut Cpu, i: usize) -> V4 {
        match self {
            Verts::At(at) => rdq(c, at[i] as u32),
            Verts::Val(v) => v[i],
        }
    }
}

/// The plane normal: a pointer or a value.
#[derive(Clone, Copy)]
enum Norm {
    At(u32),
    Val(V4),
}

impl Norm {
    fn q(self, c: &mut Cpu) -> V4 {
        match self {
            Norm::At(at) => rdq(c, at),
            Norm::Val(v) => v,
        }
    }
}

fn collide_triangle(
    c: &mut Cpu,
    tree: u32,
    p: &Verts,
    normal: Norm,
    out_push: u32,
    out_point: u32,
) -> R<bool> {
    let root = Sphere(tree, None);
    let centre = root.centre(c);
    let first = p.q(c, 0);
    let d = vsub(centre, first);
    let radius = root.radius(c);
    let n = normal.q(c);
    let dist = fp(vdot(n, d));
    if radius.lt(dist.abs()) {
        return Ok(false);
    }
    let Some(contact) = touches_triangle(c, root, normal, dist, radius, LIT_ROOT_TOLERANCE, p)?
    else {
        return Ok(false);
    };
    if read_sphere_tree(c, tree, |t| t.sph_mask) == 0 {
        let n = normal.q(c);
        let push = vscale(n, vu(radius - dist));
        wrq(c, out_push, push);
        wrq(c, out_point, contact);
        return Ok(true);
    }
    let mut count = read_sphere_tree(c, tree, |t| t.list_len);
    let mut best = lit(c, LIT_FAR);
    if count > 0 {
        let mut i = 0u32;
        loop {
            let mask = read_sphere_tree(c, tree, |t| t.sph_mask);
            if mask & (1u32 << (i & 31)) != 0 {
                let kid = Sphere(tree, Some(i));
                let centre = kid.centre(c);
                let first = p.q(c, 0);
                let d = vsub(centre, first);
                let kid_radius = kid.radius(c);
                let n = normal.q(c);
                let kid_dist = fp(vdot(n, d));
                if kid_dist.abs().lt(kid_radius) && kid_dist.lt(best) {
                    let hit = touches_triangle(
                        c,
                        kid,
                        normal,
                        kid_dist,
                        kid_radius,
                        LIT_CHILD_TOLERANCE,
                        p,
                    )?;
                    if let Some(contact) = hit {
                        let push = vscale(normal.q(c), vu(kid_radius - kid_dist));
                        best = kid_dist;
                        wrq(c, out_push, push);
                        wrq(c, out_point, contact);
                    }
                }
            }
            count = read_sphere_tree(c, tree, |t| t.list_len);
            i = i.wrapping_add(1);
            if (i as i32) >= count {
                break;
            }
        }
    }
    let none = lit(c, LIT_NONE);
    Ok(!best.eq_s(none))
}

// --- Adapter. ----------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_sphere_tree_collide_triangle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_sphere_tree_collide_triangle(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
    );
    done(c, ra, r.map(u32::from));
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0032_a1c0,
    a_rider_sphere_tree_collide_triangle,
    "RiderSphereTree_CollideTriangle",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};

    const SEEDS: u32 = 400;
    /// The gate word of the triangle test's fake (the real body runs when it is off) and its magic.
    const GATE: u32 = DATA + 0x80b0;
    const MAGIC: u32 = 0x5e0a_000b;
    /// The call counter, the word the wrappers store `v0` in, the script the fake answers from
    /// (per call, modulo 8: the answer's low and high words, the address of a quad the callee
    /// rewrites, the quad at +0x10) and the fake's log (per call, modulo 64).
    const COUNTER: u32 = DATA + 0x10f00;
    const RESULT: u32 = DATA + 0x10f10;
    const SCRIPT: u32 = DATA + 0x10f40;
    const SCRIPT_SLOTS: u32 = 8;
    const SCRIPT_SLOT: u32 = 0x20;
    const FAKE_LOG: u32 = DATA + 0x11100;
    const LOG_SLOT: u32 = 0x80;
    const LOG_SLOTS: u32 = 64;
    /// Fixture data (all 16-aligned): a tree with 40 children, the plane normal, the vertices and
    /// the two output quads.
    const TREE: u32 = DATA + 0x20000;
    const NORMAL: u32 = DATA + 0x20800;
    const P1: u32 = DATA + 0x20900;
    const P2: u32 = DATA + 0x20910;
    const P3: u32 = DATA + 0x20920;
    const OUT_PUSH: u32 = DATA + 0x20a00;
    const OUT_POINT: u32 = DATA + 0x20a10;
    const KIDS: u32 = 40;

    /// Sphere centres (and child centres) against the triangle (0,0,0) (4,0,0) (0,4,0) with the
    /// normal +z, so the plane distance is z; with radius 1.5 the vertex test, each edge's
    /// middle, before the start and past the end (a-b, a-c, b-c), and the outside all occur.
    const SPOTS: [[f32; 3]; 13] = [
        [1.0, 1.0, 0.5],
        [0.5, 0.5, 0.5],
        [2.0, -1.0, 0.5],
        [-1.0, 2.0, 0.5],
        [3.0, 3.0, 0.5],
        [8.0, 8.0, 0.5],
        [6.0, 0.5, 0.5],
        [0.5, 6.0, 0.5],
        [-1.0, 5.5, 0.5],
        [-1.0, -1.0, 1.0],
        [4.5, 1.0, 0.5],
        [1.0, 1.0, -0.5],
        [1.0, 1.0, 2.0],
    ];

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i].to_bits()
    }

    fn chance(r: &mut Rng, n: u32) -> bool {
        r.next_u32() % n == 0
    }

    /// A quad for the scene kind: the crafted xyz (w 0), random lanes of the given scale (kind 5)
    /// or edge-case lanes (kind 6).
    fn lanes(r: &mut Rng, kind: u32, xyz: [f32; 3], scale: f32) -> [u32; 4] {
        match kind {
            5 => [r.f32(scale), r.f32(scale), r.f32(scale), r.f32(1.0)],
            6 => [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
            _ => [xyz[0].to_bits(), xyz[1].to_bits(), xyz[2].to_bits(), 0],
        }
    }

    fn radius_of(r: &mut Rng, kind: u32, of: &[f32]) -> u32 {
        match kind {
            5 => f32::from_bits(r.f32(6.0)).abs().to_bits(),
            6 => r.edge_f32(),
            _ => pickf(r, of),
        }
    }

    /// A quad an output pointer lands on in the alias scenes: an input (the normal, a vertex, the
    /// tree's centre or its radius, mask and count, a child's centre or radius) or the other output.
    fn alias_target(r: &mut Rng) -> u32 {
        let kid = r.next_u32() % KIDS;
        match r.next_u32() % 10 {
            0 => NORMAL,
            1 => P1,
            2 => P2,
            3 => P3,
            4 => TREE + 0x10,
            5 => TREE + 0x20,
            6 => TREE + 0x30 + 0x20 * kid,
            7 => TREE + 0x40 + 0x20 * kid,
            8 => OUT_PUSH,
            _ => OUT_POINT,
        }
    }

    /// A quad the triangle test's callee rewrites in the alias scenes: where and the new lanes
    /// (w stays 0 for the vectors, so a store of one of them into the tree's count word, which
    /// shares a quad with the radius and the mask, leaves a count that ends the loop).
    fn rewrite(r: &mut Rng) -> (u32, [u32; 4]) {
        let lane = |r: &mut Rng| pickf(r, &[0.0, 1.0, -1.0, 0.5, 3.0, -0.25, 7.0]);
        let kid = r.next_u32() % KIDS;
        let q = [lane(r), lane(r), lane(r), 0];
        match r.next_u32() % 9 {
            0 => (NORMAL, q),
            1 => (P1, q),
            2 => (P2, q),
            3 => (P3, q),
            4 => (TREE + 0x10, q),
            5 | 8 => {
                let radius = pickf(r, &[0.0, 0.5, 1.5, 3.0]);
                let mask = pick(r, &[0, u32::MAX, 1, 0x5555_5555, 0xaaaa_aaaa, 0x8000_0000]);
                let count = pick(r, &[0, 1, 2, 3, 5, 12, 40, 0xffff_ffff]);
                (TREE + 0x20, [radius, q[0], mask, count])
            }
            6 => (TREE + 0x30 + 0x20 * kid, q),
            _ => (TREE + 0x40 + 0x20 * kid, q),
        }
    }

    /// One fixture, by seed: the triangle, the normal, the tree and its children, the `.lit4`
    /// constants, the callee's script and the argument registers. `leaf`: the root has no
    /// children (mask 0). `alias`: the outputs land on inputs and the callee rewrites inputs,
    /// with crafted lanes only (kinds 0..4).
    fn scene(c: &mut Cpu, r: &mut Rng, seed: u32, leaf: bool, alias: bool) {
        // Kinds: 0..3 crafted, 4 jittered triangle and tilted normal, 5 random lanes, 6 edge-case
        // lanes, 7 a degenerate triangle.
        let kind = if alias { seed % 5 } else { seed % 8 };
        fill(c, r, TREE, 0x180);
        fill(c, r, NORMAL, 0x100);
        let spot = |r: &mut Rng| SPOTS[r.next_u32() as usize % SPOTS.len()];

        let mut tri = [[0.0f32, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 4.0, 0.0]];
        let mut n = [0.0f32, 0.0, 1.0];
        if kind == 4 {
            for v in tri.iter_mut().flatten() {
                *v += f32::from_bits(r.f32(0.5));
            }
            n[0] = f32::from_bits(r.f32(0.5));
            n[1] = f32::from_bits(r.f32(0.5));
        }
        if kind == 7 {
            if chance(r, 2) {
                tri[1] = tri[0];
            }
            tri[2] = tri[0];
        }
        let s = spot(r);
        let centre = lanes(r, kind, s, 4.0);
        let radius = radius_of(r, kind, &[1.5, 1.5, 1.0, 2.0, 0.5, 0.0]);
        let normal = lanes(r, kind, n, 1.0);
        let verts = [
            lanes(r, kind, tri[0], 4.0),
            lanes(r, kind, tri[1], 4.0),
            lanes(r, kind, tri[2], 4.0),
        ];
        put_vec(c, NORMAL, normal);
        put_vec(c, P1, verts[0]);
        put_vec(c, P2, verts[1]);
        put_vec(c, P3, verts[2]);
        put_vec(c, TREE + 0x10, centre);
        c.bus.write32(TREE + 0x20, radius);

        let masks = [
            u32::MAX,
            r.next_u32() | 1,
            1 << (r.next_u32() % 32),
            0x8000_0000,
            0x5555_5555,
            0xaaaa_aaaa,
        ];
        let counts = [
            1u32,
            2,
            3,
            5,
            8,
            12,
            33,
            34,
            40,
            0,
            0xffff_ffff,
            0x8000_0000,
        ];
        let mask = if leaf { 0 } else { pick(r, &masks) };
        let count = pick(r, &counts);
        c.bus.write32(TREE + 0x28, mask);
        c.bus.write32(TREE + 0x2c, count);
        for i in 0..KIDS {
            let kid = TREE + 0x30 + 0x20 * i;
            let s = spot(r);
            let q = lanes(r, kind, s, 4.0);
            put_vec(c, kid, q);
            let kid_radius = radius_of(r, kind, &[0.4, 0.6, 1.5, 3.0, 0.0, -1.0]);
            c.bus.write32(kid + 0x10, kid_radius);
        }

        // The literals: the two tolerances (only passed on in `f12`), the depth the children start
        // from and the value it is compared with at the end (mostly the same).
        let far = pickf(r, &[1e10, 1e10, 2.0, 0.5, 0.0, -0.5]);
        let none = if chance(r, 3) {
            pickf(r, &[1e10, 0.5, -0.5, 0.0])
        } else {
            far
        };
        let tolerance = r.next_u32();
        c.bus.write32(GAME_GP - 0x2de0, tolerance);
        c.bus.write32(GAME_GP - 0x2dd8, tolerance ^ 0x0040_0000);
        c.bus.write32(GAME_GP - 0x2ddc, far);
        c.bus.write32(GAME_GP - 0x2dd4, none);

        // The triangle test's answers (the whole `v0`: sometimes only the high word is set).
        for k in 0..SCRIPT_SLOTS {
            let at = SCRIPT + SCRIPT_SLOT * k;
            let rnd = r.next_u32();
            let lo = pick(r, &[0, 0, 0, 1, rnd]);
            let hi = if chance(r, 6) {
                pick(r, &[0xffff_ffff, 0x8000_0000, 1])
            } else {
                0
            };
            c.bus.write32(at, lo);
            c.bus.write32(at + 4, hi);
            let (to, q) = if alias && chance(r, 2) {
                rewrite(r)
            } else {
                (0, [0; 4])
            };
            c.bus.write32(at + 8, to);
            put_vec(c, at + 0x10, q);
        }

        // The arguments: the tree exact, the quad pointers sometimes with low bits (ignored by
        // `lq`), whole registers with random upper halves.
        let ptr = |r: &mut Rng, base: u32| {
            if chance(r, 3) {
                base + r.next_u32() % 13
            } else {
                base
            }
        };
        let out_push = if alias && !chance(r, 4) {
            alias_target(r)
        } else {
            OUT_PUSH
        };
        let out_point = if alias && !chance(r, 4) {
            alias_target(r)
        } else {
            OUT_POINT
        };
        let regs = [
            (A0, TREE),
            (A1, ptr(r, P1)),
            (A2, ptr(r, P2)),
            (A3, ptr(r, P3)),
            (T0, ptr(r, NORMAL)),
            (T1, ptr(r, out_push)),
            (T2, ptr(r, out_point)),
        ];
        for (reg, v) in regs {
            let hi = if reg != A0 && chance(r, 3) {
                (r.next_u32() as u64) << 32
            } else {
                0
            };
            c.g[reg][0] = hi | v as u64;
        }
    }

    // --- The triangle test's fake (gated by `GATE`: the real body runs when it is off). ---------

    /// Logs the three vertex registers whole (+0x00), `f12` (+0x18) and the quads at `a0`..`a3`
    /// (+0x20, the last is the contact point), then applies the script's rewrite and answers the
    /// script's `v0` (low and high word).
    fn fake_triangle_intersect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_triangle_intersect),
                ssx3_ee::s10::f_0032b6a8__generated,
            );
        }
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let at = FAKE_LOG + LOG_SLOT * (n % LOG_SLOTS);
        for (i, reg) in [A0, A1, A2].into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write64(at + 8 * i as u32, v);
        }
        let f12 = c.f[12];
        c.bus.write32(at + 0x18, f12);
        for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
            let from = c.g[reg][0] as u32;
            let q = c.bus.read128(from);
            c.bus.write128(at + 0x20 + 0x10 * i as u32, q);
        }
        let s = SCRIPT + SCRIPT_SLOT * (n % SCRIPT_SLOTS);
        let (lo, hi, to) = (c.bus.read32(s), c.bus.read32(s + 4), c.bus.read32(s + 8));
        if to != 0 {
            let q = c.bus.read128(s + 0x10);
            c.bus.write128(to, q);
        }
        c.g[V0][0] = (hi as u64) << 32 | lo as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_0032B6A8),
            fake_triangle_intersect,
            prev_cell(fake_triangle_intersect),
        );
        c.bus.write32(GATE, MAGIC);
    }

    /// The whole `v0`, which the comparison reads from RAM.
    fn store_result(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_collide(c: &mut Cpu) {
        ssx3_ee::s10::f_0032a1c0__generated(c);
        store_result(c);
    }

    fn typed_collide(c: &mut Cpu) {
        a_rider_sphere_tree_collide_triangle(c);
        store_result(c);
    }

    /// A scrambled machine at the entry with the fake armed, the call counter reset, then `fix`.
    fn run(fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            old_collide,
            typed_collide,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e0a_000b, 0);
                c.pc = 0x0032_a1c0;
                arm(c);
                c.bus.write32(COUNTER, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The adapter of the value form: reads the quads the old body would read, then the core.
    fn typed_collide_value(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let tri = [1, 2, 3].map(|i| rdq(c, arg(c, i)));
        let normal = rdq(c, arg(c, 4));
        let r = rider_sphere_tree_collide_triangle_value(
            c,
            arg(c, 0),
            tri,
            normal,
            arg(c, 5),
            arg(c, 6),
        );
        done(c, ra, r.map(u32::from));
        store_result(c);
    }

    /// The value core against the old body with the real triangle test (the machine's VU0
    /// executor is the hand-written routine): leaf and children roots, the answers, push vectors
    /// and contact points the same. The old body's reads after an output store (alias scenes)
    /// are not part of the value form, so the scenes have no aliasing.
    #[test]
    fn rider_sphere_tree_collide_triangle_value_boundary() {
        fakes::boundary_mapped(
            old_collide,
            typed_collide_value,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e0a_000c, 0);
                c.pc = 0x0032_a1c0;
                ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                    .hw
                    .vu0
                    .fallback = Some(ssx3_ps2::vu::vu0lib::run);
                c.bus.write32(GATE, 0);
                c.bus.write32(COUNTER, 0);
                scene(c, &mut r, seed, seed % 3 == 0, false);
                // Whole-register pointers: the value form reads the low words only.
                for reg in [A1, A2, A3, T0, T1, T2] {
                    c.g[reg][0] = sx(c.g[reg][0] as u32);
                }
            },
            collide_value_map,
            &[],
        );
    }

    /// The old body's triangle intersection by address (the value form tests on values): not
    /// compared.
    fn collide_value_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == TRIANGLE_INTERSECT {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    // Leaf root (child mask 0). Reaches: the root early out (|dist| beyond the radius, planar
    // crafted spots and edge-case lanes), the triangle test hit (low word, and the high word
    // alone), the sphere's vertex hit, each edge's hit (a-b, a-c, b-c), the before-start and
    // past-end misses, the degenerate triangle (zero-length edges), and the leaf answer with the
    // push vector and the contact point stored (to the output pointers with low bits set).
    #[test]
    fn rider_sphere_tree_collide_triangle_leaf_boundary() {
        run(&|c, r, seed| scene(c, r, seed, true, false));
    }

    // Root with children (child masks, counts 0..40, 0xffffffff and 0x80000000 as negatives).
    // Reaches: the root hit and miss, the child loop with the mask bit clear and set, the
    // |dist| / best tests (a child nearer than the best, further than the best), the child's
    // triangle test (hit, vertex, edges, miss), the stored push and contact of each hit, the
    // best compared with the final literal (equal: 0, different: 1, and no child hit with the
    // two literals differing), and counts below 1 (the loop skipped).
    #[test]
    fn rider_sphere_tree_collide_triangle_children_boundary() {
        run(&|c, r, seed| scene(c, r, seed, false, false));
    }

    // Aliasing: the output pointers land on the normal, a vertex, the tree's centre, its
    // radius / mask / count quad, a child's centre or radius, and each other, and the callee
    // rewrites such quads (including the count and the mask) while it runs, so every reload
    // after a callback or an output store sees the new value: the next child's test, the
    // loop's count and mask, the edge tests' vertices, the leaf's normal.
    #[test]
    fn rider_sphere_tree_collide_triangle_alias_boundary() {
        run(&|c, r, seed| scene(c, r, seed, seed % 3 == 0, true));
    }
}
