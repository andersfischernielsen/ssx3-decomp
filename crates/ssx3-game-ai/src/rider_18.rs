//! `src/ai/control/handplantcontrol.cpp` (`cRider_applyJumpPop`, no C++ body), native (cluster
//! n7, list `list-n7-ai-rider-18`): `Rider_LaunchIntoAir`.
//!
//! The rider stays in guest RAM at its layout, through the named offsets below (the velocity,
//! position, ground vectors and the launch outputs are read and written there; the replay, the
//! world script, the metrix and the boost meter are still register-level and are called by
//! address). Every intermediate (the pre-launch velocity, the impulse, the cosines and sines,
//! the steering blend, the temporary vectors) is a Rust value; the old frame of 0x130 bytes held
//! only those, no buffer is handed to a callee.
//!
//! Floats: all FPU code goes through [`FpuF32`] and all VU0 macro code (add, subtract, scale by a
//! register, the four-lane dot product, `vsqrt`, `vrsqrt`, `vdiv`, the cross product) through
//! [`VuF32`] lane by lane in the old instruction order, as the other AI units do.
//!
//! Registers at the calls (the oracle compares them): `f12` is kept as the old body leaves it
//! (the two cosine angles, the steering sine angles, then `f0` for `Rider_AddBoost`, which takes
//! its amount in `f12` and gets whatever `f0` holds: `c.f[0]` is written where the old body wrote
//! `f0` on the way, and read at the call). `a1`..`a3` that the old body left stale between calls
//! are passed on where the call log shows them (the replay's id and metrix record reach
//! `WScriptMan_PostJumpEvent`, the steered flag reaches `Rider_AddBoost` and
//! `AI_GetFrameCounter`); those callees do not read them. The registers `a1`..`a3` the caller
//! passed in are not forwarded (the math functions only read `f12`): the fixture zeroes them.
//!
//! Not reproduced on purpose: cycle charges, the old frame (`s0`, `s1`, `f20`..`f27`, `ra`
//! saves), VU0 register, accumulator and Q leftovers, FPU register and FCC leftovers.
//! Kernel services: none.

use crate::abi::{arg, farg};
use crate::call::{gcall, Unwound};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::GameModule;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `float Math_Cos(float x /* f12 */)`.
const MATH_COS: u32 = 0x0031_c040;
/// `float Math_Sin(float x /* f12 */)`.
const MATH_SIN: u32 = 0x0031_bf60;
/// `int Rider_GetMainState(Rider*)`.
const GET_MAIN_STATE: u32 = 0x0011_fe98;
/// `void Replay_OnRiderLaunch(Replay*, int rider_id, void* metrix_record)`.
const REPLAY_ON_RIDER_LAUNCH: u32 = 0x0027_07e0;
/// `void WScriptMan_PostJumpEvent(WScriptMan*)`.
const POST_JUMP_EVENT: u32 = 0x0030_9848;
/// `void RiderMetrix_InterruptTrick(Metrix*, int stance_changed, int steered)`.
const INTERRUPT_TRICK: u32 = 0x0011_9e38;
/// `void Rider_AddBoost(Rider*, int mask)` (the amount in `f12`).
const RIDER_ADD_BOOST: u32 = 0x0010_e098;
/// `int AI_GetFrameCounter()`.
const AI_GET_FRAME_COUNTER: u32 = 0x0012_98c8;

// --- Guest data. -------------------------------------------------------------------------------

/// The rider: its position, the ground up vector, the velocity (`mVelocity`), the ground
/// direction (its z at +8 the slope cosine), heading and side vectors, and the flattened heading
/// written out.
const R_POS: u32 = 0x110;
const R_UP: u32 = 0x1c0;
const R_VEL: u32 = 0x1e0;
const R_VEL_Z: u32 = 0x1e8;
const R_DIR: u32 = 0x370;
const R_DIR_Y: u32 = 0x374;
const R_DIR_Z: u32 = 0x378;
const R_HEADING: u32 = 0x380;
const R_HEADING_Z: u32 = 0x388;
const R_SIDE: u32 = 0x3a0;
const R_SIDE_Z: u32 = 0x3a8;
const R_FLAT_HEADING: u32 = 0x3c0;
/// The speed cap, the flags halfword (0x20: no take-off slowdown), and the stances compared for
/// the trick metrix.
const R_MAX_SPEED: u32 = 0x2e4;
const R_FLAGS: u32 = 0x2d4;
const R_STANCE_A: u32 = 0x320;
const R_STANCE_B: u32 = 0x324;
/// The sub state (11..13 skip the take-off damping).
const R_SUB_STATE: u32 = 0x434;
/// The forward air speed out and the launched-with-a-push flag out.
const R_AIR_FORWARD: u32 = 0x5a4;
const R_PUSHED: u32 = 0x5a8;
/// The owner (take-off frame at +0x10, jump flag at +0x14), the rider's metrix and its id.
const R_OWNER: u32 = 0x77c;
const R_METRIX: u32 = 0x790;
const R_RIDER_ID: u32 = 0x86c;
const OWNER_FRAME: u32 = 0x10;
const OWNER_JUMP_FLAG: u32 = 0x14;
/// The metrix record handed to the replay.
const METRIX_RECORD: u32 = 0xfc;

