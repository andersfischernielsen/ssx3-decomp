//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-5`): `RiderGroundState_Update` (0x13d818), the ground state's
//! per-tick update: wind and the speed clamp, the two ground-speed slews, the friction / lateral
//! / side / drag accelerations, the lean-curve tilt of the normal force, the accumulated force
//! and its penetration and landing corrections, the position and velocity step, the suspension
//! channel, the grip-limited steering (and the spin-out steering), the ground probe and the
//! contact object's force handler, the velocity squeeze, the roll towards the ground, the
//! carve / boost channels and the wobble, then the world matrix.
//!
//! The rider's fields go through the typed `Rider` (`read_rider` / `with_rider`); the ground state,
//! the surface entries and the other objects stay in guest RAM at their layout, through the named
//! offsets below. Calls into code that is still register-level (the
//! wind force, the four acceleration helpers, the ground probe, the BE library, `Math_SinCos` /
//! `Math_Asin` / `Math_Atan` / `Math_Cos`, the animation controller, `Rider_RotateAroundAxis`,
//! the world matrix) are `gcall`s by address, so the call logs match the old body's.
//!
//! Floats: FPU arithmetic and compares go through [`FpuF32`] (the old operation order, the PS2
//! compare order), the VU0 macro code (vector add/subtract/scale, the four-lane dot, the length,
//! `vdiv`/`vrsqrt`, the cross product) through [`VuF32`] lane by lane in the old instruction
//! order. `f12`/`f13`/`f14` are set exactly where the old body sets them (the boundary oracle
//! compares `f12`/`f13` at every call, and the acceleration helpers read `f12`-`f14`): the
//! acceleration helpers' arguments, the `Math_SinCos` angle, the clamped dot of the bank block,
//! the arctangent quotient, the spin angle (which stays in `f12` until the steering rotation or
//! the probe), the roll's `asin` argument and angle, the wobble phase. Where the old body leaves
//! a value there and calls on without setting it, the typed body leaves the register alone too.
//!
//! Buffers a register-level callee reads or fills keep the old frame's size (0x210) and offsets:
//! the sine / cosine outputs (`sp+0x140`/`sp+0x144`), the hit record (`sp+0xc0`, filled by the
//! probe, whose last word is the distance at `sp+0x148`), the force vector handed to the contact
//! object's force method (`sp+0x40`) and the roll axis (`sp+0x60`). All other scratch of the old
//! frame (the VU spill slots, the force and velocity copies) is Rust values.
//!
//! Tick rate (as the old port did, at 60 Hz the stock bits): the grip steering's speed term is
//! scaled by `hz / 60` before its limit, the heading-alignment share is compounded to the 60 Hz
//! result over equal game time ([`yaw_align_gain`]), the steering rotation from the forward
//! speed and the velocity squeeze (its share and its downward cap) are kept per 1/60 s
//! ([`rate_step_60`], [`smoothing_60`]). The step (`.lit4`) follows the rate.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`-`s4`/`f20`-`f31`, VU0
//! register/accumulator, FCC and HI/LO leftovers, the VU spill scratch, and stale argument
//! registers the callees do not read. Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::race::rider_handler::{read_ground_motion, with_ground_motion};
use ssx3_game_base::race::surf_prop::SurfData;
use ssx3_game_base::race::{GameModule, read_rider, read_surf_prop, with_rider};
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Rider_ApplyWindForce(rider)`.
const APPLY_WIND: u32 = 0x0012_5970;
/// `RiderGroundState_ComputeFrictionAccel(gs, surface, normal_gap, speed_up, dt)` (`f12`-`f14`):
/// the normal force.
const NORMAL_FORCE: u32 = 0x0013_c878;
/// `RiderGroundState_ComputeBoostAccel(gs, surface)`: the lateral force.
const LATERAL_FORCE: u32 = 0x0013_c948;
/// `RiderGroundState_ComputeDrag(gs, surface, side_speed, normal_force / gravity)`: the side
/// force.
const SIDE_FORCE: u32 = 0x0013_ccf0;
/// `RiderGroundState_ComputeCarveAccel(gs, surface, fwd_speed, side_speed, lean)`: the drag.
const DRAG_FORCE: u32 = 0x0013_d028;
/// `RiderGroundState_ProbeGround(gs, &hit, &distance)`: non-zero when the ground was found.
const PROBE_GROUND: u32 = 0x0013_d1b8;
/// `BELibrary_GetInstance()`.
const BE_INSTANCE: u32 = 0x0014_dc80;
/// `BELibrary_GetInterface(instance, 3)`.
const BE_INTERFACE: u32 = 0x0014_dd58;
/// `BECharInt_GetAttrib3Factor_2(interface, character, context)`: the factor in `f0`.
const ATTRIB3_FACTOR: u32 = 0x0014_8e68;
/// `Math_SinCos(&sin, &cos)` (the angle in `f12`).
const SIN_COS: u32 = 0x0031_be50;
/// `AnimController_GetLayerAnimEntry(anim, layer)`.
const ANIM_ENTRY: u32 = 0x0031_1ae8;
/// `AnimController_GetLayerAnimId(anim, layer)`.
const ANIM_ID: u32 = 0x0031_2aa0;
/// `Rider_GetSubState(rider)`.
const GET_SUB_STATE: u32 = 0x0011_fee8;
/// `Math_Asin(x)` (the argument in `f12`, the result in `f0`).
const MATH_ASIN: u32 = 0x0031_c128;
/// `Math_Atan(x)`.
const MATH_ATAN: u32 = 0x0031_c228;
/// `Math_Cos(x)`.
const MATH_COS: u32 = 0x0031_c040;
/// `Rider_RotateAroundAxis(rider, &axis, angle)` (the angle in `f12`).
const ROTATE_AROUND_AXIS: u32 = 0x0011_dfe0;
/// `Rider_BuildWorldMatrix(rider)`.
const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x848`: the application object whose `+0x84` object is the `GameModule`, with the surface
/// table in `surf_prop_cache` (`+0x44`).
const GP_GAME: u32 = 0x848;
const GAME_TABLE_OWNER: u32 = 0x84;
/// Size of a surface entry (the `surf` pointer handed to the register-level force callees).
const SURFACE_SIZE: u32 = 0xb0;
/// The four-point curves (`gp - off` holds a pointer to eight floats: x, y per point).
const CURVE_LEAN_A: u32 = 0x1fa8;
const CURVE_LEAN_B: u32 = 0x1fa0;
const CURVE_BANK_A: u32 = 0x1fc0;
const CURVE_BANK_B: u32 = 0x1fb8;
const CURVE_CARVE: u32 = 0x1fc8;
const CURVE_STEER: u32 = 0x1f98;
/// Two constant vectors in the game's data: the force the slow, flat ground leaves (replacing
/// the accumulated one) and the reference vector of the grip direction.
const FORCE_SETTLED: u32 = 0x004f_f120;
const GRIP_REFERENCE: u32 = 0x004f_f160;

/// `.lit4` constants at `gp - off`.
const LIT_STEP: u32 = 0x7064;
const LIT_SPEED_SCALE_A: u32 = 0x7060;
const LIT_SPEED_SCALE_B: u32 = 0x705c;
const LIT_DEGREES: u32 = 0x7058;
const LIT_PENETRATION_FLOOR: u32 = 0x7054;
const LIT_SLOW_SPEED_SQUARED: u32 = 0x7050;
const LIT_FLAT_NORMAL: u32 = 0x704c;
const LIT_SLOW_SCALE: u32 = 0x7048;
const LIT_SUB_STATE_NORMAL: u32 = 0x7044;
const LIT_SPEED_EPSILON: u32 = 0x7040;
const LIT_SPEED_SCALE_C: u32 = 0x703c;
const LIT_BANK_WEIGHT: u32 = 0x7038;
const LIT_BANK_OFFSET: u32 = 0x7034;
const LIT_BANK_GRIP: u32 = 0x7030;
const LIT_BANK_DEGREES: u32 = 0x702c;
const LIT_SPEED_SCALE_D: u32 = 0x7028;
const LIT_GRIP_SPEED_SCALE: u32 = 0x7024;
const LIT_DIRECTION_EPSILON: u32 = 0x7020;
const LIT_GRIP_SPEED: u32 = 0x701c;
const LIT_GRIP_LIMIT_NEG: u32 = 0x7018;
const LIT_GRIP_LIMIT_POS: u32 = 0x7014;
const LIT_GRIP_SCALE_NEG: u32 = 0x7010;
const LIT_GRIP_SCALE_POS: u32 = 0x700c;
const LIT_STEER_RATE: u32 = 0x7008;
const LIT_MAX_SPIN: u32 = 0x7004;
const LIT_HALF_PI_NEG: u32 = 0x7000;
const LIT_HALF_PI: u32 = 0x6ffc;
const LIT_PI_UP: u32 = 0x6ff8;
const LIT_PI_DOWN: u32 = 0x6ff4;
const LIT_PI_MIRROR: u32 = 0x6ff0;
const LIT_INV_TWO_PI: u32 = 0x6fec;
const LIT_TWO_PI_WRAP: u32 = 0x6fe8;
const LIT_PI_SPIN: u32 = 0x6fe4;
const LIT_PI_SPIN_NEG: u32 = 0x6fe0;
const LIT_SNAP_ANGLE: u32 = 0x6fdc;
const LIT_SPIN_GAIN: u32 = 0x6fd8;
const LIT_STEER_SPEED_SCALE: u32 = 0x6fd4;
const LIT_FORWARD_FLOOR: u32 = 0x6fd0;
const LIT_SQUEEZE: u32 = 0x6fcc;
const LIT_ROLL_EPSILON: u32 = 0x6fc8;
const LIT_ROLL_STEP: u32 = 0x6fc4;
const LIT_CARVE_SPEED_SCALE: u32 = 0x6fc0;
const LIT_WOBBLE_SPEED_SCALE: u32 = 0x6fbc;
const LIT_WOBBLE_FLOOR: u32 = 0x6fb8;
const LIT_WOBBLE_RATE: u32 = 0x6fb4;
const LIT_TWO_PI: u32 = 0x6fb0;

