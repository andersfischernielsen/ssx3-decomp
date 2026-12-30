//! `src/camera/camera.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-camera-camera-7`): the rider camera target's last getters (surface type, takeoff
//! pop, ollie flag, rail flag, landing normal and velocity), the leaf `GetEyeDrop` /
//! `GetTuning` / `ResetForRider` methods of the camera algorithms, the debug printf stub and the
//! look-at chase camera's half-pipe air swing (`cLookAtChaseAlgorithm::updateHalfPipeCam`, named
//! `ChaseCameraAlgorithm_ApplyAirSwing` in the override table).
//!
//! The camera algorithm and the rider camera target stay in guest RAM (the rider's fields go
//! through the typed rider) where the register-level
//! code still reads them, through named offsets. Calls into code that is still register-level
//! (the rig's virtual methods, the cubic spline, `Math_SinCos` and `Math_Asin`, the distance
//! check) stay `gcall`s by address, so the call logs match the old body's. The float registers
//! those callees read (`f12`, `f13`) are written where the old body wrote them and left alone
//! where it did not. The two words `Math_SinCos` fills are lent guest memory (`scratch::lend`).
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order; the VU0 macro code
//! (vector add / subtract / scale by a register, the four-lane dot product built from `adda` /
//! `madda` / `madd` with `vf6.x = 1`, the cross products from `opmula` / `opmsub`, the
//! quaternion rotation) through [`VuF32`] lane by lane in the old instruction order.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames (only the lent sine /
//! cosine words), VU0 register and accumulator leftovers, FCC leftovers, the scratch values the
//! old bodies left in registers and the argument registers the old body left stale for callees
//! that do not read them (`a1` of the rig's getters, `a1`..`a3` of the spline and maths calls),
//! the stack stores of the debug printf stub (its register save area below `sp`).

/// `Math_SinCos(float* sin, float* cos, float x)` (`x` in `f12`).
#[cfg(test)]
const SIN_COS: u32 = 0x0031_be50;
use crate::abi::{arg, farg, ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::chase_post::{ChaseTuning, store_tuning};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::camera_target::target_rider;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{read_chase, read_rider, with_chase};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Math_Asin(x)` (`f12` in, `f0` out).
const ASIN: u32 = 0x0031_c128;
/// `cCSICubicSpline_Evaluate(spline, f12 = t)` (the value in `f0`).
#[cfg(test)]
const SPLINE_EVAL: u32 = 0x0031_dee0;
/// `ChaseCameraAlgorithm_CheckDistanceReset(algorithm)`.
#[cfg(test)]
const CHECK_DISTANCE: u32 = 0x0016_8150;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// "A half-pipe spline is being evaluated this frame" (`gp - 0x1e64`) and the spline that was
/// evaluated last (`gp + 0x1cf0`).
const G_SPLINE_ACTIVE: u32 = GP_BASE - 0x1e64;
const G_CUR_SPLINE: u32 = GP_BASE + 0x1cf0;
/// World up (`t4vect_ZAxis`).
const WORLD_UP: u32 = 0x004f_f160;

// The rider camera target (`camera_target::RiderCameraTarget`): its rider (`+4`).
#[cfg(test)]
const TARGET_RIDER: u32 = 0x4;
/// The landing normal and velocity are vectors inside the surface state.
const STATE_LANDING_NORMAL: u32 = 0x20;
const STATE_LANDING_VELOCITY: u32 = 0x10;

// The look-at chase algorithm (`cLookAtChaseAlgorithm`): its named fields are `ChaseAlgorithm`
// fields; the half-pipe ease curve at `+0x334` lies in the raw spline block.
const HP_ANGLE_SPLINE: u32 = 0x334;
/// The chase setup (`info`): the target position (`+0x10`) and velocity (`+0x20`).
const INFO_TPOS: u32 = 0x10;
const INFO_TVEL: u32 = 0x20;
/// The rig's virtual methods this function calls: total air time, half-pipe normal and "air
/// predictor done".
const SLOT_TOTAL_AIR_TIME: u32 = 12;
const SLOT_HALF_PIPE_NORMAL: u32 = 16;
/// `cRider::HalfPipeNormal`: where `RiderCameraTarget_GetJumpDir` (slot 16) points.
const RIDER_HALF_PIPE_NORMAL: u32 = 0x3c0;
const SLOT_AIR_DONE: u32 = 19;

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

/// A `ChaseAlgorithm` vector field (float bits) as VU lanes, and back.
fn vq(a: [u32; 4]) -> V4 {
    a.map(VuF32)
}

fn uq(v: V4) -> [u32; 4] {
    v.map(|x| x.0)
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw` / `vmulq`: every lane times a scalar.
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

/// `sqrt(dot(a, a))` through the VU's `sqrt` (Q).
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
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

/// `vdiv Q, vf0w, len` and `vmulq`: the vector divided by its length through the VU's reciprocal.
fn vnormalize(v: V4) -> V4 {
    let inv = VuF32::div(VuF32::ONE, vlength(v));
    vscale(v, inv)
}

/// The old body's quaternion rotation of `v` by `q` (`vf4 = q`, `vf5 = v`): `t = q x v`,
/// `u = q x t`, result `((((v * 1) + t * q.w) + t * q.w) + u * 1) + u * 1` on x, y, z and `w`
/// zero (`vsub.w vf8, vf8, vf8`).
fn rot_q(q: V4, v: V4) -> V4 {
    let t = vcross(q, v);
    let u = vcross(q, t);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = v[i] * VuF32::ONE;
        let acc = VuF32::madd(acc, t[i], q[3]);
        let acc = VuF32::madd(acc, t[i], q[3]);
        let acc = VuF32::madd(acc, u[i], VuF32::ONE);
        out[i] = VuF32::madd(acc, u[i], VuF32::ONE);
    }
    out
}

/// `3 t^2 - 2 t^3`, capped at 1 (FPU arithmetic in the old order).
fn smooth(t: FpuF32) -> FpuF32 {
    let three = FpuF32(0x4040_0000);
    let t2 = t * t;
    let a = t2 + t2;
    let b = t2 * three;
    let s = b - a * t;
    if FpuF32::ONE.lt(s) { FpuF32::ONE } else { s }
}

// --- The rider camera target's getters. -------------------------------------------------------

/// `int RiderCameraTarget_GetSurfaceType(target)` (0x15f750): the rider's `+0x438`.
pub fn rider_camera_target_get_surface_type(c: &mut Cpu, target: u32) -> u32 {
    let rider = target_rider(c, target);
    read_rider(c, rider, |r| r.surface_type) as u32
}

