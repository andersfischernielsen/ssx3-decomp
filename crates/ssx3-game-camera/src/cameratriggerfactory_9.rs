//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-9`): the bounded camera algorithm's update
//! (0x1736e0), its view pose (0x173e40) and its destructor (0x1741d8).
//!
//! The algorithm stays in guest RAM where the register-level code still reads it, through named
//! offsets (`+0x20` target position, `+0x30` rider target, `+0x40` position, `+0x50` heading,
//! `+0x54` pitch, and the tuning fields through `+0x78`). Calls into code that is still
//! register-level (the rider's virtual position / velocity / front getters, `Math_Atan`,
//! `Math_SinCos`, `Mat4_ToPosQuat` and the base destructor) stay `gcall`s by address (or through
//! the vtable entries read in the old order), so the call logs match the old bodies'. Buffers a
//! callee fills or reads (the three rider vectors, the sine / cosine pairs and the view matrix)
//! are lent guest memory (`scratch::lend`), read back once into Rust values.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order (including the
//! truncating `cvt.w.s` floor correction of `Wrap`), and the VU0 macro code (vector add,
//! subtract, scale by a scalar, the four-lane length, and the matrix product / translation of
//! `GetView`) through [`VuF32`] lane by lane in the old instruction order. The `.lit4` constants
//! are read from guest memory at their `gp`-relative addresses, and the fixed vectors at
//! `0x4ff150`, `0x4ff160` and `0x4ff1a0` are read from guest memory as the old bodies do.
//!
//! Not reproduced on purpose: cycle charges, stack frames, VU0 register / accumulator
//! leftovers, FCC leftovers, and the registers the old bodies left stale for callees that do
//! not read them (the rider getters' integer tail and the `a2`/`a3` lanes of the math calls; the `f13` lane is never written by the update, and `GetView` keeps
//! the `f12`/`f13` products the rotation leaves behind). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Math_Atan(x in f12)` (the result in `f0`).
const MATH_ATAN: u32 = 0x0031_c228;
/// `Math_SinCos(sin*, cos*, angle in f12)`.
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `Mat4_ToPosQuat(tPose* out, const Mat4* matrix)`.
const MAT4_TO_POS_QUAT: u32 = 0x0031_b748;
/// `BoundedCameraAlgorithmBase_dtor(this, flags)`.
const BOUNDED_BASE_DTOR: u32 = 0x0017_32b8;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` as the game runs (the `.lit4` constants are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The identity matrix (`0x4ff1a0`), the pitch axis (`0x4ff150`) and world up / the Z axis
/// (`0x4ff160`).
const IDENTITY_MAT: u32 = 0x004f_f1a0;
const PITCH_AXIS: u32 = 0x004f_f150;
const WORLD_AXIS: u32 = 0x004f_f160;

// The bounded camera algorithm (`BoundedCameraAlgorithmBase` / `BoundedCameraAlgorithm`).
const ALGO_TARGET_POS: u32 = 0x20;
const ALGO_TARGET: u32 = 0x30;
const ALGO_POSITION: u32 = 0x40;
const ALGO_HEADING: u32 = 0x50;
const ALGO_PITCH: u32 = 0x54;
const ALGO_PITCH_MULTIPLIER: u32 = 0x58;
const ALGO_HEADING_ADJUST_RATE: u32 = 0x5c;
const ALGO_PITCH_ADJUST_RATE: u32 = 0x60;
const ALGO_HEADING_LOOK_RATE: u32 = 0x64;
const ALGO_PITCH_LOOK_RATE: u32 = 0x68;
const ALGO_HEIGHT_OFFSET: u32 = 0x6c;
const ALGO_IDEAL_DIST: u32 = 0x70;
const ALGO_LEAD_DISTANCE: u32 = 0x74;
const ALGO_PITCH_OFFSET: u32 = 0x78;
const ALGO_VTABLE: u32 = 0x10;

/// The bounded camera algorithm's vtable (`0x460000 - 0x3ba8`).
const BOUNDED_VTABLE: u32 = 0x0046_0000 - 0x3ba8;

// The rider target's virtual slots, as byte offsets into its vtable
// (`{ s16 delta; s16; fn }`): position (slot 1), velocity (slot 3) and front (slot 4).
const VT_POSITION: u32 = 0x08;
const VT_VELOCITY: u32 = 0x18;
const VT_FRONT: u32 = 0x20;

/// The `.lit4` constants the update reads, as `gp - back` addresses.
const INV_2PI_YAW: u32 = 0x63d4;
const TWO_PI_YAW: u32 = 0x63d0;
const ONE_SIXTIETH_YAW: u32 = 0x63cc;
const FIVE_THOUSAND: u32 = 0x63c8;
const SPEED_SCALE: u32 = 0x63c4;
const ONE_THIRD: u32 = 0x63c0;
const DEG_TO_RAD: u32 = 0x639c;
const INV_2PI_PITCH: u32 = 0x6398;
const TWO_PI_PITCH: u32 = 0x6394;
const ONE_SIXTIETH_PITCH: u32 = 0x6390;
const INV_2PI_HEADING: u32 = 0x637c;
const TWO_PI_HEADING: u32 = 0x6378;
const ONE_SIXTIETH_HEADING: u32 = 0x6374;
const ONE_SIXTIETH_PITCH_END: u32 = 0x6360;

/// The `Atan2` helper's constants at their old call-site-specific addresses.
#[derive(Clone, Copy)]
struct AtanConst {
    neg_half_pi: u32,
    pos_half_pi: u32,
    add_pi: u32,
    sub_pi: u32,
}

const YAW_D_ATAN: AtanConst = AtanConst {
    neg_half_pi: 0x63f4,
    pos_half_pi: 0x63f0,
    add_pi: 0x63ec,
    sub_pi: 0x63e8,
};
const YAW_C_ATAN: AtanConst = AtanConst {
    neg_half_pi: 0x63e4,
    pos_half_pi: 0x63e0,
    add_pi: 0x63dc,
    sub_pi: 0x63d8,
};
const PITCH_D_ATAN: AtanConst = AtanConst {
    neg_half_pi: 0x63bc,
    pos_half_pi: 0x63b8,
    add_pi: 0x63b4,
    sub_pi: 0x63b0,
};
const PITCH_C_ATAN: AtanConst = AtanConst {
    neg_half_pi: 0x63ac,
    pos_half_pi: 0x63a8,
    add_pi: 0x63a4,
    sub_pi: 0x63a0,
};
const YAW_E_ATAN: AtanConst = AtanConst {
    neg_half_pi: 0x638c,
    pos_half_pi: 0x6388,
    add_pi: 0x6384,
    sub_pi: 0x6380,
};
const PITCH_E_ATAN: AtanConst = AtanConst {
    neg_half_pi: 0x6370,
    pos_half_pi: 0x636c,
    add_pi: 0x6368,
    sub_pi: 0x6364,
};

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

/// A `gp`-relative `.lit4` float.
fn gp_f32(c: &mut Cpu, back: u32) -> FpuF32 {
    FpuF32(c.bus.read32(GP_BASE.wrapping_sub(back)))
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored by the original).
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

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x`,
/// `madda.x` and `madd.x` with `vf6.x = 1`.
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `sqrt(dot(a, a))` through the VU's `sqrt` (`Q`).
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// `mula` / `madda` / `madd` with the broadcast lanes of `v`: the lane-wise combination
/// `rows[0] * v.x + rows[1] * v.y + rows[2] * v.z + rows[3] * v.w`.
fn vecmat(rows: &[V4; 4], v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for (i, o) in out.iter_mut().enumerate() {
        let acc = rows[0][i] * v[0];
        let acc = VuF32::madd(acc, rows[1][i], v[1]);
        let acc = VuF32::madd(acc, rows[2][i], v[2]);
        *o = VuF32::madd(acc, rows[3][i], v[3]);
    }
    out
}