/// The ground state's rider pointer (the virtual base; its named fields are `GroundMotion`).
const GS_RIDER: u32 = 0x18;

/// The rider's side-force word (`+0x3f8`), which the reference does not name.
const R_SIDE_FORCE: u32 = 0x3f8;
/// The rider's ground normal (`+0x370`), whose address goes to `Rider_RotateAroundAxis`.
const R_NORMAL: u32 = 0x370;

/// The model's scale (`k`).
#[cfg(test)]
const MODEL_SCALE: u32 = 0x140;

/// The smoothed channels used here: the lean (0), the carve (2), the spin share (3), the grip
/// (4), the boost (17) and the suspension (18).
const CH_LEAN: usize = 0;
const CH_CARVE: usize = 2;
const CH_SPIN_SHARE: usize = 3;
const CH_GRIP: usize = 4;
const CH_BOOST: usize = 17;
const CH_SUSPENSION: usize = 18;

/// The hit record: the contact object at `+0x50` (its owner at `+0xc`, whose vtable at `+0xc`
/// has the force method in slot 43).
const H_OBJECT: u32 = 0x50;
const O_OWNER: u32 = 0xc;
const OWNER_VTABLE: u32 = 0xc;
const VT_FORCE: u32 = 43;

/// The frame of the old body and the buffers in it.
const FRAME: u32 = 0x210;
const SP_ACCEL: u32 = 0x40;
const SP_AXIS: u32 = 0x60;
const SP_HIT: u32 = 0xc0;
const SP_SIN: u32 = 0x140;
const SP_COS: u32 = 0x144;
const SP_DISTANCE: u32 = 0x148;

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

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// An FPU constant.
fn fc(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// A VU result as an FPU value (the bits move through `cfc2` / `qmfc2` / `mtc1`) and back.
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

/// `vmulx.xyzw` / `vmulq.xyzw`: every lane times a scalar.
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

/// `sqrt(dot(a, a))` through the VU's `vsqrt` (Q).
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// `a / |a|` through `vrsqrt` (Q = 1 / sqrt(dot)) and a scale by Q.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    [a[0] * q, a[1] * q, a[2] * q, a[3] * q]
}

/// `a / s` through `vdiv` (Q = 1 / s) and a scale by Q.
fn vdivide(a: V4, s: FpuF32) -> V4 {
    vscale(a, VuF32::div(VuF32::ONE, vu(s)))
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

/// Run `f` with a frame of `size` bytes below `sp` (the buffers the register-level callees read
/// and fill, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// An amount per 60 Hz tick as the amount per tick at the game's rate (`x * 60 / rate`); the
/// value itself at 60.
fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

/// A per-60-Hz-tick smoothing share `a` of `x += (t - x) * a` as the share for the game's rate,
/// `1 - (1 - a)^(60/rate)`, so the filter keeps its time constant; `a` itself at 60.
fn smoothing_60(c: &mut Cpu, a: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        a
    } else {
        let a = a.to_f32();
        FpuF32::from_f32(1.0 - (1.0 - a).powf(60.0 / hz as f32))
    }
}

/// On the ground the board turns towards the velocity by a share of its heading error every
/// tick, stock once per 1/60 s. Keep the share left per 1/60 s at finer ticks; a share outside
/// (0, 1) stays as it is.
fn yaw_align_gain(hz: u32, gain: f32) -> f32 {
    if hz == 60 || !(gain > 0.0 && gain < 1.0) {
        return gain;
    }
    1.0 - (1.0 - gain).powf(60.0 / hz as f32)
}

/// A four-point piecewise-linear curve (`p` points at eight floats, x then y per point): the
/// first point's value below its start, the last point's value above its end, a linear
/// interpolation `y0 + (y1 - y0) * (x - x0) / (x1 - x0)` between.
fn curve(c: &mut Cpu, p: u32, x: FpuF32) -> FpuF32 {
    let lerp = |c: &mut Cpu, at: u32| {
        let (x0, y0) = (rdf(c, p + at), rdf(c, p + at + 4));
        let (x1, y1) = (rdf(c, p + at + 8), rdf(c, p + at + 12));
        y0 + ((y1 - y0) * (x - x0)).div(x1 - x0)
    };
    let x1 = rdf(c, p + 0x8);
    if x1.lt(x) {
        let x2 = rdf(c, p + 0x10);
        if x2.lt(x) {
            let x3 = rdf(c, p + 0x18);
            if x3.lt(x) {
                rdf(c, p + 0x1c)
            } else {
                lerp(c, 0x10)
            }
        } else {
            lerp(c, 0x8)
        }
    } else {
        let x0 = rdf(c, p);
        if x.lt(x0) {
            rdf(c, p + 0x4)
        } else {
            lerp(c, 0x0)
        }
    }
}

/// Move `cur` towards `target` by at most `rate`.
fn approach(cur: FpuF32, target: FpuF32, rate: FpuF32) -> FpuF32 {
    if (target + rate).lt(cur) {
        cur - rate
    } else if cur.lt(target - rate) {
        cur + rate
    } else {
        target
    }
}

/// `atan2(y, x)` through `Math_Atan` (the quotient in `f12`): a zero `x` answers `y` (zero) or
/// plus or minus half pi, a negative `x` moves the arctangent by plus or minus pi.
fn atan2(c: &mut Cpu, y: FpuF32, x: FpuF32) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    if x.eq_s(zero) {
        return Ok(if y.eq_s(zero) {
            y
        } else if zero.le(y) {
            lit(c, LIT_HALF_PI)
        } else {
            lit(c, LIT_HALF_PI_NEG)
        });
    }
    c.f[12] = y.div(x).0;
    gcall(c, MATH_ATAN, [])?;
    let angle = FpuF32(c.f[0]);
    Ok(if x.lt(zero) {
        if zero.lt(y) {
            let pi = lit(c, LIT_PI_UP);
            angle + pi
        } else {
            let pi = lit(c, LIT_PI_DOWN);
            angle - pi
        }
    } else {
        angle
    })
}

// --- RiderGroundState_Update. ------------------------------------------------------------------

/// `void RiderGroundState_Update(RiderGroundState* this)` (0x13d818).
pub fn rider_ground_state_update(c: &mut Cpu, gs: u32) -> R<()> {
    framed(c, FRAME, |c, sp| update_body(c, gs, sp))
}

