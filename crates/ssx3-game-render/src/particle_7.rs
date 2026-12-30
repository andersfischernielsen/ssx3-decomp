//! `particle_7` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-7`): the irradiance lookup wrapper and the two Bezier patch
//! tessellators.
//!
//! `Irradiance_GetEntryByName` (0x0038ac20) forwards whole 64-bit `IrradianceSet*` / `char*`
//! lanes through `Irradiance_FindIndex` (0x0038ac50) and `Irradiance_GetEntry` (0x0038abf8),
//! preserving the callee's whole 64-bit `v0` into the second call and the return value.
//!
//! The two tessellators evaluate the bicubic patch with the old VU0 macro operation order on
//! [`VuF32`] (`mula`/`madda`/`madda`/`madd`), read the control points and per-row/per-point basis
//! quads at their original points (with `lqc2`'s 16-byte alignment), store each packed `Vec3`
//! with the old `sdl`/`sdr`/`sw` grouping, and in the Alt pass 2 compute the cross product and
//! normalisation with [`FpuF32`] in the original `mul_s`/`sub_s`/`add_s`/`sqrt_s`/`div_s` order.
//! The VU0 scratch registers the old bodies leave behind (`VF1`..`VF23` and `ACC`) are published
//! through `ps2f::vu0_scratch`.
//!
//! `Irradiance_AddDynamicLight` (0x0038_a6a8): the value core [`irradiance_add_dynamic_light_at`]
//! takes the surface point by value, gets the light vector from
//! `particle_6::irradiance_{spot,point}_light_vector_at` and hands the direction and the scaled
//! colour by value to `particle_9::irradiance_add_directional_scaled_at` (what
//! `Irradiance_AddDirectional` does with unit intensity); no stack buffer, no guest call.
//!
//! `Irradiance_AddCameraRelativeLight` (0x0038_9cb8): the sun term is an owned value
//! (`irradiance_add_camera_relative_light_value`: the lobe after `Irradiance_Rotate`, whose
//! `rotate_channel` runs in Rust, and the scale `Irradiance_AddScaledW` applies); the adapter adds
//! it to the `w` lanes. Only `Math_SinCos` (two floats in an 8-byte lent buffer), `Math_Atan`,
//! `Math_Asin` and the camera's view-matrix slot remain guest calls.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers; the old
//! bodies' FPU/LO/HI leftovers and incidental `v0` of the void tessellators; event back-edge
//! delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an
//! event due); stale argument registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::cpu::{Cpu, reg::*};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::lighting;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type V3 = [FpuF32; 3];

// --- Guest functions still called by address. --------------------------------------------------

/// `Irradiance_FindIndex(IrradianceSet*, const char*)` (0x0038_ac50).
const IRRADIANCE_FIND_INDEX: u32 = 0x0038_ac50;
/// `Irradiance_GetEntry(IrradianceSet*, int)` (0x0038_abf8).
const IRRADIANCE_GET_ENTRY: u32 = 0x0038_abf8;

/// Loop back-edge heads of `BezierPatchCache_TessPositions` (0x0037_4180).
const TESS_ROW_HEAD: u32 = 0x0037_41e8;
const TESS_POINT_HEAD: u32 = 0x0037_4240;
/// Loop back-edge heads of `BezierPatchCache_TessPositionsAlt` (0x0037_4518).
const ALT_DU_ROW_HEAD: u32 = 0x0037_4590;
const ALT_DU_POINT_HEAD: u32 = 0x0037_45e8;
const ALT_DV_ROW_HEAD: u32 = 0x0037_4648;
const ALT_DV_POINT_HEAD: u32 = 0x0037_46b0;