/// `float RiderCameraTarget_GetTakeoffPop(target)` (0x15f760): the rider's `+0x5a4`.
pub fn rider_camera_target_get_takeoff_pop(c: &mut Cpu, target: u32) -> FpuF32 {
    let rider = target_rider(c, target);
    FpuF32::from_f32(read_rider(c, rider, |r| r.vertical_jump))
}

/// `int RiderCameraTarget_IsOllie(target)` (0x15f770): the rider's `+0x5a8`.
pub fn rider_camera_target_is_ollie(c: &mut Cpu, target: u32) -> u32 {
    let rider = target_rider(c, target);
    read_rider(c, rider, |r| r.did_pop) as u32
}

/// `int RiderCameraTarget_GetRailFlag(target)` (0x15f908): the rider's `+0x5ac`.
pub fn rider_camera_target_get_rail_flag(c: &mut Cpu, target: u32) -> u32 {
    let rider = target_rider(c, target);
    read_rider(c, rider, |r| r.riding_flex_rail) as u32
}

/// `void* RiderCameraTarget_GetLandingNormal(target)` (0x15f918): the address
/// `*(rider + 0x788) + 0x20`.
pub fn rider_camera_target_get_landing_normal(c: &mut Cpu, target: u32) -> u32 {
    let rider = target_rider(c, target);
    read_rider(c, rider, |r| r.air_predictor).wrapping_add(STATE_LANDING_NORMAL)
}

/// `void* RiderCameraTarget_GetLandingVelocity(target)` (0x15f928): the address
/// `*(rider + 0x788) + 0x10`.
pub fn rider_camera_target_get_landing_velocity(c: &mut Cpu, target: u32) -> u32 {
    let rider = target_rider(c, target);
    read_rider(c, rider, |r| r.air_predictor).wrapping_add(STATE_LANDING_VELOCITY)
}

// --- The camera algorithms' leaf methods. -----------------------------------------------------

/// `void ManualCamAlgo_ResetForRider(this, int64 id)` (0x15fd48) and
/// `CameraAlgorithm_ResetForRider` (0x167e18): nothing to do.
pub fn algorithm_reset_for_rider(_c: &mut Cpu, _this: u32, _id: u64) {}

/// `float GetEyeDrop(this)` of the manual (0x1604a0), matrix (0x1607c8), relative (0x160be0),
/// spline (0x1613d8) and idle (0x161710) chase cameras: always zero.
pub fn algorithm_get_eye_drop(_c: &mut Cpu, _this: u32) -> FpuF32 {
    FpuF32::ZERO
}

/// `void GetTuning(this, out)` of the manual (0x1604b0), matrix (0x1607d8), relative (0x160bf0),
/// spline (0x1613e8) and idle (0x161720) chase cameras: clears the word at `out + 0x10`.
pub fn algorithm_get_tuning(c: &mut Cpu, _this: u32, out: u32) {
    store_tuning(c, out, algorithm_get_tuning_value());
}

/// The owned core of the getter above (`ChaseCameraAlgorithm_PostUpdate` calls it directly):
/// no tuning.
pub fn algorithm_get_tuning_value() -> ChaseTuning {
    None
}

/// `DebugPrintf_Stub_73b8(fmt, ...)` (0x1673b8): saves its register arguments in its own frame
/// (below `sp`, gone on return) and answers its first argument, as the whole 64-bit register.
pub fn debug_printf_stub(fmt: u64) -> u64 {
    fmt
}

// --- The half-pipe air swing. -------------------------------------------------------------------

/// The half-pipe normal the rig's getter answers: `&rider.half_pipe_normal` in the game (the
/// typed field), any other answer read through a window (a quadword load ignores the low four
/// address bits).
fn half_pipe_normal_at(c: &mut Cpu, rig: u32, at: u32) -> V4 {
    let rider = target_rider(c, rig);
    if at == rider.wrapping_add(RIDER_HALF_PIPE_NORMAL) && at & 15 == 0 {
        read_rider(c, rider, |r| r.half_pipe_normal).map(|f| VuF32(f.to_bits()))
    } else {
        c.peek_at(&[at], |c| rdq(c, at))
    }
}