fn update_body(c: &mut Cpu, gs: u32, sp: u32) -> R<()> {
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;
    let hit = sp + SP_HIT;
    let accel_at = sp + SP_ACCEL;

    // --- Wind, then the clamp of the velocity to the rider's maximum speed. ---
    let rider = rd32(c, gs + GS_RIDER);
    gcall(c, APPLY_WIND, [rider])?;
    let rider = rd32(c, gs + GS_RIDER);
    let speed = fp(vlength(lanes(read_rider(c, rider, |x| x.velocity))));
    let max = FpuF32::from_f32(read_rider(c, rider, |x| x.terminal_velocity));
    if max.lt(speed) {
        let ratio = max.div(speed);
        let vel = lanes(read_rider(c, rider, |x| x.velocity));
        with_rider(c, rider, |x| x.velocity = floats(vscale(vel, vu(ratio))));
    }

    // --- The two ground speeds follow the surface's reference speeds. ---
    let idx = read_rider(c, rider, |x| x.surface_type as u32);
    let game = rd32(c, GP_BASE - GP_GAME);
    let owner = rd32(c, game + GAME_TABLE_OWNER);
    let table = c.read_object::<GameModule, _>(owner, |g| g.surf_prop_cache);
    let surf = table.wrapping_add(idx.wrapping_mul(SURFACE_SIZE));
    // The surface row is configuration: nothing in this update changes it.
    let row: SurfData = read_surf_prop(c, table, |t| t.surf_data[idx as usize]);
    let timescale = FpuF32::from_f32(read_rider(c, rider, |x| x.time_scale));
    let step = lit(c, LIT_STEP);
    let dt = timescale * step;
    let model = read_rider(c, rider, |x| x.anim_model);
    let k = FpuF32::from_f32(read_model(c, model, |m| m.scale[0]));
    let hundred = fc(100.0);
    let slew = dt * hundred;
    let target = k * FpuF32::from_f32(row.powder_depth1_g);
    let cur = FpuF32::from_f32(read_ground_motion(c, gs, |m| m.powder_depth1_g));
    let next = approach(cur, target, slew).to_f32();
    with_ground_motion(c, gs, |m| m.powder_depth1_g = next);
    let slew = dt * hundred;
    let target = k * FpuF32::from_f32(row.powder_depth3_g);
    let cur = FpuF32::from_f32(read_ground_motion(c, gs, |m| m.powder_depth3_g));
    let next = approach(cur, target, slew).to_f32();
    with_ground_motion(c, gs, |m| m.powder_depth3_g = next);

    // --- The velocity relative to the ground in the ground axes, the four forces. ---
    c.f[14] = dt.0;
    let rider = rd32(c, gs + GS_RIDER);
    let mut v = vsub(
        lanes(read_rider(c, rider, |x| x.velocity)),
        lanes(read_rider(c, rider, |x| x.ground_velocity)),
    );
    let v_up = fp(vdot(v, lanes(read_rider(c, rider, |x| x.ground_normal))));
    let v_side = fp(vdot(v, lanes(read_rider(c, rider, |x| x.ground_forward))));
    let lean_channel = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[CH_LEAN].cur));
    let gap = FpuF32::from_f32(read_rider(c, rider, |x| x.snow_offset));
    c.f[12] = gap.0;
    let v_fwd = fp(vdot(v, lanes(read_rider(c, rider, |x| x.ground_side))));
    c.f[13] = v_up.0;
    let lean = -lean_channel;

    c.lend_at(&[gs], |c| gcall(c, NORMAL_FORCE, [gs, surf]))?;
    let mut n = FpuF32(c.f[0]);
    c.lend_at(&[gs], |c| gcall(c, LATERAL_FORCE, [gs, surf]))?;
    let lateral = FpuF32(c.f[0]);
    let gravity = FpuF32::from_f32(row.gravity);
    c.f[12] = v_side.0;
    c.f[13] = n.div(gravity).0;
    c.lend_at(&[gs], |c| gcall(c, SIDE_FORCE, [gs, surf]))?;
    let side = FpuF32(c.f[0]);
    c.f[12] = v_fwd.0;
    c.f[13] = v_side.0;
    c.f[14] = lean.0;
    c.lend_at(&[gs], |c| gcall(c, DRAG_FORCE, [gs, surf]))?;
    let drag = FpuF32(c.f[0]);
    let rider = rd32(c, gs + GS_RIDER);
    if FpuF32::from_f32(read_rider(c, rider, |x| x.ground_normal[2])).lt(zero) && n.lt(zero) {
        n = zero;
    }
    wrf(c, rider + R_SIDE_FORCE, side);

    // --- The lean curves, the character's factor and the tilt of the normal force. ---
    let x = speed * lit(c, LIT_SPEED_SCALE_A);
    let p = rd32(c, GP_BASE - CURVE_LEAN_A);
    let curve_a = curve(c, p, x);
    let x = speed * lit(c, LIT_SPEED_SCALE_B);
    let p = rd32(c, GP_BASE - CURVE_LEAN_B);
    let curve_b = curve(c, p, x);

    let instance = gcall(c, BE_INSTANCE, [])?;
    let interface = gcall(c, BE_INTERFACE, [instance, 3])?;
    let rider = rd32(c, gs + GS_RIDER);
    let character = read_rider(c, rider, |x| x.ai_index as u32);
    let context = read_rider(c, rider, |x| x.stats_index as u32);
    gcall(c, ATTRIB3_FACTOR, [interface, character, context])?;
    let factor = FpuF32(c.f[0]);
    let span = curve_b - curve_a;
    let blended = curve_a + (factor * span + span);
    let degrees = lit(c, LIT_DEGREES);
    let lean_angle = ((FpuF32::from_f32(row.max_lean_angle) * blended) * degrees) * lean;
    c.f[12] = lean_angle.0;
    gcall(c, SIN_COS, [sp + SP_SIN, sp + SP_COS])?;

    let gravity = FpuF32::from_f32(row.gravity);
    let side_and_lateral = side + lateral;
    let rider = rd32(c, gs + GS_RIDER);
    let cos = FpuF32(rd32(c, sp + SP_COS));
    let two_gravity = gravity + gravity;
    let up_part = vscale(lanes(read_rider(c, rider, |x| x.ground_normal)), vu(cos));
    let sin = FpuF32(rd32(c, sp + SP_SIN));
    let tilt = n.min(two_gravity).div(cos);
    let front_part = vscale(lanes(read_rider(c, rider, |x| x.ground_side)), vu(sin));
    let tilted = vadd(up_part, front_part);
    n = n - tilt;
    let gravity = FpuF32::from_f32(row.gravity);
    let grav = [VuF32::ZERO, VuF32::ZERO, vu(-gravity), VuF32::ZERO];

    // --- The accumulated force. ---
    let normal = lanes(read_rider(c, rider, |x| x.ground_normal));
    let mut force = vadd(vscale(normal, vu(n)), vscale(tilted, vu(tilt)));
    force = vadd(
        force,
        vscale(
            lanes(read_rider(c, rider, |x| x.ground_forward)),
            vu(side_and_lateral),
        ),
    );
    force = vadd(
        force,
        vscale(lanes(read_rider(c, rider, |x| x.ground_side)), vu(drag)),
    );
    force = vadd(force, grav);
    let rider = rd32(c, gs + GS_RIDER);
    if read_rider(c, rider, |x| x.allow_natural_air as u32) == 0 {
        let pull = vscale(
            lanes(read_rider(c, rider, |x| x.ground_normal)),
            vu(fc(-1000.0)),
        );
        force = vadd(force, pull);
    }

    // --- Penetration: out of the ground along the normal, the downward speed removed. ---
    let rider = rd32(c, gs + GS_RIDER);
    let speed_b = FpuF32::from_f32(read_ground_motion(c, gs, |m| m.powder_depth3_g));
    let gap = FpuF32::from_f32(read_rider(c, rider, |x| x.snow_offset));
    let floor = lit(c, LIT_PENETRATION_FLOOR);
    let penetration = (speed_b + gap).max(floor);
    if penetration.lt(zero) {
        let out = vscale(
            lanes(read_rider(c, rider, |x| x.ground_normal)),
            vu(penetration),
        );
        let pos = lanes(read_rider(c, rider, |x| x.position));
        with_rider(c, rider, |x| x.position = floats(vsub(pos, out)));
        let gap = FpuF32::from_f32(read_rider(c, rider, |x| x.snow_offset));
        with_rider(c, rider, |x| x.snow_offset = (gap - penetration).to_f32());
        if v_up.lt(zero) {
            let down = vscale(lanes(read_rider(c, rider, |x| x.ground_normal)), vu(v_up));
            v = vsub(v, down);
            let base = lanes(read_rider(c, rider, |x| x.ground_velocity));
            with_rider(c, rider, |x| x.velocity = floats(vadd(v, base)));
        }
        let force_up = fp(vdot(
            force,
            lanes(read_rider(c, rider, |x| x.ground_normal)),
        ));
        if force_up.lt(zero) {
            let remove = vscale(
                lanes(read_rider(c, rider, |x| x.ground_normal)),
                vu(force_up),
            );
            force = vsub(force, remove);
        }
    }
    // On the ground (not airborne) a gap at or above zero is removed.
    if read_rider(c, rider, |x| x.allow_natural_air as u32) == 0 {
        let gap = FpuF32::from_f32(read_rider(c, rider, |x| x.snow_offset));
        if zero.le(gap) {
            let out = vscale(lanes(read_rider(c, rider, |x| x.ground_normal)), vu(gap));
            let pos = lanes(read_rider(c, rider, |x| x.position));
            with_rider(c, rider, |x| x.position = floats(vsub(pos, out)));
            with_rider(c, rider, |x| x.snow_offset = 0.0);
        }
    }

    // --- Slow and nearly flat: the velocity decays and the force is the settled one. ---
    let rider = rd32(c, gs + GS_RIDER);
    let speed_squared = fp(vdot(v, v));
    let height_before = fp(vdot(
        lanes(read_rider(c, rider, |x| x.position)),
        lanes(read_rider(c, rider, |x| x.damp_ground_normal)),
    ));
    let share = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[CH_SPIN_SHARE].cur)).abs();
    if fc(0.5).lt(share) {
        let limit = lit(c, LIT_SLOW_SPEED_SQUARED);
        if speed_squared.lt(limit) {
            let flat = lit(c, LIT_FLAT_NORMAL);
            let normal_z = FpuF32(lanes(read_rider(c, rider, |x| x.ground_normal))[2].0);
            if flat.lt(normal_z) {
                let mut scale = lit(c, LIT_SLOW_SCALE);
                if speed_squared.lt(fc(2.0)) {
                    scale = zero;
                }
                v = vscale(v, vu(scale));
                let base = lanes(read_rider(c, rider, |x| x.ground_velocity));
                with_rider(c, rider, |x| x.velocity = floats(vadd(base, v)));
                force = rdq(c, FORCE_SETTLED);
            }
        }
    }

    // --- The step: position by the velocity, velocity by the force, the suspension channel. ---
    let accel = vsub(grav, force);
    let rider = rd32(c, gs + GS_RIDER);
    let moved = vscale(lanes(read_rider(c, rider, |x| x.velocity)), vu(dt));
    let pos = lanes(read_rider(c, rider, |x| x.position));
    with_rider(c, rider, |x| x.position = floats(vadd(pos, moved)));
    let kicked = vscale(force, vu(dt));
    let vel = lanes(read_rider(c, rider, |x| x.velocity));
    with_rider(c, rider, |x| x.velocity = floats(vadd(vel, kicked)));
    let vel = lanes(read_rider(c, rider, |x| x.velocity));
    let base = lanes(read_rider(c, rider, |x| x.ground_velocity));
    v = vsub(vel, base);
    let height_after = fp(vdot(
        lanes(read_rider(c, rider, |x| x.position)),
        lanes(read_rider(c, rider, |x| x.damp_ground_normal)),
    ));
    let suspension = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[CH_SUSPENSION].cur));
    let grip_channel = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[CH_GRIP].cur));
    let ten = fc(10.0);
    let high = grip_channel * ten;
    let low = (one - grip_channel) * fc(-20.0);
    let mut susp = suspension + (height_before - height_after) * ten;
    susp = susp * (one - dt * fc(20.0));
    susp = if low.le(susp) { susp.min(high) } else { low };
    // The animation says whether the suspension is flattened.
    let flat_anim = {
        let r = rd32(c, gs + GS_RIDER);
        let a = read_rider(c, r, |x| x.rider_anim);
        let mut flat = gcall(c, ANIM_ENTRY, [a, 2])? == 10;
        if !flat {
            let r = rd32(c, gs + GS_RIDER);
            let a = read_rider(c, r, |x| x.rider_anim);
            flat = gcall(c, ANIM_ENTRY, [a, 2])? == 4;
        }
        if !flat {
            let r = rd32(c, gs + GS_RIDER);
            let a = read_rider(c, r, |x| x.rider_anim);
            flat = gcall(c, ANIM_ENTRY, [a, 2])? == 5;
        }
        if !flat {
            let r = rd32(c, gs + GS_RIDER);
            let a = read_rider(c, r, |x| x.rider_anim);
            flat = gcall(c, ANIM_ID, [a, 2])? == 0x16;
        }
        flat
    };
    if flat_anim {
        susp = zero;
    }
    let rider = rd32(c, gs + GS_RIDER);
    with_rider(c, rider, |x| {
        x.slewed[CH_SUSPENSION].target = (susp * k).to_f32();
        x.slewed[CH_SUSPENSION].rate = (dt * hundred).to_f32();
    });

    // --- The grip-limited steering. ---
    let mut steer = zero;
    let spd = fp(vlength(v));
    let sub = gcall(c, GET_SUB_STATE, [rider])?;
    let steering = if sub != 2 {
        true
    } else {
        let r = rd32(c, gs + GS_RIDER);
        if gcall(c, GET_SUB_STATE, [r])? != sub {
            false
        } else {
            let r = rd32(c, gs + GS_RIDER);
            let limit = lit(c, LIT_SUB_STATE_NORMAL);
            limit.lt(FpuF32::from_f32(read_rider(c, r, |x| x.ground_normal[2])))
        }
    };
    let epsilon = lit(c, LIT_SPEED_EPSILON);
    if steering && epsilon.lt(spd) {
        let rider = rd32(c, gs + GS_RIDER);
        let cn = vdivide(
            vcross(v, lanes(read_rider(c, rider, |x| x.ground_forward))),
            spd,
        );
        let dot = fp(vdot(cn, lanes(read_rider(c, rider, |x| x.ground_normal))));
        let minus_one = fc(-1.0);
        let clamped = if minus_one.le(dot) {
            dot.min(one)
        } else {
            minus_one
        };
        c.f[12] = clamped.0;
        gcall(c, MATH_ASIN, [])?;
        let mut a = -FpuF32(c.f[0]);

        let x = spd * lit(c, LIT_SPEED_SCALE_C);
        let p = rd32(c, GP_BASE - CURVE_BANK_A);
        let bank_a = curve(c, p, x);
        let lean_squared = lean * lean;
        let rider = rd32(c, gs + GS_RIDER);
        let grip_now = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[CH_GRIP].cur));
        let weighted = (one - lean_squared) * lit(c, LIT_BANK_WEIGHT);
        let grip_scaled = grip_now * lit(c, LIT_BANK_GRIP);
        let bank_degrees = bank_a * lit(c, LIT_BANK_DEGREES);
        let x = spd * lit(c, LIT_SPEED_SCALE_D);
        let divisor = grip_scaled + one;
        let steer_scale = FpuF32::from_f32(row.turn_kick_flare);
        let mut st = steer_scale * weighted;
        st = st + lit(c, LIT_BANK_OFFSET);
        st = st * lean;
        st = st * bank_degrees;
        st = st.div(divisor);
        let p = rd32(c, GP_BASE - CURVE_BANK_B);
        let bank_b = curve(c, p, x);
        st = st * bank_b;
        a = a + st;
        let rider = rd32(c, gs + GS_RIDER);
        if fp(vdot(v, lanes(read_rider(c, rider, |x| x.ground_forward)))).lt(zero) {
            a = -a;
        }

        // The share of the heading error turned per tick, and the direction of the board.
        let rider = rd32(c, gs + GS_RIDER);
        let cr = vcross(
            lanes(read_rider(c, rider, |x| x.ground_normal)),
            rdq(c, GRIP_REFERENCE),
        );
        let cr_length = fp(vlength(cr));
        let mut g =
            FpuF32::from_f32(row.turn_head_adjust_rate) * (spd * lit(c, LIT_GRIP_SPEED_SCALE));
        g = g * spd;
        g = g * dt;
        let hz = tick::rate(c);
        if hz != 60 {
            g = FpuF32::from_f32(f32::from_bits(g.0) * (hz as f32 / 60.0));
        }
        g = g.min(one);
        let direction = if lit(c, LIT_DIRECTION_EPSILON).lt(cr_length) {
            let unit = vdivide(cr, cr_length);
            vcross(lanes(read_rider(c, rider, |x| x.ground_normal)), unit)
        } else {
            lanes(read_rider(c, rider, |x| x.matrix[1]))
        };
        let along = fp(vdot(v, direction));
        let grip_speed = lit(c, LIT_GRIP_SPEED);
        let across = along.abs().div(spd);
        let speed_share = spd.div(grip_speed);
        let two_span = FpuF32::from_f32(row.slope_factor_head_mult)
            + FpuF32::from_f32(row.slope_factor_head_mult);
        let grip_base = FpuF32::from_f32(row.back_turn_head_mult);
        let turning_back = a.le(zero);
        let bonus = ((speed_share.min(one) * (fc(0.5) - across)) * two_span).max(zero);
        let grip = (grip_base + bonus).min(one);
        if turning_back {
            let limit = (-lean) * lit(c, LIT_GRIP_LIMIT_NEG);
            if grip.le(limit) {
                g = (g * lit(c, LIT_GRIP_SCALE_NEG)) * (-lean);
            } else {
                g = g * grip;
            }
        } else {
            let limit = lean * lit(c, LIT_GRIP_LIMIT_POS);
            if grip.le(limit) {
                g = (g * lit(c, LIT_GRIP_SCALE_POS)) * lean;
            } else {
                g = g * grip;
            }
        }
        if hz != 60 {
            g = FpuF32::from_f32(yaw_align_gain(hz, g.to_f32()));
        }
        let rider = rd32(c, gs + GS_RIDER);
        if !FpuF32::from_f32(read_rider(c, rider, |x| x.spin_rate)).eq_s(zero) {
            g = zero;
        }
        let rate = lit(c, LIT_STEER_RATE);
        let wanted = a * g;
        let high = dt * rate;
        let low = dt * (-rate);
        steer = if low.le(wanted) {
            wanted.min(high)
        } else {
            low
        };
    }

    // --- Spin-out: the board turns towards the velocity until it is within the snap angle. ---
    let rider = rd32(c, gs + GS_RIDER);
    if !FpuF32::from_f32(read_rider(c, rider, |x| x.spin_rate)).eq_s(zero) {
        let normal = lanes(read_rider(c, rider, |x| x.ground_normal));
        let up = fp(vdot(v, normal));
        let max_spin = lit(c, LIT_MAX_SPIN);
        let across = vsub(
            v,
            vscale(lanes(read_rider(c, rider, |x| x.ground_normal)), vu(up)),
        );
        let side_dot = fp(vdot(
            across,
            lanes(read_rider(c, rider, |x| x.ground_forward)),
        ));
        let front_dot = fp(vdot(across, lanes(read_rider(c, rider, |x| x.ground_side))));
        let (x, y) = if read_rider(c, rider, |x| x.is_riding_fakie as u32) == 0 {
            (side_dot, front_dot)
        } else {
            (-side_dot, -front_dot)
        };
        let mut angle = atan2(c, y, x)?;
        let spin = FpuF32::from_f32(read_rider(c, rider, |x| x.spin_rate));
        if !zero.lt(angle * spin) {
            angle = -angle;
        } else {
            let mirrored = lit(c, LIT_PI_MIRROR) - angle;
            let scaled = mirrored * lit(c, LIT_INV_TWO_PI) + fc(0.5);
            let mut whole = FpuF32::from_i32(scaled.to_i32());
            if scaled.lt(whole) {
                whole = whole - one;
            }
            angle = mirrored - whole * lit(c, LIT_TWO_PI_WRAP);
        }
        let spin = FpuF32::from_f32(read_rider(c, rider, |x| x.spin_rate));
        if lit(c, LIT_PI_SPIN).lt(spin.abs()) {
            angle = if angle.lt(zero) {
                angle + lit(c, LIT_PI_SPIN_NEG)
            } else {
                angle + lit(c, LIT_PI_SPIN)
            };
            // The spin slows by the maximum spin per tick.
            let decay = max_spin * dt;
            let spin = FpuF32::from_f32(read_rider(c, rider, |x| x.spin_rate));
            let slowed = if decay.lt(spin) {
                spin - decay
            } else if spin.lt(-decay) {
                spin + decay
            } else {
                zero
            };
            with_rider(c, rider, |x| x.spin_rate = slowed.to_f32());
        }
        // The angle stays in `f12`.
        c.f[12] = angle.0;
        if angle.abs().lt(lit(c, LIT_SNAP_ANGLE)) {
            with_rider(c, rider, |x| x.spin_rate = 0.0);
        } else {
            let gain = max_spin.div(lit(c, LIT_SPIN_GAIN));
            let wanted = angle * gain;
            let low = -max_spin;
            let turn = if low.le(wanted) {
                wanted.min(max_spin)
            } else {
                low
            };
            let d = (-dt) * turn;
            if d.lt(zero) && steer.lt(zero) {
                steer = steer.min(d);
            } else if zero.lt(d) && zero.lt(steer) {
                steer = steer.max(d);
            } else {
                steer = steer + d;
            }
        }
    }

    // --- The forward speed turns the board further (per 1/60 s, not per tick). ---
    let rider = rd32(c, gs + GS_RIDER);
    let forward = if zero.lt(spd) {
        let front = lanes(read_rider(c, rider, |x| x.matrix[1]));
        fp(vdot(v, front)).div(spd)
    } else {
        zero
    };
    let forward = (forward - lit(c, LIT_FORWARD_FLOOR)).max(zero);
    let x = spd * lit(c, LIT_STEER_SPEED_SCALE);
    let p = rd32(c, GP_BASE - CURVE_STEER);
    let steer_curve = curve(c, p, x);
    let lean_now = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[CH_LEAN].cur));
    let mut turn = (forward * lean_now) * steer_curve;
    turn = rate_step_60(c, turn);
    steer = steer - turn;
    if !steer.eq_s(zero) {
        c.f[12] = steer.0;
        gcall(c, ROTATE_AROUND_AXIS, [rider, rider + R_NORMAL])?;
    }

    // --- The ground probe and the contact object's force method. ---
    let found = c.lend_at(&[gs], |c| {
        gcall(c, PROBE_GROUND, [gs, hit, sp + SP_DISTANCE])
    })? != 0;
    let mut lost = false;
    if !found {
        let rider = rd32(c, gs + GS_RIDER);
        lost = read_rider(c, rider, |x| x.allow_natural_air as u32) == 0;
    } else {
        let object = rd32(c, hit + H_OBJECT);
        if object != 0 {
            let owner = rd32(c, object + O_OWNER);
            if owner != 0 {
                wrq(c, accel_at, accel);
                gvcall(c, owner, OWNER_VTABLE, VT_FORCE, &[hit, accel_at])?;
            }
        }
    }

    // --- On most surfaces the velocity loses part of its normal component. ---
    let rider = rd32(c, gs + GS_RIDER);
    let surface = read_rider(c, rider, |x| x.surface_type as u32);
    if !(surface.wrapping_sub(2) < 2 || surface == 13) {
        let normal = lanes(read_rider(c, rider, |x| x.ground_normal));
        let d = fp(vdot(v, normal));
        let length = fp(vlength(v));
        let mut squeeze = lit(c, LIT_SQUEEZE);
        let mut cap = fc(-40.0);
        if tick::rate(c) != 60 {
            let share = -squeeze;
            if share.to_f32() > 0.0 && share.to_f32() < 1.0 {
                squeeze = -smoothing_60(c, share);
            }
            cap = rate_step_60(c, cap);
        }
        let mut push = vscale(normal, vu(d * squeeze));
        if FpuF32(push[2].0).lt(cap) {
            push[2] = vu(cap);
        }
        v = vadd(v, push);
        let now = fp(vlength(v));
        if !now.eq_s(zero) {
            v = vscale(v, vu(length.div(now)));
        }
        let base = lanes(read_rider(c, rider, |x| x.ground_velocity));
        with_rider(c, rider, |x| x.velocity = floats(vadd(base, v)));
    }

    // --- Ground lost (or too high): flag it and stop here. ---
    let max_gap = FpuF32::from_f32(row.air_height);
    let rider = rd32(c, gs + GS_RIDER);
    if !found || max_gap.lt(FpuF32::from_f32(read_rider(c, rider, |x| x.snow_offset))) {
        if read_rider(c, rider, |x| x.allow_natural_air as u32) != 0 || lost {
            with_ground_motion(c, gs, |m| m.force_natural_air = 1);
        }
        gcall(c, BUILD_WORLD_MATRIX, [rider])?;
        return Ok(());
    }

    // --- Close to the ground: the board rolls to lie along it. ---
    let distance = rdf(c, sp + SP_DISTANCE);
    if distance.lt(fc(5.0)) {
        let normal = lanes(read_rider(c, rider, |x| x.ground_normal));
        let half = FpuF32(normal[2].0) * fc(0.5);
        let lift = [VuF32::ZERO, VuF32::ZERO, vu(half), VuF32::ZERO];
        let target = vnormalize(vadd(lanes(read_rider(c, rider, |x| x.ground_normal)), lift));
        let rider = rd32(c, gs + GS_RIDER);
        let up_row = lanes(read_rider(c, rider, |x| x.matrix[2]));
        let axis = vcross(target, up_row);
        let length = fp(vlength(axis));
        if lit(c, LIT_ROLL_EPSILON).lt(length) {
            let axis = vdivide(axis, length);
            wrq(c, sp + SP_AXIS, axis);
            c.f[12] = length.min(one).0;
            gcall(c, MATH_ASIN, [])?;
            let angle = FpuF32(c.f[0]);
            let roll = ((-angle) * lit(c, LIT_ROLL_STEP)) * FpuF32::from_f32(row.turn_adjust_rate);
            c.f[12] = roll.0;
            let rider = rd32(c, gs + GS_RIDER);
            gcall(c, ROTATE_AROUND_AXIS, [rider, sp + SP_AXIS])?;
        }
    }

    // --- The carve and boost channels follow the animation and the surface. ---
    let rider = rd32(c, gs + GS_RIDER);
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let layer1 = gcall(c, ANIM_ENTRY, [anim, 2])?;
    let rider = rd32(c, gs + GS_RIDER);
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let layer2 = gcall(c, ANIM_ID, [anim, 2])?;
    let rider = rd32(c, gs + GS_RIDER);
    let sub = gcall(c, GET_SUB_STATE, [rider])?;
    let rider = rd32(c, gs + GS_RIDER);
    let surface = read_rider(c, rider, |x| x.surface_type as u32);
    let carve = sub != 1 && surface.wrapping_sub(2) < 2;
    let boost = !carve && layer1 != 10 && layer1 != 5 && layer2 != 0x16 && layer2 != 2;
    let three_dt = dt * fc(3.0);
    if carve {
        let x = fp(vlength(v)) * lit(c, LIT_CARVE_SPEED_SCALE);
        let p = rd32(c, GP_BASE - CURVE_CARVE);
        let target = curve(c, p, x);
        let rider = rd32(c, gs + GS_RIDER);
        let cur = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[CH_CARVE].cur));
        with_rider(c, rider, |x| {
            x.slewed[CH_CARVE].target = target.to_f32();
            x.slewed[CH_CARVE].rate = ((cur - target).abs() * three_dt).to_f32();
        });
    } else {
        let rider = rd32(c, gs + GS_RIDER);
        with_rider(c, rider, |x| {
            x.slewed[CH_CARVE].target = 0.0;
            x.slewed[CH_CARVE].rate = three_dt.to_f32();
        });
    }
    let rider = rd32(c, gs + GS_RIDER);
    with_rider(c, rider, |x| {
        x.slewed[CH_BOOST].target = if boost { 1.0 } else { 0.0 };
        x.slewed[CH_BOOST].rate = three_dt.to_f32();
    });

    // --- The wobble: a phase advanced by the speed and the lean, wrapped at a turn. ---
    let rider = rd32(c, gs + GS_RIDER);
    let speed_now = fp(vlength(v));
    let scaled = speed_now * lit(c, LIT_WOBBLE_SPEED_SCALE);
    let share = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[CH_SPIN_SHARE].cur)).abs();
    let wobble = (lean.abs() + share) + lit(c, LIT_WOBBLE_FLOOR);
    let capped = if one.lt(scaled) { one } else { scaled };
    let amplitude = capped * wobble;
    let phase = FpuF32::from_f32(read_ground_motion(c, gs, |m| m.chatter_time));
    let mut phase = phase + amplitude * lit(c, LIT_WOBBLE_RATE);
    let turn = lit(c, LIT_TWO_PI);
    if turn.le(phase) {
        phase = phase - turn;
    }
    with_ground_motion(c, gs, |m| m.chatter_time = phase.to_f32());
    c.f[12] = phase.0;
    gcall(c, MATH_COS, [])?;
    let cosine = FpuF32(c.f[0]);
    let rider = rd32(c, gs + GS_RIDER);
    with_rider(c, rider, |x| {
        x.chatter_mag = (amplitude * (cosine * fc(7.5))).to_f32()
    });

    let rider = rd32(c, gs + GS_RIDER);
    gcall(c, BUILD_WORLD_MATRIX, [rider])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_ground_state_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_ground_state_update(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0013_d818,
    a_rider_ground_state_update,
    "RiderGroundState_Update",
)];