/// `m = m * rot`, each result row `vecmat(m, rot[row])`.
fn rotate_matrix(m: &[V4; 4], rot: &[V4; 4]) -> [V4; 4] {
    [
        vecmat(m, rot[0]),
        vecmat(m, rot[1]),
        vecmat(m, rot[2]),
        vecmat(m, rot[3]),
    ]
}

/// The Rodrigues matrix of an axis and `sin`/`cos`, with the stale `f12` / `f13` products the
/// old body leaves behind (`sin * ax`, `sin * az`).
struct Rotation {
    rows: [V4; 4],
    f12: FpuF32,
    f13: FpuF32,
}

fn axis_angle_rows(axis: [FpuF32; 3], sin: FpuF32, cos: FpuF32) -> Rotation {
    let [ax, ay, az] = axis;
    let t = FpuF32::ONE - cos;
    let t_ax = t * ax;
    let t_ay = t * ay;
    let t_az = t * az;
    let s_ax = sin * ax;
    let s_ay = sin * ay;
    let s_az = sin * az;
    let r00 = t_ax * ax + cos;
    let r01 = t_ay * ax - s_az;
    let r02 = t_az * ax + s_ay;
    let r10 = t_ax * ay + s_az;
    let r11 = t_ay * ay + cos;
    let r12 = t_az * ay - s_ax;
    let r20 = t_ax * az - s_ay;
    let r21 = t_ay * az + s_ax;
    let r22 = t_az * az + cos;
    let z = VuF32::ZERO;
    Rotation {
        rows: [
            [vu(r00), vu(r01), vu(r02), z],
            [vu(r10), vu(r11), vu(r12), z],
            [vu(r20), vu(r21), vu(r22), z],
            [z, z, z, VuF32::ONE],
        ],
        f12: s_ax,
        f13: s_az,
    }
}

/// `Math_SinCos(angle in f12, &sin, &cos)`: the results come back through pointers, two lent
/// guest words read back once. Returns (sin, cos).
fn sin_cos(c: &mut Cpu, angle: FpuF32) -> R<(FpuF32, FpuF32)> {
    c.f[12] = angle.0;
    lend(c, 0x10, |c, at| -> R<(FpuF32, FpuF32)> {
        gcall(c, MATH_SIN_COS, [at, at + 4])?;
        Ok((rdf(c, at), rdf(c, at + 4)))
    })
}