// `BezierPatchCache` fields read by the tessellators (per LOD).
const CACHE_VALUE_BASIS: u32 = 0x190;
const CACHE_COUNT: u32 = 0x19c;
const CACHE_DERIV_BASIS: u32 = 0x310;
/// Control points start at `patch + 0x40` (16 quads).
const PATCH_CONTROL: u32 = 0x40;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_guest(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// `DynamicLight` fields.
const LIGHT_TYPE: u32 = 0x10;
const LIGHT_INTENSITY: u32 = 0x14;
const LIGHT_RANGE_START: u32 = 0x1c;
const LIGHT_COLOUR: u32 = 0x20;
const LIGHT_INNER: u32 = 0x5c;
const LIGHT_OUTER: u32 = 0x60;
const LIGHT_DIST_EXP: u32 = 0x64;
const LIGHT_CONE_EXP: u32 = 0x65;
/// `gp`-relative range constants of the spot and the point light.
const SPOT_RANGE: [u32; 3] = [0x26e4, 0x26e0, 0x26dc];
const POINT_RANGE: [u32; 3] = [0x26d8, 0x26d4, 0x26d0];

fn rd_float(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

fn gp_float(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    FpuF32(c.bus.read32(gp.wrapping_sub(off)))
}

/// `base^k` for the table exponents 0..=4 in the old multiplication order.
fn pow_small(base: FpuF32, k: u32) -> FpuF32 {
    match k {
        0 => FpuF32::ONE,
        1 => base,
        2 => base * base,
        3 => (base * base) * base,
        _ => ((base * base) * base) * base,
    }
}

/// The default exponent branch: `base^|e|` by squaring (`1/base` for a negative `e`), zero for a
/// zero base.
fn pow_signed(base: FpuF32, e: i32) -> FpuF32 {
    if base.eq_s(FpuF32::ZERO) {
        return FpuF32::ZERO;
    }
    let (mut e, mut f) = if e >= 0 {
        (e, base)
    } else {
        (0i32.wrapping_sub(e), FpuF32::ONE.div(base))
    };
    let mut acc = FpuF32::ONE;
    while e != 0 {
        if e & 1 != 0 {
            acc = acc * f;
        }
        e >>= 1;
        f = f * f;
    }
    acc
}

/// The distance attenuation shared by both light kinds: 1 inside the start of the range, else
/// `1 - (dist - start) * slope`.
fn distance_falloff(c: &mut Cpu, light: u32, dist: FpuF32, consts: [u32; 3]) -> FpuF32 {
    let range = rd_float(c, light.wrapping_add(LIGHT_RANGE_START));
    let limit = gp_float(c, consts[0]);
    if range.lt(limit) {
        return FpuF32::ONE;
    }
    let start = gp_float(c, consts[1]);
    if dist.le(start) {
        return FpuF32::ONE;
    }
    let d = dist - start;
    let slope = gp_float(c, consts[2]);
    FpuF32::ONE - d * slope
}

/// The `inv * 100` shaping term: `x` (power 1), `x^2` or `x^3` below 1.0, 1.0 above or for any
/// other exponent byte.
fn inverse_shape(c: &mut Cpu, light: u32, inv: FpuF32) -> FpuF32 {
    let x = inv * FpuF32(0x42c8_0000);
    if !x.lt(FpuF32::ONE) {
        return FpuF32::ONE;
    }
    match c.lb(light.wrapping_add(LIGHT_DIST_EXP)) as i8 {
        1 => x,
        2 => x * x,
        3 => (x * x) * x,
        _ => FpuF32::ONE,
    }
}

// --- Irradiance_AddDynamicLight (0x0038a6a8). -------------------------------------------------

/// `void Irradiance_AddDynamicLight(Irradiance* ctx, const Vec3* surf, const DynamicLight* light)`
/// (0x0038a6a8): a spot (type 1) or point (type 2) light adds a directional contribution at
/// `surf`: direction from the light-vector value, colour scaled by the intensity, the distance
/// falloff, the shaping terms (and for the spot the cone terms), clamped to `[0, 5]`. Other
/// types do nothing.
///
/// The value core: the adapter reads `surf` once.
pub fn irradiance_add_dynamic_light_at(c: &mut Cpu, ctx: u64, surf: V3, light: u32) -> R<()> {
    let ty = c.lw(light.wrapping_add(LIGHT_TYPE)) as u32 as i32;
    let (vector, scale) = match ty {
        1 => {
            let Some(v) = crate::particle_6::irradiance_spot_light_vector_at(c, surf, light) else {
                return Ok(());
            };
            let plane = v.plane;
            let outer = rd_float(c, light.wrapping_add(LIGHT_OUTER));
            if !outer.le(plane) {
                return Ok(());
            }
            let falloff = distance_falloff(c, light, v.length, SPOT_RANGE);
            let shaped = inverse_shape(c, light, v.inv);
            let intensity = rd_float(c, light.wrapping_add(LIGHT_INTENSITY));
            let mut f5 = (shaped * intensity) * falloff;
            let inner = rd_float(c, light.wrapping_add(LIGHT_INNER));
            let cone = c.lb(light.wrapping_add(LIGHT_CONE_EXP)) as i8;
            let table = (0..5).contains(&cone).then_some(cone as u32);
            if inner.le(plane) {
                let k = match table {
                    Some(k) => pow_small(plane, k),
                    None => pow_signed(plane, cone as i32),
                };
                f5 = f5 * k;
            } else {
                let k = match table {
                    Some(k) => pow_small(inner, k),
                    None => pow_signed(inner, cone as i32),
                };
                let span = inner - outer;
                let rise = plane - outer;
                f5 = f5 * k;
                f5 = f5 * rise.div(span);
            }
            (v, f5)
        }
        2 => {
            let Some(v) = crate::particle_6::irradiance_point_light_vector_at(c, surf, light)
            else {
                return Ok(());
            };
            let falloff = distance_falloff(c, light, v.length, POINT_RANGE);
            let shaped = inverse_shape(c, light, v.inv);
            let intensity = rd_float(c, light.wrapping_add(LIGHT_INTENSITY));
            (v, (shaped * intensity) * falloff)
        }
        _ => return Ok(()),
    };
    let five = FpuF32(0x40a0_0000);
    let scale = if FpuF32::ZERO.le(scale) {
        scale.min(five)
    } else {
        FpuF32::ZERO
    };
    let colour = [
        rd_float(c, light.wrapping_add(LIGHT_COLOUR)) * scale,
        rd_float(c, light.wrapping_add(LIGHT_COLOUR + 4)) * scale,
        rd_float(c, light.wrapping_add(LIGHT_COLOUR + 8)) * scale,
    ];
    let [x, y, z] = vector.dir;
    crate::particle_9::irradiance_add_directional_scaled_at(
        c,
        ctx as u32,
        colour,
        FpuF32::ONE,
        x,
        y,
        z,
    );
    Ok(())
}

// --- Irradiance_GetEntryByName (0x0038ac20). --------------------------------------------------

/// `IrradianceEntry* Irradiance_GetEntryByName(IrradianceSet* s, char* name)` (0x0038ac20):
/// `Irradiance_GetEntry(s, Irradiance_FindIndex(s, name))`. Whole 64-bit argument lanes and the
/// whole 64-bit `v0` pass through unchanged.
pub fn irradiance_get_entry_by_name(c: &mut Cpu, s: u64, name: u64) -> R<u64> {
    let index = call_guest(c, IRRADIANCE_FIND_INDEX, [s, name, 0, 0, 0, 0, 0, 0])?;
    call_guest(c, IRRADIANCE_GET_ENTRY, [s, index, 0, 0, 0, 0, 0, 0])
}

// --- Irradiance_AddCameraRelativeLight (0x00389cb8). -------------------------------------------

/// `Math_SinCos(f12, float* sin, float* cos)`, `Math_Asin(f12)` and `Math_Atan(f12)` (results of
/// the last two in `f0`).
const MATH_SIN_COS: u32 = 0x0031_be50;
const MATH_ASIN: u32 = 0x0031_c128;
const MATH_ATAN: u32 = 0x0031_c228;

/// The game's `gp` (the base of the `.sdata` constants below).
const GAME_GP: u32 = 0x004a_30f0;

/// The camera object (`gp + 0x2a90`): its view matrix is the result of slot 35 of the method
/// table at `+0x10d8`.
const CAMERA: u32 = GAME_GP + 0x2a90;
const CAMERA_VTABLE: u32 = 0x10d8;
const CAMERA_VIEW_SLOT: u32 = 35;

/// Constant vectors in the image: the pole the azimuth is measured against, the two rotation
/// axes (three floats each), the `(0, 0, 0, 1)` row, the base orientation (4x4).
const CAM_POLE: u32 = 0x004f_f140;
const CAM_AXIS_ELEVATION: u32 = 0x004f_f150;
const CAM_AXIS_AZIMUTH: u32 = 0x004f_f160;
const CAM_ORIGIN: u32 = 0x004f_f130;
const CAM_BASE_FRAME: u32 = 0x004f_f1a0;
/// The axis-swap matrix (4x4), built on the first call (a function static) and its flag.
const CAM_SWAP_MATRIX: u32 = 0x0050_0c60;
const CAM_SWAP_BUILT: u32 = GAME_GP + 0x28b4;

/// Float constants: the lobe's non-zero coefficients, the smallest usable length product, a
/// quarter and a full turn, the scale of the sun term.
const CAM_LOBE_0: u32 = GAME_GP - 0x2700;
const CAM_LOBE_2: u32 = 0x004a_43c0;
const CAM_LOBE_3: u32 = GAME_GP - 0x26fc;
const CAM_LOBE_7: u32 = GAME_GP - 0x26f8;
const CAM_MIN_NORM_PRODUCT: u32 = GAME_GP - 0x26f4;
const CAM_QUARTER_TURN: u32 = GAME_GP - 0x26f0;
const CAM_FULL_TURN: u32 = GAME_GP - 0x26ec;
const CAM_SUN_SCALE: u32 = GAME_GP - 0x26e8;

/// An `Irradiance`: ten coefficient vectors (x, y, z, w), 0xa0 bytes in guest memory.
pub const IRRADIANCE_VECTORS: usize = 10;
pub const IRRADIANCE_SIZE: u32 = 0xa0;
pub type IrradianceValue = [[FpuF32; 4]; IRRADIANCE_VECTORS];

type Mat = [V4; 4];

fn rd_word(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

fn read_mat(c: &mut Cpu, a: u32) -> Mat {
    [0, 1, 2, 3].map(|i| read_quad(c, a.wrapping_add(0x10 * i)))
}

fn scale4(v: V4, k: VuF32) -> V4 {
    v.map(|x| x * k)
}

fn sub4(a: V4, b: V4) -> V4 {
    [0, 1, 2, 3].map(|i| a[i] - b[i])
}

/// `((a.x * b.x + a.y * b.y) + a.z * b.z) + a.w * b.w`, each sum one VU add.
fn dot4(a: V4, b: V4) -> VuF32 {
    let p = [0, 1, 2, 3].map(|i| a[i] * b[i]);
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `m.row0 * v.x + m.row1 * v.y + m.row2 * v.z + m.row3 * v.w`: a multiply, then three MADDs.
fn mat_vec(m: &Mat, v: V4) -> V4 {
    [0, 1, 2, 3].map(|l| {
        let acc = m[0][l] * v[0];
        let acc = VuF32::madd(acc, m[1][l], v[1]);
        let acc = VuF32::madd(acc, m[2][l], v[2]);
        VuF32::madd(acc, m[3][l], v[3])
    })
}

/// Row `i` of the product is `a` combined by the elements of row `i` of `b`.
fn mat_mul(a: &Mat, b: &Mat) -> Mat {
    [0, 1, 2, 3].map(|i| mat_vec(a, b[i]))
}

fn transpose(m: &Mat) -> Mat {
    [0, 1, 2, 3].map(|i| [0, 1, 2, 3].map(|j| m[j][i]))
}

/// A float function of one argument (`Math_Atan`, `Math_Asin`): the argument in `f12`, the
/// result in `f0`.
fn float_call(c: &mut Cpu, f: u32, x: FpuF32) -> R<FpuF32> {
    c.f[12] = x.0;
    call_guest(c, f, [0; 8])?;
    Ok(FpuF32(c.f[0]))
}

/// The rotation of `frame` by `angle` about the axis (three floats at `axis`): Rodrigues'
/// rotation matrix with the frame's row 3 as its translation row, applied to the frame with
/// row 3 replaced by `origin`. `Math_SinCos` writes the sine and cosine to the lent 8 bytes at
/// `sin_cos` (a library call without a value core).
fn rotate_frame(
    c: &mut Cpu,
    sin_cos: u32,
    frame: &Mat,
    axis: u32,
    angle: FpuF32,
    origin: V4,
) -> R<Mat> {
    c.f[12] = angle.0;
    call_guest(
        c,
        MATH_SIN_COS,
        [
            sin_cos as u64,
            sin_cos.wrapping_add(4) as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let (sn, cs) = (rd_float(c, sin_cos), rd_float(c, sin_cos.wrapping_add(4)));
    let (x, y, z) = (
        rd_float(c, axis),
        rd_float(c, axis.wrapping_add(4)),
        rd_float(c, axis.wrapping_add(8)),
    );
    let t = FpuF32::ONE - cs;
    let (tx, ty, tz) = (t * x, t * y, t * z);
    let (sn_x, sn_y, sn_z) = (sn * x, sn * y, sn * z);
    let row = |a: FpuF32, b: FpuF32, d: FpuF32| [VuF32(a.0), VuF32(b.0), VuF32(d.0), VuF32::ZERO];
    let rot = [
        row(tx * x + cs, ty * x - sn_z, tz * x + sn_y),
        row(tx * y + sn_z, ty * y + cs, tz * y - sn_x),
        row(tx * z - sn_y, ty * z + sn_x, tz * z + cs),
        frame[3],
    ];
    let mut old = *frame;
    old[3] = origin;
    Ok(mat_mul(&rot, &old))
}

/// What `Irradiance_AddCameraRelativeLight` adds to an irradiance: `lobe[i] * scale` to the `w`
/// lane of vector `i` (`Irradiance_AddScaledW(irr, lobe, scale)`).
pub struct CameraRelativeLight {
    pub lobe: [FpuF32; IRRADIANCE_VECTORS],
    pub scale: FpuF32,
}

impl CameraRelativeLight {
    /// `dst[i].w += lobe[i] * scale` as the old `Irradiance_AddScaledW` computes it.
    pub fn add_to(&self, dst: &mut IrradianceValue) {
        for (v, lobe) in dst.iter_mut().zip(self.lobe) {
            v[3] = v[3] + lobe * self.scale;
        }
    }
}

/// `Irradiance_AddCameraRelativeLight` as a value (0x389cb8): the sun at `sun` (a position, read
/// after the camera's view call) as a zonal lobe turned toward it as the camera sees it. The lobe's
/// ten coefficients are constants; the camera's position comes from its view matrix (virtual call),
/// the unit direction to `sun` gives an elevation (`Math_Atan`) and an azimuth (`Math_Asin` of the
/// cosine against the pole, measured from the quarter turn and mirrored for negative `y`; none
/// without a horizontal part or when the length product is tiny); the base orientation, moved to
/// the camera, is rotated by both angles about their axes (`Math_SinCos`), transposed and
/// multiplied by the axis-swap matrix (built on first use, a guest-side static); its 3x3 part
/// rotates the lobe (`Irradiance_Rotate` on the `w` channel, vectors 1..=9) and the sun term is
/// `scale * k`.
pub fn irradiance_add_camera_relative_light_value(
    c: &mut Cpu,
    sun: impl FnOnce(&mut Cpu) -> V4,
    scale: FpuF32,
) -> R<CameraRelativeLight> {
    let mut lobe = [0u32; IRRADIANCE_VECTORS];
    lobe[0] = rd_word(c, CAM_LOBE_0);
    lobe[2] = rd_word(c, CAM_LOBE_2);
    lobe[3] = rd_word(c, CAM_LOBE_3);
    lobe[7] = rd_word(c, CAM_LOBE_7);

    // The camera's position in its own frame: -(view^T * view.row3), w = 1.
    let camera = rd_word(c, CAMERA);
    let view_at = crate::call::gvcall(c, camera, CAMERA_VTABLE, CAMERA_VIEW_SLOT, &[])?;
    let view = read_mat(c, view_at);
    let minus_pos = scale4(view[3], VuF32(0xbf80_0000));
    let mut eye = mat_vec(&transpose(&view), minus_pos);
    eye[3] = VuF32::ONE;

    // The unit direction to the sun; its azimuth source, the horizontal length.
    let to_sun = sub4(sun(c), eye);
    let inv_len = VuF32::rsqrt(VuF32::ONE, dot4(to_sun, to_sun));
    let mut dir = scale4(to_sun, inv_len);
    let z = FpuF32(dir[2].0);
    dir[2] = VuF32::ZERO;
    let flat_sq = dot4(dir, dir);
    let flat_len = FpuF32(VuF32::sqrt(flat_sq).0);
    let elevation = -float_call(c, MATH_ATAN, z.div(flat_len))?;

    let azimuth = if FpuF32::ZERO.lt(flat_len) {
        let pole = read_quad(c, CAM_POLE);
        let norm = (FpuF32(flat_sq.0) * FpuF32(dot4(pole, pole).0)).sqrt();
        let mut azimuth = if norm.lt(rd_float(c, CAM_MIN_NORM_PRODUCT)) {
            FpuF32::ZERO
        } else {
            let cos = FpuF32(dot4(dir, pole).0).div(norm);
            let lo = FpuF32(0xbf80_0000);
            let clamped = if lo.le(cos) { cos.min(FpuF32::ONE) } else { lo };
            rd_float(c, CAM_QUARTER_TURN) - float_call(c, MATH_ASIN, clamped)?
        };
        if FpuF32(dir[1].0).lt(FpuF32::ZERO) {
            azimuth = rd_float(c, CAM_FULL_TURN) - azimuth;
        }
        azimuth
    } else {
        FpuF32::ZERO
    };

    // The base orientation with its translation row moved to the camera, then rotated.
    let mut frame = read_mat(c, CAM_BASE_FRAME);
    let moved = mat_vec(&frame, eye);
    frame[3] = moved;
    let origin = read_quad(c, CAM_ORIGIN);
    let frame = lend(c, 8, |c, sin_cos| {
        let frame = rotate_frame(c, sin_cos, &frame, CAM_AXIS_ELEVATION, -elevation, origin)?;
        rotate_frame(c, sin_cos, &frame, CAM_AXIS_AZIMUTH, -azimuth, origin)
    })?;
    let frame = transpose(&frame);

    if rd_word(c, CAM_SWAP_BUILT) == 0 {
        const ONE: u32 = 0x3f80_0000;
        const MINUS_ONE: u32 = 0xbf80_0000;
        let rows = [
            [0, 0, ONE, 0],
            [MINUS_ONE, 0, 0, 0],
            [0, ONE, 0, 0],
            [0, 0, 0, ONE],
        ];
        for (i, w) in rows.concat().into_iter().enumerate() {
            c.bus.write32(CAM_SWAP_MATRIX + 4 * i as u32, w);
        }
        c.bus.write32(CAM_SWAP_BUILT, 1);
    }
    let swap = read_mat(c, CAM_SWAP_MATRIX);
    let basis = mat_mul(&swap, &frame);
    let mat3: [FpuF32; 9] = std::array::from_fn(|n| FpuF32(basis[n / 3][n % 3].0));

    // `Irradiance_Rotate(lobe, mat3, 3, 3)`: the `w` channel of vectors 1..=9.
    let k: [FpuF32; 9] = std::array::from_fn(|i| FpuF32(lobe[1 + i]));
    let rotated = crate::particle_8::rotate_channel(k, mat3);
    let mut out = [FpuF32(lobe[0]); IRRADIANCE_VECTORS];
    out[1..].copy_from_slice(&rotated);

    let k = rd_float(c, CAM_SUN_SCALE);
    Ok(CameraRelativeLight {
        lobe: out,
        scale: scale * k,
    })
}

/// `void Irradiance_AddCameraRelativeLight(Irradiance* irr, const Vec4* sunPos, float scale)`
/// (0x389cb8): add the value core's term to `irr`'s `w` lanes.
pub fn irradiance_add_camera_relative_light(
    c: &mut Cpu,
    irr: u32,
    sun: u32,
    scale: FpuF32,
) -> R<()> {
    let term = irradiance_add_camera_relative_light_value(c, |c| read_quad(c, sun), scale)?;
    lighting::with_irradiance(c, irr, |set| {
        for (lane, lobe) in set.vectors.iter_mut().zip(term.lobe) {
            let sum = FpuF32(lane[3].to_bits()) + lobe * term.scale;
            lane[3] = f32::from_bits(sum.0);
        }
    });
    Ok(())
}

/// `Irradiance_AddScaled` as a value (0x389590): `dst[i] += src[i] * (scale * weights)`, the
/// components rotated (x by `scale*w.y`, y by `scale*w.z`, z by `scale*w.w`, w by `scale*w.x`).
pub fn irradiance_add_scaled_value(
    dst: &mut IrradianceValue,
    src: &IrradianceValue,
    weights: [FpuF32; 4],
    scale: FpuF32,
) {
    let kw = scale * weights[3];
    let kx = scale * weights[0];
    let ky = scale * weights[1];
    let kz = scale * weights[2];
    for (d, s) in dst.iter_mut().zip(src) {
        d[0] = d[0] + s[0] * ky;
        d[1] = d[1] + s[1] * kz;
        d[2] = d[2] + s[2] * kw;
        d[3] = d[3] + s[3] * kx;
    }
}

/// Read an irradiance (ten vectors): the typed set when one lives at `at`, else the guest words.
pub fn read_irradiance(c: &mut Cpu, at: u32) -> IrradianceValue {
    let vectors = lighting::read_irradiance(c, at, |i| i.vectors);
    vectors.map(|v| v.map(|lane| FpuF32(lane.to_bits())))
}

/// Write an irradiance (ten vectors): the typed set when one lives at `at`, else the guest words.
pub fn write_irradiance(c: &mut Cpu, at: u32, value: &IrradianceValue) {
    lighting::with_irradiance(c, at, |i| {
        i.vectors = value.map(|v| v.map(|lane| f32::from_bits(lane.0)));
    });
}

// --- Bezier patch tessellation helpers. -------------------------------------------------------

/// `lqc2`: a 16-byte quadword with the low address bits ignored.
fn read_quad(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn publish_vf(c: &mut Cpu, reg: usize, v: V4) {
    vu0_scratch::set_vf(c, reg, 0b1111, as_vec4(v));
}

fn publish_acc(c: &mut Cpu, v: V4) {
    vu0_scratch::set_acc(c, 0b1111, as_vec4(v));
}

/// The old `sdl`/`sdr`/`sw` copy of a packed `Vec3` (x, y, z) to `out`, keeping the
/// read-modify-write grouping and 4-byte-aligned `sw` of the original stores.
fn store_vec3(c: &mut Cpu, out: u32, x: u32, y: u32, z: u32) {
    let rt = (x as u64) | ((y as u64) << 32);
    let a = out.wrapping_add(7);
    let s = a & 7;
    let mem = c.bus.read64(a);
    let mask = if s == 7 { 0 } else { u64::MAX << ((s + 1) * 8) };
    let v = (mem & mask) | (rt >> (56 - s * 8));
    c.bus.write64(a & !7, v);
    let a = out;
    let s = a & 7;
    let mem = c.bus.read64(a);
    let mask = if s == 0 { 0 } else { u64::MAX >> ((8 - s) * 8) };
    let v = (mem & mask) | (rt << (s * 8));
    c.bus.write64(a & !7, v);
    c.sw(out.wrapping_add(8), z as u64);
}

/// The `basis_row` VU0 sequence: the basis `w` weights the four columns of each group of
/// four control points into `VF18`..`VF21`. Returns the four rows and the final `ACC` (the
/// three-term accumulator left by the last `madd`).
fn basis_row(control: &[V4; 16], w: V4) -> ([V4; 4], V4) {
    let mut rows = [[VuF32::ZERO; 4]; 4];
    let mut acc_last = [VuF32::ZERO; 4];
    for k in 0..4 {
        let base = 4 * k;
        for l in 0..4 {
            let a0 = control[base][l] * w[0];
            let a1 = VuF32::madd(a0, control[base + 1][l], w[1]);
            let a2 = VuF32::madd(a1, control[base + 2][l], w[2]);
            rows[k][l] = VuF32::madd(a2, control[base + 3][l], w[3]);
            if k == 3 {
                acc_last[l] = a2;
            }
        }
    }
    (rows, acc_last)
}

/// The `curve_point` VU0 sequence: the basis `w` weights the four curve rows into `VF23`.
/// Returns the point and the final `ACC` (three terms).
fn curve_point(rows: &[V4; 4], w: V4) -> (V4, V4) {
    let mut point = [VuF32::ZERO; 4];
    let mut acc_last = [VuF32::ZERO; 4];
    for l in 0..4 {
        let a0 = rows[0][l] * w[0];
        let a1 = VuF32::madd(a0, rows[1][l], w[1]);
        let a2 = VuF32::madd(a1, rows[2][l], w[2]);
        point[l] = VuF32::madd(a2, rows[3][l], w[3]);
        acc_last[l] = a2;
    }
    (point, acc_last)
}

/// Pass 2 of `TessPositionsAlt` at one grid entry: `a = out[i]` (d/du), `b = d/dv`, then
/// `b x a / |b x a|` (or the raw cross product when its length is zero). FPU operations run in
/// the old `mul_s`/`sub_s`/`add_s`/`sqrt_s`/`div_s` order on [`FpuF32`].
fn normal_at(a: [FpuF32; 3], b: [FpuF32; 3]) -> [FpuF32; 3] {
    let ax = a[0];
    let ay = a[1];
    let az = a[2];
    let bx = b[0];
    let by = b[1];
    let bz = b[2];
    let f7 = by * az;
    let f5 = bz * ax;
    let f0 = bz * ay;
    let f1 = bx * az;
    let f2 = bx * ay;
    let nx = f7 - f0;
    let ny = f5 - f1;
    let f4 = by * ax;
    let sq0 = nx * nx;
    let sq1 = ny * ny;
    let nz = f2 - f4;
    let sum0 = sq0 + sq1;
    let sq2 = nz * nz;
    let sum = sum0 + sq2;
    let len = sum.sqrt();
    if len.eq_s(FpuF32::ZERO) {
        [nx, ny, nz]
    } else {
        let inv = FpuF32::ONE.div(len);
        let rz = nz * inv;
        let rx = nx * inv;
        let ry = ny * inv;
        [rx, ry, rz]
    }
}

// --- BezierPatchCache_TessPositions (0x00374180). ---------------------------------------------

/// `void BezierPatchCache_TessPositions(BezierPatchCache* cache, BezierPatch* patch, Vec3* out,
/// int lod)` (0x00374180): evaluate the bicubic patch on the LOD's `n x n` parameter grid and
/// write the packed positions row by row.
pub fn bezier_patch_cache_tess_positions(
    c: &mut Cpu,
    cache: u32,
    patch: u32,
    mut out: u32,
    lod: u32,
) {
    let slot = cache.wrapping_add(lod.wrapping_mul(4));
    let basis_ptr = c.lw(slot.wrapping_add(CACHE_VALUE_BASIS)) as u32;
    let n = c.lw(slot.wrapping_add(CACHE_COUNT)) as i64;
    let cp_addr = patch.wrapping_add(PATCH_CONTROL);
    let mut control: [V4; 16] = [[VuF32::ZERO; 4]; 16];
    for k in 0..16u32 {
        control[k as usize] = read_quad(c, cp_addr.wrapping_add(k * 0x10));
    }

    let mut last_row_w = [VuF32::ZERO; 4];
    let mut last_curve = [[VuF32::ZERO; 4]; 4];
    let mut last_point_w = [VuF32::ZERO; 4];
    let mut last_point = [VuF32::ZERO; 4];
    let mut last_acc = [VuF32::ZERO; 4];
    let mut any = false;

    let mut row = 0i64;
    while row < n {
        let row_w = read_quad(c, basis_ptr.wrapping_add((row as u32).wrapping_mul(0x10)));
        let (curve, _) = basis_row(&control, row_w);
        let mut j = 0i64;
        let mut point_ptr = basis_ptr;
        while j < n {
            let point_w = read_quad(c, point_ptr);
            let (point, acc) = curve_point(&curve, point_w);
            store_vec3(c, out, point[0].0, point[1].0, point[2].0);
            out = out.wrapping_add(0xc);
            point_ptr = point_ptr.wrapping_add(0x10);
            last_row_w = row_w;
            last_curve = curve;
            last_point_w = point_w;
            last_point = point;
            last_acc = acc;
            any = true;
            j += 1;
            if j < n && event_due(c) {
                deliver_event_here(c, TESS_POINT_HEAD);
            }
        }
        row += 1;
        if row < n && event_due(c) {
            deliver_event_here(c, TESS_ROW_HEAD);
        }
    }

    for (k, cp) in control.into_iter().enumerate() {
        publish_vf(c, 1 + k, cp);
    }
    if any {
        publish_vf(c, 17, last_row_w);
        for k in 0..4 {
            publish_vf(c, 18 + k, last_curve[k]);
        }
        publish_vf(c, 22, last_point_w);
        publish_vf(c, 23, last_point);
        publish_acc(c, last_acc);
    }
}

// --- BezierPatchCache_TessPositionsAlt (0x00374518). ------------------------------------------

/// `void BezierPatchCache_TessPositionsAlt(BezierPatchCache* cache, BezierPatch* patch,
/// Vec3* out, int lod)` (0x00374518): pass 1 writes d/du to `out`; pass 2 evaluates d/dv and
/// replaces each entry with the normalised cross product (raw when zero length).
pub fn bezier_patch_cache_tess_positions_alt(
    c: &mut Cpu,
    cache: u32,
    patch: u32,
    out: u32,
    lod: u32,
) {
    let slot = cache.wrapping_add(lod.wrapping_mul(4));
    let dbasis_ptr = c.lw(slot.wrapping_add(CACHE_DERIV_BASIS)) as u32;
    let n = c.lw(slot.wrapping_add(CACHE_COUNT)) as i64;
    let basis_ptr = c.lw(slot.wrapping_add(CACHE_VALUE_BASIS)) as u32;
    let cp_addr = patch.wrapping_add(PATCH_CONTROL);
    let mut control: [V4; 16] = [[VuF32::ZERO; 4]; 16];
    for k in 0..16u32 {
        control[k as usize] = read_quad(c, cp_addr.wrapping_add(k * 0x10));
    }

    // Pass 1: d/du into out.
    let mut out_du = out;
    let mut row = 0i64;
    while row < n {
        let row_w = read_quad(c, dbasis_ptr.wrapping_add((row as u32).wrapping_mul(0x10)));
        let (curve, _) = basis_row(&control, row_w);
        let mut j = 0i64;
        let mut point_ptr = basis_ptr;
        while j < n {
            let point_w = read_quad(c, point_ptr);
            let (point, _) = curve_point(&curve, point_w);
            store_vec3(c, out_du, point[0].0, point[1].0, point[2].0);
            out_du = out_du.wrapping_add(0xc);
            point_ptr = point_ptr.wrapping_add(0x10);
            j += 1;
            if j < n && event_due(c) {
                deliver_event_here(c, ALT_DU_POINT_HEAD);
            }
        }
        row += 1;
        if row < n && event_due(c) {
            deliver_event_here(c, ALT_DU_ROW_HEAD);
        }
    }

    // Pass 2: d/dv crossed with d/du, normalised.
    let mut out_dv = out;
    let mut last_row_w = [VuF32::ZERO; 4];
    let mut last_curve = [[VuF32::ZERO; 4]; 4];
    let mut last_point_w = [VuF32::ZERO; 4];
    let mut last_point = [VuF32::ZERO; 4];
    let mut last_acc = [VuF32::ZERO; 4];
    let mut any = false;
    row = 0i64;
    while row < n {
        let row_w = read_quad(c, basis_ptr.wrapping_add((row as u32).wrapping_mul(0x10)));
        let (curve, _) = basis_row(&control, row_w);
        let mut j = 0i64;
        let mut point_ptr = dbasis_ptr;
        while j < n {
            let point_w = read_quad(c, point_ptr);
            let (dv, acc) = curve_point(&curve, point_w);
            let a = [
                FpuF32(c.bus.read32(out_dv)),
                FpuF32(c.bus.read32(out_dv.wrapping_add(4))),
                FpuF32(c.bus.read32(out_dv.wrapping_add(8))),
            ];
            let b = [FpuF32(dv[0].0), FpuF32(dv[1].0), FpuF32(dv[2].0)];
            let nrm = normal_at(a, b);
            store_vec3(c, out_dv, nrm[0].0, nrm[1].0, nrm[2].0);
            out_dv = out_dv.wrapping_add(0xc);
            point_ptr = point_ptr.wrapping_add(0x10);
            last_row_w = row_w;
            last_curve = curve;
            last_point_w = point_w;
            last_point = dv;
            last_acc = acc;
            any = true;
            j += 1;
            if j < n && event_due(c) {
                deliver_event_here(c, ALT_DV_POINT_HEAD);
            }
        }
        row += 1;
        if row < n && event_due(c) {
            deliver_event_here(c, ALT_DV_ROW_HEAD);
        }
    }

    for (k, cp) in control.into_iter().enumerate() {
        publish_vf(c, 1 + k, cp);
    }
    if any {
        publish_vf(c, 17, last_row_w);
        for k in 0..4 {
            publish_vf(c, 18 + k, last_curve[k]);
        }
        publish_vf(c, 22, last_point_w);
        publish_vf(c, 23, last_point);
        publish_acc(c, last_acc);
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_irradiance_get_entry_by_name(c: &mut Cpu) {
    adapt(c, e_irradiance_get_entry_by_name)
}

fn e_irradiance_get_entry_by_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(irradiance_get_entry_by_name(c, a.d(0), a.d(1))?))
}

fn a_irradiance_add_dynamic_light(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (ctx, surf, light) = (arg64(c, 0), arg(c, 1), arg(c, 2));
    let point = [0, 4, 8].map(|k| rd_float(c, surf.wrapping_add(k)));
    let r = irradiance_add_dynamic_light_at(c, ctx, point, light);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_irradiance_add_camera_relative_light(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = irradiance_add_camera_relative_light(c, arg(c, 0), arg(c, 1), crate::abi::farg(c, 0));
    if r.is_ok() {
        c.g[V0][0] = 0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bezier_patch_cache_tess_positions(c: &mut Cpu) {
    adapt(c, e_bezier_patch_cache_tess_positions)
}

fn e_bezier_patch_cache_tess_positions(c: &mut Cpu, a: &Args) -> Done {
    bezier_patch_cache_tess_positions(c, a.w(0), a.w(1), a.w(2), a.w(3));
    Ok(Out::VOID)
}

fn a_bezier_patch_cache_tess_positions_alt(c: &mut Cpu) {
    adapt(c, e_bezier_patch_cache_tess_positions_alt)
}

fn e_bezier_patch_cache_tess_positions_alt(c: &mut Cpu, a: &Args) -> Done {
    bezier_patch_cache_tess_positions_alt(c, a.w(0), a.w(1), a.w(2), a.w(3));
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Irradiance_AddCameraRelativeLight called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_irradiance_add_camera_relative_light(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00389cb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_irradiance_add_camera_relative_light)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = irradiance_add_camera_relative_light(c, x0, x1, ssx3_game_base::ps2f::FpuF32(f0));
        if r.is_ok() {
            c.g[V0][0] = 0;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Irradiance_AddDynamicLight called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_irradiance_add_dynamic_light(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0038a6a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_irradiance_add_dynamic_light)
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
        let (ctx, surf, light) = (ssx3_ee_rt::cpu::sx(x0), x1, x2);
        let point = [0, 4, 8].map(|k| rd_float(c, surf.wrapping_add(k)));
        let r = irradiance_add_dynamic_light_at(c, ctx, point, light);
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_a6a8,
        a_irradiance_add_dynamic_light,
        "Irradiance_AddDynamicLight",
    ),
    (
        0x0038_ac20,
        a_irradiance_get_entry_by_name,
        "Irradiance_GetEntryByName",
    ),
    (
        0x0038_9cb8,
        a_irradiance_add_camera_relative_light,
        "Irradiance_AddCameraRelativeLight",
    ),
    (
        0x0037_4180,
        a_bezier_patch_cache_tess_positions,
        "BezierPatchCache_TessPositions",
    ),
    (
        0x0037_4518,
        a_bezier_patch_cache_tess_positions_alt,
        "BezierPatchCache_TessPositionsAlt",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_7`).
    const GATE: u32 = DATA + 0x3900;
    const MAGIC: u32 = 0x5e25_0021;

    /// Private fixture range `DATA + 0xf0_0000 .. DATA + 0xf4_0000`.
    const F: u32 = DATA + 0xf0_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x10;
    const JOURNAL: u32 = F + 0x100;
    const SET: u32 = F + 0x200;
    const NAME: u32 = F + 0x280;
    const CACHE: u32 = F + 0x400;
    const PATCH: u32 = F + 0x1000;
    const VALUE: u32 = F + 0x2000;
    const DERIV: u32 = F + 0x3000;
    const OUT: u32 = F + 0x8000;

    // CFG words of the Irradiance_GetEntryByName fixture.
    const CFG_FIND_ANS: u32 = CFG;
    const CFG_GET_ANS: u32 = CFG + 8;
    const CFG_FIND_UNWIND: u32 = CFG + 0x10;
    const CFG_GET_UNWIND: u32 = CFG + 0x14;
    const UNWOUND_PC: u32 = 0xdead_ff00;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_word(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn pick_answer(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_1234_5678,
            2 => 0x8000_0000_0000_0001,
            _ => full64(r),
        }
    }

    // --- Irradiance_GetEntryByName. -----------------------------------------------------------
    // Branches: FindIndex and GetEntry normal return with full 64-bit values; FindIndex unwind
    // (no GetEntry call); GetEntry unwind; noncanonical high words on both arguments and the
    // forwarded index; the two fake journals record the full 64-bit supplied arguments.

    fn fake_find_index(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let s = c.g[A0][0];
        let name = c.g[A1][0];
        put64(c, JOURNAL, s);
        put64(c, JOURNAL + 8, name);
        let key = c.bus.read64(CFG_FIND_ANS);
        c.g[V0][0] = key ^ s.rotate_left(17) ^ name.rotate_left(41);
        c.pc = if c.bus.read32(CFG_FIND_UNWIND) != 0 {
            UNWOUND_PC
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_get_entry(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let s = c.g[A0][0];
        let index = c.g[A1][0];
        put64(c, JOURNAL + 0x10, s);
        put64(c, JOURNAL + 0x18, index);
        let key = c.bus.read64(CFG_GET_ANS);
        c.g[V0][0] = key ^ s.rotate_right(11) ^ index.rotate_left(29);
        c.pc = if c.bus.read32(CFG_GET_UNWIND) != 0 {
            UNWOUND_PC
        } else {
            c.g[RA][0] as u32
        };
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0038_ac50, fake_find_index);
            hook(0x0038_abf8, fake_get_entry);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn new_get_entry_by_name(c: &mut Cpu) {
        a_irradiance_get_entry_by_name(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn irradiance_get_entry_by_name_boundary() {
        fakes::boundary(new_get_entry_by_name, 48, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0038_ac20, 0);
            c.pc = 0x0038_ac20;
            put64(c, RESULT, 0);
            for i in 0..(0x40 / 4) {
                put32(c, JOURNAL + 4 * i, 0);
            }
            put64(c, CFG_FIND_ANS, pick_answer(&mut r, seed));
            put64(c, CFG_GET_ANS, pick_answer(&mut r, seed / 2));
            put32(c, CFG_FIND_UNWIND, (seed % 8 == 0) as u32);
            put32(c, CFG_GET_UNWIND, (seed % 8 == 1) as u32);
            c.g[A0][0] = high_word(&mut r, seed) | SET as u64;
            c.g[A1][0] = high_word(&mut r, seed / 3) | NAME as u64;
            arm(c);
        });
    }

    // --- Bezier patch tessellators. -----------------------------------------------------------

    fn tess_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let n = match (seed / 4) % 6 {
            0 => 0u32,
            1 => 0xffff_fffe,
            2 => 1,
            3 => 2,
            4 => 3,
            _ => 4,
        };
        let lod = (r.next_u32() % 3) as u32;
        fill(c, r, CACHE, 0x340 / 4);
        for l in 0..3u32 {
            put32(c, CACHE + 0x190 + 4 * l, VALUE + 0x100 * l);
            put32(c, CACHE + 0x310 + 4 * l, DERIV + 0x100 * l);
            put32(c, CACHE + 0x19c + 4 * l, n);
        }
        for i in 0..(0x300 / 4) as u32 {
            let v = if i % 17 == 0 {
                r.edge_f32()
            } else {
                r.f32(2.0)
            };
            put32(c, VALUE + 4 * i, v);
            let v = if i % 19 == 0 {
                r.edge_f32()
            } else {
                r.f32(2.0)
            };
            put32(c, DERIV + 4 * i, v);
        }
        fill(c, r, PATCH, 0x200 / 4);
        if seed % 8 == 0 {
            for i in 0..64u32 {
                put32(c, PATCH + 0x40 + 4 * i, 0);
            }
        } else {
            for i in 0..64u32 {
                let v = if i % 7 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(50.0)
                };
                put32(c, PATCH + 0x40 + 4 * i, v);
            }
        }
        fill(c, r, OUT, 0x200 / 4);
        c.g[A0][0] = high_word(r, seed) | CACHE as u64;
        c.g[A1][0] = high_word(r, seed / 2) | PATCH as u64;
        c.g[A2][0] = high_word(r, seed / 3) | OUT as u64;
        c.g[A3][0] = high_word(r, seed / 4) | lod as u64;
    }

    /// `BezierPatchCache_TessPositions` boundary. The 96 seeds cover: `n = 0` and negative
    /// (skip loops), positive `n = 1..4` (row and point loops), zero and nonzero control points,
    /// edge floats in the basis tables, all three LOD slots, and nonzero high halves of the
    /// arguments. The event back-edge checks are not reached at 60 Hz (cycles stay far below the
    /// budget's `next_event`).
    #[test]
    fn bezier_patch_cache_tess_positions_boundary() {
        fakes::boundary_mapped(
            a_bezier_patch_cache_tess_positions,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0037_4180, 0);
                c.pc = 0x0037_4180;
                tess_fixture(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `BezierPatchCache_TessPositionsAlt` boundary. The 96 seeds cover the same `n` and LOD
    /// classes; all-zero control points take the zero-length cross-product branch of the
    /// normalisation while nonzero control points take the normalised branch. The pass 1 and
    /// pass 2 row/point event back edges are not reached at 60 Hz.
    #[test]
    fn bezier_patch_cache_tess_positions_alt_boundary() {
        fakes::boundary_mapped(
            a_bezier_patch_cache_tess_positions_alt,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0037_4518, 0);
                c.pc = 0x0037_4518;
                tess_fixture(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Irradiance_AddDynamicLight. ----------------------------------------------------------
    // `Irradiance_AddDirectional` and `Irradiance_AddDirectionalScaled` run as the real ports on
    // the old side (the slot table), so the vector values, the falloff, shaping and cone terms and
    // the clamp are all compared through the irradiance set at `OUT`. Branches: light types 0/1/2/3/-1; the spot out of range;
    // the cone test `outer <= plane` failing; the distance falloff (start-of-range, inside, past
    // the slope) for both lights; the shaping exponent bytes -1/0/1/2/3/4 with the scaled inverse
    // above and below 1; the cone exponent table (0..4), the zero-base, the negative and the
    // positive-squaring defaults, in the inner and the outer cone; the clamp below 0, in range and
    // above 5.

    const DYN_LIGHT: u32 = F + 0x2_0000;
    const DYN_SURF: u32 = F + 0x2_0100;

    fn new_add_dynamic_light(c: &mut Cpu) {
        a_irradiance_add_dynamic_light(c);
    }

    /// The typed body folds `Irradiance_SpotLightVector` / `Irradiance_PointLightVector` into
    /// value cores: the old body's calls to them run for real (their stack outputs stay in the
    /// RAM comparison, the vectors reach the irradiance set) and are not compared.
    fn dyn_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            // The old body's light-vector and AddDirectional calls; the typed side calls the cores.
            0x0038_a530 | 0x0038_a618 | 0x0038_9520 | 0x0038_9308 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    #[test]
    fn irradiance_add_dynamic_light_boundary() {
        fakes::boundary_mapped(
            new_add_dynamic_light,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0038_a6a8, 0);
                // The old body's cone-exponent jump table (`0x492e30`) is read from the image.
                crate::difftest::elf_image(c);
                c.pc = 0x0038_a6a8;
                c.g[RA][0] = ssx3_ee_rt::cpu::sx(0x0040_0000u32.wrapping_add(8 * seed));
                let f = |v: f32| v.to_bits();
                for (i, v) in [0.5f32, 1.0, 0.1, 0.5, 1.0, 0.1].into_iter().enumerate() {
                    let off = [0x26e4u32, 0x26e0, 0x26dc, 0x26d8, 0x26d4, 0x26d0][i];
                    put32(c, GAME_GP - off, f(v));
                }
                fill(c, &mut r, DYN_LIGHT, 0x80 / 4);
                let ty = [1i32, 2, 1, 2, 0, 3, 1, 2, -1, 1, 2, 1][(seed % 12) as usize];
                put32(c, DYN_LIGHT + 0x10, ty as u32);
                let sv = |r: &mut Rng, n: f32| f(((r.next_u32() % 2001) as f32 / 1000.0 - 1.0) * n);
                for k in 0..3u32 {
                    put32(c, DYN_SURF + 4 * k, sv(&mut r, 3.0));
                    // Direction (`+0x2c`) and position (`+0x38`), as `particle_6` reads them.
                    put32(c, DYN_LIGHT + 0x2c + 4 * k, sv(&mut r, 1.0));
                    put32(c, DYN_LIGHT + 0x38 + 4 * k, sv(&mut r, 3.0));
                }
                put32(
                    c,
                    DYN_LIGHT + 0x14,
                    f([0.0f32, 1.0, 2.5, -1.0][(seed / 3 % 4) as usize]),
                );
                put32(
                    c,
                    DYN_LIGHT + 0x1c,
                    f([0.25f32, 2.0, 5.0, 100.0][(seed / 5 % 4) as usize]),
                );
                for k in 0..3u32 {
                    put32(c, DYN_LIGHT + 0x20 + 4 * k, f(0.25 + k as f32));
                }
                put32(
                    c,
                    DYN_LIGHT + 0x5c,
                    f([0.0f32, 0.3, 0.9, 1.0, -0.5][(seed / 7 % 5) as usize]),
                );
                put32(
                    c,
                    DYN_LIGHT + 0x60,
                    f([0.0f32, 0.1, 0.5, -1.0][(seed / 11 % 4) as usize]),
                );
                c.bus.write8(
                    DYN_LIGHT + 0x64,
                    [0xffu8, 0, 1, 2, 3, 4, 0x7f][(seed / 13 % 7) as usize],
                );
                c.bus.write8(
                    DYN_LIGHT + 0x65,
                    [0u8, 1, 2, 3, 4, 5, 0xfd, 0x80, 7, 0x7f][(seed / 17 % 10) as usize],
                );
                c.g[A0][0] = high_word(&mut r, seed) | OUT as u64;
                c.g[A1][0] = high_word(&mut r, seed / 2) | DYN_SURF as u64;
                c.g[A2][0] = high_word(&mut r, seed / 3) | DYN_LIGHT as u64;
                // The set the light is added into: finite values, so the sum is checked.
                for k in 0..40u32 {
                    put32(c, OUT + 4 * k, sv(&mut r, 2.0));
                }
                // About half the seeds hold the set as a typed object.
                if seed % 2 == 1 {
                    c.object::<ssx3_game_base::lighting::Irradiance>(OUT);
                }
            },
            dyn_map,
            &[],
        );
    }
    // --- Irradiance_AddCameraRelativeLight. ---------------------------------------------------
    // The camera's view matrix comes from a fake method (a random this-delta); `Math_Atan`,
    // `Math_Asin` and `Math_SinCos` run for real on the image's constants, on both sides.
    // `Irradiance_Rotate` and `Irradiance_AddScaledW` are Rust values in the typed body: the old
    // body's calls to them run for real (their RAM effects stay in the diff) and are dropped from
    // the call comparison. Branches: a zero view with a sun straight above (no horizontal part),
    // a zero pole (tiny length product, no azimuth), a huge pole (the cosine outside [-1, 1]:
    // both clamps), a sun of either `y` sign, the axis-swap matrix built or not, random axes,
    // base frame, constants and swap matrix.

    const CAM_VIEW: u32 = F + 0x3_0000;
    const CAM_OBJ: u32 = F + 0x3_0100;
    const CAM_VT: u32 = F + 0x3_0200;
    const CAM_SUN: u32 = F + 0x3_0400;
    const CAM_IRR: u32 = F + 0x3_0500;
    const CAM_VANS: u32 = F + 0x3_0f00;

    fn quad(r: &mut Rng, range: f32) -> [u32; 4] {
        [r.f32(range), r.f32(range), r.f32(range), r.f32(range)]
    }

    fn put_mat(c: &mut Cpu, r: &mut Rng, at: u32, range: f32) {
        for i in 0..4 {
            let v = quad(r, range);
            crate::difftest::put_vec(c, at + 0x10 * i, v);
        }
    }

    /// The view-matrix call (target `FAKE`) moves the sun and answers the word at `CAM_VANS`; the
    /// rotation and the scaled-w add are folded into Rust (dropped); the real math callees read
    /// `f12` only, so `f13` is not compared for them.
    fn camera_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let mut x = *r;
        match r[0] as u32 {
            fakes::FAKE => {
                let y = c.bus.read32(CAM_SUN + 4);
                put32(c, CAM_SUN, y);
                return fakes::Map::AsWith(*r, c.bus.read32(CAM_VANS) as i32 as i64 as u64);
            }
            0x0038_9840 | 0x0038_9620 => return fakes::Map::Drop(0),
            MATH_ATAN | MATH_ASIN | MATH_SIN_COS => x[6] = 0,
            _ => return fakes::kernel_map(c, r),
        }
        fakes::Map::As(x)
    }

    #[test]
    fn irradiance_add_camera_relative_light_boundary() {
        fakes::boundary_mapped(
            a_irradiance_add_camera_relative_light,
            200,
            &|c, seed| {
                c.pc = 0x0038_9cb8;
                crate::difftest::elf_image(c);
                let mut r = fakes::machine(c, seed, 0x0038_9cb8, 0);
                fill(c, &mut r, crate::difftest::SP - 0x300, 0xc0);
                put32(c, CAMERA, CAM_OBJ);
                put32(c, CAM_OBJ + CAMERA_VTABLE, CAM_VT);
                let slot = CAM_VT + 8 * CAMERA_VIEW_SLOT;
                c.bus
                    .write16(slot, (r.next_u32() as i16 as i32 & !3) as u16);
                put32(c, slot + 4, fakes::FAKE);
                put32(c, CAM_VANS, CAM_VIEW);
                let overhead = seed % 5 == 0;
                if overhead {
                    for i in 0..4 {
                        crate::difftest::put_vec(c, CAM_VIEW + 0x10 * i, [0; 4]);
                    }
                } else {
                    put_mat(c, &mut r, CAM_VIEW, 2.0);
                }
                let mut sun = quad(&mut r, 100.0);
                if overhead {
                    sun[0] = 0;
                    sun[1] = 0;
                    sun[3] = 0x3f80_0000;
                }
                crate::difftest::put_vec(c, CAM_SUN, sun);
                let pole = match seed % 7 {
                    1 => [0; 4],
                    2 | 4 => quad(&mut r, 1e25),
                    _ => quad(&mut r, 1.0),
                };
                crate::difftest::put_vec(c, CAM_POLE, pole);
                for at in [CAM_AXIS_ELEVATION, CAM_AXIS_AZIMUTH, CAM_ORIGIN] {
                    let v = quad(&mut r, 1.0);
                    crate::difftest::put_vec(c, at, v);
                }
                put_mat(c, &mut r, CAM_BASE_FRAME, 2.0);
                put_mat(c, &mut r, CAM_SWAP_MATRIX, 2.0);
                put32(c, CAM_SWAP_BUILT, seed & 1);
                for i in 0..40 {
                    let v = r.f32(2.0);
                    put32(c, CAM_IRR + 4 * i, v);
                }
                c.g[A0][0] = CAM_IRR as u64;
                c.g[A1][0] = CAM_SUN as u64;
                c.f[12] = r.f32(4.0);
            },
            camera_map,
            &[],
        );
    }
}
