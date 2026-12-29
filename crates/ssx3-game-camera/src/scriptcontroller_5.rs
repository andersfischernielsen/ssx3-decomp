//! `scriptcontroller_5` (camera), native: `AlgorithmicScriptCameraAlgo_ResetForRider` (0x16ad98),
//! `Math_WrapAngleDeg` (0x16bda0) and `Math_WrapAngleClampDeg` (0x16bde8).
//!
//! The script camera (`sScrCam`, 0x90 bytes) stays in guest RAM where the register-level code
//! still reads it, through named offsets; its script object (`cScriptObjCamera`) is typed
//! ([`ScriptObjCamera`](ssx3_game_base::script_engine::ScriptObjCamera): the camera entity and
//! the rotations). Calls into code that is still
//! register-level (the header and track readers, the subject-rider lookup, the rider's virtual
//! quad getter, `Math_Atan` and the two wobble updates) stay `gcall`/`gvcall` by address, so the
//! call logs match the old bodies'. `Math_SinCos` and the two angle-wrap helpers are folded to
//! their pure PS2-float cores (the old calls are dropped from the boundary call logs), because
//! their results are read back from legacy stack scratch.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order, the VU0 position
//! and direction vector work through [`VuF32`] lane by lane in the old instruction order. The
//! subject-rider pointer's whole 64-bit `v0` is checked for zero and its low word used as the
//! address, as the old body did. The final `v0` of the reset is the last call's whole 64-bit
//! result (the adapter leaves it).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, VU0 register /
//! accumulator / FPU register leftovers, the intermediate stack writes of the folded wrap
//! callees, and stale argument registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg, ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::script_engine::read_script_obj_camera;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

/// `gp` base the game runs with.
const GP_BASE: u32 = 0x004a_30f0;

// --- Guest functions called by address. ---------------------------------------------------------

/// `ScriptCam_AlgorithmicGetFloatBlock(cam)` (the header with the near/far floats and the subject
/// and world-relative bytes).
const CAMERA_HEADER: u32 = 0x0027_c6a0;
/// `ScriptCam_ReadAlgorithmicFields(cam, &self->ox)`.
const CAMERA_TRACKS: u32 = 0x0027_c6f8;
/// `cSSXScriptEngine_GetSubjectRider(engine, subject, context)`.
const SCRIPT_ENGINE_RIDER: u32 = 0x0027_9f18;
/// `CameraWobble_UpdateTarget(jitterer, focus)` and `CameraWobble_UpdateRoll(jitterer, roll)`.
const CAMERA_WOBBLE_TARGET: u32 = 0x0016_0028;
const CAMERA_WOBBLE_ROLL: u32 = 0x0016_0130;
/// `Math_Atan(x in f12)` (result in `f0`).
const MATH_ATAN: u32 = 0x0031_c228;

// --- Guest data and layouts. --------------------------------------------------------------------

/// `sScrCam` fields (the script relative algorithm's camera state).
const SELF_ROLL: u32 = 0x00;
const SELF_NEAR: u32 = 0x04;
const SELF_FAR: u32 = 0x08;
const SELF_SCRIPT_OBJ: u32 = 0x14;
const SELF_POS: u32 = 0x20;
const SELF_TARGET: u32 = 0x30;
const SELF_PITCH: u32 = 0x40;
const SELF_OX: u32 = 0x4c;
const SELF_OY: u32 = 0x50;
const SELF_OZ: u32 = 0x54;
const SELF_DIST: u32 = 0x58;
const SELF_R5C: u32 = 0x5c;
const SELF_R60: u32 = 0x60;
const SELF_R64: u32 = 0x64;
const SELF_R68: u32 = 0x68;
const SELF_R6C: u32 = 0x6c;
const SELF_JITTERER: u32 = 0x70;

/// The entity camera's (raw, `self->script->camera_entity`) script entity, and that entity's
/// context.
const HOLDER_CAMERA: u32 = 0x8;
const CAMERA_CONTEXT: u32 = 0x8;

/// The header returned by `CAMERA_HEADER`.
const HEADER_NEAR: u32 = 0x00;
const HEADER_FAR: u32 = 0x04;
const HEADER_SUBJECT: u32 = 0x1d;
const HEADER_WORLD_RELATIVE: u32 = 0x1e;

/// The rider fields the reset reads.
const RIDER_FRONT: u32 = 0x1b0;
const RIDER_UP: u32 = 0x1c0;
const RIDER_CAMERA_OBJ: u32 = 0x6c0;

/// Globals relative to `gp`: the script engine (`0x4a28a4`) and the `SSXApp` chain to the first
/// rider (`gp - 0x848`, `+0x84`, `+0xc`, `+0x28`).
const GP_SCRIPT_ENGINE: u32 = 0x84c;
const GP_SSX_APP: u32 = 0x848;
const APP_GAME: u32 = 0x84;