#[cfg(test)]
mod tests {
    use ssx3_game_base::difftest::Portable as _;
    // The game module's guest layout the fixture writes (the code reads `race::GameModule`).
    const TABLE_SURFACES: u32 = 0x44;
    // The surface row's fields (`SurfData`: gravity, air_height).
    const S_GRAVITY: u32 = 0x00;
    const S_MAX_GAP: u32 = 0x10;
    use super::*;

    // The ground part's words the fixtures write raw.
    const GS_PHASE: u32 = 0x0;
    const GS_SPEED_A: u32 = 0x4;
    const GS_SPEED_B: u32 = 0x8;
    const GS_LOST: u32 = 0xc;

    // The rider's field offsets the fixtures write (the old body reads the raw bytes).
    const R_POS: u32 = 0x110;
    const R_FRONT: u32 = 0x1b0;
    const R_UP_ROW: u32 = 0x1c0;
    const R_VEL: u32 = 0x1e0;
    const R_CHANNELS: u32 = 0x1f0;
    const R_SPIN: u32 = 0x2dc;
    const R_MAX_SPEED: u32 = 0x2e4;
    const R_TIME_SCALE: u32 = 0x300;
    const R_AIRBORNE: u32 = 0x308;
    const R_FLIPPED: u32 = 0x320;
    const R_POS_AXIS: u32 = 0x390;
    const R_SIDE_AXIS: u32 = 0x3a0;
    const R_FRONT_AXIS: u32 = 0x3b0;
    const R_BASE_VELOCITY: u32 = 0x3d0;
    const R_SURFACE: u32 = 0x438;
    const R_GAP: u32 = 0x454;
    const R_MODEL: u32 = 0x780;
    const R_ANIM: u32 = 0x784;
    const R_CHARACTER: u32 = 0x86c;
    const R_ATTRIB_CONTEXT: u32 = 0xb34;

