//! `riderspheretree`: native intersection helpers (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-riderspheretree-11`): `CollSegment_RefineTriangleHit`
//! (`cWorldLine_IntersectSubPatch`), the Newton refinement of a line segment's hit on a bicubic
//! surface patch.
//!
//! The segment, the patch and the outputs keep their guest layout where the register-level
//! callers read them, through the named offsets below; everything else is a Rust value. The
//! function is a leaf: it refines `(u, v)` in place (four Newton steps, each followed by a new
//! surface evaluation) and writes the hit point and the unit normal.
//!
//! Guest reads keep the old order: the old body never holds `u`, `v`, the segment or the patch
//! in registers across a step. It reads the segment at the start of every step, `*u` and `*v`
//! just before each of their stores, `*u` again after both stores (the value it checks and
//! evaluates), and the patch at every evaluation, after the stores. This does the same, so
//! `u` and `v` may be one word, may sit inside the patch or the segment, and the two outputs
//! may overlap (the position is written first, the normal second), exactly as before.
//!
//! Floats: the FPU code (the powers of `u` and `v`, the adjugate, the step) goes through
//! [`FpuF32`] in the old operation order, the VU0 macro code (the matrix-vector products, the
//! four-lane dot products, the cross product, the reciprocal length) through [`VuF32`] lane by
//! lane in the old instruction order.
//!
//! Not reproduced on purpose: the cycle charges, the 0x1a0-byte stack frame, the VU0 register
//! and accumulator leftovers, the FPU register leftovers (`f20`..`f23` are saved and restored),
//! the FCC leftover, and the fourth lane of the matrix-vector products (the old body computes it
//! and never reads it). Still assumed: the objects do not overlap the 0x1a0-byte stack frame.

use crate::abi::{arg, ret};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];
/// The x, y and z lanes.
type V3 = [VuF32; 3];
/// The patch: four matrices of four rows each; a row is the lanes x, y, z.
type Patch = [[V3; 4]; 4];

// --- Guest layout. -----------------------------------------------------------------------------

/// The segment: the start point (a quad, `w` unused) and the direction (three floats).
const SEG_ORIGIN: u32 = 0x60;
const SEG_DIRECTION: u32 = 0x70;
/// The patch: four matrices of 0x40 bytes from `+0x40`, a quad per row. Matrix `k` holds the
/// coefficients of `v^(3-k)`, its row `r` those of `u^(3-r)` (lane `l` for the axis).
const PATCH_MATRICES: u32 = 0x40;
const MATRIX_SIZE: u32 = 0x40;
const ROW_SIZE: u32 = 0x10;

/// Newton steps; the segment's hit is left out of the outputs once `(u, v)` leaves [0, 1].
const STEPS: u32 = 4;
/// `3.0f`.
const THREE: FpuF32 = FpuF32(0x4040_0000);

// --- Helpers. ----------------------------------------------------------------------------------

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.lw(a) as u32)
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
}

/// A quadword (`lqc2` / `lq`: the low four address bits are ignored).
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