/// `Atan2_1736E0(y, x)`: the old body's branch structure (the `x == 0` cases return `y` or the
/// two half-pi literals; otherwise `Math_Atan(y / x)` and, when `x < 0`, ±pi).
fn atan2(c: &mut Cpu, y: FpuF32, x: FpuF32, k: &AtanConst) -> R<FpuF32> {
    if x.eq_s(FpuF32::ZERO) {
        if y.eq_s(FpuF32::ZERO) {
            return Ok(y);
        }
        if FpuF32::ZERO.le(y) {
            return Ok(gp_f32(c, k.pos_half_pi));
        }
        return Ok(gp_f32(c, k.neg_half_pi));
    }
    let ratio = y.div(x);
    c.f[12] = ratio.0;
    gcall(c, MATH_ATAN, NO_ARGS)?;
    let mut a = FpuF32(c.f[0]);
    if x.lt(FpuF32::ZERO) {
        if FpuF32::ZERO.lt(y) {
            a = a + gp_f32(c, k.add_pi);
        } else {
            a = a - gp_f32(c, k.sub_pi);
        }
    }
    Ok(a)
}

/// `ffloor_1736E0(v * inv + 0.5)`: `cvt.w.s` (truncate toward zero), `cvt.s.w`, and the
/// subtract-one correction when the truncation rounded up (negative values).
fn wrap_floor(c: &mut Cpu, v: FpuF32, inv_back: u32) -> FpuF32 {
    let scaled = v * gp_f32(c, inv_back);
    let scaled = scaled + FpuF32(0x3f00_0000);
    let trunc = FpuF32::from_i32(scaled.to_i32());
    if scaled.lt(trunc) {
        trunc - FpuF32::ONE
    } else {
        trunc
    }
}

/// `Wrap_1736E0(v) = v - floor(v / 2pi + 0.5) * 2pi`, in the old operation order.
fn wrap(c: &mut Cpu, v: FpuF32, inv_back: u32, two_pi_back: u32) -> FpuF32 {
    let floor = wrap_floor(c, v, inv_back);
    let two_pi = gp_f32(c, two_pi_back);
    let whole = floor * two_pi;
    v - whole
}

/// `Len2_1736E0(x, y) = sqrt(x * x + y * y)` through the FPU `sqrt.s`.
fn len2(x: FpuF32, y: FpuF32) -> FpuF32 {
    let xx = x * x;
    let yy = y * y;
    (xx + yy).sqrt()
}

// --- BoundedCameraAlgorithmBase_Update (0x1736e0). --------------------------------------------

/// Read a rider-target virtual slot and call it with `(out, target + delta)`: the vector it
/// fills in lent guest memory, read back once.
fn rider_getter(c: &mut Cpu, this: u32, slot: u32) -> R<V4> {
    let target = rd32(c, this + ALGO_TARGET);
    let vt = rd32(c, target);
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let func = rd32(c, vt.wrapping_add(slot + 4));
    lend(c, 0x10, |c, out| -> R<V4> {
        gcall(c, func, [out, target.wrapping_add(delta)])?;
        Ok(rdq(c, out))
    })
}

