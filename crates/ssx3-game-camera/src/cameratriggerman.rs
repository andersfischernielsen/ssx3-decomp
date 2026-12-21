//! `src/camera/trigger/cameratriggerman.cpp`, native: the camera trigger bound volumes. The
//! ellipsoid, box and line volumes clamp a camera point into themselves, and the line and box
//! volumes give their points in world space.
//!
//! A bound object keeps its placement in guest RAM (register-level trigger code still reads it).
//! Its world matrix is the identity translated by the position, turned about X, Y and Z, then
//! scaled; the inverse runs the steps backwards. The identity and the axes are read from guest
//! memory, where the game writes them at start-up.
//!
//! Floats: the VU0 macro code goes through [`VuF32`] lane by lane in the old instruction order
//! (the helpers of [`crate::camera_6`]), the FPU code through [`FpuF32`], so the results are
//! bit-exact with the generated bodies. Quadword loads and stores ignore the low four address
//! bits, as `lqc2`/`sqc2` do.
//!
//! Not reproduced on purpose: cycle charges and event delivery (the box clamp's slab loop), the
//! stack frames, VU0, FPR, FCC and `HI`/`LO` leftovers, and the `v0` the void clamps leave.
//! Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::camera_6::{
    fp, rdq, rotate_matrix, rotation_matrix, vadd, vdot, vecmat, vscale, vsub, vu, wrq, V4,
};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_util::math_sincos::sin_cos;

/// Four matrix rows.
type M4 = [V4; 4];

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The identity matrix and the three world axes (X, Y, Z: the up axis).
const IDENTITY: u32 = 0x004f_f1a0;
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Y: u32 = 0x004f_f150;
const AXIS_Z: u32 = 0x004f_f160;
/// The box clamp's slab normals (three quads, copied from the axes on its first call) and the
/// word that says they are set (`gp + 0x1cf8`).
const BOX_SLABS: u32 = 0x004c_5450;
const BOX_SLABS_SET: u32 = GP_BASE + 0x1cf8;

/// The bound object: the position, the angles about the world Z, X and Y axes (in that order), the
/// scale (half extents of the box, radii of the ellipsoid, the line's scale).
const B_POSITION: u32 = 0x0;
pub(crate) const B_ANGLE_Z: u32 = 0xc;
pub(crate) const B_ANGLE_X: u32 = 0x10;
pub(crate) const B_ANGLE_Y: u32 = 0x14;
pub(crate) const B_SCALE: u32 = 0x18;
/// The box's corner points (12 bytes each) and the line's two end points, in object space.
const B_CORNERS: u32 = 0x28;
const CORNER_SIZE: u32 = 0xc;
const LINE_START: u32 = 0x2c;
const LINE_END: u32 = 0x38;

// --- Helpers. ----------------------------------------------------------------------------------

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.lw(a) as u32)
}

/// Three floats at `a` with `w`: a point loaded word by word (`lwc1`) into a quad.
pub(crate) fn point3(c: &mut Cpu, a: u32, w: VuF32) -> V4 {
    let x = rdf(c, a);
    let y = rdf(c, a.wrapping_add(4));
    let z = rdf(c, a.wrapping_add(8));
    [vu(x), vu(y), vu(z), w]
}

fn identity(c: &mut Cpu) -> M4 {
    std::array::from_fn(|k| rdq(c, IDENTITY + 0x10 * k as u32))
}

/// `m` with row 3 replaced by `m * v` (the translation).
fn translate(mut m: M4, v: V4) -> M4 {
    m[3] = vecmat(&m, v);
    m
}

/// Every row `i` of `m` times `s[i]` (`vmulx`/`vmuly`/`vmulz`/`vmulw`).
fn scale(m: M4, s: V4) -> M4 {
    std::array::from_fn(|i| vscale(m[i], s[i]))
}

/// `m` turned by `angle` about the axis at `axis`: the axis-angle matrix built from the sine and
/// cosine, times `m`.
fn rotate(c: &mut Cpu, m: M4, axis: u32, angle: FpuF32) -> M4 {
    let (sin, cos) = sin_cos(angle);
    let a = rdq(c, axis);
    rotate_matrix(&m, &rotation_matrix(sin, cos, fp(a[0]), fp(a[1]), fp(a[2])))
}