/// `.lit4` offsets (`gp - off`) read by the reset: degree/radian factors and the atan2 constants
/// (yaw uses the first set, pitch the second).
const GP_DEG_TO_RAD: u32 = 0x64f8;
const GP_DEG_TO_RAD_PITCH: u32 = 0x64e4;
const GP_YAW_NEG_HALF_PI: u32 = 0x64f4;
const GP_YAW_HALF_PI: u32 = 0x64f0;
const GP_YAW_PI_ADD: u32 = 0x64ec;
const GP_YAW_PI_SUB: u32 = 0x64e8;
const GP_PITCH_NEG_HALF_PI: u32 = 0x64e0;
const GP_PITCH_HALF_PI: u32 = 0x64dc;
const GP_PITCH_PI_ADD: u32 = 0x64d8;
const GP_PITCH_PI_SUB: u32 = 0x64d4;

/// `.lit4` offsets of `Math_WrapAngleDeg` (`GP_WRAP_*`), `Math_WrapAngleClampDeg` (`GP_CLAMP_*`)
/// and the wrappers they call.
const GP_WRAP_DEG_TO_RAD: u32 = 0x6460;
const GP_WRAP_RAD_TO_DEG: u32 = 0x645c;
const GP_WRAP_INV_TWO_PI: u32 = 0x6478;
const GP_WRAP_TWO_PI: u32 = 0x6474;
const GP_CLAMP_DEG_TO_RAD: u32 = 0x6458;
const GP_CLAMP_RAD_TO_DEG: u32 = 0x6454;
const GP_CLAMP_INV_TWO_PI: u32 = 0x6470;
const GP_CLAMP_TWO_PI: u32 = 0x646c;
const GP_CLAMP_MIN: u32 = 0x6468;
const GP_CLAMP_MAX: u32 = 0x6464;

/// The `Math_SinCos` `.lit4` constants (0x4a0230..0x4a0244), embedded in the pure core.
const TRIG_TWO_OVER_PI: FpuF32 = FpuF32(0x3f22_f983);
const TRIG_HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
const TRIG_HALF: FpuF32 = FpuF32(0x3f00_0000);
const TRIG_SIN_POLY: [FpuF32; 4] = [
    FpuF32(0x3638_ef1f),
    FpuF32(0xb950_0d03),
    FpuF32(0x3c08_8889),
    FpuF32(0xbe2a_aaab),
];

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

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// `n = round(x * 2/pi)` (ties away from zero) and `p = x - n * pi/2`.
fn quarter_turns(x: FpuF32) -> (i32, FpuF32) {
    let scaled = x * TRIG_TWO_OVER_PI;
    let biased = if x.lt(FpuF32::ZERO) {
        scaled - TRIG_HALF
    } else {
        scaled + TRIG_HALF
    };
    let n = biased.to_i32();
    (n, x - FpuF32::from_i32(n) * TRIG_HALF_PI)
}

fn horner3(s: FpuF32, k: &[FpuF32]) -> FpuF32 {
    (s * k[0] + k[1]) * s + k[2]
}

/// The pure `Math_SinCos` core (same operation order as the game's leaf and typed owner).
fn sin_cos(rad: FpuF32) -> (FpuF32, FpuF32) {
    let (n, p) = quarter_turns(rad);
    let s = p * p;
    let factor = (horner3(s, &TRIG_SIN_POLY) * s + TRIG_SIN_POLY[3]) * s + FpuF32::ONE;
    let sin_p = factor * p;
    let cos_p = (FpuF32::ONE - sin_p * sin_p).sqrt();
    match n & 3 {
        0 => (sin_p, cos_p),
        1 => (cos_p, -sin_p),
        2 => (-sin_p, -cos_p),
        _ => (-cos_p, sin_p),
    }
}

/// The FPU floor step shared by the wrap helpers: truncate toward zero, step down when the
/// truncation rounded up.
fn fpu_floor(t: FpuF32) -> FpuF32 {
    let fl = FpuF32::from_i32(t.to_i32());
    if t.lt(fl) { fl - FpuF32::ONE } else { fl }
}

/// `Math_WrapAnglePi` (0x16bce0) as a value transform: `a - floor(a / (2 pi) + 1/2) * 2 pi`, with
/// the two `.lit4` factors read at their original points.
fn wrap_angle_pi_value(c: &mut Cpu, a: FpuF32, inv_off: u32, two_pi_off: u32) -> FpuF32 {
    let inv = lit(c, inv_off);
    let turns = a * inv + TRIG_HALF;
    let whole = fpu_floor(turns);
    let two_pi = lit(c, two_pi_off);
    a - whole * two_pi
}