/// `void BoundedCameraAlgorithmBase_Update(BoundedCameraAlgorithmBase* self)` (0x1736e0, the
/// reference's `cTriggerAlgorithm_update`): the trigger camera's per-frame update. The focus
/// point is the rider target's position raised by `HeightOffset` along the Z axis and pushed by
/// `LeadDistance` along its front; yaw and pitch turn toward the front's direction and the
/// distance eases toward `IdealDist`; the new eye position is stored at `+0x40` and the heading
/// (`+0x50`) and pitch (`+0x54`) step toward the new direction.
pub fn bounded_camera_algorithm_base_update(c: &mut Cpu, this: u32) -> R<()> {
    let position = rider_getter(c, this, VT_POSITION)?;
    let velocity = rider_getter(c, this, VT_VELOCITY)?;
    let front = rider_getter(c, this, VT_FRONT)?;

    // focus = position + ZAxis * HeightOffset + front * LeadDistance.
    let height = VuF32(rd32(c, this + ALGO_HEIGHT_OFFSET));
    let focus = vadd(position, vscale(rdq(c, WORLD_AXIS), height));
    let lead = VuF32(rd32(c, this + ALGO_LEAD_DISTANCE));
    let focus = vadd(focus, vscale(front, lead));
    wrq(c, this + ALGO_TARGET_POS, focus);
    let to_focus = vsub(focus, rdq(c, this + ALGO_POSITION));

    // yawD = Atan2(toFocus.y, toFocus.x), yawC = Atan2(riderFront.y, riderFront.x).
    let yaw_d = atan2(c, fp(to_focus[1]), fp(to_focus[0]), &YAW_D_ATAN)?;
    let yaw_c = atan2(c, fp(front[1]), fp(front[0]), &YAW_C_ATAN)?;
    let diff = wrap(c, yaw_c, INV_2PI_YAW, TWO_PI_YAW) - yaw_d;
    let wd = wrap(c, diff, INV_2PI_YAW, TWO_PI_YAW);
    let len3 = fp(vlength(to_focus));
    let ideal = rdf(c, this + ALGO_IDEAL_DIST);
    let dd = ideal - len3;
    let heading_adjust = rdf(c, this + ALGO_HEADING_ADJUST_RATE);
    let yaw_n = yaw_d + (wd * heading_adjust) * gp_f32(c, ONE_SIXTIETH_YAW);
    let far = gp_f32(c, FIVE_THOUSAND).lt(dd.abs());
    let dist = if far {
        len3 + dd
    } else {
        let vel_len = fp(vlength(velocity));
        let k = vel_len * gp_f32(c, SPEED_SCALE) + FpuF32(0x4100_0000);
        let x = if FpuF32(0x41a0_0000).le(k) {
            (dd * k) * gp_f32(c, ONE_SIXTIETH_YAW)
        } else {
            dd * gp_f32(c, ONE_THIRD)
        };
        len3 + x
    };

    // pitchD = Atan2(-toFocus.z, Len2(toFocus.x, toFocus.y)),
    // pitchC = Atan2(riderFront.z, Len2(riderFront.x, riderFront.y)).
    let pitch_d = atan2(
        c,
        -fp(to_focus[2]),
        len2(fp(to_focus[0]), fp(to_focus[1])),
        &PITCH_D_ATAN,
    )?;
    let pitch_c = atan2(
        c,
        fp(front[2]),
        len2(fp(front[0]), fp(front[1])),
        &PITCH_C_ATAN,
    )?;

    // tp = pitchC * -PitchMultiplier + PitchOffset * deg2rad, wrapped; pitchN.
    let pitch_multiplier = rdf(c, this + ALGO_PITCH_MULTIPLIER);
    let pitch_offset = rdf(c, this + ALGO_PITCH_OFFSET);
    let term1 = pitch_c * -pitch_multiplier;
    let term2 = pitch_offset * gp_f32(c, DEG_TO_RAD);
    let tp = term1 + term2;
    let tp_floor = wrap_floor(c, tp, INV_2PI_PITCH);
    let wrapped_tp = tp - tp_floor * gp_f32(c, TWO_PI_PITCH);
    let pitch_n = pitch_d
        + ((wrapped_tp - pitch_d) * rdf(c, this + ALGO_PITCH_ADJUST_RATE))
            * gp_f32(c, ONE_SIXTIETH_PITCH);

    // dir = (cos(pitch) * cos(yaw), cos(pitch) * sin(yaw), -sin(pitch), 0).
    let (sin_yaw, cos_yaw) = sin_cos(c, yaw_n)?;
    let (sin_pitch, cos_pitch) = sin_cos(c, pitch_n)?;
    let dir_x = cos_pitch * cos_yaw;
    let dir_y = cos_pitch * sin_yaw;
    let dir_z = -sin_pitch;
    let dir = [vu(dir_x), vu(dir_y), vu(dir_z), VuF32::ZERO];

    // Position = focus - dir * dist; then n = focus - Position (re-read).
    let scaled = vscale(dir, VuF32(dist.0));
    let n = vsub(focus, scaled);
    wrq(c, this + ALGO_POSITION, n);
    let n = vsub(focus, rdq(c, this + ALGO_POSITION));

    // yawE = Atan2(n.y, n.x).
    let yaw_e = atan2(c, fp(n[1]), fp(n[0]), &YAW_E_ATAN)?;

    // Heading += Wrap(yawE - Heading) * HeadingLookRate / 60.
    let old_heading = rdf(c, this + ALGO_HEADING);
    let heading_wrap = wrap(c, yaw_e - old_heading, INV_2PI_HEADING, TWO_PI_HEADING);
    let new_heading = old_heading
        + (heading_wrap * rdf(c, this + ALGO_HEADING_LOOK_RATE)) * gp_f32(c, ONE_SIXTIETH_HEADING);
    wr32(c, this + ALGO_HEADING, new_heading.0);

    // pitchE = Atan2(n.z, Len2(n.x, n.y)); Pitch += (pitchE - Pitch) * PitchLookRate / 60.
    let len2_n = len2(fp(n[0]), fp(n[1]));
    let pitch_e = atan2(c, fp(n[2]), len2_n, &PITCH_E_ATAN)?;
    let old_pitch = rdf(c, this + ALGO_PITCH);
    let new_pitch = old_pitch
        + ((pitch_e - old_pitch) * rdf(c, this + ALGO_PITCH_LOOK_RATE))
            * gp_f32(c, ONE_SIXTIETH_PITCH_END);
    wr32(c, this + ALGO_PITCH, new_pitch.0);
    Ok(())
}

// --- BoundedCameraAlgorithmBase_GetView (0x173e40). -------------------------------------------

/// `tPose* BoundedCameraAlgorithmBase_GetView(tPose* out, const BoundedCameraAlgorithmBase* src)`
/// (0x173e40): the view pose. `m` is the identity matrix at `0x4ff1a0` translated by the source's
/// position (`+0x40`), rotated by `-src->Pitch` (`+0x54`) about `0x4ff150` and by `src->Heading`
/// (`+0x50`) about `0x4ff160`, then turned into `out` with `Mat4_ToPosQuat`. Returns `out`.
pub fn bounded_camera_algorithm_base_get_view(c: &mut Cpu, out: u64, src: u32) -> R<u64> {
    let mut m = [
        rdq(c, IDENTITY_MAT),
        rdq(c, IDENTITY_MAT + 0x10),
        rdq(c, IDENTITY_MAT + 0x20),
        rdq(c, IDENTITY_MAT + 0x30),
    ];
    let pos = rdq(c, src + ALGO_POSITION);
    let moved = vecmat(&m, pos);
    m[3] = moved;

    // Rotate about the pitch axis by -Pitch (+0x54).
    let angle = -rdf(c, src + ALGO_PITCH);
    let (sin, cos) = sin_cos(c, angle)?;
    let axis = [
        rdf(c, PITCH_AXIS),
        rdf(c, PITCH_AXIS + 4),
        rdf(c, PITCH_AXIS + 8),
    ];
    let rot = axis_angle_rows(axis, sin, cos);
    c.f[12] = rot.f12.0;
    c.f[13] = rot.f13.0;
    m = rotate_matrix(&m, &rot.rows);

    // Rotate about world up by Heading (+0x50).
    let heading = rdf(c, src + ALGO_HEADING);
    let (sin, cos) = sin_cos(c, heading)?;
    let axis = [
        rdf(c, WORLD_AXIS),
        rdf(c, WORLD_AXIS + 4),
        rdf(c, WORLD_AXIS + 8),
    ];
    let rot = axis_angle_rows(axis, sin, cos);
    c.f[12] = rot.f12.0;
    c.f[13] = rot.f13.0;
    m = rotate_matrix(&m, &rot.rows);

    // `Mat4_ToPosQuat` reads the matrix through a pointer: lent guest memory.
    lend(c, 0x40, |c, mat| -> R<()> {
        for (i, row) in m.iter().enumerate() {
            wrq(c, mat + 0x10 * i as u32, *row);
        }
        gcall(c, MAT4_TO_POS_QUAT, [out as u32, mat])?;
        Ok(())
    })?;
    Ok(out)
}