/// The bound object's world matrix: the position, the angles about X, Y and Z, then the scale
/// when `scaled`.
fn to_world(c: &mut Cpu, b: u32, scaled: bool) -> M4 {
    let m = identity(c);
    let pos = point3(c, b.wrapping_add(B_POSITION), VuF32::ONE);
    let m = translate(m, pos);
    let ax = rdf(c, b.wrapping_add(B_ANGLE_X));
    let m = rotate(c, m, AXIS_X, ax);
    let ay = rdf(c, b.wrapping_add(B_ANGLE_Y));
    let m = rotate(c, m, AXIS_Y, ay);
    let az = rdf(c, b.wrapping_add(B_ANGLE_Z));
    let m = rotate(c, m, AXIS_Z, az);
    if !scaled {
        return m;
    }
    let s = point3(c, b.wrapping_add(B_SCALE), VuF32::ONE);
    scale(m, s)
}

/// The inverse placement: the reciprocal scale first when `scaled` (`1.0 / s` on the FPU), the
/// negated angles about Z, Y and X, then the negated position.
fn to_object(c: &mut Cpu, b: u32, scaled: bool) -> M4 {
    let mut m = identity(c);
    if scaled {
        let s = point3(c, b.wrapping_add(B_SCALE), VuF32::ONE);
        let inv = |v: VuF32| vu(FpuF32::ONE.div(fp(v)));
        m = scale(m, [inv(s[0]), inv(s[1]), inv(s[2]), VuF32::ONE]);
    }
    let az = rdf(c, b.wrapping_add(B_ANGLE_Z));
    let m = rotate(c, m, AXIS_Z, -az);
    let ay = rdf(c, b.wrapping_add(B_ANGLE_Y));
    let m = rotate(c, m, AXIS_Y, -ay);
    let ax = rdf(c, b.wrapping_add(B_ANGLE_X));
    let m = rotate(c, m, AXIS_X, -ax);
    let pos = point3(c, b.wrapping_add(B_POSITION), VuF32::ONE);
    let neg = [
        vu(-fp(pos[0])),
        vu(-fp(pos[1])),
        vu(-fp(pos[2])),
        VuF32::ONE,
    ];
    translate(m, neg)
}

/// `v` scaled to unit length: `vrsqrt Q, vf0w, vf4x` of the four-lane dot product (one rounding
/// of `1 / sqrt(d)`), then `vmulq`.
fn normalise(v: V4) -> V4 {
    vscale(v, VuF32::rsqrt(VuF32::ONE, vdot(v, v)))
}

/// One face of a box slab: when `p` is past the face (`d = dot(n, from) > 0`, the FPU's
/// `c.lt.s` against `+0`), `p` moves back by `n * d`.
fn push_back(p: V4, n: V4, from: V4) -> V4 {
    let d = vdot(n, from);
    if FpuF32::ZERO.lt(fp(d)) {
        vsub(p, vscale(n, d))
    } else {
        p
    }
}

/// Store a clamped point: the quad, then `w = 1.0` as a word at `point + 0xc` (outside the quad
/// when `point` is off the quad boundary).
fn store_point(c: &mut Cpu, point: u32, v: V4) {
    wrq(c, point, v);
    c.sw(point.wrapping_add(0xc), VuF32::ONE.0 as u64);
}

// --- The clamps. -------------------------------------------------------------------------------

/// `void CameraEllipseBoundObj_ClampPoint(BoundObjEllipse* b, Vec4* point)` (0x16e560): pulls a
/// point outside the ellipsoid onto its surface. The point (with its own `w`) is taken into the
/// unit sphere's space; at a squared length (FPU `x*x + y*y`, `+ z*z`) under `1.0` it is inside
/// and left as it is. Otherwise its `xyz` (`w = 0`) is normalised (`vrsqrt` of the four-lane
/// dot product), given `w = 1` and taken back to world space; `w` is stored as `1.0`.
pub fn camera_ellipse_bound_obj_clamp_point(c: &mut Cpu, b: u32, point: u32) {
    let m = to_object(c, b, true);
    let p = rdq(c, point);
    let mut v = vecmat(&m, p);
    v[3] = VuF32::ZERO;
    let (x, y, z) = (fp(v[0]), fp(v[1]), fp(v[2]));
    if (x * x + y * y + z * z).lt(FpuF32::ONE) {
        return;
    }
    let mut unit = normalise(v);
    unit[3] = VuF32::ONE;
    let m = to_world(c, b, true);
    let out = vecmat(&m, unit);
    store_point(c, point, out);
}