/// `Math_WrapAngleClampHalfPi` (0x16bd30) as a value transform: wrap by 2 pi, then clamp to
/// `[min, max]` (the `.lit4` bounds read at their original points).
fn wrap_angle_clamp_value(
    c: &mut Cpu,
    a: FpuF32,
    inv_off: u32,
    two_pi_off: u32,
    min_off: u32,
    max_off: u32,
) -> FpuF32 {
    let inv = lit(c, inv_off);
    let turns = a * inv + TRIG_HALF;
    let whole = fpu_floor(turns);
    let two_pi = lit(c, two_pi_off);
    let lower = lit(c, min_off);
    let prod = whole * two_pi;
    let upper = lit(c, max_off);
    let wrapped = a - prod;
    if lower.le(wrapped) {
        wrapped.min(upper)
    } else {
        lower
    }
}

/// The inlined `Atan2` of 0x16ad98 around `Math_Atan`: zeros first; for a negative `x` the result
/// gets `+pi` when `y > 0`, else `-pi`.
fn atan2(
    c: &mut Cpu,
    y: FpuF32,
    x: FpuF32,
    neg_half_off: u32,
    pos_half_off: u32,
    pi_add_off: u32,
    pi_sub_off: u32,
) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    if x.eq_s(zero) {
        if y.eq_s(zero) {
            return Ok(y);
        }
        let neg_half = lit(c, neg_half_off);
        if zero.le(y) {
            return Ok(lit(c, pos_half_off));
        }
        return Ok(neg_half);
    }
    c.f[12] = y.div(x).0;
    gcall(c, MATH_ATAN, NO_ARGS)?;
    let mut r = FpuF32(c.f[0]);
    if x.lt(zero) {
        if zero.lt(y) {
            let pi = lit(c, pi_add_off);
            r = r + pi;
        } else {
            let pi = lit(c, pi_sub_off);
            r = r - pi;
        }
    }
    Ok(r)
}

// --- AlgorithmicScriptCameraAlgo_ResetForRider (0x16ad98). -------------------------------------