/// The rail main state (the push goes along the board's up vector).
const MAIN_STATE_RAIL: u32 = 4;
/// Sub states 11..13 skip the take-off damping.
const SUB_STATE_NO_DAMP_FIRST: u32 = 11;
const SUB_STATE_NO_DAMP_COUNT: u32 = 3;
/// Flag bit of `R_FLAGS` that keeps the take-off speed.
const FLAG_KEEP_SPEED: u32 = 0x20;

/// `gp - 0x848`: the application; `+0x84` the game, `+0x28` of that the replay.
const GP_APP: u32 = 0x848;
const APP_GAME: u32 = 0x84;
/// `gp + 0xce8`: the world script manager.
const GP_WSCRIPT: u32 = 0xce8;

/// The static vectors: the X axis (`t4vect_XAxis`, the default heading) and the Z axis.
const T4VECT_XAXIS: u32 = 0x004f_f140;
const T4VECT_ZAXIS: u32 = 0x004f_f160;

/// `.lit4` constants, subtracted from `gp`.
const LIT_DROP_PUSH: u32 = 0x7bf0; // the drop's impulse
const LIT_KNEE: u32 = 0x7bec; // the speed below which the impulse scales with it (972)
const LIT_SLOPE: u32 = 0x7be8; // its slope
const LIT_BASE: u32 = 0x7be4; // its base (361)
const LIT_FAST: u32 = 0x7be0; // the factor above the knee (708)
const LIT_MIN: u32 = 0x7bdc; // the impulse's lower clamp (361)
const LIT_MAX: u32 = 0x7bd8; // and upper clamp (708)
const LIT_ANGLE_LO: u32 = 0x7bd4; // the lower lip angle (50 degrees)
const LIT_ANGLE_HI: u32 = 0x7bd0; // the higher lip angle (70 degrees)
const LIT_SIDE_BIAS: u32 = 0x7bcc; // the share of the side vector added to the direction (0.2)
const LIT_STEER_ANGLE: u32 = 0x7bc8; // the steering sine's angle (20 degrees)
const LIT_STEER_CAP: u32 = 0x7bc4; // the steering blend's cap (0.95)
const LIT_MARGIN: u32 = 0x7bc0; // the lip margin above the high angle's cosine (0.02)
const LIT_RAMP_END: u32 = 0x7bbc; // the speed share where the undo reaches full (0.7)
const LIT_FLAT_LIMIT: u32 = 0x7bb8; // the flat ground heading z limit (0.05)
const LIT_FLAT_LIMIT_NEG: u32 = 0x7bb4; // and its negative
const LIT_FLAT_SLOW: u32 = 0x7bb0; // the flat take-off velocity scale (0.8)
const LIT_FRAME_STEP: u32 = 0x7bac; // seconds per frame (1/60)
const LIT_DAMP_TIME: u32 = 0x7ba8; // the take-off damping time (0.539)
const LIT_DAMP_EARLY: u32 = 0x7ba4; // the damping factor during it (0.694)
const LIT_DAMP_FLOOR: u32 = 0x7ba0; // the factor the ramp starts from
const LIT_DAMP_RATE: u32 = 0x7b9c; // the ramp rate

/// 0.5 and 4.0.
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const FOUR: FpuF32 = FpuF32(0x4080_0000);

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

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let a = gp(c).wrapping_sub(off);
    rdf(c, a)
}