/// The half-pipe set-up, once the target's air predictor is done (`HalfPipeCamInitialized` is
/// still 0): the inbound look, the time to land, the exit look (the inbound look mirrored about
/// the half-pipe normal, bent toward the wall's side), its component along the normal, the
/// rotator axis and angle, and the nine-key ease curve.
fn half_pipe_setup(c: &mut Cpu, this: u32, info: u32, blend_out: FpuF32) -> R<()> {
    let (focus, eye) = read_chase(c, this, |a| (vq(a.target_pos), vq(a.position)));
    let v272 = vsub(focus, eye);
    with_chase(c, this, |a| a.half_pipe_inbound_look = uq(v272));
    let dist = fp(vlength(v272));

    // `MAX(total air time - wait, 2.3)` with the total air time asked twice when it is kept.
    let rig = read_chase(c, this, |a| a.target);
    gvcall(c, rig, 0, SLOT_TOTAL_AIR_TIME, &NO_ARGS)?;
    let wait = FpuF32(read_chase(c, this, |a| a.half_pipe_init_wait));
    let mut dur = FpuF32(c.f[0]) - wait;
    let floor = lit(c, 0x691c);
    if floor.le(dur) {
        gvcall(c, rig, 0, SLOT_TOTAL_AIR_TIME, &NO_ARGS)?;
        let wait = FpuF32(read_chase(c, this, |a| a.half_pipe_init_wait));
        dur = FpuF32(c.f[0]) - wait;
    } else {
        dur = floor;
    }
    with_chase(c, this, |a| {
        a.half_pipe_time_to_land = dur.0;
        a.half_pipe_blend_out_time_left = blend_out.0;
        a.half_pipe_time_in_air = 0;
    });

    // The half-pipe normal, and the side vector `Z x up`, turned to face the velocity.
    let rig = read_chase(c, this, |a| a.target);
    gvcall(c, rig, 0, SLOT_HALF_PIPE_NORMAL, &NO_ARGS)?;
    let up_at = c.g[V0][0] as u32;
    let up = half_pipe_normal_at(c, rig, up_at);
    let zaxis = rdq(c, WORLD_UP);
    let mut side = vnormalize(vcross(zaxis, up));
    let tvel = rdq(c, info + INFO_TVEL);
    if fp(vdot(side, tvel)).lt(FpuF32::ZERO) {
        side = vscale(side, vu(FpuF32(0xbf80_0000)));
    }
    let len = fp(vlength(side));
    side = vscale(side, vu(dist.div(len)));

    // The exit look: `v272 - 2 * project(v272, up)` with z negated (the side when it is zero).
    let nn = fp(vdot(up, up));
    let vn = fp(vdot(v272, up));
    let proj = vscale(up, vu(vn.div(nn)));
    let mut v288 = vsub(v272, vscale(proj, vu(FpuF32(0x4000_0000))));
    v288[2] = vu(-fp(v288[2]));
    if fp(vdot(v288, v288)).le(FpuF32::ZERO) {
        v288 = side;
    }
    // Bent 20 % toward the side, kept at the inbound length.
    let k = lit(c, 0x6918);
    v288 = vscale(v288, vu(k));
    let k = lit(c, 0x6914);
    v288 = vadd(v288, vscale(side, vu(k)));
    let len = fp(vlength(v288));
    v288 = vscale(v288, vu(dist.div(len)));

    // Its component along the normal.
    let nn = fp(vdot(up, up));
    let vn = fp(vdot(v288, up));
    let v336 = vscale(up, vu(vn.div(nn)));
    with_chase(c, this, |a| a.half_pipe_full_out = uq(v336));
    // Pushed 200 sideways and 100 down when it would pass close to the normal.
    let lat = vsub(v288, v336);
    let limit = lit(c, 0x6910);
    if fp(vdot(lat, lat)).lt(limit) {
        let mut lat = lat;
        lat[2] = VuF32::ZERO;
        let length = fp(vlength(lat));
        if FpuF32::ONE.lt(length) {
            lat = vscale(lat, vu(FpuF32(0x4348_0000).div(length)));
            v288 = vadd(v288, lat);
            v288 = vsub(v288, vscale(zaxis, vu(FpuF32(0x42c8_0000))));
        }
    }
    with_chase(c, this, |a| a.half_pipe_exit_look = uq(v288));

    // The rotator: the axis (inbound x exit) and the angle term (pi/2 - asin of the cosine).
    let rotator = vnormalize(vcross(v272, v288));
    with_chase(c, this, |a| a.half_pipe_rotator = uq(rotator));
    let d272 = fp(vdot(v272, v272));
    let d288 = fp(vdot(v288, v288));
    let len = (d272 * d288).sqrt();
    let tiny = lit(c, 0x690c);
    let ang = if len.lt(tiny) {
        FpuF32::ZERO
    } else {
        let dot = fp(vdot(v272, v288));
        let q = dot.div(len);
        let minus_one = FpuF32(0xbf80_0000);
        let cos = if minus_one.le(q) {
            q.min(FpuF32::ONE)
        } else {
            minus_one
        };
        c.f[12] = cos.0;
        gcall(c, ASIN, NO_ARGS)?;
        let asin = FpuF32(c.f[0]);
        lit(c, 0x6908) - asin
    };
    with_chase(c, this, |a| a.half_pipe_rotator_angle = ang.0);

    // The nine-key ease curve.
    let spline = this.wrapping_add(HP_ANGLE_SPLINE);
    ssx3_game_bx::cubicspline_7::call_c_csi_cubic_spline_init_with_start_slope(c, spline, 9, 0, 0)?;
    const XS: [u32; 9] = [
        0x0000_0000,
        0x3e00_0000,
        0x3e80_0000,
        0x3ec0_0000,
        0x3f00_0000,
        0x3f20_0000,
        0x3f40_0000,
        0x3f60_0000,
        0x3f80_0000,
    ];
    // The pool entries of the keys 1..=7 (the first key is (0, 0), the last (1, 1)).
    const YS: [u32; 7] = [0x6904, 0x6900, 0x68fc, 0x68f8, 0x68f4, 0x68f0, 0x68ec];
    for (i, x) in XS.iter().enumerate() {
        let y = match i {
            0 => 0,
            8 => FpuF32::ONE.0,
            _ => lit(c, YS[i - 1]).0,
        };
        ssx3_game_bx::cubicspline::call_c_csi_cubic_spline_add_point(c, spline, *x, y)?;
    }
    with_chase(c, this, |a| a.half_pipe_cam_initialized = 1);
    Ok(())
}

/// The swing (`HalfPipeCamInitialized` is set): the time in air advances, while it lasts the
/// spline value turns the inbound look about the rotator, and the focus eases toward the chase
/// setup's target position over the first 30 % of the air time.
fn half_pipe_swing(c: &mut Cpu, this: u32, info: u32) -> R<()> {
    let step = lit(c, 0x68e8);
    let (time, dur) = read_chase(c, this, |a| {
        (
            FpuF32(a.half_pipe_time_in_air) + step,
            FpuF32(a.half_pipe_time_to_land),
        )
    });
    with_chase(c, this, |a| a.half_pipe_time_in_air = time.0);
    if time.lt(dur) {
        let frac = time.div(dur);
        wr32(c, G_SPLINE_ACTIVE, 1);
        let spline = this.wrapping_add(HP_ANGLE_SPLINE);
        wr32(c, G_CUR_SPLINE, spline);
        ssx3_game_bx::cubicspline::call_c_csi_cubic_spline_evaluate(c, spline, frac.0)?;
        let fraction = FpuF32(c.f[0]);
        let ang = FpuF32(read_chase(c, this, |a| a.half_pipe_rotator_angle));
        let half = (fraction * ang) * FpuF32(0x3f00_0000);
        c.f[12] = half.0;
        let (sn, cs) = lend(c, 0x10, |c, buf| -> R<(FpuF32, FpuF32)> {
            ssx3_game_util::math_sincos::call_sin_cos(c, buf, buf.wrapping_add(4), c.f[12])?;
            Ok((rdf(c, buf), rdf(c, buf.wrapping_add(4))))
        })?;
        let (rotator, inbound, full) = read_chase(c, this, |a| {
            (
                a.half_pipe_rotator,
                vq(a.half_pipe_inbound_look),
                vq(a.half_pipe_full_out),
            )
        });
        let [ax, ay, az] = [rotator[0], rotator[1], rotator[2]].map(FpuF32);
        let q = [vu(sn * ax), vu(sn * ay), vu(sn * az), vu(cs)];
        let look = rot_q(q, inbound);
        let out = uq(vscale(full, vu(fraction)));
        with_chase(c, this, |a| {
            a.half_pipe_new_look = uq(look);
            a.half_pipe_out = out;
        });
    }
    // The focus eases toward the target position over the first 30 % of the air time.
    let ease = lit(c, 0x68e4);
    let (dur, time) = read_chase(c, this, |a| {
        (
            FpuF32(a.half_pipe_time_to_land),
            FpuF32(a.half_pipe_time_in_air),
        )
    });
    let k = time.div(dur * ease).min(FpuF32::ONE).max(FpuF32::ZERO);
    let k = smooth(k);
    let one_minus = FpuF32::ONE - k;
    let focus = vq(read_chase(c, this, |a| a.target_pos));
    let tpos = rdq(c, info + INFO_TPOS);
    let eased = vadd(vscale(focus, vu(one_minus)), vscale(tpos, vu(k)));
    let (look, out) = with_chase(c, this, |a| {
        a.target_pos = uq(eased);
        (vq(a.half_pipe_new_look), vq(a.half_pipe_out))
    });
    let eye = uq(vadd(vsub(eased, look), out));
    with_chase(c, this, |a| a.position = eye);
    Ok(())
}