/// `void CameraBoxBoundObj_ClampPoint(BoundObjBox* b, Vec4* point)` (0x16f068): pulls a point
/// into the box. The point is taken into the box's frame (`w = 1`, no scale), then against each
/// of the three slab normals `n` (copied from the axes on the first call): past the low face
/// (`dot(-n, p0 + extent) > 0`) the point moves back along `-n` by that distance, past the high
/// face (`dot(n, p0 - extent) > 0`) along `n`. `p0` is the point before the loop, not the moved
/// one: the normals need not be orthogonal, so an earlier move could change a later distance.
/// The point goes back out with the box's world matrix; `w = 1.0`.
pub fn camera_box_bound_obj_clamp_point(c: &mut Cpu, b: u32, point: u32) {
    let m = to_object(c, b, false);
    let p = rdq(c, point);
    let mut local = vecmat(&m, p);
    local[3] = VuF32::ONE;
    let size = point3(c, b.wrapping_add(B_SCALE), VuF32::ONE);
    let low = [
        vu(-fp(size[0])),
        vu(-fp(size[1])),
        vu(-fp(size[2])),
        VuF32::ONE,
    ];
    let above_low = vsub(local, low);
    let size = point3(c, b.wrapping_add(B_SCALE), VuF32::ONE);
    let above_high = vsub(local, size);
    if c.lw(BOX_SLABS_SET) == 0 {
        let x = c.bus.read128(AXIS_X);
        let y = c.bus.read128(AXIS_Y);
        let z = c.bus.read128(AXIS_Z);
        c.bus.write128(BOX_SLABS, x);
        c.bus.write128(BOX_SLABS + 0x20, z);
        c.bus.write128(BOX_SLABS + 0x10, y);
        c.sw(BOX_SLABS_SET, 1);
    }
    const MINUS_ONE: VuF32 = VuF32(0xbf80_0000);
    for k in 0..3 {
        let slab = BOX_SLABS + 0x10 * k;
        let out = vscale(rdq(c, slab), MINUS_ONE);
        local = push_back(local, out, above_low);
        let n = rdq(c, slab);
        local = push_back(local, n, above_high);
    }
    let m = to_world(c, b, false);
    let out = vecmat(&m, local);
    store_point(c, point, out);
}

/// `void CameraLineBoundObj_ClampPoint(BoundObjLine* b, Vec4* point)` (0x16fbb8): projects a
/// point onto the line through the volume's two end points in world space: `start + d * t`, with
/// `d = end - start` and `t = dot(point - start, d) / dot(d, d)` (four-lane VU dot products, the
/// FPU division). All four lanes are stored.
pub fn camera_line_bound_obj_clamp_point(c: &mut Cpu, b: u32, point: u32) {
    let m = to_world(c, b, true);
    let start = point3(c, b.wrapping_add(LINE_START), VuF32::ONE);
    let start = vecmat(&m, start);
    let end = point3(c, b.wrapping_add(LINE_END), VuF32::ONE);
    let end = vecmat(&m, end);
    let d = vsub(end, start);
    let e = vsub(rdq(c, point), start);
    let t = fp(vdot(e, d)).div(fp(vdot(d, d)));
    wrq(c, point, vadd(start, vscale(d, vu(t))));
}

// --- The world points. -------------------------------------------------------------------------

/// `Vec4 CameraLineBoundObj_GetWorldStart(BoundObjLine* b)` (0x170240, the result through `out`):
/// the line's start point in world space.
pub fn camera_line_bound_obj_get_world_start(c: &mut Cpu, out: u32, b: u32) {
    world_point(c, out, b, b.wrapping_add(LINE_START));
}

/// `Vec4 CameraLineBoundObj_GetWorldEnd(BoundObjLine* b)` (0x1707b0): the end point.
pub fn camera_line_bound_obj_get_world_end(c: &mut Cpu, out: u32, b: u32) {
    world_point(c, out, b, b.wrapping_add(LINE_END));
}

/// `Vec4 CameraBoundObj_GetWorldPoint(BoundObjBox* b, int corner)` (0x170d20): corner `corner`
/// (`b + 0x28 + 12 * corner`, 32-bit arithmetic) in world space.
pub fn camera_bound_obj_get_world_point(c: &mut Cpu, out: u32, b: u32, corner: i32) {
    let at = b
        .wrapping_add(corner.wrapping_mul(CORNER_SIZE as i32) as u32)
        .wrapping_add(B_CORNERS);
    world_point(c, out, b, at);
}