/// An FPU value as a VU lane and back (`mfc1` / `qmtc2`, `qmfc2` / `mtc1`).
fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// A quadword (`lq` / `lqc2`).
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

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`.
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `|a|` through `vsqrt` (Q).
fn vlength(a: V4) -> FpuF32 {
    fp(VuF32::sqrt(vdot(a, a)))
}

/// `a / |a|` through `vrsqrt` and a scale by Q.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    vscale(a, q)
}

/// `opmula` then `opmsub` and `w = w - w`: the cross product `a x b`.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

// --- The function. -----------------------------------------------------------------------------

/// The push off a ground lip (not a rail): the push goes along `normalize(dir + side * 0.2)`;
/// when the side's z, the slope factor `t` and the velocity's z are all non-negative the
/// velocity is steered toward the side instead (`dir * (1-f) + side * f` and the velocity part
/// across the heading kept, `f` capped at 0.95). Returns whether it steered. `f0` is left in
/// `c.f[0]` as the old body leaves it.
fn ground_push(
    c: &mut Cpu,
    r: u32,
    impulse: FpuF32,
    speed: FpuF32,
    cos_lo: FpuF32,
    cos_hi: FpuF32,
) -> R<bool> {
    let dir_z = rdf(c, r.wrapping_add(R_DIR_Z));
    let span = cos_hi - cos_lo;
    let bias = lit(c, LIT_SIDE_BIAS);
    c.f[0] = bias.0;
    let side = rdq(c, r.wrapping_add(R_SIDE));
    let side_scaled = vscale(side, vu(bias));
    let rel = dir_z - cos_lo;
    let inv = FpuF32::ONE.div(span);
    let dir = rdq(c, r.wrapping_add(R_DIR));
    let sum = vadd(dir, side_scaled);
    let zero = FpuF32::ZERO;
    let n = vnormalize(sum);
    let t = rel * inv;
    let side_z = rdf(c, r.wrapping_add(R_SIDE_Z));
    c.f[0] = side_z.0;
    let mut steer = false;
    if !side_z.lt(zero) && !t.lt(zero) {
        let vz = rdf(c, r.wrapping_add(R_VEL_Z));
        c.f[0] = vz.0;
        steer = !vz.lt(zero);
    }
    if !steer {
        // velocity += dir * impulse.
        let push = vscale(n, vu(impulse));
        let vel = rdq(c, r.wrapping_add(R_VEL));
        wrq(c, r.wrapping_add(R_VEL), vadd(vel, push));
        return Ok(false);
    }

    // The steered push. `f12` is zero (`f22`) for the first sine.
    c.f[12] = zero.0;
    let dir_y = rdf(c, r.wrapping_add(R_DIR_Y));
    c.f[0] = dir_y.0;
    let dir_x = rdf(c, r.wrapping_add(R_DIR));
    // The ground direction flattened: x, y, 0, 0.
    let flat = vnormalize([vu(dir_x), vu(dir_y), VuF32::ZERO, VuF32::ZERO]);
    // side - flat * (side . flat), normalised.
    let side_dot = vdot(side, flat);
    c.f[0] = side_dot.0;
    let side_n = vnormalize(vsub(side, vscale(flat, side_dot)));
    // velocity - flat * (velocity . flat), normalised.
    let vel = rdq(c, r.wrapping_add(R_VEL));
    let vel_dot = vdot(vel, flat);
    c.f[0] = vel_dot.0;
    let vel_n = vnormalize(vsub(vel, vscale(flat, vel_dot)));
    // sin 0 and sin 20 degrees; `a0` still holds the velocity dot's bits from `mfc1`.
    gcall(c, MATH_SIN, [vel_dot.0])?;
    let sin_lo = FpuF32(c.f[0]);
    let steer_angle = lit(c, LIT_STEER_ANGLE);
    c.f[12] = steer_angle.0;
    gcall(c, MATH_SIN, [vel_dot.0])?;
    let sin_hi = FpuF32(c.f[0]);
    let range = sin_hi - sin_lo;
    let side_n_z = fp(side_n[2]);
    let cap = lit(c, LIT_STEER_CAP);
    let rel2 = side_n_z - sin_lo;
    let inv2 = FpuF32::ONE.div(range);
    let tf = t * rel2;
    let f = tf * inv2;
    let blend = if zero.le(f) { f.min(cap) } else { zero };

    let inv_blend = FpuF32::ONE - blend;
    c.f[0] = inv_blend.0;
    // dir = normalize(n * (1 - blend) + side * blend).
    let a = vscale(n, vu(inv_blend));
    let blend_speed = blend * speed;
    let b = vscale(side_n, vu(blend));
    let nd = vnormalize(vadd(a, b));
    // velocity = v * (1 - blend) + vdir * blend * speed + nd * impulse * 0.5.
    let vel = rdq(c, r.wrapping_add(R_VEL));
    let keep = vscale(vel, vu(inv_blend));
    let steered = vscale(vel_n, vu(blend_speed));
    let sum = vadd(keep, steered);
    let g = vscale(nd, vu(impulse));
    let h = vscale(g, vu(HALF));
    wrq(c, r.wrapping_add(R_VEL), vadd(sum, h));
    Ok(true)
}

/// On a lip steeper than the high angle (+0.02): when the change of the velocity's x and y
/// points against the old velocity's (`old . dv < 0`), take `dv * k` back off, `k` ramping 0..1
/// as the old speed goes from half to 70% of the maximum.
fn undo_backward(c: &mut Cpu, r: u32, old_vel: V4, speed: FpuF32) {
    let vel = rdq(c, r.wrapping_add(R_VEL));
    let dv = vsub(vel, old_vel);
    let old_xy = [old_vel[0], old_vel[1], VuF32::ZERO, old_vel[3]];
    let dv_xy = [dv[0], dv[1], VuF32::ZERO, dv[3]];
    let zero = FpuF32::ZERO;
    let d = fp(vdot(old_xy, dv_xy));
    if !d.lt(zero) {
        return;
    }
    let max = rdf(c, r.wrapping_add(R_MAX_SPEED));
    let ramp_end = lit(c, LIT_RAMP_END);
    let a = max * HALF;
    let b = max * ramp_end;
    let k = if !a.le(speed) {
        zero
    } else if !speed.le(b) {
        FpuF32::ONE
    } else {
        let span = b - a;
        let rel = speed - a;
        rel.div(span)
    };
    let back = vscale(dv_xy, vu(k));
    let vel = rdq(c, r.wrapping_add(R_VEL));
    wrq(c, r.wrapping_add(R_VEL), vsub(vel, back));
}

/// The ground heading flattened (z = 0) and normalised (or the X axis when x and y are 0) goes
/// to `+0x3c0`; when the heading's z is within +-0.05 (flat ground) the velocity loses its part
/// along it, the position moves 4 units along it, and unless the keep-speed flag is set the
/// velocity is scaled by ~0.8.
fn flat_ground(c: &mut Cpu, r: u32) {
    let hv = rdq(c, r.wrapping_add(R_HEADING));
    let hz = rdf(c, r.wrapping_add(R_HEADING_Z));
    let v = [hv[0], hv[1], VuF32::ZERO, hv[3]];
    let zero = FpuF32::ZERO;
    let nonzero = zero.lt(fp(v[0]).abs()) || zero.lt(fp(v[1]).abs());
    let v = if nonzero {
        let len = VuF32::sqrt(vdot(v, v));
        let q = VuF32::div(VuF32::ONE, len);
        [v[0] * q, v[1] * q, v[2] * q, v[3] * q]
    } else {
        rdq(c, T4VECT_XAXIS)
    };
    let limit = lit(c, LIT_FLAT_LIMIT);
    wrq(c, r.wrapping_add(R_FLAT_HEADING), v);
    if !hz.lt(limit) {
        return;
    }
    let neg_limit = lit(c, LIT_FLAT_LIMIT_NEG);
    if !neg_limit.lt(hz) {
        return;
    }
    // velocity -= v * (velocity . v / v . v); position += v * 4.
    let vel = rdq(c, r.wrapping_add(R_VEL));
    let along = fp(vdot(vel, v));
    let norm = fp(vdot(v, v));
    let k = along.div(norm);
    wrq(c, r.wrapping_add(R_VEL), vsub(vel, vscale(v, vu(k))));
    let step = vscale(v, vu(FOUR));
    let pos = rdq(c, r.wrapping_add(R_POS));
    wrq(c, r.wrapping_add(R_POS), vadd(pos, step));
    let flags = c.lh(r.wrapping_add(R_FLAGS)) as u32;
    if flags & FLAG_KEEP_SPEED != 0 {
        return;
    }
    let slow = lit(c, LIT_FLAT_SLOW);
    let vel = rdq(c, r.wrapping_add(R_VEL));
    wrq(c, r.wrapping_add(R_VEL), vscale(vel, vu(slow)));
}

/// `void Rider_LaunchIntoAir(Rider *r, float push /* f12 */)` (0x114298): the jump impulse at
/// take-off. A negative `push` is an ollie-less drop (the owner's jump flag set to -1, a fixed
/// small impulse); otherwise the impulse is `push^2 * f(speed)` clamped to 361..708. On a rail
/// (main state 4) it goes along the board's up vector; otherwise along the ground direction plus
/// a fifth of the side vector, and on lips at most as steep as 50 degrees the velocity is also
/// steered toward the side by a slope factor. Then the replay, the world script (jump event),
/// the trick metrix (interrupt) and the boost meter are told. On lips steeper than 70 degrees
/// the backward part of the change is undone with speed; on flat ground the lateral part of
/// the velocity is removed (and slowed), the speed is capped at the maximum, early take-offs
/// are damped, and the forward air speed (`+0x5a4`) and the pushed flag (`+0x5a8`) are stored.
pub fn rider_launch_into_air(c: &mut Cpu, r: u32, push: FpuF32) -> R<()> {
    let negative = push.lt(FpuF32::ZERO);
    // The velocity before the push, and its length.
    let old_vel = rdq(c, r.wrapping_add(R_VEL));
    let speed = vlength(old_vel);

    let impulse = if negative {
        let owner = rd32(c, r.wrapping_add(R_OWNER));
        wr32(c, owner.wrapping_add(OWNER_JUMP_FLAG), u32::MAX);
        lit(c, LIT_DROP_PUSH)
    } else {
        // push^2 * (speed < 972 ? speed * k + 361 : 708), clamped to 361..708.
        let knee = lit(c, LIT_KNEE);
        let squared = push * push;
        let factor = if speed.lt(knee) {
            let slope = lit(c, LIT_SLOPE);
            let base = lit(c, LIT_BASE);
            speed * slope + base
        } else {
            lit(c, LIT_FAST)
        };
        let scaled = squared * factor;
        let lo = lit(c, LIT_MIN);
        let hi = lit(c, LIT_MAX);
        if lo.le(scaled) {
            scaled.min(hi)
        } else {
            lo
        }
    };

    // The cosines of the two lip angles.
    let angle_lo = lit(c, LIT_ANGLE_LO);
    c.f[12] = angle_lo.0;
    gcall(c, MATH_COS, [r])?;
    let cos_lo = FpuF32(c.f[0]);
    let angle_hi = lit(c, LIT_ANGLE_HI);
    c.f[12] = angle_hi.0;
    gcall(c, MATH_COS, [r])?;
    let cos_hi = FpuF32(c.f[0]);

    let mut steered = false;
    if gcall(c, GET_MAIN_STATE, [r])? == MAIN_STATE_RAIL {
        // On a rail: velocity += up * impulse.
        let up = rdq(c, r.wrapping_add(R_UP));
        let push_v = vscale(up, vu(impulse));
        let vel = rdq(c, r.wrapping_add(R_VEL));
        wrq(c, r.wrapping_add(R_VEL), vadd(vel, push_v));
    } else {
        steered = ground_push(c, r, impulse, speed, cos_lo, cos_hi)?;
    }

    // Tell the replay, the world script, the metrix and the boost meter.
    let app_slot = gp(c).wrapping_sub(GP_APP);
    let app = rd32(c, app_slot);
    let metrix = rd32(c, r.wrapping_add(R_METRIX));
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let rider_id = rd32(c, r.wrapping_add(R_RIDER_ID));
    let record = metrix.wrapping_add(METRIX_RECORD);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    gcall(c, REPLAY_ON_RIDER_LAUNCH, [replay, rider_id, record])?;
    // `a1`/`a2` still hold the replay call's id and record (the callee reads only `a0`).
    let wscript_slot = gp(c).wrapping_add(GP_WSCRIPT);
    let wscript = rd32(c, wscript_slot);
    gcall(c, POST_JUMP_EVENT, [wscript, rider_id, record])?;
    let stance_b = rd32(c, r.wrapping_add(R_STANCE_B));
    let stance_a = rd32(c, r.wrapping_add(R_STANCE_A));
    let metrix = rd32(c, r.wrapping_add(R_METRIX));
    let stance_changed = (stance_a ^ stance_b) != 0;
    gcall(
        c,
        INTERRUPT_TRICK,
        [metrix, stance_changed as u32, steered as u32],
    )?;
    // `Rider_AddBoost` takes its amount from `f12`, which the old body fills from `f0`.
    c.f[12] = c.f[0];
    gcall(c, RIDER_ADD_BOOST, [r, 1, steered as u32])?;

    // On a steep lip the backward part of the change is undone with speed.
    let margin = lit(c, LIT_MARGIN);
    let dir_z = rdf(c, r.wrapping_add(R_DIR_Z));
    let limit = cos_hi + margin;
    if limit.lt(dir_z) {
        undo_backward(c, r, old_vel, speed);
    }

    flat_ground(c, r);

    // Cap the speed at the maximum.
    let max = rdf(c, r.wrapping_add(R_MAX_SPEED));
    let vel = rdq(c, r.wrapping_add(R_VEL));
    let len = vlength(vel);
    if max.lt(len) {
        let k = max.div(len);
        wrq(c, r.wrapping_add(R_VEL), vscale(vel, vu(k)));
    }

    // A real push outside sub states 11..13: the take-off damping, 0.694 for the first 0.539 s
    // after the owner's take-off frame, then ramping to 1.
    if FpuF32::ZERO.le(push) {
        let sub = rd32(c, r.wrapping_add(R_SUB_STATE)).wrapping_sub(SUB_STATE_NO_DAMP_FIRST);
        if sub >= SUB_STATE_NO_DAMP_COUNT {
            let now = gcall(c, AI_GET_FRAME_COUNTER, [r, 1, steered as u32])?;
            let owner = rd32(c, r.wrapping_add(R_OWNER));
            let per_frame = lit(c, LIT_FRAME_STEP);
            let start = rd32(c, owner.wrapping_add(OWNER_FRAME));
            let early = lit(c, LIT_DAMP_TIME);
            let frames = FpuF32::from_i32(now.wrapping_sub(start) as i32);
            let t = frames * per_frame;
            let damp = if !t.le(early) {
                let since = t - early;
                let floor = lit(c, LIT_DAMP_FLOOR);
                let rate = lit(c, LIT_DAMP_RATE);
                let u = since * rate;
                let u = u.min(FpuF32::ONE);
                let rest = FpuF32::ONE - u;
                let rest = rest * floor;
                u + rest
            } else {
                lit(c, LIT_DAMP_EARLY)
            };
            let vel = rdq(c, r.wrapping_add(R_VEL));
            wrq(c, r.wrapping_add(R_VEL), vscale(vel, vu(damp)));
        }
    }

    // Forward air speed: (velocity . dir) * |(axis x velocity)^ x dir|.
    let axis = rdq(c, T4VECT_ZAXIS);
    let vel = rdq(c, r.wrapping_add(R_VEL));
    let cross = vcross(axis, vel);
    let cross_len = vlength(cross);
    let forward = if !FpuF32::ZERO.lt(cross_len) {
        FpuF32::ZERO
    } else {
        let inv = FpuF32::ONE.div(cross_len);
        let unit = vscale(cross, vu(inv));
        let dir = rdq(c, r.wrapping_add(R_DIR));
        let across = vcross(unit, dir);
        let along = fp(vdot(vel, dir));
        let across_len = vlength(across);
        along * across_len
    };
    wr32(c, r.wrapping_add(R_AIR_FORWARD), forward.0);
    let pushed = FpuF32::ZERO.lt(push);
    wr32(c, r.wrapping_add(R_PUSHED), pushed as u32);
    Ok(())
}

fn a_rider_launch_into_air(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_launch_into_air(c, arg(c, 0), farg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0011_4298, a_rider_launch_into_air, "Rider_LaunchIntoAir")];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, Rng, DATA, GAME_GP, SP};
    use ssx3_ee_rt::cpu::sx;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6470;
    const MAGIC: u32 = 0x5e07_0047;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x30000;
    const OWNER: u32 = DATA + 0x31000;
    const METRIX: u32 = DATA + 0x31200;
    const APP: u32 = DATA + 0x31400;
    const GAME: u32 = DATA + 0x31500;
    const REPLAY: u32 = DATA + 0x31600;
    const WSCRIPT: u32 = DATA + 0x31700;
    /// Answers of the fakes: `Rider_GetMainState` and `AI_GetFrameCounter`.
    const FX_MAIN: u32 = DATA + 0x32000;
    const FX_FRAME: u32 = DATA + 0x32010;

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        // The math functions answer in f0, from their argument.
        fake_cos s10 OVERRIDE_0031C040 f_0031c040__generated |c| {
            let x = f32::from_bits(c.f[12]);
            c.f[0] = x.cos().to_bits();
            0
        }
        fake_sin s10 OVERRIDE_0031BF60 f_0031bf60__generated |c| {
            let x = f32::from_bits(c.f[12]);
            c.f[0] = x.sin().to_bits();
            0
        }
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            c.bus.read32(FX_MAIN)
        }
        fake_frame s00 OVERRIDE_001298C8 f_001298c8__generated |c| {
            c.bus.read32(FX_FRAME)
        }
        // The replay, the world script, the metrix and the boost meter: no answer; the oracle
        // compares their arguments.
        fake_replay s07 OVERRIDE_002707E0 f_002707e0__generated |c| {
            0
        }
        fake_post_jump s10 OVERRIDE_00309848 f_00309848__generated |c| {
            0
        }
        fake_trick s00 OVERRIDE_00119E38 f_00119e38__generated |c| {
            0
        }
        fake_boost s00 OVERRIDE_0010E098 f_0010e098__generated |c| {
            0
        }
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s00::f_00114298__generated(c);
    }

    fn new(c: &mut Cpu) {
        a_rider_launch_into_air(c);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[(r.next_u32() as usize) % of.len()]
    }

    /// A w lane: zero mostly, sometimes a small value.
    fn w_lane(r: &mut Rng) -> u32 {
        if r.next_u32() % 5 == 0 {
            r.f32(0.5)
        } else {
            0
        }
    }

    fn put_vec(c: &mut Cpu, at: u32, v: [u32; 4]) {
        for (i, w) in v.iter().enumerate() {
            c.bus.write32(at + 4 * i as u32, *w);
        }
    }

    /// `Rider_LaunchIntoAir`. By seed: the push -1 / -0 / 0 / small / around one / large (the
    /// negative drop, `0 < push` false and `0 <= push` true, the impulse below the 361 floor,
    /// inside the range, above 708, with the speed below and above the 972 knee); the main
    /// state 4 (rail) or not; the ground direction's z from below the 70 degree cosine to above
    /// the 50 degree one (the push straight, the side/velocity-z gates of the steer, the steer
    /// with a blend of any size up to the 0.95 cap, the lip margin test and the undo with the
    /// old speed below half the maximum, between half and 70% of it, and above, and with
    /// `old . dv` of either sign); the side vector's z and the velocity's z of either sign; the
    /// heading with x and y both zero (the X axis), x zero only, or both set, and z inside and
    /// outside +-0.05 (the flat ground branch, the keep-speed flag on and off); the maximum
    /// speed far above the speed (no cap) or below it (the cap); the sub state 11..13 or other,
    /// the take-off frame 0 / 10 / 32 / 33 / 40 / 100 / 3000 frames ago (the constant damping,
    /// the ramp, its clamp to 1); the velocity's x and y zero (no forward air speed). The
    /// stance words equal or not. Not reachable: the steering blend `f < 0` (`side.z >= 0` is
    /// a gate of the steer, and the side vector's z survives the flattening); a callee
    /// unwinding (the fakes never do here).
    #[test]
    fn rider_launch_into_air_boundary() {
        fakes::boundary_mapped(
            old,
            new,
            3000,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0047_0000 ^ 0x114298, 0);
                elf_image(c);
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                // The math functions do not read the caller's `a1`..`a3`.
                for reg in [A1, A2, A3] {
                    c.g[reg][0] = 0;
                }
                // The words neither body writes before reading are the same (zero).
                for off in (0..0x200u32).step_by(4) {
                    c.bus.write32(SP - 0x200 + off, 0);
                }
                for off in (0..0x900u32).step_by(4) {
                    let w = r.next_u32();
                    c.bus.write32(RIDER + off, w);
                }
                // The static axes.
                c.bus.write128(T4VECT_XAXIS, 0x3f80_0000u128);
                c.bus.write128(T4VECT_ZAXIS, (0x3f80_0000u128) << 64);

                // The velocity: speeds below and above the knee, sometimes straight up/down.
                let scale = pick(&mut r, &[50.0f32, 400.0, 900.0, 1500.0, 3000.0]);
                let (mut vx, mut vy) = (r.f32(scale), r.f32(scale));
                let vz = r.f32(scale);
                if r.next_u32() % 6 == 0 {
                    vx = 0;
                    vy = 0;
                }
                let vw = w_lane(&mut r);
                put_vec(c, RIDER + R_VEL, [vx, vy, vz, vw]);
                let fl = |b: u32| f32::from_bits(b) as f64;
                let speed = (fl(vx).powi(2) + fl(vy).powi(2) + fl(vz).powi(2) + fl(vw).powi(2))
                    .sqrt() as f32;
                let speed = speed.max(1.0);
                let max = match r.next_u32() % 6 {
                    0 => speed / 0.3,
                    1 | 2 => speed / 0.6,
                    3 => speed / 0.9,
                    4 => speed * 0.8,
                    _ => 1.0e6,
                };
                c.bus.write32(RIDER + R_MAX_SPEED, max.to_bits());

                let up = [r.f32(1.0), r.f32(1.0), r.f32(1.0), 0];
                put_vec(c, RIDER + R_UP, up);
                let dir_z = pick(
                    &mut r,
                    &[
                        -0.2f32, 0.1, 0.3, 0.35, 0.4, 0.5, 0.6, 0.64, 0.65, 0.7, 0.85, 0.99,
                    ],
                );
                let dir_z = if r.next_u32() % 4 == 0 {
                    r.f32(1.0)
                } else {
                    dir_z.to_bits()
                };
                let dir = [r.f32(1.0), r.f32(1.0), dir_z, 0];
                put_vec(c, RIDER + R_DIR, dir);
                let side_z = pick(&mut r, &[-0.5f32, -0.01, 0.0, 0.2, 0.6, 0.9]);
                let side = [r.f32(1.0), r.f32(1.0), side_z.to_bits(), 0];
                put_vec(c, RIDER + R_SIDE, side);
                let (hx, hy) = match r.next_u32() % 4 {
                    0 => (0, 0),
                    1 => (0, r.f32(1.0)),
                    _ => (r.f32(1.0), r.f32(1.0)),
                };
                let hz = pick(
                    &mut r,
                    &[
                        0.0f32, 0.02, -0.02, 0.049, 0.051, -0.049, -0.051, 0.06, -0.06, 0.5,
                    ],
                );
                let hw = w_lane(&mut r);
                put_vec(c, RIDER + R_HEADING, [hx, hy, hz.to_bits(), hw]);
                let pos = [r.f32(100.0), r.f32(100.0), r.f32(100.0), 0];
                put_vec(c, RIDER + R_POS, pos);
                let keep = if r.next_u32() % 2 == 0 {
                    FLAG_KEEP_SPEED
                } else {
                    0
                };
                let flags = (r.next_u32() & !FLAG_KEEP_SPEED) | keep;
                c.bus.write32(RIDER + R_FLAGS, flags);
                let sub = pick(&mut r, &[0u32, 5, 10, 11, 12, 13, 14, 20]);
                c.bus.write32(RIDER + R_SUB_STATE, sub);
                let (sa, sb) = (r.next_u32(), r.next_u32());
                c.bus.write32(RIDER + R_STANCE_A, sa);
                let same = r.next_u32() % 2 == 0;
                c.bus
                    .write32(RIDER + R_STANCE_B, if same { sa } else { sb });
                c.bus.write32(RIDER + R_RIDER_ID, r.next_u32() % 8);
                c.bus.write32(RIDER + R_OWNER, OWNER);
                c.bus.write32(RIDER + R_METRIX, METRIX);
                let now = 5000u32;
                let ago = pick(&mut r, &[0u32, 10, 32, 33, 40, 100, 3000]);
                c.bus.write32(OWNER + OWNER_FRAME, now - ago);
                let flag = r.next_u32();
                c.bus.write32(OWNER + OWNER_JUMP_FLAG, flag);
                c.bus.write32(FX_FRAME, now);
                let main = if r.next_u32() % 4 == 0 {
                    MAIN_STATE_RAIL
                } else {
                    r.next_u32() % 4
                };
                c.bus.write32(FX_MAIN, main);
                // The application, the game and the replay, and the world script manager.
                c.bus.write32(GAME_GP - GP_APP, APP);
                c.bus.write32(APP + APP_GAME, GAME);
                c.bus.write32(GAME + 0x28, REPLAY);
                c.bus.write32(GAME_GP + GP_WSCRIPT, WSCRIPT);

                let push = pick(
                    &mut r,
                    &[
                        -1.0f32, -0.0, 0.0, 0.05, 0.3, 0.8, 1.0, 1.2, 1.4, 2.0, 3.0, 10.0,
                    ],
                );
                c.f[12] = push.to_bits();
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