/// `void AlgorithmicScriptCameraAlgo_ResetForRider(AlgorithmicScriptCameraAlgo* this)`
/// (0x16ad98): the scripted camera's per-rider reset. Reads the camera header and the
/// script-relative tracks (`+0x4c..+0x6c`), writes the near/far floats, roll and pitch, resolves
/// the subject rider (or the first rider through the application chain), places the position at
/// the rider's camera quad plus the scaled front and up vectors, builds the look direction from
/// the header's world-relative flag (atan2 yaw/pitch or the stored lead angles), subtracts the
/// offset along that direction from the position to get the target and updates the two wobble
/// jitterers.
pub fn algorithmic_script_camera_algo_reset_for_rider(c: &mut Cpu, this: u32) -> R<()> {
    let deg = lit(c, GP_DEG_TO_RAD);
    let script_obj = rd32(c, this.wrapping_add(SELF_SCRIPT_OBJ));
    let holder = read_script_obj_camera(c, script_obj, |o| o.camera_entity);
    let cam = rd32(c, holder.wrapping_add(HOLDER_CAMERA));
    let header = gcall(c, CAMERA_HEADER, [cam])?;
    gcall(c, CAMERA_TRACKS, [cam, this.wrapping_add(SELF_OX)])?;

    let near = rdf(c, header.wrapping_add(HEADER_NEAR));
    let r64 = rdf(c, this.wrapping_add(SELF_R64));
    wrf(c, this.wrapping_add(SELF_NEAR), near);
    let roll = r64 * deg;
    let r60 = rdf(c, this.wrapping_add(SELF_R60));
    let far = rdf(c, header.wrapping_add(HEADER_FAR));
    let script_obj = rd32(c, this.wrapping_add(SELF_SCRIPT_OBJ));
    let pitch_base = r60 * deg;
    wrf(c, this.wrapping_add(SELF_FAR), far);
    wrf(c, this.wrapping_add(SELF_ROLL), roll);
    let engine = rd32(c, GP_BASE.wrapping_sub(GP_SCRIPT_ENGINE));
    let rot_x = FpuF32::from_f32(read_script_obj_camera(c, script_obj, |o| o.base_rot_x));
    let pitch = pitch_base + rot_x;
    wrf(c, this.wrapping_add(SELF_PITCH), pitch);
    let context = rd32(c, cam.wrapping_add(CAMERA_CONTEXT));
    let subject = c.lb(header.wrapping_add(HEADER_SUBJECT)) as u32;
    let _ = gcall(c, SCRIPT_ENGINE_RIDER, [engine, subject, context])?;
    let rider_wide = c.g[V0][0];
    let rider = if rider_wide != 0 {
        rider_wide as u32
    } else {
        let app = rd32(c, GP_BASE.wrapping_sub(GP_SSX_APP));
        let game = rd32(c, app.wrapping_add(APP_GAME));
        let race = c.read_object::<GameModule, _>(game, |g| g.ai);
        c.read_object::<Ai, _>(race, |a| a.riders[0])
    };
    let model = read_rider(c, rider, |r| r.anim_model);
    let rot = read_model(c, model, |m| m.scale).map(VuF32::from_f32);
    let obj = rider.wrapping_add(RIDER_CAMERA_OBJ);
    let rp = gvcall(c, obj, 0, 5, &NO_ARGS)?;

    // Rows of the rider's matrix, and its position.
    let front_at = rider.wrapping_add(RIDER_FRONT);
    let up_at = rider.wrapping_add(RIDER_UP);
    let (front, up, rp_quad) = c.peek_at(&[front_at, up_at, rp], |c| {
        (rdq(c, front_at), rdq(c, up_at), rdq(c, rp))
    });
    let ox = rdf(c, this.wrapping_add(SELF_OX));
    let rot_y = FpuF32(rot[1].0);
    let scaled_front = vscale(front, vu(ox * rot_y));
    let sum = vadd(rp_quad, scaled_front);
    let oy = rdf(c, this.wrapping_add(SELF_OY));
    let rot_x = FpuF32(rot[0].0);
    let scaled_up = vscale(up, vu(oy * rot_x));
    let pos = vadd(sum, scaled_up);
    wrq(c, this.wrapping_add(SELF_POS), pos);

    let world_relative = c.lb(header.wrapping_add(HEADER_WORLD_RELATIVE));
    let (yaw, pit, k) = if world_relative != 0 {
        let dist = rdf(c, this.wrapping_add(SELF_DIST));
        let yaw = dist * deg;
        let r5c = rdf(c, this.wrapping_add(SELF_R5C));
        let k = rdf(c, this.wrapping_add(SELF_OZ));
        let pit = r5c * deg;
        (yaw, pit, k)
    } else {
        let v = front;
        let vx = FpuF32(v[0].0);
        let vy = FpuF32(v[1].0);
        let vz = FpuF32(v[2].0);
        let dist = rdf(c, this.wrapping_add(SELF_DIST));
        let a = dist * deg;
        let len = (vx * vx + vy * vy).sqrt();
        let yaw_raw = atan2(
            c,
            vz,
            len,
            GP_YAW_NEG_HALF_PI,
            GP_YAW_HALF_PI,
            GP_YAW_PI_ADD,
            GP_YAW_PI_SUB,
        )?;
        let yaw = yaw_raw - a;
        let r5c = rdf(c, this.wrapping_add(SELF_R5C));
        let deg2 = lit(c, GP_DEG_TO_RAD_PITCH);
        let b = r5c * deg2;
        let pitch_raw = atan2(
            c,
            vy,
            vx,
            GP_PITCH_NEG_HALF_PI,
            GP_PITCH_HALF_PI,
            GP_PITCH_PI_ADD,
            GP_PITCH_PI_SUB,
        )?;
        let pit = b + pitch_raw;
        let k = rdf(c, this.wrapping_add(SELF_OZ));
        (yaw, pit, k)
    };

    let script_obj = rd32(c, this.wrapping_add(SELF_SCRIPT_OBJ));
    let (rot_y, rot_z) = read_script_obj_camera(c, script_obj, |o| {
        (
            FpuF32::from_f32(o.base_rot_y),
            FpuF32::from_f32(o.base_rot_z),
        )
    });
    let pit = pit + rot_z;
    let yaw = yaw + rot_y;
    let (sin_pit, cos_pit) = sin_cos(pit);
    let (sin_yaw, cos_yaw) = sin_cos(yaw);
    let d = [
        vu(cos_yaw * cos_pit),
        vu(cos_yaw * sin_pit),
        vu(-sin_yaw),
        VuF32::ZERO,
    ];
    let scaled = vscale(d, vu(k));
    let pos_now = rdq(c, this.wrapping_add(SELF_POS));
    let target = vsub(pos_now, scaled);
    let focus = rdf(c, this.wrapping_add(SELF_R68));
    wrq(c, this.wrapping_add(SELF_TARGET), target);

    c.f[12] = focus.0;
    gcall(c, CAMERA_WOBBLE_TARGET, [this.wrapping_add(SELF_JITTERER)])?;
    c.f[12] = rdf(c, this.wrapping_add(SELF_R6C)).0;
    gcall(c, CAMERA_WOBBLE_ROLL, [this.wrapping_add(SELF_JITTERER)])?;
    Ok(())
}

// --- Math_WrapAngleDeg (0x16bda0) and Math_WrapAngleClampDeg (0x16bde8). ----------------------