/// A VU result as an FPU value (the bits move through `qmfc2` / `mtc1`) and back.
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`) and `w = w - w`: the cross product `a x b`.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The four-lane vector times the four rows of `m` (`mula`, `madda`, `madda`, `madd` with the
/// lanes of `x` as the scalars): lane `l` is `r0[l]*x0 + r1[l]*x1 + r2[l]*x2 + r3[l]*x3`.
fn mtx_vec(m: &[V3; 4], x: V4) -> V3 {
    std::array::from_fn(|l| {
        let acc = m[0][l] * x[0];
        let acc = VuF32::madd(acc, m[1][l], x[1]);
        let acc = VuF32::madd(acc, m[2][l], x[2]);
        VuF32::madd(acc, m[3][l], x[3])
    })
}

/// Lane `l` of the four vectors, as one vector.
fn column(c: &[V3; 4], l: usize) -> V4 {
    [c[0][l], c[1][l], c[2][l], c[3][l]]
}

fn read_patch(c: &mut Cpu, patch: u32) -> Patch {
    std::array::from_fn(|k| {
        std::array::from_fn(|r| {
            let at = patch
                .wrapping_add(PATCH_MATRICES)
                .wrapping_add(MATRIX_SIZE * k as u32)
                .wrapping_add(ROW_SIZE * r as u32);
            let q = rdq(c, at);
            [q[0], q[1], q[2]]
        })
    })
}

// --- The surface. ------------------------------------------------------------------------------

/// The patch at `(u, v)`: the point and the partial derivatives along `u` and `v`.
struct Surface {
    pos: V3,
    du: [FpuF32; 3],
    dv: [FpuF32; 3],
}

fn evaluate(m: &Patch, u: FpuF32, v: FpuF32) -> Surface {
    let (u2, v2) = (u * u, v * v);
    let (u3, v3) = (u * u2, v * v2);
    let one = VuF32::ONE;
    let upow = [vu(u3), vu(u2), vu(u), one];
    let vpow = [vu(v3), vu(v2), vu(v), one];
    let dupow = [vu(u2 * THREE), vu(u + u), one, VuF32::ZERO];
    let dvpow = [vu(v2 * THREE), vu(v + v), one, VuF32::ZERO];
    // One product per matrix with `(u^3, u^2, u, 1)`, and with its derivative for `dP/du`.
    let cu: [V3; 4] = std::array::from_fn(|k| mtx_vec(&m[k], upow));
    let cdu: [V3; 4] = std::array::from_fn(|k| mtx_vec(&m[k], dupow));
    Surface {
        pos: std::array::from_fn(|l| vdot(column(&cu, l), vpow)),
        du: std::array::from_fn(|l| fp(vdot(vpow, column(&cdu, l)))),
        dv: std::array::from_fn(|l| fp(vdot(dvpow, column(&cu, l)))),
    }
}

/// One Newton step: solve `[dP/du dP/dv -dir] * (du, dv, t) = d` (`d = origin - P`, `n = -dir`)
/// through the 3x3 adjugate, and return the steps of `u` and `v`.
fn newton_step(s: &Surface, d: [FpuF32; 3], n: [FpuF32; 3]) -> (FpuF32, FpuF32) {
    let [dux, duy, duz] = s.du;
    let [dvx, dvy, dvz] = s.dv;
    let [nx, ny, nz] = n;
    let adj = [
        dvy * nz - dvz * ny,
        ny * duz - nz * duy,
        duy * dvz - duz * dvy,
        nx * dvz - nz * dvx,
        dux * nz - duz * nx,
        dvx * duz - dvz * dux,
        dvx * ny - dvy * nx,
        nx * duy - ny * dux,
        dux * dvy - duy * dvx,
    ];
    let det = dux * adj[0] + dvx * adj[1] + nx * adj[2];
    let inv = FpuF32::ONE.div(det);
    let m = adj.map(|a| a * inv);
    (
        m[0] * d[0] + m[3] * d[1] + m[6] * d[2],
        m[1] * d[0] + m[4] * d[1] + m[7] * d[2],
    )
}

/// `CollSegment_RefineTriangleHit(segment, patch, &u, &v, outPos, outNrm)`: Newton refinement of
/// the segment's hit on the patch from `(*u, *v)`. `*u` and `*v` are updated after every step; the
/// function returns at once (nothing written to the outputs) when a step leaves [0, 1]. After
/// four steps it writes the surface point (`w = 1`) to `outPos` and the normalised `dP/dv x dP/du`
/// to `outNrm`. Guest words are read where the old body reads them (module comment): with
/// `pu == pv`, the second read of a step sees the first store.
pub fn coll_segment_refine_triangle_hit(
    c: &mut Cpu,
    seg: u32,
    patch: u32,
    pu: u32,
    pv: u32,
    out_pos: u32,
    out_nrm: u32,
) {
    let v = rdf(c, pv);
    let u = rdf(c, pu);
    let mut s = evaluate(&read_patch(c, patch), u, v);
    for _ in 0..STEPS {
        let origin = rdq(c, seg.wrapping_add(SEG_ORIGIN));
        let dir = [
            rdf(c, seg.wrapping_add(SEG_DIRECTION)),
            rdf(c, seg.wrapping_add(SEG_DIRECTION + 4)),
            rdf(c, seg.wrapping_add(SEG_DIRECTION + 8)),
        ];
        let n = dir.map(|x| -x);
        let d: [FpuF32; 3] = std::array::from_fn(|l| fp(origin[l] - s.pos[l]));
        let (du, dv) = newton_step(&s, d, n);
        let u = rdf(c, pu) + du;
        wrf(c, pu, u);
        let v = rdf(c, pv) + dv;
        wrf(c, pv, v);
        let u = rdf(c, pu);
        if u.lt(FpuF32::ZERO) || FpuF32::ONE.lt(u) || v.lt(FpuF32::ZERO) || FpuF32::ONE.lt(v) {
            return;
        }
        s = evaluate(&read_patch(c, patch), u, v);
    }

    let lanes = |x: [FpuF32; 3]| [vu(x[0]), vu(x[1]), vu(x[2]), VuF32::ZERO];
    let cross = vcross(lanes(s.dv), lanes(s.du));
    let q = VuF32::rsqrt(VuF32::ONE, vdot(cross, cross));
    wrq(c, out_pos, [s.pos[0], s.pos[1], s.pos[2], VuF32::ONE]);
    wrq(c, out_nrm, cross.map(|x| x * q));
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_coll_segment_refine_triangle_hit(c: &mut Cpu) {
    let (seg, patch, pu, pv) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    let (out_pos, out_nrm) = (arg(c, 4), arg(c, 5));
    coll_segment_refine_triangle_hit(c, seg, patch, pu, pv, out_pos, out_nrm);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0032_e9a0,
    a_coll_segment_refine_triangle_hit,
    "CollSegment_RefineTriangleHit",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, Rng, DATA};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 320;
    const ENTRY: u32 = 0x0032_e9a0;
    // This list's magic (the machine salt; the leaf has no gated fakes, so its gate word
    // `DATA + 0x8060` is not used).
    const MAGIC: u64 = 0x5e0a_0006;
    // The words around the objects are random so a stray store (or a read of the unused fourth
    // lane of a patch row) shows in the RAM diff.
    const SCRATCH: u32 = DATA + 0x10000;
    const SCRATCH_WORDS: u32 = 0x100;
    // The segment (its start point at `+0x60`, its direction at `+0x70`), the patch (its matrices
    // from `+0x40`), the two refined parameters and the outputs; all aligned (`lq` / `sq` ignore
    // the low four address bits and plain `lw` / `sw` fault on a misaligned one).
    const SEG: u32 = SCRATCH;
    const PATCH: u32 = SCRATCH + 0x80;
    const UV_U: u32 = SCRATCH + 0x300;
    const UV_V: u32 = SCRATCH + 0x308;
    const OUT_POS: u32 = SCRATCH + 0x310;
    const OUT_NRM: u32 = SCRATCH + 0x320;
    /// A patch as the fixtures build it: matrix, row, lane x/y/z.
    type Coeffs = [[[f32; 3]; 4]; 4];

    fn unit(r: &mut Rng, lo: f32, hi: f32) -> f32 {
        lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)
    }

    fn put_f(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
    }

    fn put_patch(c: &mut Cpu, m: &Coeffs) {
        for (k, mk) in m.iter().enumerate() {
            for (r, row) in mk.iter().enumerate() {
                for (l, x) in row.iter().enumerate() {
                    let at = PATCH
                        + PATCH_MATRICES
                        + MATRIX_SIZE * k as u32
                        + ROW_SIZE * r as u32
                        + 4 * l as u32;
                    put_f(c, at, *x);
                }
            }
        }
    }

    fn put_segment(c: &mut Cpu, origin: [f32; 3], dir: [f32; 3]) {
        for i in 0..3u32 {
            put_f(c, SEG + SEG_ORIGIN + 4 * i, origin[i as usize]);
            put_f(c, SEG + SEG_DIRECTION + 4 * i, dir[i as usize]);
        }
    }

    /// An affine patch `P = o + b*u + a*v` (matrix 2 row 3 = `a`, matrix 3 row 2 = `b`, row 3 =
    /// `o`) and a segment aimed at `P(target)` at distance `t`: Newton lands on the target in one
    /// step.
    struct Scene {
        m: Coeffs,
        origin: [f32; 3],
        dir: [f32; 3],
        t: f32,
    }

    impl Scene {
        /// Move one direction component and the start point with it (the aimed hit stays).
        fn set_dir(&mut self, i: usize, x: f32) {
            self.origin[i] += (x - self.dir[i]) * self.t;
            self.dir[i] = x;
        }
    }

    fn affine(r: &mut Rng, target: (f32, f32)) -> Scene {
        let a = [
            1.0 + unit(r, -0.2, 0.2),
            unit(r, 0.0, 0.3),
            unit(r, -0.2, 0.2),
        ];
        let b = [
            unit(r, 0.0, 0.3),
            1.0 + unit(r, -0.2, 0.2),
            unit(r, 0.0, 0.4),
        ];
        let o = [unit(r, -1.0, 1.0), unit(r, -1.0, 1.0), unit(r, -1.0, 1.0)];
        let dir = [
            unit(r, 0.0, 0.4),
            unit(r, -0.3, 0.3),
            1.0 + unit(r, -0.2, 0.2),
        ];
        let t = unit(r, 0.0, 2.0);
        let mut m: Coeffs = [[[0.0; 3]; 4]; 4];
        m[2][3] = a;
        m[3][2] = b;
        m[3][3] = o;
        let origin = [0, 1, 2].map(|i| o[i] + b[i] * target.0 + a[i] * target.1 + dir[i] * t);
        Scene { m, origin, dir, t }
    }

    /// `affine` with a concave quadratic term in `u` along y (`P.y = u - 0.4 u^2`, the axes
    /// nearly decoupled): from `u0` about 0.2 the steps creep up to the root just above 1 and
    /// leave [0, 1] at the third or fourth step.
    fn concave(r: &mut Rng, u_star: f32, v_star: f32) -> Scene {
        let j = |r: &mut Rng| unit(r, -0.01, 0.01);
        let a = [1.0 + j(r), j(r), j(r)];
        let b = [j(r), 1.0 + j(r), j(r)];
        let q = [j(r), -0.4 + j(r), j(r)];
        let o = [unit(r, -1.0, 1.0), unit(r, -1.0, 1.0), unit(r, -1.0, 1.0)];
        let dir = [j(r), j(r), 1.0 + j(r)];
        let t = unit(r, 0.0, 2.0);
        let mut m: Coeffs = [[[0.0; 3]; 4]; 4];
        m[2][3] = a;
        m[3][2] = b;
        m[3][1] = q;
        m[3][3] = o;
        let origin = [0, 1, 2]
            .map(|i| o[i] + b[i] * u_star + a[i] * v_star + q[i] * (u_star * u_star) + dir[i] * t);
        Scene { m, origin, dir, t }
    }

    /// Where the fixture puts the words the function reads and stores (the aliasing cases).
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Alias {
        /// Separate words.
        None,
        /// `&u == &v`.
        SameWord,
        /// `&u == &v`, the word is a coefficient of the patch.
        SameWordInPatch,
        /// `&u` is a coefficient of the patch.
        UInPatch,
        /// `&v` is a coefficient of the patch.
        VInPatch,
        /// `&u` is a component of the segment's direction.
        UInDir,
        /// `&v` is a component of the segment's direction.
        VInDir,
        /// `outNrm` is in the same quadword as `outPos`.
        OutOverlap,
    }

    const ALIASES: [Alias; 8] = [
        Alias::None,
        Alias::SameWord,
        Alias::SameWordInPatch,
        Alias::UInPatch,
        Alias::VInPatch,
        Alias::UInDir,
        Alias::VInDir,
        Alias::OutOverlap,
    ];

    /// The fixture of one seed: all modes with all placements (the old body and the typed one run
    /// it on two fresh machines).
    fn setup(c: &mut Cpu, seed: u32) {
        setup_with(
            c,
            seed,
            seed % 10,
            ALIASES[(seed / 10) as usize % ALIASES.len()],
        );
    }

    fn setup_with(c: &mut Cpu, seed: u32, mode: u32, alias: Alias) {
        let mut r = fakes::machine(c, seed, MAGIC, 0);
        c.pc = ENTRY;
        fill(c, &mut r, SCRATCH, SCRATCH_WORDS);
        let inside = |r: &mut Rng| unit(r, 0.2, 0.8);
        let (mut u0, mut v0);
        let mut scene = match mode {
            0 => {
                // Random patch and segment: mostly leaves [0, 1] at the first step.
                let mut m: Coeffs = [[[0.0; 3]; 4]; 4];
                for x in m.iter_mut().flatten().flatten() {
                    *x = unit(&mut r, -2.0, 2.0);
                }
                let origin = [0; 3].map(|_| unit(&mut r, -2.0, 2.0));
                let dir = [0; 3].map(|_| unit(&mut r, -2.0, 2.0));
                (u0, v0) = (unit(&mut r, 0.0, 1.0), unit(&mut r, 0.0, 1.0));
                Scene {
                    m,
                    origin,
                    dir,
                    t: 0.0,
                }
            }
            1 => {
                // Edge floats everywhere (zeros of both signs, denormals, the largest
                // exponent, integers): the arithmetic and the division by (nearly) zero.
                let mut m: Coeffs = [[[0.0; 3]; 4]; 4];
                for x in m.iter_mut().flatten().flatten() {
                    *x = f32::from_bits(r.edge_f32());
                }
                let origin = [0; 3].map(|_| f32::from_bits(r.edge_f32()));
                let dir = [0; 3].map(|_| f32::from_bits(r.edge_f32()));
                if seed % 20 == 1 {
                    (u0, v0) = (unit(&mut r, 0.0, 1.0), unit(&mut r, 0.0, 1.0));
                } else {
                    (u0, v0) = (f32::from_bits(r.edge_f32()), f32::from_bits(r.edge_f32()));
                }
                Scene {
                    m,
                    origin,
                    dir,
                    t: 0.0,
                }
            }
            2 => {
                // The target is inside: all four steps and the outputs.
                (u0, v0) = (unit(&mut r, 0.1, 0.9), unit(&mut r, 0.1, 0.9));
                let target = (inside(&mut r), inside(&mut r));
                affine(&mut r, target)
            }
            3 => {
                // The target is above 1 in u (second range check).
                (u0, v0) = (unit(&mut r, 0.3, 0.7), unit(&mut r, 0.3, 0.7));
                let target = (unit(&mut r, 1.4, 2.0), inside(&mut r));
                affine(&mut r, target)
            }
            4 => {
                // The target is below 0 in v (third range check).
                (u0, v0) = (unit(&mut r, 0.3, 0.7), unit(&mut r, 0.3, 0.7));
                let target = (inside(&mut r), unit(&mut r, -1.0, -0.3));
                affine(&mut r, target)
            }
            5 => {
                // The target is below 0 in u (first range check).
                (u0, v0) = (unit(&mut r, 0.3, 0.7), unit(&mut r, 0.3, 0.7));
                let target = (unit(&mut r, -1.0, -0.3), inside(&mut r));
                affine(&mut r, target)
            }
            6 => {
                // The target is above 1 in v (fourth range check).
                (u0, v0) = (unit(&mut r, 0.3, 0.7), unit(&mut r, 0.3, 0.7));
                let target = (inside(&mut r), unit(&mut r, 1.4, 2.0));
                affine(&mut r, target)
            }
            7 => {
                // A cubic patch (every coefficient of the affine one moved a little): the four
                // steps are not exact and every power of `u` and `v` matters.
                (u0, v0) = (unit(&mut r, 0.1, 0.9), unit(&mut r, 0.1, 0.9));
                let target = (inside(&mut r), inside(&mut r));
                let mut s = affine(&mut r, target);
                for x in s.m.iter_mut().flatten().flatten() {
                    *x += unit(&mut r, -0.05, 0.05);
                }
                s
            }
            8 => {
                // A root just above 1 that the steps approach from inside: later exits.
                (u0, v0) = (unit(&mut r, 0.15, 0.25), unit(&mut r, 0.3, 0.7));
                let u_star = [1.005, 1.03, 1.1][r.next_u32() as usize % 3];
                let v_star = inside(&mut r);
                concave(&mut r, u_star, v_star)
            }
            _ => {
                // No derivative at all (the determinant is zero): the reciprocal of zero, the
                // zero normal and its reciprocal length; the constant term moves the point.
                let mut m: Coeffs = [[[0.0; 3]; 4]; 4];
                if seed % 20 == 19 {
                    m[3][3] = [0; 3].map(|_| unit(&mut r, -1.0, 1.0));
                }
                let origin = [0; 3].map(|_| unit(&mut r, -1.0, 1.0));
                let dir = [0; 3].map(|_| unit(&mut r, -1.0, 1.0));
                (u0, v0) = (unit(&mut r, 0.0, 1.0), unit(&mut r, 0.0, 1.0));
                Scene {
                    m,
                    origin,
                    dir,
                    t: 0.0,
                }
            }
        };
        // Which words are shared. A patch word is one that is zero in the affine scenes (a small
        // value there is a mild perturbation, so the first step usually stays inside).
        let pick = r.next_u32();
        let (mut pu, mut pv) = (UV_U, UV_V);
        let (out_pos, mut out_nrm) = (OUT_POS, OUT_NRM);
        let (k, row, lane) = match (pick % 4, (pick >> 2) % 4) {
            (2, 3) | (3, 1..) => (0, (pick >> 2) % 4, (pick >> 4) % 3),
            (k, row) => (k, row, (pick >> 4) % 3),
        };
        let word = PATCH + PATCH_MATRICES + MATRIX_SIZE * k + ROW_SIZE * row + 4 * lane;
        let small = unit(&mut r, 0.0, 0.15);
        let dir_i = (pick >> 8) as usize % 2;
        let dir_word = |i: usize| SEG + SEG_DIRECTION + 4 * i as u32;
        match alias {
            Alias::None => {}
            Alias::SameWord => pv = pu,
            Alias::SameWordInPatch => {
                (pu, pv) = (word, word);
                (u0, v0) = (small, small);
            }
            Alias::UInPatch => {
                pu = word;
                u0 = small;
            }
            Alias::VInPatch => {
                pv = word;
                v0 = small;
            }
            Alias::UInDir => {
                pu = dir_word(dir_i);
                scene.set_dir(dir_i, u0);
            }
            Alias::VInDir => {
                pv = dir_word(dir_i);
                scene.set_dir(dir_i, v0);
            }
            Alias::OutOverlap => out_nrm = out_pos + 4 * ((pick >> 12) % 4),
        }
        put_patch(c, &scene.m);
        put_segment(c, scene.origin, scene.dir);
        put_f(c, pu, u0);
        put_f(c, pv, v0);
        // The outputs hold sentinels: a hit overwrites them, an early return leaves them.
        for k in 0..4 {
            c.bus.write32((out_pos & !15) + 4 * k, 0xdead_0000 + k);
            c.bus.write32((out_nrm & !15) + 4 * k, 0xbeef_0000 + k);
        }
        for (reg, v) in [
            (A0, SEG),
            (A1, PATCH),
            (A2, pu),
            (A3, pv),
            (T0, out_pos),
            (T1, out_nrm),
        ] {
            c.g[reg][0] = sx(v);
        }
    }

    // Branches (the old body's paths), reached by `seed % 10`: the first step leaves [0, 1] at
    // each of the four range checks (modes 5, 3, 4, 6, and the random and edge modes at
    // whichever check they hit), a later step does (mode 8: the third or fourth), and all four
    // steps stay inside and write the outputs (modes 2, 7, 9). Mode 9 has a zero determinant (the
    // division by zero, a zero cross product and the reciprocal square root of zero); mode 1 has
    // the edge floats (zeros of both signs, denormals, exponent 255). `seed / 10 % 8` picks the
    // aliasing (`ALIASES`): the old body reads `u`, `v`, the segment and the patch from guest
    // memory where it uses them, after the stores of the steps before, and so must the typed one.
    #[test]
    fn coll_segment_refine_triangle_hit_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_0032e9a0__generated,
            a_coll_segment_refine_triangle_hit,
            SEEDS,
            &|c, seed| setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // The aliasing cases alone, on the affine scenes (modes 2 and 7), where the first step stays
    // inside and the stores of one step feed the next one's evaluation. An implementation that
    // kept `u`, `v`, the segment or the patch in locals differs here: with `&u == &v` the second
    // read of a step sees the first store (`v' = u' + dv` instead of `v + dv`), and a patch or
    // direction word is the value just stored when the next step reads it.
    fn aliased_case(seed: u32) -> (u32, usize) {
        (
            [2, 7][(seed % 2) as usize],
            1 + (seed / 2) as usize % (ALIASES.len() - 1),
        )
    }

    const ALIASED_SEEDS: u32 = 280;

    #[test]
    fn coll_segment_refine_triangle_hit_aliased() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_0032e9a0__generated,
            a_coll_segment_refine_triangle_hit,
            ALIASED_SEEDS,
            &|c, seed| {
                let (mode, alias) = aliased_case(seed);
                setup_with(c, seed, mode, ALIASES[alias])
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The cases reach past the first step (the cost of the old body: 2 * 476 + 475 and more),
    // else they would not tell the two orders apart; a full hit for `&u == &v` (it oscillates
    // between `v0` and `u* + v* - v0`) and for the overlapping outputs.
    #[test]
    fn coll_segment_refine_triangle_hit_aliased_paths() {
        let step2 = 475 + 476;
        let hit = 2239;
        let mut costs: Vec<Vec<u64>> = vec![vec![]; ALIASES.len()];
        for seed in 0..ALIASED_SEEDS {
            let (mode, alias) = aliased_case(seed);
            let mut c = crate::difftest::fresh();
            setup_with(&mut c, seed, mode, ALIASES[alias]);
            let before = c.cycles;
            ssx3_ee::s11::f_0032e9a0__generated(&mut c);
            costs[alias].push(c.cycles - before);
        }
        for (alias, seen) in costs.iter().enumerate().skip(1) {
            assert!(
                seen.iter().any(|&p| p >= step2),
                "{:?} never passed the first step (costs {seen:?})",
                ALIASES[alias]
            );
        }
        for alias in [Alias::SameWord, Alias::OutOverlap] {
            let seen = &costs[ALIASES.iter().position(|&a| a == alias).unwrap()];
            assert!(
                seen.contains(&hit),
                "{alias:?} never wrote the outputs (costs {seen:?})"
            );
        }
    }

    // The fixtures take the paths above: the total cycle cost of the old body identifies the
    // path (298 for the entry, 172 for each step's start, 4 more for each range check passed, 292
    // for a step that stays inside, 32 and 5 for the end).
    #[test]
    fn coll_segment_refine_triangle_hit_paths() {
        let exit = |step: u64, check: u64| 475 + 476 * (step - 1) + 4 * check;
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            ssx3_ee::s11::f_0032e9a0__generated(&mut c);
            seen.insert(c.cycles - before);
        }
        let hit = 2239;
        for p in [exit(1, 0), exit(1, 1), exit(1, 2), exit(1, 3), hit] {
            assert!(seen.contains(&p), "path {p} never taken (seen {seen:?})");
        }
        assert!(
            seen.iter().any(|&p| p >= exit(2, 0) && p < hit),
            "no exit after the first step (seen {seen:?})"
        );
    }
}