/// The object-space point at `at` (`w = 1`) through `b`'s scaled world matrix, into `out`.
fn world_point(c: &mut Cpu, out: u32, b: u32, at: u32) {
    let m = to_world(c, b, true);
    let p = point3(c, at, VuF32::ONE);
    wrq(c, out, vecmat(&m, p));
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_camera_ellipse_bound_obj_clamp_point(c: &mut Cpu) {
    camera_ellipse_bound_obj_clamp_point(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_camera_box_bound_obj_clamp_point(c: &mut Cpu) {
    camera_box_bound_obj_clamp_point(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_camera_line_bound_obj_clamp_point(c: &mut Cpu) {
    camera_line_bound_obj_clamp_point(c, arg(c, 0), arg(c, 1));
    ret(c);
}

/// The world-point getters return `out`: the whole 64-bit `a0`, as the generated bodies move it.
fn a_camera_line_bound_obj_get_world_start(c: &mut Cpu) {
    let out = arg64(c, 0);
    camera_line_bound_obj_get_world_start(c, out as u32, arg(c, 1));
    c.g[V0][0] = out;
    ret(c);
}

fn a_camera_line_bound_obj_get_world_end(c: &mut Cpu) {
    let out = arg64(c, 0);
    camera_line_bound_obj_get_world_end(c, out as u32, arg(c, 1));
    c.g[V0][0] = out;
    ret(c);
}

fn a_camera_bound_obj_get_world_point(c: &mut Cpu) {
    let out = arg64(c, 0);
    camera_bound_obj_get_world_point(c, out as u32, arg(c, 1), arg(c, 2) as i32);
    c.g[V0][0] = out;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_e560,
        a_camera_ellipse_bound_obj_clamp_point,
        "CameraEllipseBoundObj_ClampPoint",
    ),
    (
        0x0016_f068,
        a_camera_box_bound_obj_clamp_point,
        "CameraBoxBoundObj_ClampPoint",
    ),
    (
        0x0016_fbb8,
        a_camera_line_bound_obj_clamp_point,
        "CameraLineBoundObj_ClampPoint",
    ),
    (
        0x0017_0240,
        a_camera_line_bound_obj_get_world_start,
        "CameraLineBoundObj_GetWorldStart",
    ),
    (
        0x0017_07b0,
        a_camera_line_bound_obj_get_world_end,
        "CameraLineBoundObj_GetWorldEnd",
    ),
    (
        0x0017_0d20,
        a_camera_bound_obj_get_world_point,
        "CameraBoundObj_GetWorldPoint",
    ),
];

/// The formulations against the VU0 model's macro instructions (`ssx3_ee_rt::vu0` on the test
/// machine's platform), on edge-valued lanes: denormals, zeros of both signs, the largest
/// exponents, ones and ordinary values.
#[cfg(test)]
mod vu0_tests {
    use super::*;
    use crate::difftest::{fresh, Rng};
    use ssx3_ee_rt::vu0::{Src, W, X, Y, Z};

    const CASES: u32 = 20_000;

    fn lane(r: &mut Rng) -> u32 {
        match r.next_u32() % 3 {
            0 => r.edge_f32(),
            1 => [0.0f32, 1.0, -1.0, 0.5, 2.0, -3.25, 100.0, 1e-3][r.next_u32() as usize % 8]
                .to_bits(),
            _ => {
                let e = 100 + r.next_u32() % 56;
                (r.next_u32() & 0x807f_ffff) | e << 23
            }
        }
    }

    fn quad(r: &mut Rng) -> [u32; 4] {
        [lane(r), lane(r), lane(r), lane(r)]
    }

    fn v4(q: [u32; 4]) -> V4 {
        q.map(VuF32)
    }

    fn bits(v: V4) -> [u32; 4] {
        v.map(|l| l.0)
    }

    /// `vmulax`/`vmadday`/`vmaddaz`/`vmaddw` of the matrix rows in vf4..vf7 by vf8 (the
    /// translation, the point transforms and every row of the matrix products).
    #[test]
    fn vecmat_matches_vu0() {
        let mut c = fresh();
        let mut r = Rng(0xca3e_0001);
        for _ in 0..CASES {
            let rows = [quad(&mut r), quad(&mut r), quad(&mut r), quad(&mut r)];
            let v = quad(&mut r);
            for (k, row) in rows.iter().enumerate() {
                c.vu0().set_vf(4 + k, *row);
            }
            c.vu0().set_vf(8, v);
            c.vu0().mula(0b1111, 4, Src::Bc(8, X));
            c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
            c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
            c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
            let typed = vecmat(&rows.map(v4), v4(v));
            assert_eq!(bits(typed), c.vu0().vf(12), "{rows:x?} {v:x?}");
        }
    }

    /// The ellipsoid's normalisation: `vaddw.x vf6, vf0, vf0w`, `vmul`, `vadda.x`, `vmaddaz.x`,
    /// `vmaddw.x`, `vrsqrt Q, vf0w, vf4x`, `vmulq` (vf3 = the point with `w = 0`).
    #[test]
    fn normalise_matches_vu0() {
        let mut c = fresh();
        let mut r = Rng(0xca3e_0002);
        for _ in 0..CASES {
            let mut v = quad(&mut r);
            v[3] = 0;
            c.vu0().set_vf(3, v);
            c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
            c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
            c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
            c.vu0().rsqrt(0, 3, 4, 0);
            c.vu0().waitq();
            c.vu0().mul(0b1111, 5, 3, Src::Q);
            let typed = normalise(v4(v));
            assert_eq!(bits(typed), c.vu0().vf(5), "{v:x?}");
        }
    }

    /// One box slab face: the normal times `-1` (`vmulx` by a register holding `-1.0`), the
    /// four-lane dot product with the offset point into `f0` (`qmfc2`, `mtc1`), the FPU's
    /// `c.lt.s` against `+0` and, when it holds, the move `p - n * d` (`vmulx`, `vsub`).
    #[test]
    fn slab_step_matches_vu0() {
        let mut c = fresh();
        let mut r = Rng(0xca3e_0003);
        for _ in 0..CASES {
            let (n, a, p) = (quad(&mut r), quad(&mut r), quad(&mut r));
            c.vu0().set_vf(4, n);
            c.vu0().set_vf(3, [0xbf80_0000, 0, 0, 0]);
            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
            let neg = c.vu0().vf(5);
            c.vu0().set_vf(3, neg);
            c.vu0().set_vf(5, a);
            c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
            c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
            c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
            let d = c.vu0().vf(4)[0];
            c.f[0] = d;
            c.f[1] = 0;
            c.c_lt_s(1, 0);
            let expected = if c.fcc() {
                c.vu0().set_vf(4, neg);
                c.vu0().set_vf(3, [d, 0, 0, 0]);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.vu0().set_vf(3, p);
                let moved = c.vu0().vf(5);
                c.vu0().set_vf(4, moved);
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.vu0().vf(5)
            } else {
                p
            };
            let t_neg = vscale(v4(n), VuF32(0xbf80_0000));
            assert_eq!(bits(t_neg), neg, "{n:x?}");
            let typed = push_back(v4(p), t_neg, v4(a));
            assert_eq!(bits(typed), expected, "{n:x?} {a:x?} {p:x?}");
        }
    }
}

#[cfg(all(test, feature = "ee-reference"))]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{elf_image, put_vec, Rng, DATA, GAME_GP};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 400;
    /// The bound volumes' fixture range: the bound object, the point (the box's slab table is the
    /// game's own `BOX_SLABS`), the return word of the getters.
    pub(crate) const OBJ: u32 = DATA + 0x2_c000;
    pub(crate) const POINT: u32 = DATA + 0x2_c400;
    pub(crate) const RESULT: u32 = DATA + 0x2_c800;
    /// The box's eight corners end the object.
    const OBJ_SIZE: u32 = B_CORNERS + 8 * CORNER_SIZE;
    const MATH_SIN_COS: u32 = 0x0031_be50;

    pub(crate) fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    pub(crate) fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float: ordinary values one way or another, an edge float one time in six.
    pub(crate) fn rf(r: &mut Rng, of: &[f32]) -> u32 {
        if r.next_u32() % 6 == 0 {
            r.edge_f32()
        } else {
            pick(r, of).to_bits()
        }
    }

    pub(crate) const COORDS: [f32; 12] = [
        0.0, -0.0, 1.0, -1.0, 0.5, 3.0, -7.25, 120.0, -950.5, 4096.0, 0.001, 33.3,
    ];
    const ANGLES: [f32; 10] = [
        0.0, -0.0, 0.5, -0.5, 1.5708, 3.1416, -2.0, 6.2832, 12.0, 0.01,
    ];
    const SCALES: [f32; 10] = [1.0, 2.0, 0.5, 10.0, 100.0, 0.0, -3.0, 0.25, 7.5, 1e-3];

    /// The old body's calls of the real `Math_SinCos` leaf are not compared: the typed body calls
    /// the pure core, which `Math_SinCos`'s own boundary covers.
    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == MATH_SIN_COS {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    /// The axes and the identity, which the game fills at start-up (they are zero in the image).
    fn put_axes(c: &mut Cpu) {
        let rows = [0, 1, 2, 3].map(|k| IDENTITY + 0x10 * k);
        for (at, lane) in [AXIS_X, AXIS_Y, AXIS_Z].into_iter().zip(0..) {
            put_unit(c, at, lane);
        }
        for (at, lane) in rows.into_iter().zip(0..) {
            put_unit(c, at, lane);
        }
    }

    /// The unit vector along `lane` at `a`.
    fn put_unit(c: &mut Cpu, a: u32, lane: usize) {
        let mut v = [0; 4];
        v[lane] = 1.0f32.to_bits();
        put_vec(c, a, v);
    }

    /// The game image (`Math_SinCos`'s constants), the identity and the axes, a bound object with
    /// every field and all eight corners drawn (one seed in eight with an axis or an identity row
    /// replaced, to show both sides read them from memory) and the point (its `w` too). The point
    /// is at `POINT`, at each word off the quad boundary (the quad stores ignore the low bits),
    /// or the object itself: at its base, and at `+0xc`, where the clamps' separate `w` store
    /// lands on the scale.
    fn scene(c: &mut Cpu, r: &mut Rng, entry: u32) -> (u32, u32) {
        elf_image(c);
        c.pc = entry;
        put_axes(c);
        for k in 0..OBJ_SIZE / 4 {
            let of: &[f32] = match k {
                3..=5 => &ANGLES,
                6..=8 => &SCALES,
                _ => &COORDS,
            };
            let v = rf(r, of);
            put32(c, OBJ + 4 * k, v);
        }
        if r.next_u32() % 8 == 0 {
            let at = pick(r, &[AXIS_X, AXIS_Y, AXIS_Z, IDENTITY, IDENTITY + 0x30]);
            let v = [
                rf(r, &COORDS),
                rf(r, &COORDS),
                rf(r, &COORDS),
                rf(r, &COORDS),
            ];
            put_vec(c, at, v);
        }
        let point = match r.next_u32() % 8 {
            0 => POINT + 4,
            1 => POINT + 8,
            2 => POINT + 0xc,
            3 => OBJ,
            4 => OBJ + 0xc,
            _ => POINT,
        };
        let v = [
            rf(r, &COORDS),
            rf(r, &COORDS),
            rf(r, &COORDS),
            rf(r, &COORDS),
        ];
        put_vec(c, point & !0xf, v);
        (OBJ, point)
    }

    pub(crate) fn args(c: &mut Cpu, r: &mut Rng, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2][i]][0] = if r.next_u32() % 4 == 0 {
                (r.next_u32() as u64) << 32 | *v as u64
            } else {
                sx(*v)
            };
        }
    }

    pub(crate) fn run(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        fix: &dyn Fn(&mut Cpu, &mut Rng),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0xca3e_0000 ^ entry as u64, 0);
                fix(c, &mut r);
            },
            drop_sin_cos,
            &[],
        );
    }

    /// Branch coverage: replays every seed's fixture and asks `probe` which way each decision of
    /// the function goes there; each decision must go both ways on some seeds.
    fn reaches(
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng),
        probe: &dyn Fn(&mut Cpu) -> Vec<bool>,
    ) {
        let mut seen: Vec<[u32; 2]> = Vec::new();
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            let mut r = fakes::machine(&mut c, seed, 0xca3e_0000 ^ entry as u64, 0);
            fix(&mut c, &mut r);
            for (i, taken) in probe(&mut c).into_iter().enumerate() {
                if seen.len() <= i {
                    seen.push([0, 0]);
                }
                seen[i][taken as usize] += 1;
            }
        }
        for (i, [no, yes]) in seen.iter().enumerate() {
            assert!(
                *no > 0 && *yes > 0,
                "decision {i}: not taken {no}, taken {yes}"
            );
        }
    }

    /// The box clamp's six face decisions on the fixture (the old body's order).
    fn box_faces(c: &mut Cpu) -> Vec<bool> {
        let (b, point) = (arg(c, 0), arg(c, 1));
        let m = to_object(c, b, false);
        let p = rdq(c, point);
        let mut local = vecmat(&m, p);
        local[3] = VuF32::ONE;
        let size = point3(c, b.wrapping_add(B_SCALE), VuF32::ONE);
        let low = [
            vu(-fp(size[0])),
            vu(-fp(size[1])),
            vu(-fp(size[2])),
            VuF32::ONE,
        ];
        let (above_low, above_high) = (vsub(local, low), vsub(local, size));
        let slab = |c: &mut Cpu, k: u32| {
            if c.lw(BOX_SLABS_SET) == 0 {
                rdq(c, [AXIS_X, AXIS_Y, AXIS_Z][k as usize])
            } else {
                rdq(c, BOX_SLABS + 0x10 * k)
            }
        };
        let mut faces = Vec::new();
        for k in 0..3 {
            let n = slab(c, k);
            let out = vscale(n, VuF32(0xbf80_0000));
            faces.push(FpuF32::ZERO.lt(fp(vdot(out, above_low))));
            faces.push(FpuF32::ZERO.lt(fp(vdot(n, above_high))));
        }
        faces.push(c.lw(BOX_SLABS_SET) == 0);
        faces
    }

    /// A point exactly on the unit sphere (squared length `1.0` in the object's space): the
    /// object at the origin with no turn and unit radii, the point on an axis, within a few ulps
    /// of `1.0` where the inverse matrix (rounded `sin_cos(0)`) maps it to exactly `1.0`; its `w`
    /// is drawn (the clamp stores `w = 1`, so the surface case shows even when `xyz` come back
    /// the same). Leaves the drawn point if no candidate lands on the surface.
    fn on_surface(c: &mut Cpu, r: &mut Rng, b: u32, point: u32) {
        for k in 0..9 {
            let v = if k >= 6 { 1.0f32.to_bits() } else { 0 };
            put32(c, b + 4 * k, v);
        }
        let axis = (r.next_u32() % 3) as usize;
        let sign = pick(r, &[0u32, 0x8000_0000]);
        let w = rf(r, &COORDS);
        for bits in (0x3f7f_fff0u32..0x3f80_0010).map(|x| x | sign) {
            let mut v = [0, 0, 0, w];
            v[axis] = bits;
            put_vec(c, point & !0xf, v);
            let m = to_object(c, b, true);
            let l = vecmat(&m, rdq(c, point));
            let (x, y, z) = (fp(l[0]), fp(l[1]), fp(l[2]));
            if (x * x + y * y + z * z).eq_s(FpuF32::ONE) {
                return;
            }
        }
    }

    /// The getters' `v0` (whole) and the return `pc` into `RESULT`: the oracle compares neither.
    macro_rules! with_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v0 = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v0);
                c.bus.write32(RESULT + 8, pc);
            }
        };
    }
    pub(crate) use with_v0;

    // Branches: inside the ellipsoid (left as it is) and outside (onto the surface), with the
    // point's own `w` in the transform; zero, negative, tiny and edge radii (the reciprocal's
    // overflow); edge angles and coordinates; the point off the quad boundary and inside the
    // object; replaced axes and identity rows. Points near the surface come from coordinates at
    // the radii.
    #[test]
    fn camera_ellipse_bound_obj_clamp_point_boundary() {
        let fix = |c: &mut Cpu, r: &mut Rng| {
            let (b, p) = scene(c, r, 0x0016_e560);
            if r.next_u32() % 6 == 0 && p & !0xf != b {
                on_surface(c, r, b, p);
            }
            args(c, r, &[b, p]);
        };
        run(
            0x0016_e560,
            ssx3_ee::s02::f_0016e560__generated,
            a_camera_ellipse_bound_obj_clamp_point,
            &fix,
        );
        reaches(0x0016_e560, &fix, &|c| {
            let (b, point) = (arg(c, 0), arg(c, 1));
            let m = to_object(c, b, true);
            let p = rdq(c, point);
            let v = vecmat(&m, p);
            let (x, y, z) = (fp(v[0]), fp(v[1]), fp(v[2]));
            let len = x * x + y * y + z * z;
            vec![len.lt(FpuF32::ONE), len.eq_s(FpuF32::ONE)]
        });
    }

    // Branches: each slab's low and high face test both ways (a point inside, outside on either
    // side of each axis, past corners), the slab table copied on the first call (the flag clear)
    // or already set (then the table's own normals, drawn), edge sizes and angles, the point off
    // the quad boundary and inside the object.
    #[test]
    fn camera_box_bound_obj_clamp_point_boundary() {
        let fix = |c: &mut Cpu, r: &mut Rng| {
            let (b, p) = scene(c, r, 0x0016_f068);
            if r.next_u32() % 2 == 0 {
                put32(c, GAME_GP + 0x1cf8, 0);
            } else {
                put32(c, GAME_GP + 0x1cf8, pick(r, &[1, 0x8000_0000, 0xffff_ffff]));
                for k in 0..3 {
                    let v = [
                        rf(r, &COORDS),
                        rf(r, &COORDS),
                        rf(r, &COORDS),
                        rf(r, &COORDS),
                    ];
                    put_vec(c, BOX_SLABS + 0x10 * k, v);
                }
            }
            args(c, r, &[b, p]);
        };
        run(
            0x0016_f068,
            ssx3_ee::s02::f_0016f068__generated,
            a_camera_box_bound_obj_clamp_point,
            &fix,
        );
        reaches(0x0016_f068, &fix, &box_faces);
    }

    // The slab distances are the entry point's. The cached normals are not orthogonal: the first
    // slab moves the point (3, 0, 0) to (1, 0, 0), and the second normal (1, 1, 0) is past its
    // face from (3, 0, 0) but not from the moved point.
    #[test]
    fn camera_box_bound_obj_clamp_point_skewed_slabs_boundary() {
        let quad = |x: f32, y: f32, z: f32, w: f32| [x, y, z, w].map(f32::to_bits);
        let fix = |c: &mut Cpu, r: &mut Rng| {
            scene(c, r, 0x0016_f068);
            put_axes(c);
            for k in 0..9 {
                let v = if k * 4 >= B_SCALE {
                    1.0f32.to_bits()
                } else {
                    0
                };
                put32(c, OBJ + 4 * k, v);
            }
            put32(c, BOX_SLABS_SET, 1);
            put_vec(c, BOX_SLABS, quad(1.0, 0.0, 0.0, 0.0));
            put_vec(c, BOX_SLABS + 0x10, quad(1.0, 1.0, 0.0, 0.0));
            put_vec(c, BOX_SLABS + 0x20, quad(0.0, 0.0, 1.0, 0.0));
            put_vec(c, POINT, quad(3.0, 0.0, 0.0, 1.0));
            args(c, r, &[OBJ, POINT]);
        };
        run(
            0x0016_f068,
            ssx3_ee::s02::f_0016f068__generated,
            a_camera_box_bound_obj_clamp_point,
            &fix,
        );
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 0, 0, 0);
        fix(&mut c, &mut r);
        // Only the high faces of the first two slabs.
        let faces = [false, true, false, true, false, false, false];
        assert_eq!(box_faces(&mut c), faces);
        a_camera_box_bound_obj_clamp_point(&mut c);
        // (3, 0, 0) - 2 * (1, 0, 0) - 1 * (1, 1, 0); from the moved point it would stay (1, 0, 0).
        for (k, want) in [0.0f32, -1.0, 0.0, 1.0].into_iter().enumerate() {
            let got = f32::from_bits(c.bus.read32(POINT + 4 * k as u32));
            assert!((got - want).abs() < 1e-3, "lane {k}: {got} vs {want}");
        }
    }

    // Branches: none in the code (the projection always stores). Drawn end points, one seed in six
    // with equal ones (a zero `dot(d, d)`); edge coordinates; the point off the quad boundary and
    // inside the object.
    #[test]
    fn camera_line_bound_obj_clamp_point_boundary() {
        let equal_ends = |c: &mut Cpu| {
            let mut words = |at: u32| [0, 4, 8].map(|k| c.bus.read32(OBJ + at + k));
            words(LINE_START) == words(LINE_END)
        };
        let fix = |c: &mut Cpu, r: &mut Rng| {
            let (b, p) = scene(c, r, 0x0016_fbb8);
            if r.next_u32() % 6 == 0 {
                for k in [0, 4, 8] {
                    let w = c.bus.read32(OBJ + LINE_START + k);
                    put32(c, OBJ + LINE_END + k, w);
                }
                assert!(equal_ends(c));
            }
            args(c, r, &[b, p]);
        };
        run(
            0x0016_fbb8,
            ssx3_ee::s02::f_0016fbb8__generated,
            a_camera_line_bound_obj_clamp_point,
            &fix,
        );
        reaches(0x0016_fbb8, &fix, &|c| vec![equal_ends(c)]);
    }

    with_v0!(old_start, ssx3_ee::s02::f_00170240__generated);
    with_v0!(typed_start, a_camera_line_bound_obj_get_world_start);
    with_v0!(old_end, ssx3_ee::s02::f_001707b0__generated);
    with_v0!(typed_end, a_camera_line_bound_obj_get_world_end);
    with_v0!(old_point, ssx3_ee::s02::f_00170d20__generated);
    with_v0!(typed_point, a_camera_bound_obj_get_world_point);

    // No branches; `out` off the quad boundary or inside the object, and a whole `a0` (the
    // result `v0`) with a random upper word.
    #[test]
    fn camera_line_bound_obj_get_world_start_boundary() {
        run(0x0017_0240, old_start, typed_start, &|c, r| {
            let (b, out) = scene(c, r, 0x0017_0240);
            args(c, r, &[out, b]);
        });
    }

    #[test]
    fn camera_line_bound_obj_get_world_end_boundary() {
        run(0x0017_07b0, old_end, typed_end, &|c, r| {
            let (b, out) = scene(c, r, 0x0017_07b0);
            args(c, r, &[out, b]);
        });
    }

    // Corners 0..7, and a negative and a large index (the 32-bit multiply wraps): -1 reads the
    // words before the corners and 0x15555556 the ones at +0x30.
    #[test]
    fn camera_bound_obj_get_world_point_boundary() {
        run(0x0017_0d20, old_point, typed_point, &|c, r| {
            let (b, out) = scene(c, r, 0x0017_0d20);
            let corner = pick(r, &[0u32, 1, 2, 3, 4, 5, 6, 7, 0xffff_ffff, 0x1555_5556]);
            args(c, r, &[out, b, corner]);
        });
    }
}