/// `void Math_WrapAngleDeg(float* angle)` (0x16bda0): converts the angle in degrees to radians,
/// wraps it into [-pi, pi) and converts it back to degrees.
pub fn math_wrap_angle_deg(c: &mut Cpu, angle: u32) {
    let in_scale = lit(c, GP_WRAP_DEG_TO_RAD);
    let x = rdf(c, angle);
    let scaled = x * in_scale;
    let wrapped = wrap_angle_pi_value(c, scaled, GP_WRAP_INV_TWO_PI, GP_WRAP_TWO_PI);
    let out_scale = lit(c, GP_WRAP_RAD_TO_DEG);
    wrf(c, angle, wrapped * out_scale);
}

/// `void Math_WrapAngleClampDeg(float* angle)` (0x16bde8): converts the angle in degrees to
/// radians, wraps it by 2 pi and clamps it to [-pi/2, pi/2], then converts it back to degrees.
pub fn math_wrap_angle_clamp_deg(c: &mut Cpu, angle: u32) {
    let in_scale = lit(c, GP_CLAMP_DEG_TO_RAD);
    let x = rdf(c, angle);
    let scaled = x * in_scale;
    let wrapped = wrap_angle_clamp_value(
        c,
        scaled,
        GP_CLAMP_INV_TWO_PI,
        GP_CLAMP_TWO_PI,
        GP_CLAMP_MIN,
        GP_CLAMP_MAX,
    );
    let out_scale = lit(c, GP_CLAMP_RAD_TO_DEG);
    wrf(c, angle, wrapped * out_scale);
}

// --- Thin adapters. ---------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_algorithmic_script_camera_algo_reset_for_rider(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = algorithmic_script_camera_algo_reset_for_rider(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_math_wrap_angle_deg(c: &mut Cpu) {
    math_wrap_angle_deg(c, arg(c, 0));
    ret(c);
}