    /// A channel's address offset.
    fn channel(i: u32) -> u32 {
        R_CHANNELS + 12 * i
    }
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, put_vec};
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE: u32 = DATA + 0x63a0;
    const MAGIC: u32 = 0x5e07_003a;
    /// The ground state, the scripts of the fakes (eight answers per kind, 0x40 bytes each).
    const GS: u32 = DATA + 0x1_0000;
    const SCRIPT: u32 = DATA + 0x1_0100;
    /// What the fakes record (the acceleration helpers' arguments, the rotations, the force
    /// method's vector).
    const REC: u32 = DATA + 0x1_0600;
    /// The hit record the fake probe copies, the contact object, its owner and the vtable.
    const HITSRC: u32 = DATA + 0x1_0a00;
    const OBJ: u32 = DATA + 0x1_0b00;
    const OWNER: u32 = DATA + 0x1_0c00;
    const VT: u32 = DATA + 0x1_0d00;
    /// The BE library answers.
    const INST: u32 = DATA + 0x1_0f00;
    const IFACE: u32 = DATA + 0x1_0f40;
    const RIDER: u32 = DATA + 0x1_1000;
    /// The rider's model (the scale at `+0x140`), the animation controller, the application
    /// object and the object holding the surface table, the curves, the surface table.
    const MODEL: u32 = DATA + 0x1_2000;
    const ANIM: u32 = DATA + 0x1_2200;
    const GAMEOBJ: u32 = DATA + 0x1_2300;
    const GAME2: u32 = DATA + 0x1_2400;
    const CURVES: u32 = DATA + 0x1_2500;
    const SURFACES: u32 = DATA + 0x1_3000;
    const SURFACE_COUNT: u32 = 14;

    /// The force method of the owner's vtable: a real address whose slot the fake hooks.
    const METH_FORCE: u32 = 0x0011_fa10;

    const K_SUB: u32 = 0;
    const K_FOUND: u32 = 1;
    const K_NORMAL: u32 = 2;
    const K_LATERAL: u32 = 3;
    const K_SIDE: u32 = 4;
    const K_DRAG: u32 = 5;
    const K_ATTR: u32 = 6;
    const K_ENTRY: u32 = 7;
    const K_ID: u32 = 8;
    const K_DISTANCE: u32 = 9;
    const SEEDS: u32 = 1500;

    thread_local! {
        /// (callee, key) of every gated fake call made in this test thread.
        static HITS: RefCell<BTreeSet<(u32, u32)>> = const { RefCell::new(BTreeSet::new()) };
    }

    fn record(target: u32, key: u32) {
        HITS.with(|h| {
            h.borrow_mut().insert((target, key));
        });
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// The next scripted answer of kind `kind`.
    fn next(c: &mut Cpu, kind: u32) -> u32 {
        let base = SCRIPT + kind * 0x40;
        let n = c.bus.read32(base);
        c.bus.write32(base, n + 1);
        c.bus.read32(base + 4 + 4 * (n % 8))
    }

    /// Record a call's arguments (`f12`-`f14`, `a0`, `a1`) in the slot `slot` of `REC`, so the
    /// RAM comparison sees `f14` (the oracle's call log has `f12`/`f13` only).
    fn log_args(c: &mut Cpu, slot: u32) {
        let at = REC + slot * 0x20;
        let words = [
            c.f[12],
            c.f[13],
            c.f[14],
            c.g[A0][0] as u32,
            c.g[A1][0] as u32,
        ];
        for (i, w) in words.into_iter().enumerate() {
            c.bus.write32(at + 4 * i as u32, w);
        }
    }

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

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_wind s00 OVERRIDE_00125970 f_00125970__generated |c| {
            record(0x0012_5970, 0);
            answer(c, 0)
        };
        fake_normal s01 OVERRIDE_0013C878 f_0013c878__generated |c| {
            log_args(c, 0);
            let bits = next(c, K_NORMAL);
            record(0x0013_c878, 0);
            answer_f(c, bits)
        };
        fake_lateral s01 OVERRIDE_0013C948 f_0013c948__generated |c| {
            log_args(c, 1);
            let bits = next(c, K_LATERAL);
            record(0x0013_c948, 0);
            answer_f(c, bits)
        };
        fake_side s01 OVERRIDE_0013CCF0 f_0013ccf0__generated |c| {
            log_args(c, 2);
            let bits = next(c, K_SIDE);
            record(0x0013_ccf0, 0);
            answer_f(c, bits)
        };
        fake_drag s01 OVERRIDE_0013D028 f_0013d028__generated |c| {
            log_args(c, 3);
            let bits = next(c, K_DRAG);
            record(0x0013_d028, 0);
            answer_f(c, bits)
        };
        fake_probe s01 OVERRIDE_0013D1B8 f_0013d1b8__generated |c| {
            // The hit record: copied from the fixture; the distance through the third argument.
            let hit = c.g[A1][0] as u32;
            let dist = c.g[A2][0] as u32;
            for i in 0..0x20 {
                let w = c.bus.read32(HITSRC + 4 * i);
                c.bus.write32(hit + 4 * i, w);
            }
            let d = next(c, K_DISTANCE);
            c.bus.write32(dist, d);
            let v = next(c, K_FOUND);
            record(0x0013_d1b8, v);
            answer(c, v)
        };
        fake_inst s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| answer(c, INST);
        fake_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| answer(c, IFACE);
        fake_attr s01 OVERRIDE_00148E68 f_00148e68__generated |c| {
            let bits = next(c, K_ATTR);
            record(0x0014_8e68, 0);
            answer_f(c, bits)
        };
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            // Sine and cosine of the angle, written through the pointers.
            let x = f32::from_bits(c.f[12]);
            let (s, k) = (x.psin(), x.pcos());
            let (ps, pk) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            c.bus.write32(ps, s.to_bits());
            c.bus.write32(pk, k.to_bits());
            record(0x0031_be50, 0);
            answer(c, 0)
        };
        fake_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let v = next(c, K_ENTRY);
            record(0x0031_1ae8, v);
            answer(c, v)
        };
        fake_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| {
            let v = next(c, K_ID);
            record(0x0031_2aa0, v);
            answer(c, v)
        };
        fake_sub s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let v = next(c, K_SUB);
            record(0x0011_fee8, v);
            answer(c, v)
        };
        fake_asin s10 OVERRIDE_0031C128 f_0031c128__generated |c| {
            let x = f32::from_bits(c.f[12]);
            record(0x0031_c128, 0);
            answer_f(c, x.clamp(-1.0, 1.0).pasin().to_bits())
        };
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let x = f32::from_bits(c.f[12]);
            record(0x0031_c228, 0);
            answer_f(c, x.patan().to_bits())
        };
        fake_cos s10 OVERRIDE_0031C040 f_0031c040__generated |c| {
            let x = f32::from_bits(c.f[12]);
            record(0x0031_c040, 0);
            answer_f(c, x.pcos().to_bits())
        };
        fake_rotate s00 OVERRIDE_0011DFE0 f_0011dfe0__generated |c| {
            // Record the angle and the axis; two calls per update at most.
            let n = c.bus.read32(REC + 0x7c);
            c.bus.write32(REC + 0x7c, n + 1);
            let at = REC + 0x80 + 0x20 * (n % 4);
            c.bus.write32(at, c.f[12]);
            let axis = c.bus.read128(c.g[A1][0] as u32);
            c.bus.write128(at + 0x10, axis);
            record(0x0011_dfe0, 0);
            answer(c, 0)
        };
        fake_matrix s00 OVERRIDE_0011E098 f_0011e098__generated |c| {
            record(0x0011_e098, 0);
            answer(c, 0)
        };
        fake_force s00 OVERRIDE_0011FA10 f_0011fa10__generated |c| {
            let a2 = c.g[A2][0] as u32;
            let q = c.bus.read128(a2);
            c.bus.write128(REC + 0x1c0, q);
            let this = c.g[A0][0] as u32;
            c.bus.write32(REC + 0x1d0, this);
            record(METH_FORCE, 0);
            answer(c, 0)
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_lit(c: &mut Cpu, off: u32, x: f32) {
        put32(c, GAME_GP - off, x.to_bits());
    }

    fn put_f(c: &mut Cpu, a: u32, x: f32) {
        put32(c, a, x.to_bits());
    }

    /// A random lane: small and large magnitudes of both signs.
    fn lane(r: &mut Rng) -> u32 {
        pick(
            r,
            &[
                3.0f32, -2.0, 0.5, -0.25, 7.0, -40.0, 400.0, -300.0, 0.0, 1.5,
            ],
        )
        .to_bits()
    }

    fn rand_vec(r: &mut Rng) -> [u32; 4] {
        let w = pick(r, &[0.0f32, 1.0]).to_bits();
        [lane(r), lane(r), lane(r), w]
    }

    /// A small float for channels and surface fields.
    fn small(r: &mut Rng) -> u32 {
        pick(
            r,
            &[
                0.0f32, 0.1, 0.5, 1.0, 2.0, -1.0, -0.4, 0.8, 3.0, 10.0, 100.0, 0.9,
            ],
        )
        .to_bits()
    }

    /// The `.lit4` pool the function reads.
    fn pool(c: &mut Cpu) {
        use std::f32::consts::{FRAC_PI_2, PI, TAU};
        put32(c, GAME_GP - LIT_STEP, tick::step_bits(60));
        put_lit(c, LIT_SPEED_SCALE_A, 0.036);
        put_lit(c, LIT_SPEED_SCALE_B, 0.036);
        put_lit(c, LIT_DEGREES, 0.017_453_294);
        put_lit(c, LIT_PENETRATION_FLOOR, -10.0);
        put_lit(c, LIT_SLOW_SPEED_SQUARED, 250_026.64);
        put_lit(c, LIT_FLAT_NORMAL, 0.8661);
        put_lit(c, LIT_SLOW_SCALE, 0.9);
        put_lit(c, LIT_SUB_STATE_NORMAL, 0.65);
        put_lit(c, LIT_SPEED_EPSILON, 1.0e-5);
        put_lit(c, LIT_SPEED_SCALE_C, 0.036);
        put_lit(c, LIT_BANK_WEIGHT, 0.4);
        put_lit(c, LIT_BANK_OFFSET, 1.1);
        put_lit(c, LIT_BANK_GRIP, 0.995_568_1);
        put_lit(c, LIT_BANK_DEGREES, 0.017_453_294);
        put_lit(c, LIT_SPEED_SCALE_D, 0.036);
        put_lit(c, LIT_GRIP_SPEED_SCALE, 1.0e-6);
        put_lit(c, LIT_DIRECTION_EPSILON, 0.001);
        put_lit(c, LIT_GRIP_SPEED, 555.555_54);
        put_lit(c, LIT_GRIP_LIMIT_NEG, 0.9);
        put_lit(c, LIT_GRIP_LIMIT_POS, 0.9);
        put_lit(c, LIT_GRIP_SCALE_NEG, 0.9);
        put_lit(c, LIT_GRIP_SCALE_POS, 0.9);
        put_lit(c, LIT_STEER_RATE, TAU);
        put_lit(c, LIT_MAX_SPIN, 8.203_049);
        put_lit(c, LIT_HALF_PI_NEG, -FRAC_PI_2);
        put_lit(c, LIT_HALF_PI, FRAC_PI_2);
        put_lit(c, LIT_PI_UP, PI);
        put_lit(c, LIT_PI_DOWN, PI);
        put_lit(c, LIT_PI_MIRROR, PI);
        put_lit(c, LIT_INV_TWO_PI, 0.159_154_94);
        put_lit(c, LIT_TWO_PI_WRAP, TAU);
        put_lit(c, LIT_PI_SPIN, PI);
        put_lit(c, LIT_PI_SPIN_NEG, -PI);
        put_lit(c, LIT_SNAP_ANGLE, 0.261_799_42);
        put_lit(c, LIT_SPIN_GAIN, 0.785_398_24);
        put_lit(c, LIT_STEER_SPEED_SCALE, 0.036);
        put_lit(c, LIT_FORWARD_FLOOR, 0.1);
        put_lit(c, LIT_SQUEEZE, -0.4);
        put_lit(c, LIT_ROLL_EPSILON, 0.001);
        put_lit(c, LIT_ROLL_STEP, 0.016_666_668);
        put_lit(c, LIT_CARVE_SPEED_SCALE, 0.036);
        put_lit(c, LIT_WOBBLE_SPEED_SCALE, 0.000_36);
        put_lit(c, LIT_WOBBLE_FLOOR, 0.1);
        put_lit(c, LIT_WOBBLE_RATE, 2.65);
        put_lit(c, LIT_TWO_PI, TAU);
    }

    fn script(c: &mut Cpu, r: &mut Rng, kind: u32, of: &[u32]) {
        put32(c, SCRIPT + kind * 0x40, r.next_u32() % 8);
        for i in 0..8u32 {
            let v = pick(r, of);
            put32(c, SCRIPT + kind * 0x40 + 4 + 4 * i, v);
        }
    }

    fn bits(of: &[f32]) -> Vec<u32> {
        of.iter().map(|x| x.to_bits()).collect()
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003a_0000_0000 ^ 0x13_d818, 0);
        c.pc = 0x0013_d818;
        arm(c);
        c.g[A0][0] = sx(GS);
        pool(c);
        // The stack words neither body writes before reading are the same (zero).
        for off in (0..0x300u32).step_by(4) {
            put32(c, crate::difftest::SP - 0x300 + off, 0);
        }
        for off in (0..0x400u32).step_by(4) {
            put32(c, REC + off, 0);
        }

        // The ground state: the wobble phase (below and at the wrap), the two speeds, the flag.
        let phase = pick(&mut r, &[0.0f32, 1.0, 5.5, 6.2, 6.28]);
        put_f(c, GS + GS_PHASE, phase);
        let a = lane(&mut r);
        put32(c, GS + GS_SPEED_A, a);
        let b = lane(&mut r);
        put32(c, GS + GS_SPEED_B, b);
        let lost = pick(&mut r, &[0u32, 5]);
        put32(c, GS + GS_LOST, lost);
        put32(c, GS + GS_RIDER, RIDER);

        // The rider: garbage everywhere, then the fields the function reads.
        for off in (0..0xb40u32).step_by(4) {
            let w = r.next_u32();
            put32(c, RIDER + off, w);
        }
        for off in [
            R_POS,
            R_FRONT,
            R_UP_ROW,
            R_POS_AXIS,
            R_SIDE_AXIS,
            R_FRONT_AXIS,
        ] {
            let q = rand_vec(&mut r);
            put_vec(c, RIDER + off, q);
        }
        let mut vel = rand_vec(&mut r);
        let scale = pick(&mut r, &[0.02f32, 0.5, 1.0, 3.0, 8.0]);
        for lane_bits in vel.iter_mut().take(3) {
            *lane_bits = (f32::from_bits(*lane_bits) * scale).to_bits();
        }
        put_vec(c, RIDER + R_VEL, vel);
        let mut base = rand_vec(&mut r);
        for lane_bits in base.iter_mut().take(3) {
            *lane_bits = (f32::from_bits(*lane_bits) * 0.02).to_bits();
        }
        put_vec(c, RIDER + R_BASE_VELOCITY, base);
        let mut normal = rand_vec(&mut r);
        for lane_bits in normal.iter_mut().take(2) {
            *lane_bits = (f32::from_bits(*lane_bits) * 0.1).to_bits();
        }
        normal[2] = pick(&mut r, &[0.99f32, -0.5, 0.9, 0.5, -0.9, 0.3, 0.7]).to_bits();
        put_vec(c, RIDER + R_NORMAL, normal);
        for i in 0..19u32 {
            for field in 0..3u32 {
                let v = small(&mut r);
                put32(c, RIDER + channel(i) + 4 * field, v);
            }
        }
        let spin = pick(&mut r, &[0.0f32, 0.5, -1.0, 4.0, -4.0, 0.1, 3.2, 0.0]);
        put_f(c, RIDER + R_SPIN, spin);
        let max = pick(&mut r, &[100.0f32, 700.0, 5000.0, 20.0, 2000.0]);
        put_f(c, RIDER + R_MAX_SPEED, max);
        let ts = pick(&mut r, &[1.0f32, 0.5, 2.0, 0.9]);
        put_f(c, RIDER + R_TIME_SCALE, ts);
        let airborne = pick(&mut r, &[0u32, 0, 1]);
        put32(c, RIDER + R_AIRBORNE, airborne);
        let flipped = pick(&mut r, &[0u32, 1]);
        put32(c, RIDER + R_FLIPPED, flipped);
        let surface = r.next_u32() % SURFACE_COUNT;
        let surface = pick(&mut r, &[surface, 0, 2, 3, 13, 1, 5]);
        put32(c, RIDER + R_SURFACE, surface);
        let gap = pick(&mut r, &[-2.0f32, -0.5, 0.0, 0.5, 5.0, 20.0, -12.0, -0.1]);
        put_f(c, RIDER + R_GAP, gap);
        put32(c, RIDER + R_MODEL, MODEL);
        put32(c, RIDER + R_ANIM, ANIM);
        let character = r.next_u32() % 8;
        put32(c, RIDER + R_CHARACTER, character);
        let context = 0x6000 + (r.next_u32() & 0xff0);
        put32(c, RIDER + R_ATTRIB_CONTEXT, context);
        let k = pick(&mut r, &[1.0f32, 0.5, 2.0, 0.0]);
        put_f(c, MODEL + MODEL_SCALE, k);

        // The surface table and the objects leading to it.
        put32(c, GAME_GP - GP_GAME, GAMEOBJ);
        put32(c, GAMEOBJ + GAME_TABLE_OWNER, GAME2);
        put32(c, GAME2 + TABLE_SURFACES, SURFACES);
        for e in 0..SURFACE_COUNT {
            let at = SURFACES + e * SURFACE_SIZE;
            for off in (0..SURFACE_SIZE).step_by(4) {
                let v = small(&mut r);
                put32(c, at + off, v);
            }
            let g = pick(&mut r, &[980.0f32, 700.0, 1200.0]);
            put_f(c, at + S_GRAVITY, g);
            let max_gap = pick(&mut r, &[-1.0f32, 0.5, 5.0, 50.0, 1.0e4, 50.0]);
            put_f(c, at + S_MAX_GAP, max_gap);
        }

        // The six curves: four points each, x ascending from a random start.
        for (i, off) in [
            CURVE_LEAN_A,
            CURVE_LEAN_B,
            CURVE_BANK_A,
            CURVE_BANK_B,
            CURVE_CARVE,
            CURVE_STEER,
        ]
        .into_iter()
        .enumerate()
        {
            let at = CURVES + 0x20 * i as u32;
            put32(c, GAME_GP - off, at);
            let mut x = pick(&mut r, &[0.0f32, 5.0, 15.0, 30.0, -1.0]);
            for point in 0..4u32 {
                put_f(c, at + 8 * point, x);
                let y = pick(&mut r, &[-5.0f32, 0.0, 0.5, 1.0, 2.0, 10.0, 100.0]);
                put_f(c, at + 8 * point + 4, y);
                x += pick(&mut r, &[1.0f32, 5.0, 10.0, 20.0]);
            }
        }

        // The constant vectors.
        let q = rand_vec(&mut r);
        put_vec(c, FORCE_SETTLED, q);
        let q = rand_vec(&mut r);
        put_vec(c, GRIP_REFERENCE, q);

        // The hit record the fake probe copies: the contact object (or none), its owner
        // (or none) and the owner's vtable with the force method in slot 43.
        for i in 0..0x20u32 {
            let w = r.next_u32();
            put32(c, HITSRC + 4 * i, w);
        }
        let has_object = r.next_u32() % 4 != 0;
        put32(c, HITSRC + H_OBJECT, if has_object { OBJ } else { 0 });
        let has_owner = r.next_u32() % 4 != 0;
        put32(c, OBJ + O_OWNER, if has_owner { OWNER } else { 0 });
        put32(c, OWNER + OWNER_VTABLE, VT);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VT + VT_FORCE * 8, delta as u16);
        put32(c, VT + VT_FORCE * 8 + 4, METH_FORCE);

        // The scripted answers.
        script(c, &mut r, K_SUB, &[1, 2, 0, 3, 2, 2, 1, 2]);
        script(c, &mut r, K_FOUND, &[1, 1, 1, 0, 1, 1, 1, 1]);
        script(
            c,
            &mut r,
            K_NORMAL,
            &bits(&[0.0, 100.0, -50.0, 2000.0, 300.0, -3000.0, 10.0, 1500.0]),
        );
        script(c, &mut r, K_LATERAL, &bits(&[0.0, 5.0, -5.0, 20.0, 0.5]));
        script(c, &mut r, K_SIDE, &bits(&[0.0, 50.0, -80.0, 300.0, 1.5]));
        script(c, &mut r, K_DRAG, &bits(&[0.0, 40.0, -40.0, 400.0, -2.0]));
        script(c, &mut r, K_ATTR, &bits(&[0.0, 1.0, 0.3, 2.0, -0.2]));
        script(c, &mut r, K_ENTRY, &[10, 4, 5, 0, 7, 10, 2, 3]);
        script(c, &mut r, K_ID, &[0x16, 2, 0, 5, 1, 0x16, 3, 2]);
        script(
            c,
            &mut r,
            K_DISTANCE,
            &bits(&[0.0, 2.0, 4.9, 5.0, 9.0, 1.0, 3.0, 20.0]),
        );
    }

    /// Whether the run uses every seed (the coverage checks need them).
    fn full_run() -> bool {
        matches!(
            std::env::var("SSX3_DIFF_SEEDS").as_deref(),
            Err(_) | Ok("all")
        )
    }

    /// `Update`, against the old body with every callee faked. The random fixtures aim at: the
    /// speed clamp (the maximum below and above the speed); both ground-speed slews in each of
    /// their three arms; every surface including the squeeze-free ones (2, 3, 13); the normal
    /// force's clamp (a downward normal and a negative force); the airborne flag (the pull along
    /// the normal and the gap removal); the penetration branch with and without a downward speed
    /// and a downward force; the slow-and-flat settle (the decay scale 0 and 0.9) and its misses;
    /// every arm of the suspension clamp and the animation chain (entries 10, 4, 5, the id 0x16);
    /// the steering block entered by sub state (not 2, 2 with a flat and a steep normal), the
    /// clamped dot, the sign of the lateral speed, the direction from the cross product or the
    /// board's front, both grip comparisons for a positive and a negative angle, the spin
    /// cancelling the share and the steering clamp; the spin-out block with each arctangent arm
    /// (the zero denominator with a zero, positive and negative numerator, the flipped board,
    /// the quotient with a negative denominator), the mirrored and the plain angle, the fast-spin
    /// slowdown (the three arms) and the snap; the forward-speed rotation; the probe (found with
    /// and without a contact object and owner, not found and lost or airborne); the squeeze with
    /// a long downward push and the zero length; the ground-lost flag; the roll block (the
    /// distance below and above 5, the axis length above and below its epsilon); the carve /
    /// boost channels (carve with sub state 1 and not, boost and each of its vetoes); the wobble
    /// (the speed share above and below 1, the phase wrap). Whether every one is hit is not
    /// asserted (the fixtures are random; the call-kind coverage below is asserted with every
    /// seed, the arms show in the RAM comparison).
    #[test]
    fn rider_ground_state_update_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            ssx3_ee::s01::f_0013d818__generated,
            a_rider_ground_state_update,
            SEEDS,
            &setup,
            fakes::kernel_map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for key in [
                (0x0012_5970u32, 0),
                (0x0013_c878, 0),
                (0x0013_c948, 0),
                (0x0013_ccf0, 0),
                (0x0013_d028, 0),
                (0x0013_d1b8, 0),
                (0x0013_d1b8, 1),
                (0x0014_8e68, 0),
                (0x0031_be50, 0),
                (0x0031_1ae8, 10),
                (0x0031_2aa0, 0x16),
                (0x0011_fee8, 2),
                (0x0031_c128, 0),
                (0x0031_c228, 0),
                (0x0031_c040, 0),
                (0x0011_dfe0, 0),
                (0x0011_e098, 0),
                (METH_FORCE, 0),
            ] {
                assert!(h.contains(&key), "{key:x?} not reached");
            }
        });
    }

    /// Typed side only: the helpers that keep the update's per-tick amounts per 1/60 s. At 60 Hz
    /// they return their input bits; at 120 and 240 Hz the alignment share compounds back to the
    /// 60 Hz share, a share outside (0, 1) stays, the rotation amount is scaled by `60 / rate`
    /// and the squeeze share compounds like the alignment. The whole update still runs (and
    /// returns) at 120 and 240 Hz.
    #[test]
    fn rider_ground_state_update_rate() {
        for hz in [60u32, 120, 240] {
            for gain in [0.05f32, 0.1, 0.5, 0.9] {
                let mut error = 1.0f32;
                for _ in 0..hz / 60 {
                    error -= yaw_align_gain(hz, gain) * error;
                }
                assert!((error - (1.0 - gain)).abs() < 1e-6, "{hz} {gain}: {error}");
            }
            for gain in [0.0f32, 1.0, -0.5, 9.7] {
                assert_eq!(yaw_align_gain(hz, gain).to_bits(), gain.to_bits());
            }
            let mut c = crate::difftest::fresh();
            tick::set_for_test(&mut c, hz);
            let amount = fc(0.25);
            let scaled = rate_step_60(&mut c, amount).to_f32();
            assert!(
                (scaled - 0.25 * 60.0 / hz as f32).abs() < 1e-6,
                "{hz}: {scaled}"
            );
            let share = smoothing_60(&mut c, fc(0.4)).to_f32();
            let mut left = 1.0f32;
            for _ in 0..hz / 60 {
                left -= share * left;
            }
            assert!((left - 0.6).abs() < 1e-5, "{hz}: {left}");
            if hz == 60 {
                assert_eq!(rate_step_60(&mut c, amount).0, amount.0);
                assert_eq!(smoothing_60(&mut c, fc(0.4)).0, fc(0.4).0);
            }
        }
        for hz in [120u32, 240] {
            for seed in 0..40 {
                let mut c = crate::difftest::fresh();
                setup(&mut c, seed);
                tick::set_for_test(&mut c, hz);
                let ra = c.g[RA][0] as u32;
                a_rider_ground_state_update(&mut c);
                assert_eq!(c.pc, ra, "{hz} Hz, seed {seed}");
            }
        }
    }
}