// --- BoundedCameraAlgorithm_dtor (0x1741d8). --------------------------------------------------

/// `void BoundedCameraAlgorithm_dtor(BoundedCameraAlgorithm* this, uint flags)` (0x1741d8):
/// install the bounded algorithm's vtable at `this + 0x10` and tail-call the base destructor
/// with the same `this` and `flags`.
pub fn bounded_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + ALGO_VTABLE, BOUNDED_VTABLE);
    gcall(c, BOUNDED_BASE_DTOR, [this, flags])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Restore the caller's return address on success (a callee that unwound leaves its own
/// `pc`/`ra` untouched); `v0` keeps the last callee's answer.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bounded_camera_algorithm_base_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bounded_camera_algorithm_base_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_bounded_camera_algorithm_base_get_view(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bounded_camera_algorithm_base_get_view(c, arg64(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_bounded_camera_algorithm_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bounded_camera_algorithm_dtor(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_36e0,
        a_bounded_camera_algorithm_base_update,
        "BoundedCameraAlgorithmBase_Update",
    ),
    (
        0x0017_3e40,
        a_bounded_camera_algorithm_base_get_view,
        "BoundedCameraAlgorithmBase_GetView",
    ),
    (
        0x0017_41d8,
        a_bounded_camera_algorithm_dtor,
        "BoundedCameraAlgorithm_dtor",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill, put_vec};
    use ssx3_ee_rt::cpu::reg::{A0, A1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// The base destructor's vtable (`0x460000 - 0x4220`), stored by the base dtor.
    const BASE_VTABLE: u32 = 0x0046_0000 - 0x4220;

    const SEEDS: u32 = 128;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_9`).
    const GATE: u32 = DATA + 0x47d0;
    const MAGIC: u32 = 0x5e32_000e;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const OBJ: u32 = FIX + 0x1000;
    const TARGET: u32 = FIX + 0x1200;
    const VT: u32 = FIX + 0x1300;
    const OUT: u32 = FIX + 0x2000;
    const SRC: u32 = FIX + 0x2100;
    const JOURNAL: u32 = FIX + 0x3000;
    /// The vectors the rider target's getters hand back.
    const RIDER_POS: u32 = FIX + 0x1400;
    const RIDER_VEL: u32 = FIX + 0x1410;
    const RIDER_FRONT: u32 = FIX + 0x1420;
    /// `RiderCameraTarget`'s position, velocity and forward getters.
    const TARGET_POSITION: u32 = 0x0015_f568;
    const TARGET_VELOCITY: u32 = 0x0015_f5b0;
    const TARGET_FORWARD: u32 = 0x0015_f5f8;

    const ENTRY_UPDATE: u32 = 0x0017_36e0;
    const ENTRY_GET_VIEW: u32 = 0x0017_3e40;
    const ENTRY_DTOR: u32 = 0x0017_41d8;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_f(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
    }

    fn put_vec_f(c: &mut Cpu, a: u32, v: [f32; 4]) {
        put_vec(
            c,
            a,
            [
                v[0].to_bits(),
                v[1].to_bits(),
                v[2].to_bits(),
                v[3].to_bits(),
            ],
        );
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// Gated fakes: with the gate off the real generated bodies run.
    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_math_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let x = FpuF32(c.f[12]);
            let sin = x * FpuF32(0x3f00_0000);
            let cos = x * FpuF32(0x3f00_0000) + FpuF32(0x3e80_0000);
            let s = c.g[A0][0] as u32;
            let co = c.g[A1][0] as u32;
            c.bus.write32(s, sin.0);
            c.bus.write32(co, cos.0);
            answer(c, 0)
        };
        fake_math_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let x = FpuF32(c.f[12]);
            let r = x.div(x.abs() + FpuF32::ONE);
            answer_f(c, r.0)
        };
        fake_mat4_to_pos_quat s10 OVERRIDE_0031B748 f_0031b748__generated |c| {
            let m = c.g[A1][0] as u32;
            for i in 0..4u32 {
                let q = c.bus.read128(m + 16 * i);
                c.bus.write128(JOURNAL + 16 * i, q);
            }
            answer(c, 0)
        };
        fake_bounded_base_dtor s02 OVERRIDE_001732B8 f_001732b8__generated |c| {
            c.g[V0][0] = sx(BASE_VTABLE);
            c.pc = c.g[RA][0] as u32;
        };
        // The rider target's position / velocity / forward getters: copy the fixture's vector
        // to the caller's `out` (`a0`).
        fake_target_position s01 OVERRIDE_0015F568 f_0015f568__generated |c| {
            write_out_quad(c, RIDER_POS)
        };
        fake_target_velocity s01 OVERRIDE_0015F5B0 f_0015f5b0__generated |c| {
            write_out_quad(c, RIDER_VEL)
        };
        fake_target_forward s01 OVERRIDE_0015F5F8 f_0015f5f8__generated |c| {
            write_out_quad(c, RIDER_FRONT)
        };
    }

    /// A hidden-output getter: the quad at `src` to `a0`.
    fn write_out_quad(c: &mut Cpu, src: u32) {
        let out = c.g[A0][0] as u32;
        let q = c.bus.read128(src);
        c.bus.write128(out, q);
        answer(c, 0)
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_get_view(c: &mut Cpu) {
        ssx3_ee::s02::f_00173e40__generated(c);
        store_v0(c);
    }

    fn typed_get_view(c: &mut Cpu) {
        a_bounded_camera_algorithm_base_get_view(c);
        store_v0(c);
    }

    fn old_dtor(c: &mut Cpu) {
        ssx3_ee::s02::f_001741d8__generated(c);
        store_v0(c);
    }

    fn typed_dtor(c: &mut Cpu) {
        a_bounded_camera_algorithm_dtor(c);
        store_v0(c);
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e32_000e ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn sym(r: &mut Rng, m: f32) -> f32 {
        ((r.next_u32() as f32 / u32::MAX as f32) * 2.0 - 1.0) * m
    }

    fn unit(r: &mut Rng) -> f32 {
        r.next_u32() as f32 / u32::MAX as f32
    }

    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 6 == 0 {
            r.edge_f32()
        } else {
            [
                0.0f32, 0.5, 1.0, -1.0, 2.0, -2.0, 5.0, -5.0, 10.0, 0.125, 3.5, -0.5,
            ][r.next_u32() as usize % 12]
                .to_bits()
        }
    }

    /// Build the update fixture for one seed. Seeds 0..24 are targeted cases covering the
    /// `Atan2`, `Wrap`, distance and k branches; later seeds are randomized with nonzero
    /// height / lead / tuning fields.
    fn update_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        crate::difftest::elf_image(c);
        // The Z axis vector at 0x4ff160 is not in the ELF image: make it (0, 0, 1, 0).
        put_vec_f(c, WORLD_AXIS, [0.0, 0.0, 1.0, 0.0]);

        fill(c, r, OBJ, 0x84 / 4);
        fill(c, r, VT, 0x40 / 4);
        put32(c, OBJ + ALGO_TARGET, TARGET);
        put32(c, TARGET, VT);
        let deltas: [i16; 5] = [0, 8, -8, 0x20, -0x20];
        c.bus
            .write16(VT + VT_POSITION, deltas[seed as usize % 5] as u16);
        put32(c, VT + VT_POSITION + 4, TARGET_POSITION);
        c.bus
            .write16(VT + VT_VELOCITY, deltas[(seed as usize + 1) % 5] as u16);
        put32(c, VT + VT_VELOCITY + 4, TARGET_VELOCITY);
        c.bus
            .write16(VT + VT_FRONT, deltas[(seed as usize + 2) % 5] as u16);
        put32(c, VT + VT_FRONT + 4, TARGET_FORWARD);

        // Defaults; targeted cases and randomized seeds override them.
        let mut pos = [1.0f32, 0.0, 0.0, 0.0];
        let _ = pos;
        let mut vel = [30.0f32, 0.0, 0.0, 0.0];
        let mut front = [1.0f32, 0.0, 0.0, 0.0];
        let _ = front;
        let mut position = [0.0f32; 4];
        let mut heading = 0.0f32;
        let mut pitch = 0.0f32;
        let mut pitch_multiplier = 1.0f32;
        let mut heading_adjust = 0.0f32;
        let mut pitch_adjust = 0.0f32;
        let mut heading_look = 30.0f32;
        let mut pitch_look = 30.0f32;
        let mut height = 0.0f32;
        let mut ideal = 1000.0f32;
        let mut lead = 0.0f32;
        let mut pitch_offset = 0.0f32;

        if seed < 24 {
            match seed {
                0 => {
                    pos = [0.0, 0.0, 0.0, 0.0];
                    vel = [0.0; 4];
                    front = [0.0; 4];
                    ideal = 0.0;
                }
                1 => {
                    pos = [0.0, 3.0, 0.0, 0.0];
                    front = [1.0, 2.0, 0.0, 0.0];
                }
                2 => {
                    pos = [0.0, -3.0, 0.0, 0.0];
                    front = [-1.0, 2.0, 0.0, 0.0];
                }
                3 => {
                    pos = [-2.0, 3.0, 0.0, 0.0];
                    front = [-1.0, -2.0, 0.0, 0.0];
                }
                4 => {
                    pos = [-2.0, -3.0, 0.0, 0.0];
                    front = [-1.0, 0.0, 0.0, 0.0];
                }
                5 => {
                    pos = [-2.0, 0.0, 0.0, 0.0];
                    front = [0.0, 3.0, 0.0, 0.0];
                }
                6 => {
                    pos = [2.0, 3.0, 0.0, 0.0];
                    front = [0.0, -3.0, 0.0, 0.0];
                }
                7 => {
                    // front = (1, 0, 3): pitchC = atan2(3, 1) -> x > 0; yawC x > 0.
                    pos = [1.0, 0.0, 0.0, 0.0];
                    front = [1.0, 0.0, 3.0, 0.0];
                }
                8 => {
                    // pitchC x = 0, y < 0 (-pi/2).
                    pos = [1.0, 0.0, 0.0, 0.0];
                    front = [0.0, 0.0, -3.0, 0.0];
                    ideal = -1000.0;
                }
                9 => {
                    // pitchD x = 0, y > 0 (+pi/2).
                    pos = [0.0, 0.0, -3.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                }
                10 => {
                    // pitchD x = 0, y < 0 (-pi/2).
                    pos = [0.0, 0.0, 3.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                    ideal = -1000.0;
                }
                11 => {
                    // yawD = -0.5 -> cos(yaw) = 0 -> yawE x = 0, y < 0.
                    pos = [1.0, -1.0, 0.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                }
                12 => {
                    // yawE x = 0, y > 0 (negative distance flips n.y).
                    pos = [1.0, -1.0, 0.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                    ideal = -1000.0;
                }
                13 => {
                    // yawD ~ -0.25 -> dir.x > 0, dir.y < 0; negative distance gives
                    // yawE x < 0, y > 0 (the subtract-pi branch is not this one: add pi).
                    pos = [3.0, -1.0, 0.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                    ideal = -1000.0;
                }
                14 => {
                    // yawD ~ -2.475 (x < 0, y < 0): dir.x, dir.y < 0 -> yawE x < 0, y < 0.
                    pos = [-1.0, -2.0, 0.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                }
                15 => {
                    // yawD = 0 -> sin(yaw) = 0 -> n.y = 0 exactly; negative distance -> x < 0.
                    pos = [1.0, 0.0, 0.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                    ideal = -1000.0;
                }
                16 => {
                    // yawE x > 0, y = 0.
                    pos = [1.0, 0.0, 0.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                    ideal = 1000.0;
                }
                17 => {
                    // pitchD = -0.5 -> cos(pitchN) = 0 -> dir.x = dir.y = 0, dir.z = 0.25;
                    // pitchE x = 0, y > 0; yawE x = y = 0.
                    pos = [1.0, 0.0, 1.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                }
                18 => {
                    // pitchE x = 0, y < 0.
                    pos = [1.0, 0.0, 1.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                    ideal = -1000.0;
                }
                19 => {
                    // Wrap(diff) floor correction true: yawC = -pi, yawD ~ +2.14.
                    pos = [-1.0, 100.0, 0.0, 0.0];
                    front = [-1.0, 0.0, 0.0, 0.0];
                }
                20 => {
                    // Wrap(tp) floor correction true: pitchC > 0, PitchMultiplier 4 -> tp < -pi.
                    pos = [1.0, 0.0, 0.0, 0.0];
                    front = [1.0, 0.0, 10.0, 0.0];
                    pitch_multiplier = 4.0;
                    pitch_adjust = 60.0;
                }
                21 => {
                    // Heading wrap floor correction true: yawE - Heading < -pi.
                    pos = [1.0, 0.0, 0.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                    heading = 10.0;
                    pitch = 5.0;
                    heading_look = 60.0;
                    pitch_look = 60.0;
                }
                22 => {
                    // k >= 20 branch: |velocity| = 4000.
                    pos = [1.0, 0.0, 0.0, 0.0];
                    vel = [4000.0, 0.0, 0.0, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                    pitch_offset = 90.0;
                }
                _ => {
                    // |dd| > 5000 branch with height / lead active.
                    pos = [1.0, 2.0, 3.0, 0.0];
                    position = [0.5, 0.5, 0.5, 0.0];
                    front = [1.0, 0.0, 0.0, 0.0];
                    height = 5.0;
                    lead = 2.0;
                    ideal = 10000.0;
                    vel = [100.0, 0.0, 0.0, 0.0];
                }
            }
        } else {
            pos = [sym(r, 50.0), sym(r, 50.0), sym(r, 50.0), 0.0];
            let speed = if seed % 4 == 0 { 4000.0 } else { 30.0 };
            vel = [sym(r, speed), sym(r, speed), sym(r, speed), 0.0];
            front = [sym(r, 1.0), sym(r, 1.0), sym(r, 1.0), 0.0];
            if seed % 5 == 0 {
                front[0] = 0.0;
            }
            if seed % 7 == 0 {
                front[1] = 0.0;
            }
            position = [sym(r, 50.0), sym(r, 50.0), sym(r, 50.0), 0.0];
            heading = sym(r, 10.0);
            pitch = sym(r, 3.0);
            pitch_multiplier = unit(r) * 4.0 - 2.0;
            heading_adjust = sym(r, 120.0);
            pitch_adjust = sym(r, 120.0);
            heading_look = sym(r, 120.0);
            pitch_look = sym(r, 120.0);
            height = sym(r, 10.0);
            lead = sym(r, 20.0);
            ideal = if seed % 3 == 0 {
                10000.0 * unit(r)
            } else {
                30.0 * unit(r)
            };
            pitch_offset = sym(r, 60.0);
        }

        put_vec_f(c, RIDER_POS, pos);
        put_vec_f(c, RIDER_VEL, vel);
        put_vec_f(c, RIDER_FRONT, front);
        put_vec_f(c, OBJ + ALGO_POSITION, position);
        put_f(c, OBJ + ALGO_HEADING, heading);
        put_f(c, OBJ + ALGO_PITCH, pitch);
        put_f(c, OBJ + ALGO_PITCH_MULTIPLIER, pitch_multiplier);
        put_f(c, OBJ + ALGO_HEADING_ADJUST_RATE, heading_adjust);
        put_f(c, OBJ + ALGO_PITCH_ADJUST_RATE, pitch_adjust);
        put_f(c, OBJ + ALGO_HEADING_LOOK_RATE, heading_look);
        put_f(c, OBJ + ALGO_PITCH_LOOK_RATE, pitch_look);
        put_f(c, OBJ + ALGO_HEIGHT_OFFSET, height);
        put_f(c, OBJ + ALGO_IDEAL_DIST, ideal);
        put_f(c, OBJ + ALGO_LEAD_DISTANCE, lead);
        put_f(c, OBJ + ALGO_PITCH_OFFSET, pitch_offset);
        c.g[A0][0] = sx(OBJ);
    }

    /// `BoundedCameraAlgorithmBase_Update` against the generated body.
    ///
    /// Branches reached by the fixture: all three virtual rider getters with signed slot deltas;
    /// `Atan2` x == 0 / y == 0 / y > 0 / y < 0 and x < 0 (add pi, subtract pi) and x >= 0 arms for
    /// yawD, yawC and yawE; the nonnegative-x arms (x == 0 with y == 0, y > 0, y < 0 and x > 0)
    /// for pitchD, pitchC and pitchE; both floor-correction arms of `Wrap(diff)`, `Wrap(tp)` and
    /// the heading wrap; `|dd| > 5000` both ways; the k branch both `k >= 20` and `k < 20`; and
    /// nonzero height / lead scaling. Unreached: the first `Wrap(yawC)` floor correction (its
    /// scaled value cannot be negative for a yaw strictly above -pi), and the `x < 0` arm of
    /// `Atan2` for pitchD / pitchC / pitchE (their `x` is a nonnegative square root).
    #[test]
    fn bounded_camera_algorithm_base_update_boundary() {
        run(
            ssx3_ee::s02::f_001736e0__generated,
            a_bounded_camera_algorithm_base_update,
            ENTRY_UPDATE,
            SEEDS,
            &|c, r, seed| update_fixture(c, r, seed),
        );
    }

    /// The GetView fixture: random identity rows, axes, source object, position, pitch and
    /// heading; the matrix handed to `Mat4_ToPosQuat` is copied into the fixture journal.
    fn get_view_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        for i in 0..4u32 {
            let q = [rf(r), rf(r), rf(r), rf(r)];
            put_vec(c, IDENTITY_MAT + 0x10 * i, q);
        }
        for base in [PITCH_AXIS, WORLD_AXIS] {
            for i in 0..4u32 {
                put32(c, base + 4 * i, rf(r));
            }
        }
        fill(c, r, SRC, 0x80 / 4);
        for i in 0..4u32 {
            put32(c, SRC + ALGO_POSITION + 4 * i, rf(r));
        }
        put32(c, SRC + ALGO_HEADING, rf(r));
        put32(c, SRC + ALGO_PITCH, rf(r));
        fill(c, r, OUT, 0x40 / 4);
        // Seed the whole 64-bit A0; the old body returns it unchanged.
        c.g[A0][0] = ((seed as u64 + 1) << 32) | (OUT as u64);
        c.g[A1][0] = sx(SRC);
    }

    /// `BoundedCameraAlgorithmBase_GetView` against the generated body.
    ///
    /// Straight-line: both rotations (two `Math_SinCos` calls, with `f13` carrying the product
    /// the first rotation left behind) and `Mat4_ToPosQuat` (whose matrix is compared through
    /// the fixture journal). Branches reached: none. Unreached: none.
    #[test]
    fn bounded_camera_algorithm_base_get_view_boundary() {
        run(
            old_get_view,
            typed_get_view,
            ENTRY_GET_VIEW,
            SEEDS,
            &|c, r, seed| get_view_fixture(c, r, seed),
        );
    }

    /// The destructor fixture: a garbage object and flags with bit 0 clear and set.
    fn dtor_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        fill(c, r, OBJ, 0x84 / 4);
        let flags = [0u32, 1, 2, 3, 0x1_0001, 0xffff_ffff][seed as usize % 6];
        args(c, &[OBJ, flags]);
    }

    /// `BoundedCameraAlgorithm_dtor` against the generated body.
    ///
    /// Straight-line: installs `D_0045C458` at `+0x10` and chains to the base destructor with
    /// both arguments (the fake base destructor records the call; flags 0 and nonzero). Branches
    /// reached: none. Unreached: none.
    #[test]
    fn bounded_camera_algorithm_dtor_boundary() {
        run(old_dtor, typed_dtor, ENTRY_DTOR, SEEDS, &|c, r, seed| {
            dtor_fixture(c, r, seed)
        });
    }
}