fn a_math_wrap_angle_clamp_deg(c: &mut Cpu) {
    math_wrap_angle_clamp_deg(c, arg(c, 0));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_ad98,
        a_algorithmic_script_camera_algo_reset_for_rider,
        "AlgorithmicScriptCameraAlgo_ResetForRider",
    ),
    (0x0016_bda0, a_math_wrap_angle_deg, "Math_WrapAngleDeg"),
    (
        0x0016_bde8,
        a_math_wrap_angle_clamp_deg,
        "Math_WrapAngleClampDeg",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, SP, adopt_stale, fill, put_vec};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::script_engine::ScriptObjCamera;

    // The offsets of typed fields, to fill the block.
    const RIDER_MODEL: u32 = 0x780;
    /// The model's scale quad (`cAnimModel::ScaleVect`).
    const MODEL_ROT: u32 = 0x140;

    const RACE_RIDERS: u32 = 0x28;

    const GAME_RACE: u32 = 0x0c;

    /// This module's gate word and magic, and the private fixture range.
    const GATE: u32 = DATA + 0x4740;
    const MAGIC: u32 = 0x5e32_0005;
    const F: u32 = DATA + 0x174_0000;

    /// Result word(s) the wrappers store `v0` into, and the fake answer words.
    const RESULT: u32 = F + 0x0000;
    const ANS_RIDER64: u32 = F + 0x0008;
    const ANS_V0: u32 = F + 0x0010;

    /// The script camera and the camera entity chain.
    const SELF: u32 = F + 0x0100;
    const SCRIPT: u32 = F + 0x0200;
    const HOLDER: u32 = F + 0x0280;
    const CAM: u32 = F + 0x0300;
    const HEADER: u32 = F + 0x0340;
    const TRACK: u32 = F + 0x0380;
    const QUAD: u32 = F + 0x0400;
    const VT: u32 = F + 0x0500;
    const MODEL_A: u32 = F + 0x0600;
    const MODEL_B: u32 = F + 0x0800;
    const RIDER_A: u32 = F + 0x1000;
    const RIDER_B: u32 = F + 0x2000;
    const APP: u32 = F + 0x3000;
    const GAME: u32 = F + 0x3100;
    const RACE: u32 = F + 0x3200;
    const ENGINE: u32 = F + 0x3300;
    const ANGLE: u32 = F + 0x3400;

    /// A real function with an override slot, used as the rider camera object's virtual slot.
    const RIG_FN: u32 = 0x0015_f680;
    const MATH_SIN_COS: u32 = 0x0031_be50;

    /// The script camera's (`cScriptObjCamera`) camera entity and rotations, where the fixture
    /// writes them raw.
    const SCRIPT_OBJ_HOLDER: u32 = 0x14;
    const SCRIPT_ROT_X: u32 = 0x70;
    const SCRIPT_ROT_Y: u32 = 0x74;
    const SCRIPT_ROT_Z: u32 = 0x78;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn fc(x: f32) -> FpuF32 {
        FpuF32::from_f32(x)
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            const POOL: [f32; 12] = [
                0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 0.25, 3.5, 300.0, 0.0078125, 127.0,
            ];
            POOL[(r.next_u32() as usize) % POOL.len()].to_bits()
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees (armed per machine through `GATE`). ---------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back($c, fakes::prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(fakes::hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name,
                        fakes::prev_cell($name),
                    );)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_header s07 OVERRIDE_0027C6A0 f_0027c6a0__generated |c| answer(c, HEADER);
        fake_tracks s07 OVERRIDE_0027C6F8 f_0027c6f8__generated |c| {
            let dst = c.g[A1][0] as u32;
            for i in 0..9u32 {
                let v = c.bus.read32(TRACK + 4 * i);
                c.bus.write32(dst.wrapping_add(4 * i), v);
            }
            answer(c, 0)
        };
        fake_rider s07 OVERRIDE_00279F18 f_00279f18__generated |c| {
            let v = c.bus.read64(ANS_RIDER64);
            c.g[V0][0] = v;
            c.pc = c.g[RA][0] as u32;
        };
        fake_rig_quad s01 OVERRIDE_0015F680 f_0015f680__generated |c| answer(c, QUAD);
        fake_wobble_target s01 OVERRIDE_00160028 f_00160028__generated |c| answer(c, 0);
        fake_wobble_roll s01 OVERRIDE_00160130 f_00160130__generated |c| {
            let v = c.bus.read64(ANS_V0);
            c.g[V0][0] = v;
            c.pc = c.g[RA][0] as u32;
        };
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let x = FpuF32(c.f[12]);
            let y = x * fc(0.5) + fc(0.25);
            c.f[0] = y.0;
            c.pc = c.g[RA][0] as u32;
        };
    }

    // --- Fixtures. ------------------------------------------------------------------------------

    /// The reset's `.lit4` constants (degree/radian factors, atan2 bounds/corrections and the
    /// folded Math_SinCos polynomial constants).
    const RESET_LITS: [(u32, u32); 16] = [
        (GP_DEG_TO_RAD, 0x3c8e_fa36),
        (GP_DEG_TO_RAD_PITCH, 0x3c8e_fa36),
        (GP_YAW_NEG_HALF_PI, 0xbfc9_0fdb),
        (GP_YAW_HALF_PI, 0x3fc9_0fdb),
        (GP_YAW_PI_ADD, 0x4049_0fdb),
        (GP_YAW_PI_SUB, 0x4049_0fdb),
        (GP_PITCH_NEG_HALF_PI, 0xbfc9_0fdb),
        (GP_PITCH_HALF_PI, 0x3fc9_0fdb),
        (GP_PITCH_PI_ADD, 0x4049_0fdb),
        (GP_PITCH_PI_SUB, 0x4049_0fdb),
        (0x2ec0, 0x3f22_f983),
        (0x2ebc, 0x3fc9_0fdb),
        (0x2eb8, 0x3638_ef1f),
        (0x2eb4, 0xb950_0d03),
        (0x2eb0, 0x3c08_8889),
        (0x2eac, 0xbe2a_aaab),
    ];

    fn reset_prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0016_ad98, 0);
        c.pc = 0x0016_ad98;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        for i in 0..0x400 / 4 {
            c.bus.write32(SP.wrapping_sub(0x400) + 4 * i, 0);
        }
        for (off, bits) in RESET_LITS {
            c.bus.write32(GAME_GP.wrapping_sub(off), bits);
        }
        fill(c, &mut r, SELF, 0x90 / 4);
        fill(c, &mut r, SCRIPT, 0x80 / 4);
        fill(c, &mut r, HOLDER, 0x40 / 4);
        fill(c, &mut r, CAM, 0x40 / 4);
        fill(c, &mut r, HEADER, 0x40 / 4);
        fill(c, &mut r, TRACK, 0x40 / 4);
        fill(c, &mut r, QUAD, 0x40 / 4);
        fill(c, &mut r, VT, 0x40 / 4);
        fill(c, &mut r, APP, 0x40 / 4);
        fill(c, &mut r, GAME, 0x40 / 4);
        fill(c, &mut r, RACE, 0x40 / 4);
        put_vec(c, QUAD, [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)]);
        for i in 0..9u32 {
            put32(c, TRACK + 4 * i, rf(&mut r));
        }
        put32(c, SELF.wrapping_add(SELF_SCRIPT_OBJ), SCRIPT);
        put32(c, SCRIPT.wrapping_add(SCRIPT_OBJ_HOLDER), HOLDER);
        put32(c, HOLDER.wrapping_add(HOLDER_CAMERA), CAM);
        put32(c, CAM.wrapping_add(CAMERA_CONTEXT), r.next_u32());
        for off in [SCRIPT_ROT_X, SCRIPT_ROT_Y, SCRIPT_ROT_Z] {
            put32(c, SCRIPT.wrapping_add(off), rf(&mut r));
        }
        put32(c, HEADER.wrapping_add(HEADER_NEAR), rf(&mut r));
        put32(c, HEADER.wrapping_add(HEADER_FAR), rf(&mut r));
        let subject = match seed % 5 {
            0 => 0,
            1 => 1,
            2 => 0x7f,
            3 => 0x80,
            _ => 0xff,
        };
        put8(c, HEADER.wrapping_add(HEADER_SUBJECT), subject);

        // Rider camera object and vtable, both riders with models and quads, and the fallback
        // application chain.
        let delta = match seed % 4 {
            0 => 0i16,
            1 => 4,
            2 => -4,
            _ => (r.next_u32() as i16) & !3,
        };
        put16(c, VT.wrapping_add(0x28), delta as u16);
        put32(c, VT.wrapping_add(0x2c), RIG_FN);
        put32(c, GAME_GP.wrapping_sub(GP_SSX_APP), APP);
        put32(c, GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), ENGINE);
        put32(c, APP.wrapping_add(APP_GAME), GAME);
        put32(c, GAME.wrapping_add(GAME_RACE), RACE);
        put32(c, RACE.wrapping_add(RACE_RIDERS), RIDER_B);

        let mode = seed % 12;
        let flag = match mode {
            0 => 1,
            1 => 0xff,
            _ => 0,
        };
        put8(c, HEADER.wrapping_add(HEADER_WORLD_RELATIVE), flag);
        let (fx, fy, fz) = match mode {
            2 => (0u32, 0u32, 0u32),
            3 => (0, 0, 1.0f32.to_bits()),
            4 => (0, 0, (-1.0f32).to_bits()),
            5 => (0, 1.0f32.to_bits(), 0.3f32.to_bits()),
            6 => (0, (-1.0f32).to_bits(), (-2.0f32).to_bits()),
            7 => (1.0f32.to_bits(), 2.0f32.to_bits(), 0.5f32.to_bits()),
            8 => ((-1.0f32).to_bits(), 2.0f32.to_bits(), (-0.5f32).to_bits()),
            9 => ((-1.0f32).to_bits(), (-2.0f32).to_bits(), 0.5f32.to_bits()),
            10 => ((-1.0f32).to_bits(), 0, 0),
            11 => (0x8000_0000u32, 2.0f32.to_bits(), 0.5f32.to_bits()),
            _ => (rf(&mut r), rf(&mut r), rf(&mut r)),
        };
        for (rider, model) in [(RIDER_A, MODEL_A), (RIDER_B, MODEL_B)] {
            fill(c, &mut r, rider, 0x800 / 4);
            fill(c, &mut r, model, 0x200 / 4);
            put_vec(c, rider.wrapping_add(RIDER_FRONT), [fx, fy, fz, rf(&mut r)]);
            put_vec(
                c,
                rider.wrapping_add(RIDER_UP),
                [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)],
            );
            put32(c, rider.wrapping_add(RIDER_CAMERA_OBJ), VT);
            put32(c, rider.wrapping_add(RIDER_MODEL), model);
            hold_live::<Rider>(c, rider);
            put_vec(
                c,
                model.wrapping_add(MODEL_ROT),
                [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)],
            );
        }
        // Subject rider lookup: the returned rider or zero (fallback through the app chain);
        // noncanonical high words on some seeds.
        let rider_ret = if seed % 3 == 0 {
            0u64
        } else {
            let high = if seed % 5 == 0 {
                0xdead_beef_0000_0000
            } else {
                0
            };
            (RIDER_A as u64) | high
        };
        c.bus.write64(ANS_RIDER64, rider_ret);
        let v0 = match seed % 4 {
            // The position row of the live rider's matrix.
            0 => 0xdead_beef_0000_0000 | (RIDER_A + 0x1d0) as u64,
            1 => 0x8000_0000_0000_0040,
            2 => 0x0000_0001_0000_0000,
            _ => r.next_u32() as u64 | ((r.next_u32() as u64) << 32),
        };
        c.bus.write64(ANS_V0, v0);
        // About half the seeds: the script camera is a live typed object with wrong bytes behind
        // it.
        if (seed / 60) % 2 == 1 {
            adopt_stale::<ScriptObjCamera>(c, SCRIPT);
        }
        args(c, &[SELF]);
        r
    }

    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == MATH_SIN_COS {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn old_reset(c: &mut Cpu) {
        ssx3_ee::s02::f_0016ad98__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_reset(c: &mut Cpu) {
        a_algorithmic_script_camera_algo_reset_for_rider(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// Branches reached: header flag (world relative) zero/nonzero; subject id 0/1/0x7f/0x80/0xff;
    /// rider lookup nonzero or zero through the app->game->race->riders chain; vtable delta
    /// zero/positive/negative; yaw atan2 length zero (front x=y=0) and nonzero, z zero/positive/
    /// negative; pitch atan2 x zero with y zero/positive/negative, x positive, x negative with
    /// y positive/zero/negative, and x = -0.0 treated as zero; final v0 whole 64-bit (noncanonical
    /// high words) stored; folded Math_SinCos calls dropped from the call log. Not reached: callee
    /// unwind/early-return paths and the yaw x<0 correction (x is a length, never negative).
    #[test]
    fn algorithmic_script_camera_algo_reset_for_rider_boundary() {
        fakes::boundary_mapped(
            old_reset,
            new_reset,
            192,
            &|c, seed| {
                let _ = reset_prepare(c, seed);
            },
            drop_sin_cos,
            &[],
        );
    }

    fn wrap_prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        r
    }

    fn drop_wrap_pi(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == 0x0016_bce0 {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn drop_wrap_clamp(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == 0x0016_bd30 {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    /// A fixed edge pool plus random edge floats (the degree value at `ANGLE`).
    fn wrap_angle(r: &mut Rng, seed: u32) -> u32 {
        const FIXED: [u32; 18] = [
            0x0000_0000,
            0x8000_0000,
            0x3f80_0000,
            0xbf80_0000,
            0x4300_0000,
            0xc300_0000,
            0x43a0_0000,
            0xc3a0_0000,
            0x42b4_0000,
            0xc2b4_0000,
            0x42a0_0000,
            0xc2a0_0000,
            0x4370_0000,
            0xc370_0000,
            0x7149_f2ca,
            0xf149_f2ca,
            0x0000_0001,
            0x7f7f_ffff,
        ];
        if let Some(v) = FIXED.get(seed as usize) {
            *v
        } else {
            match seed % 4 {
                0 => r.edge_f32(),
                1 => r.f32(1000.0),
                2 => r.f32(20.0),
                _ => (r.next_u32() & 0x8000_0000) | 0x3f00_0000 | (r.next_u32() & 0x007f_ffff),
            }
        }
    }

    fn old_wrap_deg(c: &mut Cpu) {
        ssx3_ee::s02::f_0016bda0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_wrap_deg(c: &mut Cpu) {
        a_math_wrap_angle_deg(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: angle zero, -0, exact turns, negative values where the floor correction
    /// steps down, positive/negative degrees, huge and denormal bit patterns; the folded wrap call
    /// is dropped from the log; final v0 remains the entry value.
    #[test]
    fn math_wrap_angle_deg_boundary() {
        fakes::boundary_mapped(
            old_wrap_deg,
            new_wrap_deg,
            160,
            &|c, seed| {
                let mut r = wrap_prepare(c, seed, 0x0016_bda0);
                for (off, bits) in [
                    (GP_WRAP_DEG_TO_RAD, 0x3c8e_fa36),
                    (GP_WRAP_INV_TWO_PI, 0x3e22_f983),
                    (GP_WRAP_TWO_PI, 0x40c9_0fdb),
                    (GP_WRAP_RAD_TO_DEG, 0x4265_2ee0),
                ] {
                    put32(c, GAME_GP.wrapping_sub(off), bits);
                }
                put32(c, ANGLE, wrap_angle(&mut r, seed));
                args(c, &[ANGLE]);
            },
            drop_wrap_pi,
            &[],
        );
    }

    fn old_wrap_clamp_deg(c: &mut Cpu) {
        ssx3_ee::s02::f_0016bde8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_wrap_clamp_deg(c: &mut Cpu) {
        a_math_wrap_angle_clamp_deg(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached: angle zero, -0, values wrapping inside range, below -pi/2 (clamped to the
    /// lower bound), above +pi/2 (min clamps to the upper bound), exact turns and negative floor
    /// corrections, huge and denormal bit patterns; the folded clamp call is dropped from the
    /// log; final v0 remains the entry value.
    #[test]
    fn math_wrap_angle_clamp_deg_boundary() {
        fakes::boundary_mapped(
            old_wrap_clamp_deg,
            new_wrap_clamp_deg,
            160,
            &|c, seed| {
                let mut r = wrap_prepare(c, seed, 0x0016_bde8);
                for (off, bits) in [
                    (GP_CLAMP_DEG_TO_RAD, 0x3c8e_fa36),
                    (GP_CLAMP_INV_TWO_PI, 0x3e22_f983),
                    (GP_CLAMP_TWO_PI, 0x40c9_0fdb),
                    (GP_CLAMP_MIN, 0xbfc9_0fdb),
                    (GP_CLAMP_MAX, 0x3fc9_0fdb),
                    (GP_CLAMP_RAD_TO_DEG, 0x4265_2ee0),
                ] {
                    put32(c, GAME_GP.wrapping_sub(off), bits);
                }
                put32(c, ANGLE, wrap_angle(&mut r, seed));
                args(c, &[ANGLE]);
            },
            drop_wrap_clamp,
            &[],
        );
    }
}