/// After the swing (`DoingHalfPipeCam` is off) while `HalfPipeBlendOutTimeLeft` lasts: both
/// points blend back toward the chase pose, saving the last look and target delta and the
/// cross-blend times a following half-pipe swing blends out of.
fn half_pipe_blend_out(c: &mut Cpu, this: u32, info: u32, blend_out: FpuF32) {
    let left = FpuF32(read_chase(c, this, |a| a.half_pipe_blend_out_time_left));
    let step = lit(c, 0x68e0);
    let bt = (left - step).max(FpuF32::ZERO);
    let frac = bt.div(blend_out);
    with_chase(c, this, |a| a.half_pipe_blend_out_time_left = bt.0);
    let s = smooth(frac);
    let one_minus = FpuF32::ONE - s;
    let tpos = rdq(c, info + INFO_TPOS);
    let focus_before = vq(read_chase(c, this, |a| a.target_pos));
    let focus = vadd(vscale(focus_before, vu(one_minus)), vscale(tpos, vu(s)));
    let (eye, look, out) = with_chase(c, this, |a| {
        a.target_pos = uq(focus);
        (
            vq(a.position),
            vq(a.half_pipe_new_look),
            vq(a.half_pipe_out),
        )
    });
    let scaled_eye = vscale(eye, vu(one_minus));
    let target_eye = vadd(vsub(tpos, look), out);
    let eye = vadd(scaled_eye, vscale(target_eye, vu(s)));
    let last_look = uq(vsub(focus, eye));
    let last_delta = uq(vsub(focus, focus_before));
    with_chase(c, this, |a| {
        a.position = uq(eye);
        a.half_pipe_blend_out_last_look = last_look;
        a.half_pipe_blend_out_last_target_delta = last_delta;
        let left = a.half_pipe_blend_out_time_left;
        a.half_pipe_cross_blend_time = left;
        a.half_pipe_cross_blend_full_time = left;
    });
}

/// The cross blend: while the half-pipe camera is on and both cross-blend times last, the last
/// look and target delta of the previous swing's blend-out fade out of the new pose.
fn half_pipe_cross_blend(c: &mut Cpu, this: u32) {
    let left = FpuF32(read_chase(c, this, |a| a.half_pipe_cross_blend_time));
    if !FpuF32::ZERO.lt(left) {
        return;
    }
    let total = FpuF32(read_chase(c, this, |a| a.half_pipe_cross_blend_full_time));
    if !FpuF32::ZERO.lt(total) {
        return;
    }
    let step = lit(c, 0x68dc);
    let bt = (left - step).max(FpuF32::ZERO);
    let frac = bt.div(total);
    with_chase(c, this, |a| a.half_pipe_cross_blend_time = bt.0);
    let s = smooth(frac);
    let (focus, eye, last_look, delta) = read_chase(c, this, |a| {
        (
            vq(a.target_pos),
            vq(a.position),
            vq(a.half_pipe_blend_out_last_look),
            vq(a.half_pipe_blend_out_last_target_delta),
        )
    });
    let look = vsub(focus, eye);
    let one_minus = FpuF32::ONE - s;
    let dd = vadd(vscale(last_look, vu(s)), vscale(look, vu(one_minus)));
    let focus = vadd(focus, vscale(delta, vu(s)));
    let eye = uq(vsub(focus, dd));
    with_chase(c, this, |a| {
        a.target_pos = uq(focus);
        a.position = eye;
    });
}

/// `void cLookAtChaseAlgorithm::updateHalfPipeCam(cChaseSetup* info, float blendOut)` (0x164878,
/// `ChaseCameraAlgorithm_ApplyAirSwing`): swings the eye around the rider through a half-pipe
/// air (`DoingHalfPipeCam`) and blends it back afterwards; the eye is kept at least 60 % of its
/// starting distance from the target, then `CheckDistanceReset` runs.
pub fn chase_camera_algorithm_apply_air_swing(
    c: &mut Cpu,
    this: u32,
    info: u32,
    blend_out: FpuF32,
) -> R<()> {
    wr32(c, G_SPLINE_ACTIVE, 0);
    let (focus0, eye0) = read_chase(c, this, |a| (vq(a.target_pos), vq(a.position)));
    let off0 = vsub(focus0, eye0);

    if read_chase(c, this, |a| a.doing_half_pipe_cam) != 0 {
        let mut init = read_chase(c, this, |a| a.half_pipe_cam_initialized);
        if init == 0 {
            let step = lit(c, 0x6920);
            let wait = FpuF32(read_chase(c, this, |a| a.half_pipe_init_wait)) + step;
            let rig = with_chase(c, this, |a| {
                a.half_pipe_init_wait = wait.0;
                a.target
            });
            gvcall(c, rig, 0, SLOT_AIR_DONE, &NO_ARGS)?;
            // The old body tests the whole 64-bit `v0`.
            if c.g[V0][0] != 0 {
                half_pipe_setup(c, this, info, blend_out)?;
            }
            init = read_chase(c, this, |a| a.half_pipe_cam_initialized);
        }
        if init != 0 {
            half_pipe_swing(c, this, info)?;
        }
    } else if FpuF32::ZERO.lt(FpuF32(read_chase(c, this, |a| {
        a.half_pipe_blend_out_time_left
    }))) {
        half_pipe_blend_out(c, this, info, blend_out);
    }
    if read_chase(c, this, |a| a.doing_half_pipe_cam) != 0 {
        half_pipe_cross_blend(c, this);
    }

    // The eye is kept at least 60 % of its starting distance from the target.
    let (focus, eye) = read_chase(c, this, |a| (vq(a.target_pos), vq(a.position)));
    let cur = vsub(focus, eye);
    let ratio = lit(c, 0x68d8);
    let lmin = fp(vlength(off0)) * ratio;
    let length = fp(vlength(cur));
    if length.lt(lmin) {
        if FpuF32::ONE.lt(length) {
            let cur = vscale(cur, vu(lmin.div(length)));
            let eye = uq(vsub(focus, cur));
            with_chase(c, this, |a| a.position = eye);
        } else {
            with_chase(c, this, |a| a.position = uq(eye0));
        }
    }
    crate::chase_view::call_check_distance(c, this)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_rider_camera_target_get_surface_type(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_surface_type)
}

