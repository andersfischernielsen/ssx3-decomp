//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-15`): the handplant state's `Update` and `UpdateVelocity`,
//! `DangerMan_GetRiderDangerLevel`, the `MissionRider` destructor, `RaceStateRace_Enter`, the debug
//! printf stub and the nine `RiderIface` leaf stubs.
//!
//! Guest state stays in guest RAM at its address and layout (register-level code still reads it),
//! through the named offsets below, except the rider's named fields (the typed rider:
//! `read_rider`/`with_rider`); register-level callees are `gcall`s by address, so the call
//! logs match the old bodies'.
//!
//! Floats: FPU arithmetic and compares go through [`FpuF32`] (the old operation order, the PS2
//! compare order); the VU0 macro code (vector scale, add, subtract, cross product, four-lane dot,
//! `vrsqrt` normalise, the quaternion product) goes through [`VuF32`] lane by lane in the old
//! instruction order. `f12`/`f13` are set exactly where the old bodies set them and never touched
//! elsewhere (the oracle compares them at every call).
//!
//! Guest memory is lent (`scratch::lend`) only where a register-level callee gets a pointer
//! (`Update`: the sine and cosine; `GetRiderDangerLevel`: the avalanche record at `+0` and the
//! position copy at `+0x20`; the destructor of a base subobject: the vtable copies the rider keeps
//! pointing at, in the old frame's 0x130 bytes so that they keep the old addresses).
//!
//! Not reproduced on purpose: cycle charges, the stack saves, the vector temporaries of the old
//! frames, VU0 register / accumulator / Q / FCC leftovers, FPU register leftovers, and stale
//! argument registers the callees do not read (`a1`..`a3` of the calls; `UpdateVelocity` takes
//! only `this`, `Rider_BuildWorldMatrix` only the rider). The debug stub's stores of its argument
//! registers land below `sp` and are dead. Kernel services: none.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{
    HandplantMotion, read_handplant_motion, with_handplant_motion,
};
use ssx3_game_base::race::{ai_table_word, read_air_predictor, read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `Math_SinCos(&sin, &cos)` with the angle in `f12`.
const SINCOS: u32 = 0x0031_be50;

// --- Guest data. -------------------------------------------------------------------------------

/// The all-zero quad (`0x500000 - 0xee0`), the "up" quad (`0x500000 - 0xea0`) and the default
/// vector the leaf stubs answer (`0x500000 - 0xe60`).
const ZERO_VEC: u32 = 0x004f_f120;
const UP_VEC: u32 = 0x004f_f160;
const DEFAULT_VEC: u32 = 0x004f_f1a0;

/// `.lit4` constants at `gp - off`.
/// `Update`: the tick (1/60), the launch time, the two step times of the air predictor, the
/// orientation scale.
const LIT_TICK: u32 = 0x7204;
const LIT_LAUNCH_TIME: u32 = 0x7200;
const LIT_AP_DT_LAUNCH: u32 = 0x71fc;
const LIT_ORIENT_SCALE: u32 = 0x71f8;
const LIT_AP_DT_STEP: u32 = 0x71f4;
/// `UpdateVelocity`: the side factor, then the speed factor of kinds 3, 4, 5, the kind 6 speed and
/// its lift.
const LIT_SIDE: u32 = 0x71f0;
const LIT_SPEED_3: u32 = 0x71ec;
const LIT_SPEED_4: u32 = 0x71e8;
const LIT_SPEED_5: u32 = 0x71e4;
const LIT_SPEED_6: u32 = 0x71e0;
const LIT_LIFT_6: u32 = 0x71dc;
/// `GetRiderDangerLevel`: the avalanche bands (1200.446, 2999.697).
const LIT_BAND_NEAR: u32 = 0x6e24;
const LIT_BAND_FAR: u32 = 0x6e20;

/// Float immediates of the old bodies (bits).
const F_2_0: u32 = 0x4000_0000;
const F_5_0: u32 = 0x40a0_0000;
const F_10_0: u32 = 0x4120_0000;
const F_15_0: u32 = 0x4170_0000;
const F_MINUS_1: u32 = 0xbf80_0000;
const F_ONE: u32 = 0x3f80_0000;
const F_HALF: u32 = 0x3f00_0000;

/// The handplant motion (`cHandplantMotion`): its `_vb$6cRider` (`+0xa0`, handler `+0x1b0`) is
/// not a field of the part: it is read with `vbase` (typed once the handler adopts its 31
/// words), once per call. The rest is read through the typed part (`init_pos`,
/// `exit_vel`, `spline_dir`, `spline_pos`, `approach_dir`, `air_predictor_pos`,
/// `air_predictor_vel`, `snap_rotation_axis`, `snap_rotation_rate`, `enter_sec`, `elapsed_sec`,
/// `init_tangent_speed`, `is_rail_spline`).
const HP_RIDER: u32 = 0xa0;
/// The offsets of the launch position and velocity quads, the pointers handed to the predictor.
const HP_LPOS: u32 = 0x50;
const HP_LVEL: u32 = 0x60;
/// The air predictor: two quads and the state (1 and 3 are landed).
const AP_VEC10: u32 = 0x10;
const AP_VEC20: u32 = 0x20;

/// The lent memory: `Update`'s sine and cosine words, `GetRiderDangerLevel`'s avalanche record
/// and position copy, and the destructor's vtable copies (the old frame's size).
const SINCOS_BYTES: u32 = 0x10;
const DANGER_BYTES: u32 = 0x30;
const DANGER_POS: u32 = 0x20;
const DTOR_COPIES: u32 = 0x130;

/// The `DangerMan`: the AI, the tracked elements (`0x1c` bytes each from `+4`), their
/// count, the live avalanche count and the per-player levels (`0xc` bytes each).
const DM_AI: u32 = 0x0;
const DM_ELEMENTS: u32 = 0x4;
const DM_COUNT: u32 = 0x704;
const DM_AVALANCHE: u32 = 0x708;
const DM_LEVEL: u32 = 0x70c;
const DM_LEVEL_STRIDE: u32 = 12;
/// A tracked element: the radius, the state (2 is skipped) and the position.
const EL_RADIUS: u32 = 0x0;
const EL_STATE: u32 = 0x8;
const EL_POS: u32 = 0xc;
const EL_SIZE: u32 = 0x1c;
const EL_MAX: i32 = 64;
const EL_SKIPPED: u32 = 2;
/// The rider's position provider (a vtable at `+0x6c0`, slot 5).
const R_PROVIDER: u32 = 0x6c0;
const PROVIDER_GET_POSITION_SLOT: u32 = 5;
/// The avalanche record's nearest distance.
const AV_DISTANCE: u32 = 0x14;

/// The `MissionRider` destructor: the object's `_vb$6cRider` (`+0x18`, the ground motion's,
/// read once with `vbase`), the object's vtable word (`+0xde8`, a guest word),
/// the class' vtables (`0x460000 - x`), the rider's vtable words and the halfwords of the rider
/// vtable copy that are relocated.
const MR_RIDER: u32 = 0x18;
const MR_VTABLE: u32 = 0xde8;
const VT_BASE: u32 = 0x46_0000;
const MR_OBJECT_VT: u32 = 0x7cc8;
const MR_SCRIPT_VT: u32 = 0x7dc0;
const MR_RIDER_VT: u32 = 0x7d78;
const SCRIPT_RIDER_VT: u32 = 0x6470;
const MR_RIDER_AT: u32 = 0xe10;
const R_SCRIPT_OBJ_VT: u32 = 0x6e8;
const R_SCRIPT_RIDER_VT: u32 = 0x6d0;
const R_VT: u32 = 0x6c0;
const SCRIPT_VT_SIZE: u32 = 0x48;
const RIDER_VT_COPY: u32 = 0x50;
const RIDER_VT_SIZE: u32 = 0xb0;
const VT_DELTA: u32 = 0x8;
const RIDER_VT_DELTAS: [u32; 6] = [0x8, 0x80, 0x88, 0x90, 0x98, 0xa0];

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
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A VU result as an FPU value (the bits move through `qmfc2` / `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// An FPU value as a VU lane (`mfc1` / `qmtc2`).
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

/// A quad of the handplant motion as VU lanes.
fn hp_quad(c: &mut Cpu, hp: u32, f: impl FnOnce(&HandplantMotion) -> [f32; 4]) -> V4 {
    read_handplant_motion(c, hp, |m| lanes(f(m)))
}

/// A float of the handplant motion.
fn hp_f(c: &mut Cpu, hp: u32, f: impl FnOnce(&HandplantMotion) -> f32) -> FpuF32 {
    read_handplant_motion(c, hp, |m| FpuF32::from_f32(f(m)))
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar (broadcast from `vf3.x`).
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old code builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `a / |a|` through `vrsqrt` (Q = 1 / sqrt(dot)) and a scale by Q.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    [a[0] * q, a[1] * q, a[2] * q, a[3] * q]
}

/// `opmula` then `opmsub` and `w = w - w` (`vf4 = a`, `vf5 = b`): the cross product `a x b`.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The quaternion product `q * r` the old code builds on the VU0: the lane products (`vf7`), the
/// cross product (`vf6`), and the accumulator (`xyz`: `q.xyz * r.w`, then `+ r.xyz * q.w`; `w`:
/// `q.w * r.w - q.x * r.x - q.y * r.y - q.z * r.z`), the cross product added to `xyz`.
fn quat_mul(q: V4, r: V4) -> V4 {
    let p = [q[0] * r[0], q[1] * r[1], q[2] * r[2], q[3] * r[3]];
    let cross = vcross(q, r);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = q[i] * r[3];
        let acc = VuF32::madd(acc, r[i], q[3]);
        out[i] = VuF32::madd(acc, cross[i], VuF32::ONE);
    }
    let acc = p[3] - p[0];
    let acc = VuF32::msub(acc, VuF32::ONE, p[1]);
    out[3] = VuF32::msub(acc, VuF32::ONE, p[2]);
    out
}

/// The position the rider's getter answered: three words, read through a pointer that may point
/// into the typed rider.
fn read_pos(c: &mut Cpu, pos: u32) -> [u32; 3] {
    c.peek_at(&[pos], |c| [0, 4, 8].map(|o| rd32(c, pos.wrapping_add(o))))
}

/// The air predictor has landed (state 1 or 3).
fn landed(c: &mut Cpu, ap: u32) -> bool {
    let st = read_air_predictor(c, ap, |x| x.sim_state);
    st == 1 || st == 3
}

// --- RiderHandplantState_UpdateVelocity. --------------------------------------------------------

/// `bool RiderHandplantState_UpdateVelocity(state)` (0x139548): when the exit velocity is already
/// set (any lane differs from the zero quad) nothing changes and the answer is true. Otherwise,
/// by the handplant kind at `rider + 0x32c`: 3 pushes sideways off the up/direction cross product
/// (the sign from the dot with the `+0x40` quad), 4 and 5 along the normalised cross product of
/// the `+0x20` quad with up (the sign flipped by the dot, opposite ways), 6 along the `+0x20`
/// quad with a lift; each stores the velocity quad (`+0x10`) and its lift (`+0x18`) and answers
/// true. Any other kind answers false.
pub fn rider_handplant_state_update_velocity(c: &mut Cpu, hp: u32) -> bool {
    let exit_vel = read_handplant_motion(c, hp, |m| m.exit_vel);
    for (i, lane) in exit_vel.into_iter().enumerate() {
        let v = FpuF32::from_f32(lane);
        let z = rdf(c, ZERO_VEC + 4 * i as u32);
        if !v.eq_s(z) {
            return true;
        }
    }
    let rider = vbase(c, hp + HP_RIDER);
    let kind = read_rider(c, rider, |x| x.handplant_mode) as u32;
    let flag = read_handplant_motion(c, hp, |m| m.is_rail_spline) != 0;
    match kind {
        3 => {
            let side = lit(c, LIT_SIDE);
            let speed = lit(c, LIT_SPEED_3);
            let up = rdq(c, UP_VEC);
            let v20 = hp_quad(c, hp, |m| m.spline_dir);
            let n = vnormalize(vcross(up, v20));
            let a = hp_f(c, hp, |m| m.init_tangent_speed) * side;
            let k = FpuF32(if flag { F_15_0 } else { F_2_0 });
            let v40 = hp_quad(c, hp, |m| m.approach_dir);
            let d = fp(vdot(v40, n));
            let mut f = k * speed;
            if d.lt(FpuF32::ZERO) {
                f = -f;
            }
            let u = vscale(v20, vu(a));
            let v = vscale(n, vu(f));
            let res = vsub(u, v);
            with_handplant_motion(c, hp, |m| m.exit_vel = floats(res));
            let z = FpuF32(if flag { F_10_0 } else { 0 });
            with_handplant_motion(c, hp, |m| m.exit_vel[2] = (z * speed).to_f32());
            true
        }
        4 | 5 => {
            let speed = lit(c, if kind == 4 { LIT_SPEED_4 } else { LIT_SPEED_5 });
            let up = rdq(c, UP_VEC);
            let v20 = hp_quad(c, hp, |m| m.spline_dir);
            let mut n = vnormalize(vcross(v20, up));
            let v40 = hp_quad(c, hp, |m| m.approach_dir);
            let d = fp(vdot(n, v40));
            let flip = if kind == 4 {
                d.lt(FpuF32::ZERO)
            } else {
                FpuF32::ZERO.lt(d)
            };
            if flip {
                n = vscale(n, VuF32(F_MINUS_1));
            }
            let k = FpuF32(if flag { F_15_0 } else { F_5_0 });
            let res = vscale(n, vu(k * speed));
            with_handplant_motion(c, hp, |m| m.exit_vel = floats(res));
            let z = FpuF32(if flag { F_5_0 } else { 0 });
            with_handplant_motion(c, hp, |m| m.exit_vel[2] = (z * speed).to_f32());
            true
        }
        6 => {
            let speed = lit(c, LIT_SPEED_6);
            let v20 = hp_quad(c, hp, |m| m.spline_dir);
            let res = vscale(v20, vu(speed));
            with_handplant_motion(c, hp, |m| m.exit_vel = floats(res));
            let lift = lit(c, LIT_LIFT_6);
            let z = hp_f(c, hp, |m| m.exit_vel[2]) + lift;
            with_handplant_motion(c, hp, |m| m.exit_vel[2] = z.to_f32());
            true
        }
        _ => false,
    }
}

// --- RiderHandplantState_Update. ----------------------------------------------------------------

/// `void RiderHandplantState_Update(state)` (0x1391a8): advances the handplant time by the rider's
/// time scale. While it is within the duration the rider's position follows `start + (start -
/// target) * u (u - 2)` (`u` = time / duration), its `w` is 1 and its orientation is multiplied by
/// the spin quaternion. After it the rider is put at the target with zero velocity; once the exit
/// velocity is the zero quad the velocity is computed (`UpdateVelocity`) and the air predictor
/// primed and stepped (at least eight steps, until it has landed); with an exit velocity set the
/// predictor is stepped once, or, when it has landed moving along its `+0x20` quad, the rider's
/// orientation is updated. The rider's world matrix is rebuilt at the end.
pub fn rider_handplant_state_update(c: &mut Cpu, hp: u32) -> R<()> {
    // The `_vb$6cRider` word: one read (no callee moves it).
    let rider = vbase(c, hp + HP_RIDER);
    let scale = FpuF32(read_rider(c, rider, |x| x.time_scale.to_bits()));
    let step = scale * lit(c, LIT_TICK);
    let dur = hp_f(c, hp, |m| m.enter_sec);
    let time = hp_f(c, hp, |m| m.elapsed_sec) + step;
    with_handplant_motion(c, hp, |m| m.elapsed_sec = time.to_f32());
    if time.le(dur) {
        let u = time.div(dur);
        let start = hp_quad(c, hp, |m| m.init_pos);
        let target = hp_quad(c, hp, |m| m.spline_pos);
        let diff = vsub(start, target);
        let t = u * (u - FpuF32(F_2_0));
        let pos = vadd(vscale(diff, vu(t)), start);
        with_rider(c, rider, |x| x.position = floats(pos));
        with_rider(c, rider, |x| x.position[3] = f32::from_bits(F_ONE));
        let spin = hp_f(c, hp, |m| m.snap_rotation_rate);
        let angle = (spin * step) * FpuF32(F_HALF);
        c.f[12] = angle.0;
        let (sin, cos) = lend(c, SINCOS_BYTES, |c, buf| -> R<(FpuF32, FpuF32)> {
            gcall(c, SINCOS, [buf, buf + 4, rider])?;
            Ok((rdf(c, buf), rdf(c, buf + 4)))
        })?;
        let [ax, ay, az] = read_handplant_motion(c, hp, |m| {
            let a = m.snap_rotation_axis;
            [a[0], a[1], a[2]].map(FpuF32::from_f32)
        });
        let q = [vu(sin * ax), vu(sin * ay), vu(sin * az), vu(cos)];
        let r = lanes(read_rider(c, rider, |x| x.rotation));
        let res = quat_mul(q, r);
        with_rider(c, rider, |x| x.rotation = floats(res));
    } else {
        let target = hp_quad(c, hp, |m| m.spline_pos);
        with_rider(c, rider, |x| x.position = floats(target));
        let zero = rdq(c, ZERO_VEC);
        with_rider(c, rider, |x| x.velocity = floats(zero));
        let mut vel_zero = true;
        let exit_vel = read_handplant_motion(c, hp, |m| m.exit_vel);
        for (i, lane) in exit_vel.into_iter().enumerate() {
            let v = FpuF32::from_f32(lane);
            let z = rdf(c, ZERO_VEC + 4 * i as u32);
            if !v.eq_s(z) {
                vel_zero = false;
                break;
            }
        }
        if vel_zero {
            // The velocity step reads and fills the part through the pointer.
            let moved = c.lend_whole(&[hp], |c| call_update_velocity(c, hp))? != 0;
            if moved {
                let up = rdq(c, UP_VEC);
                let up5 = vscale(up, VuF32(F_5_0));
                c.f[12] = lit(c, LIT_LAUNCH_TIME).0;
                let target = hp_quad(c, hp, |m| m.spline_pos);
                let launch = floats(vadd(target, up5));
                with_handplant_motion(c, hp, |m| {
                    m.air_predictor_pos = launch;
                    m.air_predictor_vel = m.exit_vel;
                });
                let ap = read_rider(c, rider, |x| x.air_predictor);
                c.lend_at(&[hp + HP_LPOS, hp + HP_LVEL], |c| {
                    crate::airpredictor::call_air_predictor_prime(
                        c,
                        ap,
                        hp + HP_LPOS,
                        hp + HP_LVEL,
                        c.f[12],
                    )
                })?;
                let mut i = 0u32;
                loop {
                    let ap = read_rider(c, rider, |x| x.air_predictor);
                    if i >= 8 && landed(c, ap) {
                        break;
                    }
                    c.f[12] = lit(c, LIT_AP_DT_LAUNCH).0;
                    c.lend_at(&[hp + HP_LPOS, hp + HP_LVEL], |c| {
                        crate::airpredictor::call_air_predictor_update(
                            c,
                            ap,
                            hp + HP_LPOS,
                            hp + HP_LVEL,
                            c.f[12],
                        )
                    })?;
                    i += 1;
                }
            }
        } else {
            let ap = read_rider(c, rider, |x| x.air_predictor);
            if !landed(c, ap) {
                let ap = read_rider(c, rider, |x| x.air_predictor);
                c.f[12] = lit(c, LIT_AP_DT_STEP).0;
                // The old body leaves the rider in `a3`.
                c.lend_at(&[hp + HP_LPOS, hp + HP_LVEL], |c| {
                    crate::airpredictor::call_air_predictor_update(
                        c,
                        ap,
                        hp + HP_LPOS,
                        hp + HP_LVEL,
                        c.f[12],
                    )
                })?;
            } else {
                let ap = read_rider(c, rider, |x| x.air_predictor);
                let n =
                    read_air_predictor(c, ap, |x| x.guess_land_normal.map(|f| VuF32(f.to_bits())));
                let vel = hp_quad(c, hp, |m| m.exit_vel);
                let d = fp(vdot(n, vel));
                if FpuF32::ZERO.lt(d) {
                    let s = FpuF32(read_rider(c, rider, |x| x.time_scale.to_bits()));
                    c.f[12] = (s + s).0;
                    let k = lit(c, LIT_ORIENT_SCALE);
                    c.f[13] = (s * k).0;
                    // The landing normal and velocity are fields of the typed predictor.
                    c.peek_at(&[ap + AP_VEC20, ap + AP_VEC10], |c| {
                        crate::rider_14::call_rider_update_orientation(
                            c,
                            rider,
                            ap + AP_VEC20,
                            ap + AP_VEC10,
                            c.f[12],
                            c.f[13],
                        )
                    })?;
                }
            }
        }
    }
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;
    Ok(())
}

// --- DangerMan_GetRiderDangerLevel. -------------------------------------------------------------

/// `int DangerMan_GetRiderDangerLevel(DangerMan* man, int player)` (0x1441b8): the player's base
/// level (`+0x70c + player * 12`); zero answers zero. With live avalanches, the avalanche nearest
/// distance to the rider's position gives a band (3 within 1200.446, 2 within 2999.697, else 1);
/// a band above the level answers the band. A level below 2, or no tracked elements, answers 1.
/// Otherwise the first non-skipped tracked element (up to 64, while elements remain) whose
/// radius reaches the rider's position answers the level; none answers 1.
pub fn danger_man_get_rider_danger_level(c: &mut Cpu, man: u32, player: u32) -> R<u32> {
    let ai = rd32(c, man.wrapping_add(DM_AI));
    let lvl_at = man
        .wrapping_add(player.wrapping_mul(DM_LEVEL_STRIDE))
        .wrapping_add(DM_LEVEL);
    let lvl = rd32(c, lvl_at) as i32;
    let rider = ai_table_word(c, ai, player);
    if lvl == 0 {
        return Ok(0);
    }
    let provider = rider.wrapping_add(R_PROVIDER);
    let pos = gvcall(c, provider, 0, PROVIDER_GET_POSITION_SLOT, &[provider])?;
    if rd32(c, man + DM_AVALANCHE) != 0 {
        let p = read_pos(c, pos);
        let dist = lend(c, DANGER_BYTES, |c, buf| -> R<FpuF32> {
            for (i, w) in p.into_iter().enumerate() {
                wr32(c, buf + DANGER_POS + 4 * i as u32, w);
            }
            ssx3_game_visualfx::avalanche_6::call_avalanche_get_proximity_info(
                c,
                buf,
                buf + DANGER_POS,
            )?;
            Ok(rdf(c, buf + AV_DISTANCE))
        })?;
        let near = lit(c, LIT_BAND_NEAR);
        let mut band = 1i32;
        if dist.lt(near) {
            band = 3;
        } else {
            let far = lit(c, LIT_BAND_FAR);
            if dist.lt(far) {
                band = 2;
            }
        }
        if lvl < band {
            return Ok(band as u32);
        }
    }
    if lvl < 2 {
        return Ok(1);
    }
    let count = rd32(c, man + DM_COUNT);
    if count == 0 {
        return Ok(1);
    }
    let [px, py, pz] = read_pos(c, pos).map(FpuF32);
    let mut elem = man.wrapping_add(DM_ELEMENTS);
    let mut i = 0i32;
    let mut remaining = count;
    let mut state = rd32(c, elem + EL_STATE);
    loop {
        if state == EL_SKIPPED {
            i += 1;
        } else {
            let rad = rdf(c, elem + EL_RADIUS);
            let dx = rdf(c, elem + EL_POS) - px;
            let rsq = rad * rad;
            let dx2 = dx * dx;
            remaining = remaining.wrapping_sub(1);
            if rsq.lt(dx2) {
                i += 1;
            } else {
                let dy = rdf(c, elem + EL_POS + 4) - py;
                let dy2 = dy * dy;
                if rsq.lt(dy2) {
                    i += 1;
                } else {
                    let sum = dx2 + dy2;
                    let dz = rdf(c, elem + EL_POS + 8) - pz;
                    let dz2 = dz * dz;
                    let sum = sum + dz2;
                    if !rsq.lt(sum) {
                        return Ok(lvl as u32);
                    }
                    i += 1;
                }
            }
        }
        elem = elem.wrapping_add(EL_SIZE);
        if i < EL_MAX && remaining != 0 {
            state = rd32(c, elem + EL_STATE);
            continue;
        }
        break;
    }
    Ok(1)
}

// --- MissionRider_dtor. -------------------------------------------------------------------------

/// `void MissionRider_dtor(MissionRider* self, int flags)` (0x1446f8): points the object and its
/// rider at the MissionRider vtables; with flags zero (a base subobject) the script-object vtable
/// (0x48 bytes) and the rider vtable (0xb0 bytes) are copied into lent memory (`+0`, `+0x50`),
/// their `this` deltas (and the five more halfwords of the rider copy) relocated, and the rider's
/// vtable words pointed at the copies (the rider keeps them after the return, so the lend has the
/// old frame's size: the copies keep the old addresses; `Player_dtor` runs while they are lent).
/// Then `Player_dtor(self, 0)`; flags bit 1 runs `Rider_dtor(rider, 0)` and bit 0 deletes `self`.
pub fn mission_rider_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let script_vt = VT_BASE.wrapping_sub(MR_SCRIPT_VT);
    let rider_vt = VT_BASE.wrapping_sub(MR_RIDER_VT);
    wr32(c, this + MR_VTABLE, VT_BASE.wrapping_sub(MR_OBJECT_VT));
    // The `_vb$6cRider` word: one read (neither the copies nor the destructors move it).
    let rider = vbase(c, this + MR_RIDER);
    wr32(c, rider.wrapping_add(R_SCRIPT_OBJ_VT), script_vt);
    wr32(
        c,
        rider.wrapping_add(R_SCRIPT_RIDER_VT),
        VT_BASE.wrapping_sub(SCRIPT_RIDER_VT),
    );
    wr32(c, rider.wrapping_add(R_VT), rider_vt);
    if flags == 0 {
        return lend(c, DTOR_COPIES, |c, buf| {
            for i in 0..SCRIPT_VT_SIZE / 4 {
                let w = rd32(c, script_vt.wrapping_add(4 * i));
                wr32(c, buf.wrapping_add(4 * i), w);
            }
            wr32(c, rider.wrapping_add(R_SCRIPT_OBJ_VT), buf);
            let delta = this.wrapping_sub(rider.wrapping_sub(MR_RIDER_AT));
            let d = c.lhu(script_vt.wrapping_add(VT_DELTA)) as u32;
            c.sh(buf.wrapping_add(VT_DELTA), d.wrapping_add(delta) as u64);
            let copy = buf.wrapping_add(RIDER_VT_COPY);
            for i in 0..RIDER_VT_SIZE / 4 {
                let w = rd32(c, rider_vt.wrapping_add(4 * i));
                wr32(c, copy.wrapping_add(4 * i), w);
            }
            wr32(c, rider.wrapping_add(R_VT), copy);
            for off in RIDER_VT_DELTAS {
                let d = c.lhu(rider_vt.wrapping_add(off)) as u32;
                c.sh(copy.wrapping_add(off), d.wrapping_add(delta) as u64);
            }
            crate::rider_27::call_player_dtor(c, this, 0)?;
            Ok(())
        });
    }
    crate::rider_27::call_player_dtor(c, this, 0)?;
    if flags & 2 != 0 {
        crate::rider_25::call_rider_dtor(c, rider, 0)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

// --- RaceStateRace_Enter and the stubs. ---------------------------------------------------------

/// The game comm object word (`gp - 0x204`).
const GP_GAME_COMM: u32 = 0x204;

/// `void RaceStateRace_Enter(void)` (0x113d88): when the game comm object exists,
/// `cGameComm_OnRaceStart(comm)`.
pub fn race_state_race_enter(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let comm = rd32(c, gp.wrapping_sub(GP_GAME_COMM));
    if comm != 0 {
        ssx3_game_dirtysock::gamecomm_4::call_c_game_comm_on_race_start(c, comm)?;
    }
    Ok(())
}

/// `DebugPrintf_Stub_f8b8(fmt, ...)` (0x13f8b8): answers its first argument (the whole register);
/// the old body only spilled the argument registers below `sp`.
pub fn debug_printf_stub_f8b8(fmt: u64) -> u64 {
    fmt
}

/// `RiderIface_GetVelocity` (0x1406b0): the zero quad.
pub fn rider_iface_get_velocity_001406b0() -> u32 {
    ZERO_VEC
}

/// `RiderIface_HasVisited` (0x1406c0): false.
pub fn rider_iface_has_visited_001406c0() -> u32 {
    0
}

/// `RiderIface_AddVelocity` (0x1406c8): nothing.
pub fn rider_iface_add_velocity_001406c8() {}

/// `RiderIface_GetPosition` (0x1406d0): the zero quad.
pub fn rider_iface_get_position_001406d0() -> u32 {
    ZERO_VEC
}

/// `Rider_GetDefaultVector` (0x1406e0): the default vector.
pub fn rider_get_default_vector_001406e0() -> u32 {
    DEFAULT_VEC
}

/// `RiderIface_GetIndex` (0x1406f0): zero.
pub fn rider_iface_get_index_001406f0() -> u32 {
    0
}

/// `RiderIface_IsHuman` (0x1406f8): false.
pub fn rider_iface_is_human_001406f8() -> u32 {
    0
}

/// `RiderIface_IsComputer` (0x140700): false.
pub fn rider_iface_is_computer_00140700() -> u32 {
    0
}

/// `RiderIface_ResetAtMatrix` (0x140708): nothing.
pub fn rider_iface_reset_at_matrix_00140708() {}

// --- Register adapters. ------------------------------------------------------------------------

/// Finish a function that made calls: put the result (if any) and the caller's return address
/// back (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<Option<u32>>) {
    if let Ok(v) = r {
        if let Some(v) = v {
            set_ret(c, v);
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_update_velocity(c: &mut Cpu) {
    let v = rider_handplant_state_update_velocity(c, arg(c, 0));
    set_ret(c, v as u32);
    ret(c);
}

fn a_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_handplant_state_update(c, arg(c, 0));
    done(c, ra, r.map(|_| None));
}

fn a_danger_level(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = danger_man_get_rider_danger_level(c, arg(c, 0), arg(c, 1));
    done(c, ra, r.map(Some));
}

fn a_mission_rider_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mission_rider_dtor(c, arg(c, 0), arg(c, 1));
    done(c, ra, r.map(|_| None));
}

fn a_race_enter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = race_state_race_enter(c);
    done(c, ra, r.map(|_| None));
}

fn a_debug_printf(c: &mut Cpu) {
    c.g[V0][0] = debug_printf_stub_f8b8(c.g[A0][0]);
    ret(c);
}

macro_rules! leaf_adapters {
    ($($adapter:ident $typed:ident;)*) => {
        $(
            fn $adapter(c: &mut Cpu) {
                set_ret(c, $typed());
                ret(c);
            }
        )*
    };
}

leaf_adapters! {
    a_get_velocity rider_iface_get_velocity_001406b0;
    a_has_visited rider_iface_has_visited_001406c0;
    a_get_position rider_iface_get_position_001406d0;
    a_get_default_vector rider_get_default_vector_001406e0;
    a_get_index rider_iface_get_index_001406f0;
    a_is_human rider_iface_is_human_001406f8;
    a_is_computer rider_iface_is_computer_00140700;
}

fn a_add_velocity(c: &mut Cpu) {
    rider_iface_add_velocity_001406c8();
    ret(c);
}

fn a_reset_at_matrix(c: &mut Cpu) {
    rider_iface_reset_at_matrix_00140708();
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// RiderHandplantState_UpdateVelocity called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_velocity(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00139548;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_velocity)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = rider_handplant_state_update_velocity(c, x0);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DangerMan_GetRiderDangerLevel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_danger_level(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001441b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_danger_level)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = danger_man_get_rider_danger_level(c, x0, x1);
        done(c, ra, r.map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_9548,
        a_update_velocity,
        "RiderHandplantState_UpdateVelocity",
    ),
    (0x0014_41b8, a_danger_level, "DangerMan_GetRiderDangerLevel"),
    (0x0013_91a8, a_update, "RiderHandplantState_Update"),
    (0x0014_46f8, a_mission_rider_dtor, "MissionRider_dtor"),
    (0x0011_3d88, a_race_enter, "RaceStateRace_Enter"),
    (0x0013_f8b8, a_debug_printf, "DebugPrintf_Stub_f8b8"),
    (0x0014_06b0, a_get_velocity, "RiderIface_GetVelocity"),
    (0x0014_06c0, a_has_visited, "RiderIface_HasVisited"),
    (0x0014_06c8, a_add_velocity, "RiderIface_AddVelocity"),
    (0x0014_06d0, a_get_position, "RiderIface_GetPosition"),
    (0x0014_06e0, a_get_default_vector, "Rider_GetDefaultVector"),
    (0x0014_06f0, a_get_index, "RiderIface_GetIndex"),
    (0x0014_06f8, a_is_human, "RiderIface_IsHuman"),
    (0x0014_0700, a_is_computer, "RiderIface_IsComputer"),
    (0x0014_0708, a_reset_at_matrix, "RiderIface_ResetAtMatrix"),
];

#[cfg(test)]
mod tests {
    /// The air predictor's word at this offset (the fixtures write it raw).
    const AP_STATE: u32 = 0xac;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale, elf_image, maybe_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::Ai;
    use ssx3_game_base::vbase::VbPtr;

    /// This module's gate word and magic (other modules of the crate hook the same slots); its
    /// fixture words are in `DATA+0x30000..`.
    const GATE_WORD: u32 = DATA + 0x6350;
    const MAGIC: u32 = 0x5e07_0035;
    /// Where the wrappers store `v0`, the avalanche fake records the position it was given, the
    /// predictor-step counter and its landing threshold, the avalanche distance, the answer of
    /// `UpdateVelocity` and the state the predictor lands in.
    const RES: u32 = DATA + 0x3_0000;
    const REC: u32 = DATA + 0x3_0010;
    const CNT: u32 = DATA + 0x3_0020;
    const THRESH: u32 = DATA + 0x3_0024;
    const DIST: u32 = DATA + 0x3_0028;
    const UV_RESULT: u32 = DATA + 0x3_002c;
    const LANDED: u32 = DATA + 0x3_0030;

    /// The fixture windows.
    const HP_W: u32 = DATA + 0x2_0000;
    const RIDER_W: u32 = DATA + 0x2_1000;
    const AP_W: u32 = DATA + 0x2_2000;
    const MAN_W: u32 = DATA + 0x2_3000;
    const RIDERS_W: u32 = DATA + 0x2_4000;
    /// The AI's rider table.
    const RIDER_TABLE_BIAS: u32 = 0x28;
    const VT_W: u32 = DATA + 0x2_5000;
    const POS_W: u32 = DATA + 0x2_6000;

    const SEEDS: u32 = 400;

    /// The handplant motion's fields the fixtures write raw.
    const HP_VEL: u32 = 0x10;
    const HP_DUR: u32 = 0x84;
    const HP_TIME: u32 = 0x88;
    const HP_PARAM: u32 = 0x8c;
    const HP_FLAG: u32 = 0x90;

    /// The rider offsets the fixtures write raw.
    const R_POS: u32 = 0x110;
    const R_TIME_SCALE: u32 = 0x300;
    const R_KIND: u32 = 0x32c;
    const R_AIR_PREDICTOR: u32 = 0x788;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE_WORD) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE_WORD, MAGIC);
            }
        };
    }

    // Each fake answers from its arguments (and the fixture words) only; the oracle compares the
    // target and `a0`-`a3`, `f12`, `f13` of every call.
    gated_fakes! {
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let h = fakes::mix(c.f[12] as u64 ^ 0x51);
            let (p, q) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let sin = ((h & 0xffff) as f32 / 32768.0 - 1.0).to_bits();
            let cos = (((h >> 16) & 0xffff) as f32 / 32768.0 - 1.0).to_bits();
            c.bus.write32(p, sin);
            c.bus.write32(q, cos);
            answer(c, h as u32)
        };
        fake_build_world s00 OVERRIDE_0011E098 f_0011e098__generated |c| {
            let h = fakes::mix(c.g[A0][0] ^ 0x31) as u32;
            answer(c, h)
        };
        fake_update_velocity s01 OVERRIDE_00139548 f_00139548__generated |c| {
            let a0 = c.g[A0][0] as u32;
            for i in 0..4u32 {
                let h = fakes::mix(a0 as u64 ^ (i as u64) << 40);
                let v = ((h & 0xffff) as f32 / 64.0 - 500.0).to_bits();
                c.bus.write32(a0 + HP_VEL + 4 * i, v);
            }
            let v = c.bus.read32(UV_RESULT);
            answer(c, v)
        };
        fake_launch s00 OVERRIDE_001135B8 f_001135b8__generated |c| {
            let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(9) ^ 0x77) as u32;
            answer(c, h)
        };
        fake_ap_update s00 OVERRIDE_00113648 f_00113648__generated |c| {
            let n = c.bus.read32(CNT) + 1;
            c.bus.write32(CNT, n);
            if n >= c.bus.read32(THRESH) {
                let ap = c.g[A0][0] as u32;
                let st = c.bus.read32(LANDED);
                c.bus.write32(ap + AP_STATE, st);
            }
            let h = fakes::mix(c.g[A0][0] ^ (n as u64) << 32) as u32;
            answer(c, h)
        };
        fake_orient s00 OVERRIDE_00121AA0 f_00121aa0__generated |c| {
            let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(9)) as u32;
            answer(c, h)
        };
        fake_player_dtor s00 OVERRIDE_00125EB8 f_00125eb8__generated |c| {
            let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(9) ^ 0x13) as u32;
            answer(c, h)
        };
        fake_rider_dtor s00 OVERRIDE_0011B978 f_0011b978__generated |c| {
            let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(9)) as u32;
            answer(c, h)
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            let h = fakes::mix(c.g[A0][0]) as u32;
            answer(c, h)
        };
        fake_avalanche s09 OVERRIDE_002DA1C0 f_002da1c0__generated |c| {
            let (out, pos) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let d = c.bus.read32(DIST);
            c.bus.write32(out + AV_DISTANCE, d);
            for i in 0..3u32 {
                let w = c.bus.read32(pos + 4 * i);
                c.bus.write32(REC + 4 * i, w);
            }
            let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(9)) as u32;
            answer(c, h)
        };
        fake_comm s06 OVERRIDE_00258988 f_00258988__generated |c| {
            let h = fakes::mix(c.g[A0][0]) as u32;
            answer(c, h)
        };
        fake_get_position s01 OVERRIDE_001406D0 f_001406d0__generated |c| {
            let h = fakes::mix(c.g[A0][0]);
            answer(c, POS_W + 0x10 * (h & 3) as u32)
        };
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(at + i, w);
        }
    }

    /// `n` random floats (edge cases mixed in) from `at`.
    fn fill_f(c: &mut Cpu, r: &mut Rng, at: u32, n: u32) {
        for i in 0..n {
            let w = if r.next_u32() % 4 == 0 {
                r.edge_f32()
            } else {
                r.f32(10.0)
            };
            c.bus.write32(at + 4 * i, w);
        }
    }

    /// Run `f`, then store `v0` where the oracle sees it.
    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    /// The machine every fixture starts from: scrambled registers, the game image (the `.lit4`
    /// constants, the zero and up quads), the gate open, the result word cleared.
    fn base(c: &mut Cpu, seed: u32, pc: u32) -> Rng {
        let r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ pc as u64, 0);
        elf_image(c);
        arm(c);
        c.pc = pc;
        c.bus.write64(RES, 0);
        r
    }

    // --- The leaf stubs. ---

    macro_rules! leaf_tests {
        ($($test:ident $adapter:ident $gen:ident $pc:literal;)*) => {
            $(
                #[test]
                fn $test() {
                    fn typed(c: &mut Cpu) {
                        store_v0(c, $adapter);
                    }
                    fakes::boundary_mapped(
                        typed,
                        20,
                        &|c, seed| {
                            let _ = base(c, seed, $pc);
                        },
                        fakes::kernel_map,
                        &[],
                    );
                }
            )*
        };
    }

    // Each stub's answer is stored through `v0` (the debug stub: the whole `a0` register).
    leaf_tests! {
        rider_iface_get_velocity_boundary a_get_velocity f_001406b0__generated 0x0014_06b0;
        rider_iface_has_visited_boundary a_has_visited f_001406c0__generated 0x0014_06c0;
        rider_iface_get_position_boundary a_get_position f_001406d0__generated 0x0014_06d0;
        rider_get_default_vector_boundary a_get_default_vector f_001406e0__generated 0x0014_06e0;
        rider_iface_get_index_boundary a_get_index f_001406f0__generated 0x0014_06f0;
        rider_iface_is_human_boundary a_is_human f_001406f8__generated 0x0014_06f8;
        rider_iface_is_computer_boundary a_is_computer f_00140700__generated 0x0014_0700;
        debug_printf_stub_boundary a_debug_printf f_0013f8b8__generated 0x0013_f8b8;
    }

    // The two stubs with no answer: nothing but the return.
    #[test]
    fn rider_iface_add_velocity_boundary() {
        fakes::boundary_mapped(
            a_add_velocity,
            20,
            &|c, seed| {
                let _ = base(c, seed, 0x0014_06c8);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn rider_iface_reset_at_matrix_boundary() {
        fakes::boundary_mapped(
            a_reset_at_matrix,
            20,
            &|c, seed| {
                let _ = base(c, seed, 0x0014_0708);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RaceStateRace_Enter. ---

    /// The comm object present (the call) or missing (none), by seed.
    #[test]
    fn race_state_race_enter_boundary() {
        fakes::boundary_mapped(
            a_race_enter,
            100,
            &|c, seed| {
                let mut r = base(c, seed, 0x0011_3d88);
                let gp = c.g[GP][0] as u32;
                let comm = if seed % 3 == 0 {
                    0
                } else {
                    DATA + 0x2_0000 + 0x10 * (r.next_u32() % 64)
                };
                c.bus.write32(gp - GP_GAME_COMM, comm);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderHandplantState_UpdateVelocity. ---

    /// The state: the exit velocity (the zero quad, with random zero signs, for `seed % 5 == 0`;
    /// else one lane off it, so the early answer), the vectors, the parameters, the flag and the
    /// rider's kind (`3..=7` by seed: the four kinds, and 5 and 6 more for none... 7 is none);
    /// both flag values and, for the kinds 3, 4 and 5, both dot signs come up over the seeds.
    fn uv_setup(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0013_9548);
        fill_f(c, &mut r, HP_W, 0x28);
        let mut zero = [0u32; 4];
        for (i, z) in zero.iter_mut().enumerate() {
            *z = c.bus.read32(ZERO_VEC + 4 * i as u32);
        }
        if seed % 5 != 0 {
            let lane = r.next_u32() % 4;
            for i in 0..4u32 {
                let w = if i == lane {
                    r.f32(100.0) | 0x0010_0000
                } else {
                    zero[i as usize]
                };
                c.bus.write32(HP_W + HP_VEL + 4 * i, w);
            }
        } else {
            for i in 0..4u32 {
                let z = zero[i as usize];
                let w = if z & 0x7fff_ffff == 0 && r.next_u32() & 1 == 1 {
                    z ^ 0x8000_0000
                } else {
                    z
                };
                c.bus.write32(HP_W + HP_VEL + 4 * i, w);
            }
        }
        fill_f(c, &mut r, HP_W + HP_PARAM, 1);
        c.bus.write32(HP_W + HP_FLAG, r.next_u32() % 2);
        c.bus.write32(HP_W + HP_RIDER, RIDER_W);
        c.bus.write32(RIDER_W + R_KIND, 3 + (seed / 5) % 5);
        // Half the seeds: the `_vb$6cRider` word is a live typed word with wrong bytes behind
        // it (after every raw write), so a raw read of it fails the test.
        maybe_stale::<VbPtr>(c, &mut r, HP_W + HP_RIDER);
        c.g[A0][0] = sx(HP_W);
    }

    #[test]
    fn rider_handplant_state_update_velocity_boundary() {
        fn typed(c: &mut Cpu) {
            store_v0(c, a_update_velocity);
        }
        fakes::boundary_mapped(typed, 600, &uv_setup, fakes::kernel_map, &[]);
    }

    // --- RiderHandplantState_Update. ---

    /// By `seed % 8`: 0, 1 the in-duration path (position, quaternion, `SinCos`); 2..=4 past the
    /// duration with the exit velocity at the zero quad (`UpdateVelocity` answering by seed, the
    /// predictor primed and stepped until the fake lands it after `seed / 8 % 14` steps); 5..=7
    /// past the duration with an exit velocity set (the predictor not landed: one step; landed
    /// moving along the `+0x20` quad: the orientation call, or none by the dot sign). The
    /// predictor's state is any of 0..=4. Entry `a3` is cleared (the old body leaves the caller's
    /// value in it at the first call).
    fn update_setup(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0013_91a8);
        let sel = seed % 8;
        fill_f(c, &mut r, HP_W, 0x28);
        fill_f(c, &mut r, RIDER_W + R_POS, 0x10);
        fill_f(c, &mut r, AP_W, 0x10);
        c.bus.write32(HP_W + HP_RIDER, RIDER_W);
        c.bus.write32(RIDER_W + R_AIR_PREDICTOR, AP_W);
        let scale = [1.0f32, 0.5, 2.0, 0.0, 1.5][(r.next_u32() % 5) as usize];
        c.bus.write32(RIDER_W + R_TIME_SCALE, scale.to_bits());
        let (time, dur) = if sel < 2 {
            (1.0f32, 10.0f32)
        } else {
            (1.0, 0.5)
        };
        c.bus.write32(HP_W + HP_TIME, time.to_bits());
        c.bus.write32(HP_W + HP_DUR, dur.to_bits());
        let mut zero = [0u32; 4];
        for (i, z) in zero.iter_mut().enumerate() {
            *z = c.bus.read32(ZERO_VEC + 4 * i as u32);
        }
        for i in 0..4u32 {
            let z = zero[i as usize];
            let w = if (2..5).contains(&sel) {
                if z & 0x7fff_ffff == 0 && r.next_u32() & 1 == 1 {
                    z ^ 0x8000_0000
                } else {
                    z
                }
            } else {
                r.f32(50.0) | 0x0010_0000
            };
            c.bus.write32(HP_W + HP_VEL + 4 * i, w);
        }
        let state = [0u32, 1, 2, 3, 4][(r.next_u32() % 5) as usize];
        c.bus.write32(AP_W + AP_STATE, state);
        c.bus.write32(UV_RESULT, (seed / 8) % 2);
        c.bus.write32(CNT, 0);
        c.bus.write32(THRESH, (seed / 8) % 14);
        c.bus
            .write32(LANDED, if r.next_u32() % 2 == 0 { 1 } else { 3 });
        // Half the seeds: the `_vb$6cRider` word is live and stale (after every raw write).
        maybe_stale::<VbPtr>(c, &mut r, HP_W + HP_RIDER);
        c.g[A0][0] = sx(HP_W);
        c.g[A3][0] = 0;
    }

    #[test]
    fn rider_handplant_state_update_boundary() {
        fakes::boundary_mapped(a_update, 600, &update_setup, fakes::kernel_map, &[]);
    }

    // --- DangerMan_GetRiderDangerLevel. ---

    /// The manager: the rider table, the base level of the player (`0, 1, 2, 3, 5, -1`), the live
    /// avalanche count (by seed) with the fake's distance in each band, the tracked elements
    /// (random radii and positions around the rider's; a third skipped; for `seed % 7 == 0` all
    /// skipped with a count of 100, so the loop runs out at 64) and the count (`0` too).
    fn danger_setup(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0014_41b8);
        let player = seed % 3;
        c.bus.write32(MAN_W + DM_AI, RIDERS_W);
        for p in 0..3u32 {
            c.bus.write32(RIDERS_W + RIDER_TABLE_BIAS + 4 * p, RIDER_W);
        }
        c.bus.write32(RIDER_W + R_PROVIDER, VT_W);
        let delta = 0x10 * (r.next_u32() % 4);
        c.bus.write16(VT_W + 0x28, delta as u16);
        c.bus.write32(VT_W + 0x2c, 0x0014_06d0);
        let lvl = [0u32, 1, 2, 2, 3, 5, u32::MAX][(r.next_u32() % 7) as usize];
        c.bus
            .write32(MAN_W + DM_LEVEL + DM_LEVEL_STRIDE * player, lvl);
        let av = if r.next_u32() % 2 == 0 {
            0
        } else {
            1 + r.next_u32() % 3
        };
        c.bus.write32(MAN_W + DM_AVALANCHE, av);
        let dist =
            [100.0f32, 1200.0, 1201.0, 2000.0, 2999.0, 3000.0, 5000.0][(r.next_u32() % 7) as usize];
        c.bus.write32(DIST, dist.to_bits());
        for i in 0..4u32 {
            for k in 0..3u32 {
                let w = r.f32(10.0);
                c.bus.write32(POS_W + 0x10 * i + 4 * k, w);
            }
        }
        let all_skipped = seed % 7 == 0;
        for i in 0..EL_MAX as u32 {
            let el = MAN_W + DM_ELEMENTS + EL_SIZE * i;
            c.bus.write32(el + EL_RADIUS, r.f32(20.0));
            let st = if all_skipped {
                EL_SKIPPED
            } else {
                [0, 1, EL_SKIPPED][(r.next_u32() % 3) as usize]
            };
            c.bus.write32(el + EL_STATE, st);
            fill_f(c, &mut r, el + EL_POS, 3);
        }
        let count = if all_skipped {
            100
        } else {
            [0u32, 1, 2, 5, 12, 64][(r.next_u32() % 6) as usize]
        };
        c.bus.write32(MAN_W + DM_COUNT, count);
        c.bus.write64(REC, 0);
        c.g[A0][0] = sx(MAN_W);
        c.g[A1][0] = player as u64;
        maybe_stale::<Ai>(c, &mut r, RIDERS_W);
    }

    #[test]
    fn danger_man_get_rider_danger_level_boundary() {
        fn typed(c: &mut Cpu) {
            store_v0(c, a_danger_level);
        }
        fakes::boundary_mapped(typed, 800, &danger_setup, fakes::kernel_map, &[]);
    }

    /// A player outside the six riders is a word of the table next to them, in the live AI too:
    /// 6 is `players[0]`, -1 `podium_actors[1]`. The rider there is asked for its position.
    #[test]
    fn danger_man_get_rider_danger_level_asks_a_rider_of_the_next_table() {
        for player in [6i32, -1] {
            let mut c = crate::difftest::fresh();
            let c = &mut *c;
            base(c, 0, 0x0014_41b8);
            c.bus.write32(MAN_W + DM_AI, RIDERS_W);
            let level = (MAN_W + DM_LEVEL).wrapping_add_signed(DM_LEVEL_STRIDE as i32 * player);
            c.bus.write32(level, 1);
            let entry = (RIDERS_W + RIDER_TABLE_BIAS).wrapping_add_signed(4 * player);
            c.bus.write32(entry, RIDER_W);
            c.bus.write32(RIDER_W + R_PROVIDER, VT_W);
            c.bus.write16(VT_W + 0x28, 8);
            c.bus.write32(VT_W + 0x2c, fakes::FAKE);
            adopt_stale::<Ai>(c, RIDERS_W);
            let level = danger_man_get_rider_danger_level(c, MAN_W, player as u32);
            assert_eq!(level.ok(), Some(1), "player {player}");
            assert_eq!(fakes::logged_targets(c), [fakes::FAKE], "player {player}");
            let asked = c.bus.read32(fakes::LOG_START + 0x10 + 16 * A0 as u32);
            assert_eq!(asked, RIDER_W + R_PROVIDER + 8, "player {player}");
        }
    }

    // --- MissionRider_dtor. ---

    /// The object at a random 16-byte offset with its rider link (`+0x18`) at a random offset in
    /// the rider window, random vtable sources (so the delta halfwords and copies are checked),
    /// the flags `seed % 8`: zero (the frame copies), 1, 2, 3 (the callees) and 4..7 (neither).
    #[test]
    fn mission_rider_dtor_boundary() {
        fakes::boundary_mapped(
            a_mission_rider_dtor,
            SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, 0x0014_46f8);
                let this = HP_W + 0x10 * (r.next_u32() % 8);
                fill(c, &mut r, HP_W, 0x100);
                fill(c, &mut r, RIDER_W, 0x800);
                fill(c, &mut r, VT_BASE - MR_SCRIPT_VT, 0x100);
                let rider = RIDER_W + 0x10 * (r.next_u32() % 16);
                c.bus.write32(this + MR_RIDER, rider);
                // Half the seeds: the `_vb$6cRider` word is live and stale.
                maybe_stale::<VbPtr>(c, &mut r, this + MR_RIDER);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = (seed % 8) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