fn e_rider_camera_target_get_surface_type(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_surface_type(c, a.w(0))))
}

fn a_rider_camera_target_get_takeoff_pop(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_takeoff_pop)
}

fn e_rider_camera_target_get_takeoff_pop(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_camera_target_get_takeoff_pop(c, a.w(0))))
}

fn a_rider_camera_target_is_ollie(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_is_ollie)
}

fn e_rider_camera_target_is_ollie(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_is_ollie(c, a.w(0))))
}

fn a_rider_camera_target_get_rail_flag(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_rail_flag)
}

fn e_rider_camera_target_get_rail_flag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_rail_flag(c, a.w(0))))
}

fn a_rider_camera_target_get_landing_normal(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_landing_normal)
}

fn e_rider_camera_target_get_landing_normal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_landing_normal(c, a.w(0))))
}

fn a_rider_camera_target_get_landing_velocity(c: &mut Cpu) {
    adapt(c, e_rider_camera_target_get_landing_velocity)
}

fn e_rider_camera_target_get_landing_velocity(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_camera_target_get_landing_velocity(
        c,
        a.w(0),
    )))
}

fn a_algorithm_get_eye_drop(c: &mut Cpu) {
    adapt(c, e_algorithm_get_eye_drop)
}

fn e_algorithm_get_eye_drop(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(algorithm_get_eye_drop(c, a.w(0))))
}

fn a_algorithm_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_algorithm_reset_for_rider)
}

fn e_algorithm_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(1);
    algorithm_reset_for_rider(c, a.w(0), id);
    Ok(Out::VOID)
}

fn a_algorithm_get_tuning(c: &mut Cpu) {
    adapt(c, e_algorithm_get_tuning)
}

fn e_algorithm_get_tuning(c: &mut Cpu, a: &Args) -> Done {
    algorithm_get_tuning(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_debug_printf_stub(c: &mut Cpu) {
    c.g[V0][0] = debug_printf_stub(c.g[A0][0]);
    ret(c);
}

fn a_chase_camera_algorithm_apply_air_swing(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let blend_out = farg(c, 0);
    let r = chase_camera_algorithm_apply_air_swing(c, arg(c, 0), arg(c, 1), blend_out);
    // Put the caller's return address back (nothing if a callee unwound).
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// ChaseCameraAlgorithm_ApplyAirSwing called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_camera_algorithm_apply_air_swing(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00164878;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_camera_algorithm_apply_air_swing)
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
        let blend_out = ssx3_game_base::ps2f::FpuF32(f0);
        let r = chase_camera_algorithm_apply_air_swing(c, x0, x1, blend_out);
        // Put the caller's return address back (nothing if a callee unwound).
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
        0x0015_f750,
        a_rider_camera_target_get_surface_type,
        "RiderCameraTarget_GetSurfaceType",
    ),
    (
        0x0015_f760,
        a_rider_camera_target_get_takeoff_pop,
        "RiderCameraTarget_GetTakeoffPop",
    ),
    (
        0x0015_f770,
        a_rider_camera_target_is_ollie,
        "RiderCameraTarget_IsOllie",
    ),
    (
        0x0015_f908,
        a_rider_camera_target_get_rail_flag,
        "RiderCameraTarget_GetRailFlag",
    ),
    (
        0x0015_f918,
        a_rider_camera_target_get_landing_normal,
        "RiderCameraTarget_GetLandingNormal",
    ),
    (
        0x0015_f928,
        a_rider_camera_target_get_landing_velocity,
        "RiderCameraTarget_GetLandingVelocity",
    ),
    (
        0x0015_fd48,
        a_algorithm_reset_for_rider,
        "ManualCamAlgo_ResetForRider",
    ),
    (
        0x0016_04a0,
        a_algorithm_get_eye_drop,
        "ManualChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0016_04b0,
        a_algorithm_get_tuning,
        "ManualChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0016_07c8,
        a_algorithm_get_eye_drop,
        "MatrixChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0016_07d8,
        a_algorithm_get_tuning,
        "MatrixChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0016_0be0,
        a_algorithm_get_eye_drop,
        "RelativeChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0016_0bf0,
        a_algorithm_get_tuning,
        "RelativeChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0016_13d8,
        a_algorithm_get_eye_drop,
        "SplineCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0016_13e8,
        a_algorithm_get_tuning,
        "SplineCameraAlgorithm_GetTuning",
    ),
    (
        0x0016_1710,
        a_algorithm_get_eye_drop,
        "IdleChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0016_1720,
        a_algorithm_get_tuning,
        "IdleChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0016_4878,
        a_chase_camera_algorithm_apply_air_swing,
        "ChaseCameraAlgorithm_ApplyAirSwing",
    ),
    (0x0016_73b8, a_debug_printf_stub, "DebugPrintf_Stub_73b8"),
    (
        0x0016_7e18,
        a_algorithm_reset_for_rider,
        "CameraAlgorithm_ResetForRider",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::camera_target::RiderCameraTarget;

    const RIDER_SURFACE_TYPE: u32 = 0x438;
    const RIDER_TAKEOFF_POP: u32 = 0x5a4;

    /// `ChaseAlgorithm` offsets the fixtures write raw: the target position, the target object
    /// (the rig) and the eye, then the half-pipe fields.
    const CA_FOCUS: u32 = 0x20;
    const CA_RIG: u32 = 0x30;
    const CA_EYE: u32 = 0x40;
    const HP_INBOUND_LOOK: u32 = 0x110;
    const HP_EXIT_LOOK: u32 = 0x120;
    const HP_ROTATOR: u32 = 0x130;
    const HP_NEW_LOOK: u32 = 0x140;
    const HP_FULL_OUT: u32 = 0x150;
    const HP_OUT: u32 = 0x160;
    const HP_BLEND_OUT_LAST_LOOK: u32 = 0x170;
    const HP_BLEND_OUT_LAST_DELTA: u32 = 0x180;
    const HP_INIT_WAIT: u32 = 0x22c;
    const HP_TIME_TO_LAND: u32 = 0x230;
    const HP_TIME_IN_AIR: u32 = 0x234;
    const HP_ROTATOR_ANGLE: u32 = 0x238;
    const HP_BLEND_OUT_TIME_LEFT: u32 = 0x23c;
    const HP_CROSS_BLEND_LEFT: u32 = 0x240;
    const HP_CROSS_BLEND_TOTAL: u32 = 0x244;
    const HP_DOING: u32 = 0x2d0;
    const HP_INITIALIZED: u32 = 0x2d8;
    const SEEDS: u32 = 200;
    const AIR_SEEDS: u32 = 400;
    /// The gate word of this unit's fakes (the real bodies run when it is off) and where the
    /// wrappers store `f0` and `v0`.
    const GATE: u32 = DATA + 0xe800;
    const MAGIC: u32 = 0xca37_0007;
    const RESF: u32 = DATA + 0xe804;
    const RES: u32 = DATA + 0xe808;
    /// The rider camera target, its rider (0x800 bytes), also the `GetTuning` output record.
    const TARGET: u32 = DATA + 0xe820;
    const RIDER: u32 = DATA + 0xe840;
    /// The air swing: the algorithm, the rig with its vtable, the chase setup, the half-pipe
    /// normal, the total-air-time answers (call counter and table) and the "done" answer.
    const OBJ: u32 = DATA + 0xe840;
    const RIG: u32 = DATA + 0xeb20;
    const VT: u32 = DATA + 0xeb30;
    const INFO: u32 = DATA + 0xec00;
    const UPV: u32 = DATA + 0xec40;
    const TOT_N: u32 = DATA + 0xec60;
    const DONE_VAL: u32 = DATA + 0xec64;
    const TOT_TAB: u32 = DATA + 0xec70;
    /// Nonzero: the half-pipe normal getter answers the rig's rider's typed normal.
    const NORMAL_TYPED: u32 = DATA + 0xec68;
    /// The rig's rider in the game's shape (0xb40 bytes, adopted in half of those seeds).
    const AIR_RIDER: u32 = DATA + 0x1_0000;
    /// The rig's methods the fixtures point the vtable slots at (small getters, faked).
    const DONE_FN: u32 = 0x0015_f770;
    const TOTAL_FN: u32 = 0x0015_f908;
    const NORMAL_FN: u32 = 0x0015_f918;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i].to_bits()
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 6 == 0 {
            r.edge_f32()
        } else {
            pickf(
                r,
                &[
                    0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 0.25, 3.5, 300.0, 0.0078125, 127.0,
                ],
            )
        }
    }

    /// A vector: ordinary continuous lanes (mode 0) or the lanes of `rf` (mode 1).
    fn qv(r: &mut Rng, mode: u32) -> [u32; 4] {
        if mode == 0 {
            [r.f32(50.0), r.f32(50.0), r.f32(50.0), r.f32(50.0)]
        } else {
            [rf(r), rf(r), rf(r), rf(r)]
        }
    }

    fn rq(c: &mut Cpu, r: &mut Rng, a: u32) {
        let mode = r.next_u32() % 3 / 2;
        let v = qv(r, mode);
        put_vec(c, a, v);
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RESF, v);
            }
        };
    }

    /// The callees of the air swing whose registers the old body leaves stale beyond what they
    /// read: `f13` for the maths and spline evaluation (they take `f12` only), `f12` and `f13`
    /// for the rig's getters and the distance check (they take no float).
    fn air_map(c: &mut Cpu, rec: &[u64; 7]) -> Map {
        match fakes::kernel_map(c, rec) {
            Map::Keep => {}
            other => return other,
        }
        let mut x = *rec;
        match rec[0] as u32 {
            SIN_COS | ASIN | SPLINE_EVAL => x[6] = 0,
            CHECK_DISTANCE | DONE_FN | TOTAL_FN | NORMAL_FN => {
                x[5] = 0;
                x[6] = 0;
            }
            _ => return Map::Keep,
        }
        Map::As(x)
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run_mapped(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0xca37_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_mapped(typed, entry, seeds, fakes::kernel_map, fix)
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    fn fc(x: f32) -> FpuF32 {
        FpuF32::from_f32(x)
    }

    /// The next call index of the counter at `at`.
    fn next_call(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n + 1);
        n
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(TOT_N, 0);
            }
        };
    }

    gated_fakes! {
        fake_done s01 OVERRIDE_0015F770 f_0015f770__generated |c| {
            let v = c.bus.read32(DONE_VAL);
            answer(c, v)
        };
        fake_total s01 OVERRIDE_0015F908 f_0015f908__generated |c| {
            let n = next_call(c, TOT_N);
            let v = c.bus.read32(TOT_TAB + 4 * (n % 4));
            answer_f(c, v)
        };
        fake_normal s01 OVERRIDE_0015F918 f_0015f918__generated |c| {
            if c.bus.read32(NORMAL_TYPED) != 0 {
                answer(c, AIR_RIDER + RIDER_HALF_PIPE_NORMAL)
            } else {
                answer(c, UPV)
            }
        };
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let x = FpuF32(c.f[12]);
            let (sp, cp) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            c.bus.write32(sp, (x * fc(0.75) - fc(0.125)).0);
            c.bus.write32(cp, (x * fc(0.5) + fc(0.25)).0);
            answer(c, 0)
        };
        fake_asin s10 OVERRIDE_0031C128 f_0031c128__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.5) + fc(0.25)).0)
        };
        fake_spline_init s10 OVERRIDE_0031D738 f_0031d738__generated |c| answer(c, 0);
        fake_spline_add s10 OVERRIDE_0031D7E0 f_0031d7e0__generated |c| answer(c, 0);
        fake_spline_eval s10 OVERRIDE_0031DEE0 f_0031dee0__generated |c| {
            let t = FpuF32(c.f[12]);
            let spline = c.g[A0][0] as u32;
            answer_f(
                c,
                (t * fc(0.75) + fc(0.125) * FpuF32::from_i32(((spline >> 2) & 7) as i32)).0,
            )
        };
        fake_check s02 OVERRIDE_00168150 f_00168150__generated |c| answer(c, 0);
    }

    // --- The rider camera target's getters. -------------------------------------------------------

    /// The target's rider, filled with random words (the rider's `+0x788` is a plain word here:
    /// the landing getters only add to it).
    fn rider_chain(c: &mut Cpu, r: &mut Rng) {
        put32(c, TARGET + TARGET_RIDER, RIDER);
        fill(c, r, RIDER, 0x200);
        for off in [RIDER_TAKEOFF_POP, RIDER_SURFACE_TYPE] {
            let v = rf(r);
            put32(c, RIDER + off, v);
        }
        args(c, &[TARGET]);
        // Half the seeds: the target is a live typed object with a wrong rider word behind it.
        crate::difftest::maybe_stale::<RiderCameraTarget>(c, r, TARGET);
    }

    macro_rules! float_getter_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident) => {
            #[test]
            fn $test() {
                store_f0!(t, $adapter);
                run(t, $addr, SEEDS, &|c, r, _| rider_chain(c, r));
            }
        };
    }

    macro_rules! word_getter_test {
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident) => {
            #[test]
            fn $test() {
                store_v0!(t, $adapter);
                run(t, $addr, SEEDS, &|c, r, _| rider_chain(c, r));
            }
        };
    }

    word_getter_test!(
        get_surface_type_boundary,
        0x0015_f750,
        f_0015f750__generated,
        a_rider_camera_target_get_surface_type
    );
    float_getter_test!(
        get_takeoff_pop_boundary,
        0x0015_f760,
        f_0015f760__generated,
        a_rider_camera_target_get_takeoff_pop
    );
    word_getter_test!(
        is_ollie_boundary,
        0x0015_f770,
        f_0015f770__generated,
        a_rider_camera_target_is_ollie
    );
    word_getter_test!(
        get_rail_flag_boundary,
        0x0015_f908,
        f_0015f908__generated,
        a_rider_camera_target_get_rail_flag
    );
    word_getter_test!(
        get_landing_normal_boundary,
        0x0015_f918,
        f_0015f918__generated,
        a_rider_camera_target_get_landing_normal
    );
    word_getter_test!(
        get_landing_velocity_boundary,
        0x0015_f928,
        f_0015f928__generated,
        a_rider_camera_target_get_landing_velocity
    );

    // --- The leaf methods. ------------------------------------------------------------------------

    macro_rules! eye_drop_test {
        ($test:ident, $addr:expr, $shard:ident, $gen:ident) => {
            #[test]
            fn $test() {
                store_f0!(t, a_algorithm_get_eye_drop);
                run(t, $addr, SEEDS, &|c, r, _| {
                    // `f0` holds garbage before the call: the answer must be zero.
                    c.f[0] = r.next_u32() | 1;
                    fill(c, r, TARGET, 0x20);
                    args(c, &[TARGET]);
                });
            }
        };
    }

    macro_rules! tuning_test {
        ($test:ident, $addr:expr, $shard:ident, $gen:ident) => {
            #[test]
            fn $test() {
                run(a_algorithm_get_tuning, $addr, SEEDS, &|c, r, _| {
                    // The record is random: the zero at `+0x10` must show.
                    fill(c, r, RIDER, 0x20);
                    let this = r.next_u32();
                    args(c, &[this, RIDER]);
                });
            }
        };
    }

    eye_drop_test!(
        manual_eye_drop_boundary,
        0x0016_04a0,
        s01,
        f_001604a0__generated
    );
    eye_drop_test!(
        matrix_eye_drop_boundary,
        0x0016_07c8,
        s01,
        f_001607c8__generated
    );
    eye_drop_test!(
        relative_eye_drop_boundary,
        0x0016_0be0,
        s01,
        f_00160be0__generated
    );
    eye_drop_test!(
        spline_eye_drop_boundary,
        0x0016_13d8,
        s01,
        f_001613d8__generated
    );
    eye_drop_test!(
        idle_eye_drop_boundary,
        0x0016_1710,
        s01,
        f_00161710__generated
    );
    tuning_test!(
        manual_tuning_boundary,
        0x0016_04b0,
        s01,
        f_001604b0__generated
    );
    tuning_test!(
        matrix_tuning_boundary,
        0x0016_07d8,
        s01,
        f_001607d8__generated
    );
    tuning_test!(
        relative_tuning_boundary,
        0x0016_0bf0,
        s01,
        f_00160bf0__generated
    );
    tuning_test!(
        spline_tuning_boundary,
        0x0016_13e8,
        s01,
        f_001613e8__generated
    );
    tuning_test!(
        idle_tuning_boundary,
        0x0016_1720,
        s01,
        f_00161720__generated
    );

    macro_rules! reset_test {
        ($test:ident, $addr:expr, $shard:ident, $gen:ident) => {
            #[test]
            fn $test() {
                run(a_algorithm_reset_for_rider, $addr, SEEDS, &|c, r, _| {
                    fill(c, r, RIDER, 0x20);
                    let this = r.next_u32();
                    c.g[A0][0] = sx(this);
                    c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                });
            }
        };
    }

    reset_test!(
        manual_cam_reset_for_rider_boundary,
        0x0015_fd48,
        s01,
        f_0015fd48__generated
    );
    reset_test!(
        camera_algorithm_reset_for_rider_boundary,
        0x0016_7e18,
        s02,
        f_00167e18__generated
    );

    /// The stub answers its first argument as the whole 64-bit register; the register save area
    /// is below `sp` (inside the stack window the oracle skips).
    #[test]
    fn debug_printf_stub_boundary() {
        store_v0!(t, a_debug_printf_stub);
        run(t, 0x0016_73b8, SEEDS, &|c, r, _| {
            c.g[A0][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            for reg in [A1, A2, A3, T0, T1, T2, T3] {
                c.g[reg][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            }
            for i in [12, 14, 16, 18] {
                c.f[i] = rf(r);
            }
        });
    }

    // --- The half-pipe air swing. -----------------------------------------------------------------

    /// The pool entries the function reads and their usual values.
    const LITS: [(u32, f32); 19] = [
        (0x6920, 1.0 / 60.0),
        (0x691c, 2.3),
        (0x6918, 0.8),
        (0x6914, 0.2),
        (0x6910, 40000.0),
        (0x690c, 0.001),
        (0x6908, std::f32::consts::FRAC_PI_2),
        (0x6904, 0.063_972_59),
        (0x6900, 0.307_852_5),
        (0x68fc, 0.552_838_5),
        (0x68f8, 0.657_742_5),
        (0x68f4, 0.728_873_6),
        (0x68f0, 0.827_086_87),
        (0x68ec, 0.941_438_4),
        (0x68e8, 1.0 / 60.0),
        (0x68e4, 0.3),
        (0x68e0, 1.0 / 60.0),
        (0x68dc, 1.0 / 60.0),
        (0x68d8, 0.6),
    ];

    /// A scrambled algorithm with the rig, its vtable, the chase setup and the fakes' tables.
    ///
    /// Branches the fixtures reach: the half-pipe camera on (4 of 5) or off with a blend-out
    /// left or not; initialised or not; the air predictor done or not; the total air time kept
    /// (asked twice) or floored at 2.3; the side vector flipped toward the velocity or not; the
    /// exit look replaced by the side (the focus equals the eye in an eighth of the seeds) or
    /// not; the lateral push (limit 40000, 0.5 or 1e9; length above 1 or not); the rotator
    /// angle zero (tiny length) or through `Math_Asin`, the cosine clamped below, kept or
    /// capped (the clamps only when the random lanes happen to make them); the swing running or
    /// past its end; the cross blend running or not; the eye kept at its distance (shortened, or
    /// reset to the old eye when the look is no longer than 1).
    fn air_fixture(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        arm(c);
        for (off, v) in LITS {
            let bits = match r.next_u32() % 8 {
                0 => rf(r),
                _ if off == 0x6910 => pickf(r, &[40000.0, 0.5, 1.0e9, 40000.0]),
                _ => v.to_bits(),
            };
            put32(c, GAME_GP - off, bits);
        }
        let mode = r.next_u32() % 3 / 2;
        let v = qv(r, mode);
        put_vec(c, WORLD_UP, v);

        fill(c, r, OBJ, 0xb8);
        let focus = qv(r, mode);
        put_vec(c, OBJ + CA_FOCUS, focus);
        let eye = if r.next_u32() % 8 == 0 {
            focus
        } else {
            qv(r, mode)
        };
        put_vec(c, OBJ + CA_EYE, eye);
        put32(c, OBJ + CA_RIG, RIG);
        for off in [
            HP_INBOUND_LOOK,
            HP_EXIT_LOOK,
            HP_ROTATOR,
            HP_NEW_LOOK,
            HP_FULL_OUT,
            HP_OUT,
            HP_BLEND_OUT_LAST_LOOK,
            HP_BLEND_OUT_LAST_DELTA,
        ] {
            rq(c, r, OBJ + off);
        }
        let waits = [0.0, 0.5, 1.0, 3.0, -1.0];
        let w = if r.next_u32() % 5 == 0 {
            rf(r)
        } else {
            pickf(r, &waits)
        };
        put32(c, OBJ + HP_INIT_WAIT, w);
        let d = if r.next_u32() % 5 == 0 {
            rf(r)
        } else {
            pickf(r, &[0.5, 1.0, 3.0, 5.0, 0.0])
        };
        put32(c, OBJ + HP_TIME_TO_LAND, d);
        let t = if r.next_u32() % 5 == 0 {
            rf(r)
        } else {
            pickf(r, &[0.0, 0.1, 0.5, 1.0, 2.0, 4.9])
        };
        put32(c, OBJ + HP_TIME_IN_AIR, t);
        let a = rf(r);
        put32(c, OBJ + HP_ROTATOR_ANGLE, a);
        let left = if r.next_u32() % 5 == 0 {
            rf(r)
        } else {
            pickf(r, &[0.0, 0.01, 0.5, 2.0, -1.0])
        };
        put32(c, OBJ + HP_BLEND_OUT_TIME_LEFT, left);
        for off in [HP_CROSS_BLEND_LEFT, HP_CROSS_BLEND_TOTAL] {
            let v = if r.next_u32() % 5 == 0 {
                rf(r)
            } else {
                pickf(r, &[0.0, 0.01, 0.5, 1.0])
            };
            put32(c, OBJ + off, v);
        }
        let doing = if r.next_u32() % 5 == 0 {
            0
        } else {
            pick(r, &[1, 0xffff_ffff])
        };
        put32(c, OBJ + HP_DOING, doing);
        let init = r.next_u32() % 2;
        put32(c, OBJ + HP_INITIALIZED, init);

        // The rig: vtable with the total air time (12), half-pipe normal (16) and air
        // predictor done (19) methods, each at a random `this` delta.
        put32(c, RIG, VT);
        for (slot, f) in [
            (SLOT_TOTAL_AIR_TIME, TOTAL_FN),
            (SLOT_HALF_PIPE_NORMAL, NORMAL_FN),
            (SLOT_AIR_DONE, DONE_FN),
        ] {
            let delta = (r.next_u32() as i16 as i32 & !3) as u16;
            c.bus.write16(VT + 8 * slot, delta);
            put32(c, VT + 8 * slot + 4, f);
        }
        let done = if r.next_u32() % 4 == 0 { 0 } else { 1 };
        put32(c, DONE_VAL, done);
        for i in 0..4 {
            let v = if r.next_u32() % 4 == 0 {
                rf(r)
            } else {
                pickf(r, &[0.5, 1.0, 2.0, 2.3, 2.5, 5.0, 8.0, 100.0])
            };
            put32(c, TOT_TAB + 4 * i, v);
        }
        // The half-pipe normal: now and then the world's z or w axis.
        let up = match r.next_u32() % 6 {
            0 => [0, 0, 0x3f80_0000, 0],
            1 => [0, 0, 0, 0x3f80_0000],
            _ => qv(r, mode),
        };
        put_vec(c, UPV, up);
        // A third of the seeds take the game's shape: the getter answers the rig's rider's
        // half-pipe normal, adopted with wrong bytes behind it in half of them.
        let typed = r.next_u32() % 3;
        put32(c, NORMAL_TYPED, u32::from(typed != 0));
        if typed != 0 {
            put32(c, RIG + 4, AIR_RIDER);
            put_vec(c, AIR_RIDER + RIDER_HALF_PIPE_NORMAL, up);
        }
        // The chase setup: target position and velocity.
        let tpos = qv(r, mode);
        put_vec(c, INFO + INFO_TPOS, tpos);
        let tvel = qv(r, mode);
        put_vec(c, INFO + INFO_TVEL, tvel);

        let blend_out = if r.next_u32() % 5 == 0 {
            rf(r)
        } else {
            pickf(r, &[1.0, 0.5, -2.0, 3.0, 0.0])
        };
        c.f[12] = blend_out;
        c.f[13] = rf(r);
        args(c, &[OBJ, INFO]);
        if typed == 2 {
            crate::difftest::adopt_stale::<ssx3_game_base::race::Rider>(c, AIR_RIDER);
        }
    }

    #[test]
    fn apply_air_swing_boundary() {
        run_mapped(
            a_chase_camera_algorithm_apply_air_swing,
            0x0016_4878,
            AIR_SEEDS,
            air_map,
            &air_fixture,
        );
    }
}
