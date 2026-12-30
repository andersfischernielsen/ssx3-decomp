//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-18`): the board press sub-state's spin check and press finish
//! (`RiderBoardPressSub_CheckSpin`, `_FinishPress`), the handplant sub-state's enter, init and
//! animation start (`RiderHandplantSub_Enter`, `_Init`, `_PlayAnim`) and the uber grind
//! sub-state's enter (`RiderUberGrindSub_Enter`).
//!
//! The rider is the typed `Rider` (named fields through `read_rider`/`with_rider`); the
//! sub-states, the animation controller and the two animation tables stay in guest RAM where
//! the register-level code still reads them, through the named offsets below.
//! Everything the bodies call (the rider's helpers, the metrix, the animation controller, the
//! audio system, the maths library, the sub-states' other methods) is still register-level:
//! `gcall` by address, so the call logs match the old bodies' (the functions of this file call
//! each other by address as well: `FinishPress` from `CheckSpin`, `PlayAnim` from `Enter`).
//!
//! The FPU arithmetic that reaches RAM or a branch goes through `FpuF32` in the old operation
//! order; the VU0 macro code (the length and dot product of `Init` and `CheckSpin`, the
//! quaternion product of `PlayAnim`) goes through `VuF32` lane by lane in the old instruction
//! order. `f12` is set where the old bodies set it (the angle and quotient for `Math_Atan`, the
//! wrapped angle for the later callees, `-1.0` for `PlayAnim`, the blend `0.33` for
//! `FadeOutLayer`, the boost for `AddBoost`) and left alone otherwise; where the old bodies
//! pass a callee's float answer on (`f0` into `f12`), it is read back after the call.
//!
//! The buffers a register-level callee writes through (the sine and cosine of `Math_SinCos`)
//! are lent guest memory (`scratch::lend`) for the call; the rotation quaternion is built
//! in Rust values and stored once.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (all restored by
//! the old bodies), the scratch copies of the VU0 results the old bodies bounce through their
//! stack, the VU0 registers, accumulator and `Q` the macro code leaves behind, the FPU
//! leftovers and condition bit, the stale argument registers the old bodies leave for callees
//! that do not read them, and `v0`/`a*` of the void functions.
//!
//! Uncertain: nothing known.

use crate::abi::{arg, farg};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{
    read_board_press_control, read_handplant_control, read_uber_grind_control,
    with_board_press_control, with_handplant_control, with_uber_grind_control,
};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. --------------------------------------------------

/// `Math_Atan(x in f12)` (answers in `f0`), `Math_SinCos(&sin, &cos, angle in f12)`.
const MATH_ATAN: u32 = 0x0031_c228;
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `SSXAudioSystem_GetInstance()`, `SSXAudioSystem_PlayHandplantSfx(audio, rider)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_PLAY_HANDPLANT_SFX: u32 = 0x0029_dc48;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;

/// The handplant animation table: `[mode][type]` rows of `{anim, flip}` (8 bytes, 16 per mode)
/// and the uber grind table: rows of 0x24 bytes (four animations, the metrix word at `+0x20`).
const HANDPLANT_TABLE: u32 = 0x0045_9fc8;
const UBER_TABLE: u32 = 0x0045_a038;
const UBER_STRIDE: u32 = 0x24;
const UBER_ANIM_1: u32 = 0x4;
const UBER_ANIM_2: u32 = 0x8;
const UBER_ANIM_3: u32 = 0xc;
const UBER_METRIX_WORD: u32 = 0x20;
/// The data-segment vectors the rail spin quaternion is built from: the rotation base copied to
/// the anim's `+0x30` and the spin axis.
const ROT_BASE: u32 = 0x004f_f130;
const ROT_AXIS: u32 = 0x004f_f160;

// `.lit4` constants, as offsets from `gp`. The stick scale (1 / 31), the dead zone and the
// settle thresholds of `CheckSpin`.
const LIT_STICK_SCALE: i32 = -0x769c;
const LIT_DEAD_ZONE: i32 = -0x7698;
const LIT_SETTLE_LOW: i32 = -0x7694;
const LIT_SETTLE_HIGH: i32 = -0x7690;
const LIT_SETTLE_MIN: i32 = -0x768c;
// The arctangent's axis results and quarter turns (-pi/2, +pi/2, +pi, -pi).
const LIT_ATAN_NEG_HALF: i32 = -0x7688;
const LIT_ATAN_POS_HALF: i32 = -0x7684;
const LIT_ATAN_PLUS_PI: i32 = -0x7680;
const LIT_ATAN_MINUS_PI: i32 = -0x767c;
// The heading: pi, 1 / (2 pi) and 2 pi for the error wrap.
const LIT_PI: i32 = -0x7678;
const LIT_INV_TWO_PI: i32 = -0x7674;
const LIT_TWO_PI: i32 = -0x7670;
// The turn threshold, the lean targets of a hard turn and a soft turn (each with its own pool
// entry per sign), the tick (1 / 60), the three copies of the wrap's constants (one per case)
// and 1 / pi.
const LIT_TURN_LIMIT: i32 = -0x766c;
const LIT_LEAN_HARD_NEG: i32 = -0x7668;
const LIT_LEAN_HARD_POS: i32 = -0x7664;
const LIT_LEAN_SOFT_NEG: i32 = -0x7660;
const LIT_LEAN_SOFT_POS: i32 = -0x765c;
const LIT_TICK: i32 = -0x7658;
const LIT_WRAP_A_TWO_PI: i32 = -0x7654;
const LIT_WRAP_A_INV: i32 = -0x7650;
const LIT_WRAP_C_TWO_PI: i32 = -0x764c;
const LIT_WRAP_C_INV: i32 = -0x7648;
const LIT_WRAP_B_INV: i32 = -0x7644;
const LIT_WRAP_B_TWO_PI: i32 = -0x7640;
const LIT_INV_PI: i32 = -0x763c;
// The press window (0.15 .. 0.85) and the factor of the press speed.
const LIT_PRESS_LOW: i32 = -0x7638;
const LIT_PRESS_HIGH: i32 = -0x7634;
const LIT_PRESS_SPEED: i32 = -0x7630;
// The handplant slew rate and blend, the missed-handplant speed, the half turn.
const LIT_HANDPLANT_RATE: i32 = -0x756c;
const LIT_HANDPLANT_BLEND: i32 = -0x7568;
const LIT_HANDPLANT_MISSED: i32 = -0x7564;
const LIT_HALF_TURN: i32 = -0x7548;
// The uber grind spin angles (stance 4, 2 and the others) and its blend.
const LIT_UBER_ANGLE_4: i32 = -0x72e8;
const LIT_UBER_ANGLE_2: i32 = -0x72e4;
const LIT_UBER_ANGLE_X: i32 = -0x72e0;
const LIT_UBER_BLEND: i32 = -0x72dc;

/// The board press sub-state (`BoardPressControl`): the rider pointer (`+0x14`) is the part's
/// virtual-base pointer (`vbase`), no named field. The settle flag (`+0xc`) is `press_timer` and
/// the id (`+0x10`; nonzero for the second rider) is `is_ollie_held`.
const BP_RIDER: u32 = 0x14;
/// The handplant sub-state (`HandplantControl`): the rider pointer (`+0x14`) is the part's
/// virtual-base pointer (`vbase`).
const HP_RIDER: u32 = 0x14;
/// The uber grind sub-state (`UberGrindControl`): the rider pointer (`+8`) is the part's
/// virtual-base pointer (`vbase`).
const UG_RIDER: u32 = 0x8;

/// The hit record's spline (`+0x58`) and the spline's flags (`+0x1c`, bit 0: rail).
const HIT_SPLINE: u32 = 0x58;
const SPLINE_FLAGS: u32 = 0x1c;

/// The pad input: the stick word at `+4` (bits 0..5 the x field, bits 6..11 the y field, both
/// signed 6-bit).
const PAD_STICK: u32 = 0x4;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const ONE: FpuF32 = FpuF32(0x3f80_0000);
const MINUS_ONE_BITS: u32 = 0xbf80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn ff(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// The lean slew ends at `target`: current and target there, rate cleared.
fn set_lean(c: &mut Cpu, rider: u32, target: FpuF32) {
    with_rider(c, rider, |x| {
        x.slewed[12].rate = 0.0;
        x.slewed[12].cur = target.to_f32();
        x.slewed[12].target = target.to_f32();
    });
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A word at `gp + off`.
fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

/// A float of the `.lit4` pool at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(gp_word(c, off))
}

/// The controller's orientation position becomes the quadword at `ROT_BASE` (`lq` then `sq`).
fn set_rot_base(c: &mut Cpu, anim_ctrl: u32) {
    let q = c.bus.read128(ROT_BASE);
    let v = [0, 1, 2, 3].map(|i| f32::from_bits((q >> (32 * i)) as u32));
    with_anim(c, anim_ctrl, |a| a.orientation_offset[0] = v);
}

fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`): the cross product `a x b` in x, y, z.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The quaternion product `a * b`: x, y, z as `a.xyz * b.w + b.xyz * a.w + a x b`, w as
/// `((a.w b.w - a.x b.x) - a.y b.y) - a.z b.z` (`vmul`, `opmula`/`opmsub`, `mula`/`madda`,
/// `suba`/`msuba`/`msub`, `madd`).
fn vqmul(a: V4, b: V4) -> V4 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cr = vcross(a, b);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = a[i] * b[3];
        let acc = VuF32::madd(acc, b[i], a[3]);
        out[i] = VuF32::madd(acc, cr[i], VuF32::ONE);
    }
    let acc = p[3] - p[0];
    let acc = VuF32::msub(acc, VuF32::ONE, p[1]);
    out[3] = VuF32::msub(acc, VuF32::ONE, p[2]);
    out
}

/// The floor of `v` the way the game computes it (`cvt.w.s` truncates toward zero; one is
/// subtracted when `v` was below the truncated value).
fn floor(v: FpuF32) -> FpuF32 {
    let mut f = FpuF32::from_i32(v.to_i32());
    if v.lt(f) {
        f = f - ONE;
    }
    f
}

// --- RiderBoardPressSub_CheckSpin. -------------------------------------------------------------

/// `atan2(y, x)` as the game computes it, with `f12` where the old body leaves it (the result in
/// every case): `x == 0` gives `y` (zero) or minus/plus half pi by the sign of `y`, otherwise
/// `Math_Atan(y / x)` shifted by plus or minus pi for `x < 0`.
fn atan2(c: &mut Cpu, y: FpuF32, x: FpuF32) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    if x.eq_s(zero) {
        let r = if y.eq_s(zero) {
            y
        } else if zero.le(y) {
            lit(c, LIT_ATAN_POS_HALF)
        } else {
            lit(c, LIT_ATAN_NEG_HALF)
        };
        c.f[12] = r.0;
        return Ok(r);
    }
    c.f[12] = y.div(x).0;
    gcall(c, MATH_ATAN, NO_ARGS)?;
    let mut r = FpuF32(c.f[0]);
    if x.lt(zero) {
        r = if zero.lt(y) {
            r + lit(c, LIT_ATAN_PLUS_PI)
        } else {
            r - lit(c, LIT_ATAN_MINUS_PI)
        };
    }
    c.f[12] = r.0;
    Ok(r)
}

/// The press is not turning (stick in the dead zone, board moving against the press, or the
/// second rider): settle the slew, then keep the press going (answer 1) while the lean is
/// strictly between the settle limits, or end it (answer 0; with the settle flag raised when
/// the stick is also under the minimum).
fn settle_press(c: &mut Cpu, this: u32, stick: FpuF32) -> R<u32> {
    c.lend_whole(&[this], |c| {
        crate::ai_3::call_rider_board_press_sub_settle_slew(c, this)
    })?;
    let rider = vbase(c, this + BP_RIDER);
    let lean = ff(read_rider(c, rider, |x| x.slewed[12].cur)).abs();
    let low = lit(c, LIT_SETTLE_LOW);
    if !lean.le(low) {
        let high = lit(c, LIT_SETTLE_HIGH);
        if !high.le(lean) {
            return Ok(1);
        }
    }
    let min = lit(c, LIT_SETTLE_MIN);
    if stick.lt(min) {
        with_board_press_control(c, this, |p| p.press_timer = ONE.to_f32());
    }
    c.lend_whole(&[this], |c| {
        call_rider_board_press_sub_finish_press(c, this)
    })?;
    Ok(0)
}

/// `bool RiderBoardPressSub_CheckSpin(BoardPressSub* self, const PadIn* in)` (0x1308d8): the
/// pivot check (`cBoardPressControl_checkForPivot`). The stick (two signed 6-bit fields, scaled
/// by 1/31, the y one negated for a flipped rider) is the target direction of the press; the
/// lean (`rider + 0x280`) is slewed towards it, with a hard step to +-0.85 / +-0.15 when the
/// stick is far from the current heading (and the rider is not already in a press animation),
/// else a step of `error / 60 * 2 * speed` with the heading wrapped to one turn. A stick in the
/// dead zone, a board moving against the stick or the second rider settle instead. Answers
/// whether the press continues; when the lean leaves the 0.15 .. 0.85 window the press ends
/// (`FinishPress`), otherwise the press animation matching the lean's side and the rider's mode
/// (29/30 or 37/38) is played unless it already plays.
pub fn rider_board_press_sub_check_spin(c: &mut Cpu, this: u32, input: u32) -> R<u32> {
    let k = lit(c, LIT_STICK_SCALE);
    let word = rd32(c, input + PAD_STICK);
    let raw_a = ((word << 20) as i32) >> 26;
    let raw_b = ((word << 26) as i32) >> 26;
    let mut a = FpuF32::from_i32(raw_a) * k;
    let b = FpuF32::from_i32(raw_b) * k;
    let (abs_a, abs_b) = (a.abs(), b.abs());
    let stick = if abs_a.lt(abs_b) { abs_b } else { abs_a };

    let zero = FpuF32::ZERO;
    let dead = lit(c, LIT_DEAD_ZONE);
    let mut settle = stick.lt(dead);
    let rider = vbase(c, this + BP_RIDER);
    if !settle {
        let (velocity, direction) =
            read_rider(c, rider, |x| (lanes(x.velocity), lanes(x.ground_forward)));
        let dot = fp(vdot(velocity, direction));
        settle = dot.lt(zero) || read_board_press_control(c, this, |p| p.is_ollie_held) != 0;
    }
    if settle {
        return settle_press(c, this, stick);
    }

    // The heading of the stick.
    if read_rider(c, rider, |x| x.is_riding_fakie as u32) != 0 {
        a = -a;
    }
    let angle = atan2(c, a, b)?;

    // The error against the lean's heading, wrapped to one turn.
    let rider = vbase(c, this + BP_RIDER);
    let pi = lit(c, LIT_PI);
    let inv_two_pi = lit(c, LIT_INV_TWO_PI);
    let two_pi = lit(c, LIT_TWO_PI);
    let heading = ff(read_rider(c, rider, |x| x.slewed[12].cur)) * pi;
    let error = angle - heading;
    let turns = floor(error * inv_two_pi + HALF);
    let error = error - turns * two_pi;
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    let anim = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, anim_ctrl, 2)?;
    let special = anim.wrapping_sub(0x25) < 2 || anim == 0x1d || anim == 0x1e;

    let limit = lit(c, LIT_TURN_LIMIT);
    let rider = vbase(c, this + BP_RIDER);
    if !special && limit.le(error.abs()) {
        // Far off the heading: a hard step to one side.
        let lean = ff(read_rider(c, rider, |x| x.slewed[12].cur)).abs();
        let target = if HALF.lt(lean) {
            if zero.lt(error) {
                lit(c, LIT_LEAN_HARD_NEG)
            } else {
                lit(c, LIT_LEAN_HARD_POS)
            }
        } else if error.lt(zero) {
            lit(c, LIT_LEAN_SOFT_NEG)
        } else {
            lit(c, LIT_LEAN_SOFT_POS)
        };
        set_lean(c, rider, target);
    } else {
        // Follow the heading: a step of `error / 60 * (2 * speed)` that wraps through a turn
        // when it crosses the back of the circle.
        let tick = lit(c, LIT_TICK);
        let speed = ff(read_rider(c, rider, |x| x.time_scale));
        let step = (error * tick) * (speed + speed);
        let (x, term) = if heading.lt(zero) && zero.lt(step) {
            let two_pi = lit(c, LIT_WRAP_A_TWO_PI);
            let inv = lit(c, LIT_WRAP_A_INV);
            let x = (heading + step) - two_pi;
            c.f[12] = x.0;
            (x, floor(x * inv + HALF) * two_pi)
        } else if !zero.lt(heading) || !step.lt(zero) {
            let x = heading + step;
            c.f[12] = x.0;
            let inv = lit(c, LIT_WRAP_B_INV);
            let two_pi = lit(c, LIT_WRAP_B_TWO_PI);
            (x, floor(x * inv + HALF) * two_pi)
        } else {
            let two_pi = lit(c, LIT_WRAP_C_TWO_PI);
            let inv = lit(c, LIT_WRAP_C_INV);
            let x = (heading + step) + two_pi;
            c.f[12] = x.0;
            (x, floor(x * inv + HALF) * two_pi)
        };
        let inv_pi = lit(c, LIT_INV_PI);
        let target = (x - term) * inv_pi;
        let rider = vbase(c, this + BP_RIDER);
        set_lean(c, rider, target);
    }

    // Is the lean still in the press window?
    let rider = vbase(c, this + BP_RIDER);
    let lean = ff(read_rider(c, rider, |x| x.slewed[12].cur)).abs();
    let low = lit(c, LIT_PRESS_LOW);
    if !low.le(lean) {
        c.lend_whole(&[this], |c| {
            call_rider_board_press_sub_finish_press(c, this)
        })?;
        return Ok(0);
    }
    let high = lit(c, LIT_PRESS_HIGH);
    if !lean.le(high) {
        c.lend_whole(&[this], |c| {
            call_rider_board_press_sub_finish_press(c, this)
        })?;
        return Ok(0);
    }
    let press_speed = lit(c, LIT_PRESS_SPEED);
    let speed = ff(read_rider(c, rider, |x| x.time_scale));
    with_rider(c, rider, |x| {
        x.slewed[11].target = HALF.to_f32();
        x.slewed[11].rate = (speed * press_speed).to_f32();
    });
    let rider = vbase(c, this + BP_RIDER);
    let mode = read_rider(c, rider, |x| x.press_mode as u32);
    let side = ff(read_rider(c, rider, |x| x.slewed[12].cur));
    let wanted: u32 = match (mode == 1, zero.lt(side)) {
        (true, true) => 0x1d,
        (true, false) => 0x1e,
        (false, true) => 0x25,
        (false, false) => 0x26,
    };
    if anim == wanted {
        return Ok(1);
    }
    if !special {
        c.lend_whole(&[this], |c| {
            crate::ai_3::call_rider_board_press_sub_flip_stance(c, this)
        })?;
    }
    let rider = vbase(c, this + BP_RIDER);
    c.f[12] = MINUS_ONE_BITS;
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(
        c, anim_ctrl, wanted, 0, c.f[12],
    )?;
    Ok(1)
}

// --- RiderBoardPressSub_FinishPress. -----------------------------------------------------------

/// The press ends as a spin: the metrix is told the press mode, the rider gets a boost of what
/// it answers (read back from `f0`), animation `anim_id` plays and the press mode becomes `mode`.
fn press_spin(c: &mut Cpu, this: u32, rider: u32, anim_id: u32, mode: u32) -> R<()> {
    let flag = read_rider(c, rider, |x| x.press_mode as u32);
    let metrix = read_rider(c, rider, |x| x.metrix);
    crate::ridermetrix_3::call_set_press_spin(c, metrix, flag)?;
    let rider = vbase(c, this + BP_RIDER);
    crate::computer_3::call_rider_add_boost(c, rider, 1, c.f[0])?;
    let rider = vbase(c, this + BP_RIDER);
    c.f[12] = MINUS_ONE_BITS;
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(
        c, anim_ctrl, anim_id, 0, c.f[12],
    )?;
    let rider = vbase(c, this + BP_RIDER);
    with_rider(c, rider, |x| x.press_mode = mode as i32);
    Ok(())
}

/// The press ends as a stance flip: flip the stance, then play animation `anim_id`.
fn press_flip(c: &mut Cpu, this: u32, anim_id: u32) -> R<()> {
    c.lend_whole(&[this], |c| {
        crate::ai_3::call_rider_board_press_sub_flip_stance(c, this)
    })?;
    let rider = vbase(c, this + BP_RIDER);
    c.f[12] = MINUS_ONE_BITS;
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(
        c, anim_ctrl, anim_id, 0, c.f[12],
    )?;
    Ok(())
}

/// `void RiderBoardPressSub_FinishPress(BoardPressSub* self)` (0x131428):
/// `cBoardPressControl_blendOutOfPivot`. In the two press animations (37..38 and 29..30) the
/// press either spins (the lean at or under 0.5 for 37..38, at or over 0.5 for 29..30: pivot
/// metrics, a boost, the pivot animation and the press mode 1 / 2) or flips the stance and
/// plays the matching animation. Any other animation leaves it alone.
pub fn rider_board_press_sub_finish_press(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + BP_RIDER);
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    let anim = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, anim_ctrl, 2)?;
    if anim.wrapping_sub(0x25) < 2 {
        let rider = vbase(c, this + BP_RIDER);
        let lean = ff(read_rider(c, rider, |x| x.slewed[12].cur)).abs();
        if lean.le(HALF) {
            press_spin(c, this, rider, 0x1c, 1)?;
        } else {
            press_flip(c, this, 0x24)?;
        }
    } else if anim.wrapping_sub(0x1d) < 2 {
        let rider = vbase(c, this + BP_RIDER);
        let lean = ff(read_rider(c, rider, |x| x.slewed[12].cur)).abs();
        if HALF.le(lean) {
            press_spin(c, this, rider, 0x24, 2)?;
        } else {
            press_flip(c, this, 0x1c)?;
        }
    }
    Ok(())
}

// --- RiderHandplantSub_Enter. ------------------------------------------------------------------

/// The row `[mode][type]` of the handplant animation table.
fn handplant_row(mode: u32, ty: u32) -> u32 {
    HANDPLANT_TABLE
        .wrapping_add(ty << 3)
        .wrapping_add(mode << 4)
}

/// `void RiderHandplantSub_Enter(HandplantSub* self)` (0x1328b0): the handplant's entry. Both
/// slew slots of the rider go to a zero target at the rate 0.05, the rider's handplant mode
/// becomes 1, the handplant sound plays, the entry animation's frame rate becomes its length
/// over `self->EnterSec`, the handplant animation of this mode and type starts, and the rider's
/// animation goes back to frame rate 1.0 with the balance cleared and both layers blended out
/// at 0.33.
pub fn rider_handplant_sub_enter(c: &mut Cpu, this: u32) -> R<()> {
    let rate = lit(c, LIT_HANDPLANT_RATE);
    let blend = lit(c, LIT_HANDPLANT_BLEND);
    let rider = vbase(c, this + HP_RIDER);
    with_rider(c, rider, |x| {
        x.slewed[1].rate = rate.to_f32();
        x.slewed[1].target = 0.0;
    });
    let rider = vbase(c, this + HP_RIDER);
    with_rider(c, rider, |x| {
        x.slewed[0].rate = rate.to_f32();
        x.slewed[0].target = 0.0;
    });
    let rider = vbase(c, this + HP_RIDER);
    with_rider(c, rider, |x| x.handplant_mode = 1);

    // The sound (the audio system answers its instance; `a0` still holds the mode, 1).
    let audio = gcall(c, AUDIO_GET_INSTANCE, [1])?;
    let rider = vbase(c, this + HP_RIDER);
    gcall(c, AUDIO_PLAY_HANDPLANT_SFX, [audio, rider])?;

    // The entry animation's length over the entry time sets its frame rate.
    let rider = vbase(c, this + HP_RIDER);
    let ty = read_handplant_control(c, this, |h| h.handplant_type) as u32;
    let mode = read_rider(c, rider, |x| x.handplant_mode as u32);
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    let id = rd32(c, handplant_row(mode, ty));
    ssx3_game_animation::rideranimbase::call_anim_controller_get_current_anim_length(
        c, anim_ctrl, id,
    )?;
    let enter_sec = ff(read_handplant_control(c, this, |h| h.enter_sec));
    let rider = vbase(c, this + HP_RIDER);
    let frame_rate = FpuF32(c.f[0]).div(enter_sec);
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    with_anim(c, anim_ctrl, |a| a.frame_rate_factor = frame_rate.to_f32());

    // The handplant animation for this mode and type.
    let rider = vbase(c, this + HP_RIDER);
    let ty = read_handplant_control(c, this, |h| h.handplant_type) as u32;
    let mode = read_rider(c, rider, |x| x.handplant_mode as u32);
    c.peek_at(&[this], |c| {
        call_rider_handplant_sub_play_anim(c, this, mode, ty)
    })?;

    // Back to the rest: frame rate 1.0, balance 0, both layers blended out.
    let rider = vbase(c, this + HP_RIDER);
    c.f[12] = blend.0;
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    with_anim(c, anim_ctrl, |a| a.frame_rate_factor = ONE.to_f32());
    with_handplant_control(c, this, |h| h.cur_balance = 0.0);
    let rider = vbase(c, this + HP_RIDER);
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_layers::call_anim_fade_out_layer(c, anim_ctrl, 1, c.f[12])?;
    let rider = vbase(c, this + HP_RIDER);
    c.f[12] = blend.0;
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_layers::call_anim_fade_out_layer(c, anim_ctrl, 0, c.f[12])?;
    Ok(())
}

// --- RiderHandplantSub_Init. -------------------------------------------------------------------

/// `void RiderHandplantSub_Init(HandplantSub* self, tIntersectInfo* hit, int flag, float enter)`
/// (0x1329b0; `enter` is passed in `f12`): store the entry time and the handplant type (`flag`
/// nonzero: 1), flag a missed handplant when the rider's velocity length (VU0 `vsqrt`) is over
/// the 2222.2 limit, and flag a rail when the hit's spline has its rail bit (1) set.
pub fn rider_handplant_control_init(c: &mut Cpu, this: u32, hit: u32, flag: u32, enter: u32) {
    with_handplant_control(c, this, |h| {
        h.enter_sec = f32::from_bits(enter);
        h.handplant_type = (flag != 0) as i32;
    });
    let rider = vbase(c, this + HP_RIDER);
    let limit = lit(c, LIT_HANDPLANT_MISSED);
    let velocity = lanes(read_rider(c, rider, |x| x.velocity));
    let length = fp(VuF32::sqrt(vdot(velocity, velocity)));
    let missed = limit.lt(length) as i32;
    with_handplant_control(c, this, |h| h.is_missed_handplant = missed);
    let spline = rd32(c, hit + HIT_SPLINE);
    let rail = spline != 0 && (rd32(c, spline + SPLINE_FLAGS) & 1) != 0;
    with_handplant_control(c, this, |h| h.is_rail_spline = rail as i32);
}

// --- RiderHandplantSub_PlayAnim. ---------------------------------------------------------------

/// `void RiderHandplantSub_PlayAnim(HandplantSub* self, int mode, int type)` (0x132fb8): play
/// the handplant animation of the table row `[mode][type]` on the rider. A row with the flip
/// flag first turns the rider's orientation by the quaternion `(flip vector, 0)` (VU0 quaternion
/// product with the rider's orientation, stored back), rebuilds the world matrix and rotates the
/// animation roots by half a turn; the animation then plays with blend -1.0.
pub fn rider_handplant_sub_play_anim(c: &mut Cpu, this: u32, mode: u32, ty: u32) -> R<()> {
    let row = handplant_row(mode, ty);
    if rd32(c, row + 4) != 0 {
        let rider = vbase(c, this + HP_RIDER);
        let flip = lanes(read_rider(c, rider, |x| x.matrix[2]));
        let turn = [flip[0], flip[1], flip[2], VuF32::ZERO];
        let orientation = lanes(read_rider(c, rider, |x| x.rotation));
        let rotated = vqmul(turn, orientation);
        let rider = vbase(c, this + HP_RIDER);
        with_rider(c, rider, |x| x.rotation = floats(rotated));
        let rider = vbase(c, this + HP_RIDER);
        crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;
        let rider = vbase(c, this + HP_RIDER);
        c.f[12] = gp_word(c, LIT_HALF_TURN);
        let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
        ssx3_game_animation::root_rotation::call_rotate_roots(c, anim_ctrl, c.f[12])?;
    }
    let rider = vbase(c, this + HP_RIDER);
    let id = rd32(c, row);
    c.f[12] = MINUS_ONE_BITS;
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim_ctrl, id, 0, c.f[12])?;
    Ok(())
}

// --- RiderUberGrindSub_Enter. ------------------------------------------------------------------

/// Build the entry rotation in the animation controller: the sine and cosine of the angle in
/// `f12` (`Math_SinCos` writes them through pointers into lent guest memory), and the quaternion
/// `(sin * axis, cos)` at the controller's `+0x40`. Leaves `f12 = -1.0` for `PlayAnim`.
fn uber_rotation(c: &mut Cpu, anim_ctrl: u32) -> R<()> {
    let (sin, cos) = ssx3_game_base::scratch::lend(c, 8, |c, out| -> R<(FpuF32, FpuF32)> {
        gcall(c, MATH_SIN_COS, [out, out + 4])?;
        Ok((rdf(c, out), rdf(c, out + 4)))
    })?;
    let ax = rdf(c, ROT_AXIS);
    let ay = rdf(c, ROT_AXIS + 4);
    let az = rdf(c, ROT_AXIS + 8);
    c.f[12] = MINUS_ONE_BITS;
    let quat = [
        VuF32((sin * ax).0),
        VuF32((sin * ay).0),
        VuF32((sin * az).0),
        VuF32(cos.0),
    ];
    let quat = floats(quat);
    with_anim(c, anim_ctrl, |a| a.orientation_offset[1] = quat);
    Ok(())
}

/// Play the animation at `entry + off` of the uber grind table on the sub-state's rider.
fn uber_play(c: &mut Cpu, this: u32, entry: u32, off: u32) -> R<()> {
    let rider = vbase(c, this + UG_RIDER);
    let id = rd32(c, entry + off);
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim_ctrl, id, 0, c.f[12])?;
    Ok(())
}

/// `void RiderUberGrindSub_Enter(UberGrindSub* self)` (0x136268): start the uber grind. The
/// rider's rail stance picks the entry animation of the row `self->index` of the uber table: 4
/// plays the first (after copying the rotation base and building the quarter-turn quaternion),
/// 3 the second, 2 the third (clearing the fakie flag and the flip word, with the same
/// rotation) and anything else the fourth (with the rotation). Then the metrix starts the grind
/// (its answer is the rider's boost), the stance becomes 3, the timer is cleared, the stance
/// hook runs and both animation layers blend out at 0.33.
pub fn rider_uber_grind_sub_enter(c: &mut Cpu, this: u32) -> R<()> {
    let index = read_uber_grind_control(c, this, |u| u.current_grind) as u32;
    let rider = vbase(c, this + UG_RIDER);
    let entry = UBER_TABLE.wrapping_add(index.wrapping_mul(UBER_STRIDE));
    match read_rider(c, rider, |x| x.railslide_mode as u32) {
        4 => {
            let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
            c.f[12] = gp_word(c, LIT_UBER_ANGLE_4);
            set_rot_base(c, anim_ctrl);
            uber_rotation(c, anim_ctrl)?;
            uber_play(c, this, entry, 0)?;
        }
        3 => {
            let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
            let id = rd32(c, entry + UBER_ANIM_1);
            ssx3_game_animation::anim_play::call_anim_controller_play_anim(
                c,
                anim_ctrl,
                id,
                0,
                MINUS_ONE_BITS,
            )?;
        }
        2 => {
            with_rider(c, rider, |x| x.is_riding_fakie = 0);
            c.f[12] = gp_word(c, LIT_UBER_ANGLE_2);
            let rider = vbase(c, this + UG_RIDER);
            let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
            with_anim(c, anim_ctrl, |a| a.is_flipped = 0);
            let rider = vbase(c, this + UG_RIDER);
            let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
            set_rot_base(c, anim_ctrl);
            uber_rotation(c, anim_ctrl)?;
            uber_play(c, this, entry, UBER_ANIM_2)?;
        }
        _ => {
            let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
            c.f[12] = gp_word(c, LIT_UBER_ANGLE_X);
            set_rot_base(c, anim_ctrl);
            uber_rotation(c, anim_ctrl)?;
            uber_play(c, this, entry, UBER_ANIM_3)?;
        }
    }

    // The metrix starts the grind and answers the boost.
    let rider = vbase(c, this + UG_RIDER);
    let word = rd32(c, entry + UBER_METRIX_WORD);
    let stance = read_rider(c, rider, |x| x.railslide_mode as u32);
    let blend = lit(c, LIT_UBER_BLEND);
    let metrix = read_rider(c, rider, |x| x.metrix);
    crate::ridermetrix_6::call_start_uber_grind(c, metrix, word, stance)?;
    let rider = vbase(c, this + UG_RIDER);
    crate::computer_3::call_rider_add_boost(c, rider, 1, c.f[0])?;
    let rider = vbase(c, this + UG_RIDER);
    with_rider(c, rider, |x| x.railslide_mode = 3);
    with_uber_grind_control(c, this, |u| u.grind_state = 0);
    let rider = vbase(c, this + UG_RIDER);
    crate::rider_5::call_rider_empty_stance_hook(c, rider)?;
    let rider = vbase(c, this + UG_RIDER);
    c.f[12] = blend.0;
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_layers::call_anim_fade_out_layer(c, anim_ctrl, 1, c.f[12])?;
    let rider = vbase(c, this + UG_RIDER);
    c.f[12] = blend.0;
    let anim_ctrl = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_layers::call_anim_fade_out_layer(c, anim_ctrl, 0, c.f[12])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls and has no result: put the caller's return address back
/// (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_board_press_sub_check_spin(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_check_spin)
}

fn e_rider_board_press_sub_check_spin(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_board_press_sub_check_spin(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_board_press_sub_finish_press(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_finish_press)
}

fn e_rider_board_press_sub_finish_press(c: &mut Cpu, a: &Args) -> Done {
    rider_board_press_sub_finish_press(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_handplant_sub_enter(c: &mut Cpu) {
    adapt(c, e_rider_handplant_sub_enter)
}

fn e_rider_handplant_sub_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_handplant_sub_enter(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_handplant_sub_play_anim(c: &mut Cpu) {
    adapt(c, e_rider_handplant_sub_play_anim)
}

fn e_rider_handplant_sub_play_anim(c: &mut Cpu, a: &Args) -> Done {
    rider_handplant_sub_play_anim(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_rider_uber_grind_sub_enter(c: &mut Cpu) {
    adapt(c, e_rider_uber_grind_sub_enter)
}

fn e_rider_uber_grind_sub_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_uber_grind_sub_enter(c, a.w(0))?;
    Ok(Out::VOID)
}

/// `Init` is a leaf with the entry time in `f12`.
fn a_rider_handplant_control_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, hit, flag) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let enter = farg(c, 0).0;
    rider_handplant_control_init(c, this, hit, flag, enter);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

/// The replacements of this unit: (address, adapter, name).
/// RiderBoardPressSub_FinishPress called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_board_press_sub_finish_press(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00131428;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_board_press_sub_finish_press)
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
        let ra = c.g[RA][0];
        let r = rider_board_press_sub_finish_press(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderHandplantSub_PlayAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_handplant_sub_play_anim(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00132fb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_handplant_sub_play_anim)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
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
        let r = rider_handplant_sub_play_anim(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderHandplantSub_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_handplant_control_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001329b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_handplant_control_init)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (this, hit, flag) = (x0, x1, x2);
        let enter = ssx3_game_base::ps2f::FpuF32(f0).0;
        rider_handplant_control_init(c, this, hit, flag, enter);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_08d8,
        a_rider_board_press_sub_check_spin,
        "RiderBoardPressSub_CheckSpin",
    ),
    (
        0x0013_1428,
        a_rider_board_press_sub_finish_press,
        "RiderBoardPressSub_FinishPress",
    ),
    (
        0x0013_28b0,
        a_rider_handplant_sub_enter,
        "RiderHandplantSub_Enter",
    ),
    (
        0x0013_29b0,
        a_rider_handplant_control_init,
        "RiderHandplantSub_Init",
    ),
    (
        0x0013_2fb8,
        a_rider_handplant_sub_play_anim,
        "RiderHandplantSub_PlayAnim",
    ),
    (
        0x0013_6268,
        a_rider_uber_grind_sub_enter,
        "RiderUberGrindSub_Enter",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::difftest::Portable as _;

    /// Raw offsets of the sub-state fields the fixtures write.
    const BP_ID: u32 = 0x10;
    const HP_ENTER_SEC: u32 = 0x0;
    const HP_TYPE: u32 = 0x10;
    const UG_INDEX: u32 = 0x4;

    /// Raw offsets of the rider fields the fixtures write.
    const R_ORIENTATION: u32 = 0x120;
    const R_FLIP_VECTOR: u32 = 0x1c0;
    const R_VELOCITY: u32 = 0x1e0;
    const R_LEAN: u32 = 0x280;
    const R_SPEED: u32 = 0x300;
    const R_STANCE: u32 = 0x328;
    const R_PRESS_MODE: u32 = 0x330;
    const R_DIRECTION: u32 = 0x3a0;
    const R_ANIM: u32 = 0x784;
    const R_METRIX: u32 = 0x790;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{
        DATA, Rng, elf_image, fill, maybe_stale, put_equal_floats, put_floats, put_vec,
    };
    use ssx3_game_base::vbase::VbPtr;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6180;
    const MAGIC: u32 = 0x5e07_0018;
    /// The call counter, the script of answers the scripted callees read, and where the
    /// wrappers store `v0` for the oracle.
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    const RESULT: u32 = DATA + 0x10ff0;
    /// Fixture data.
    const SELF: u32 = DATA + 0x20000;
    const RIDER: u32 = DATA + 0x21000;
    const ANIM: u32 = DATA + 0x23000;
    const PAD: u32 = DATA + 0x26000;
    const METRIX: u32 = DATA + 0x26100;
    const HIT: u32 = DATA + 0x26200;
    const SPLINE: u32 = DATA + 0x26300;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    /// A signed 6-bit stick field (zero, one, small, any).
    fn stick_field(r: &mut Rng) -> u32 {
        match r.next_u32() % 6 {
            0 => 0,
            1 => 1,
            2 => (r.next_u32() % 4).wrapping_sub(2) & 0x3f,
            _ => r.next_u32() & 0x3f,
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The next word of the 16-entry script.
    fn scripted(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        c.bus.read32(SCRIPT + 4 * (n % 16))
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_settle s00 OVERRIDE_001313A8 f_001313a8__generated |_| 0;
        fake_finish_press s00 OVERRIDE_00131428 f_00131428__generated |_| 0;
        fake_flip_stance s00 OVERRIDE_0012FEC8 f_0012fec8__generated |_| 0;
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            // The host arctangent of f12, in f0.
            c.f[0] = f32::from_bits(c.f[12]).patan().to_bits();
            0
        };
        fake_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            // Write the sine and cosine through the pointers, from the angle.
            let (s, k) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let angle = c.f[12];
            c.bus.write32(s, angle ^ 0x0012_3456);
            c.bus.write32(k, angle.wrapping_add(0x0100_0000));
            0
        };
        fake_anim_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| scripted(c);
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated |_| 0;
        fake_anim_length s10 OVERRIDE_00312790 f_00312790__generated |c| {
            c.f[0] = 0x3f00_0000 | (((c.g[A1][0] as u32) & 0xffff) << 4);
            0
        };
        fake_fade_out s10 OVERRIDE_00311E88 f_00311e88__generated |_| 0;
        fake_rotate_roots s10 OVERRIDE_00311B48 f_00311b48__generated |_| 0;
        fake_set_press_spin s00 OVERRIDE_00119AD8 f_00119ad8__generated |c| {
            c.f[0] = 0x3e00_0000 ^ ((c.g[A1][0] as u32) << 12);
            0
        };
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated |_| 0;
        fake_start_uber_grind s00 OVERRIDE_00119938 f_00119938__generated |c| {
            c.f[0] = 0x3e80_0000 ^ ((c.g[A1][0] as u32) << 8) ^ ((c.g[A2][0] as u32) << 14);
            0
        };
        fake_stance_hook s00 OVERRIDE_00116930 f_00116930__generated |_| 0;
        fake_build_world_matrix s00 OVERRIDE_0011E098 f_0011e098__generated |_| 0;
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated |_| 0x0080_1230;
        fake_handplant_sfx s08 OVERRIDE_0029DC48 f_0029dc48__generated |_| 0;
        fake_handplant_play s01 OVERRIDE_00132FB8 f_00132fb8__generated |_| 0;
    }

    /// A scrambled machine at `entry`, the fakes armed, the image loaded (the `.lit4` pool, the
    /// data-segment vectors and the animation tables), the stack window zeroed, the script
    /// counter reset, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0018 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                elf_image(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Wrappers that store `v0` for the oracle (the old body leaves its answer there).
    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    /// The sub-state and the rider with random contents, the animation controller and metrix
    /// pointers set.
    fn rider_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SELF, 8);
        fill(c, r, RIDER, 0x230);
        fill(c, r, ANIM, 0x40);
        put32(c, RIDER + R_ANIM, ANIM);
        put32(c, RIDER + R_METRIX, METRIX);
    }

    wrapped!(typed_check_spin, a_rider_board_press_sub_check_spin);

    // Branches: the stick under the dead zone, the board moving against the press (negative
    // dot product) or the second rider (id nonzero), each settling (the lean at or under 0.2 or
    // at or over 0.8, with the stick under or over the minimum, finishing the press; or in
    // between, answering 1); the flipped rider; both stick fields zero, x zero with y of either
    // sign, x negative with y positive or not, x positive (the atan2 shapes); the animation
    // one of the special four or not; the hard step (lean over or under 0.5, error positive or
    // not) and the smooth step in all three wrap cases (heading negative with a positive step,
    // heading positive with a negative step, the others); the lean out of the 0.15 .. 0.85
    // window (finish) or inside it (mode 1 or not, lean positive or not, the animation already
    // the wanted one or not, special or not: flip the stance).
    #[test]
    fn rider_board_press_sub_check_spin_boundary() {
        run(typed_check_spin, 0x0013_08d8, &|c, r, seed| {
            rider_fixture(c, r);
            let lits = [
                (LIT_STICK_SCALE, 1.0 / 31.0),
                (LIT_DEAD_ZONE, 0.1),
                (LIT_SETTLE_LOW, 0.2),
                (LIT_SETTLE_HIGH, 0.8),
                (LIT_SETTLE_MIN, 0.1),
                (LIT_ATAN_NEG_HALF, -std::f32::consts::FRAC_PI_2),
                (LIT_ATAN_POS_HALF, std::f32::consts::FRAC_PI_2),
                (LIT_ATAN_PLUS_PI, std::f32::consts::PI),
                (LIT_ATAN_MINUS_PI, std::f32::consts::PI),
                (LIT_PI, std::f32::consts::PI),
                (LIT_INV_TWO_PI, 1.0 / std::f32::consts::TAU),
                (LIT_TWO_PI, std::f32::consts::TAU),
                (LIT_TURN_LIMIT, 0.47),
                (LIT_LEAN_HARD_NEG, -0.85),
                (LIT_LEAN_HARD_POS, 0.85),
                (LIT_LEAN_SOFT_NEG, -0.15),
                (LIT_LEAN_SOFT_POS, 0.15),
                (LIT_TICK, 1.0 / 60.0),
                (LIT_WRAP_A_TWO_PI, std::f32::consts::TAU),
                (LIT_WRAP_A_INV, 1.0 / std::f32::consts::TAU),
                (LIT_WRAP_C_TWO_PI, std::f32::consts::TAU),
                (LIT_WRAP_C_INV, 1.0 / std::f32::consts::TAU),
                (LIT_WRAP_B_TWO_PI, std::f32::consts::TAU),
                (LIT_WRAP_B_INV, 1.0 / std::f32::consts::TAU),
                (LIT_INV_PI, std::f32::consts::FRAC_1_PI),
                (LIT_PRESS_LOW, 0.15),
                (LIT_PRESS_HIGH, 0.85),
                (LIT_PRESS_SPEED, 1.0 / 60.0),
            ];
            let lits = lits.map(|(off, v)| (GP_BASE.wrapping_add_signed(off), v));
            // The hard step takes the lean to an end of the press window: exactly, as in the
            // game, in half of the seeds.
            if seed.is_multiple_of(2) {
                put_floats(c, &lits);
            } else {
                put_equal_floats(c, &lits);
            }
            put32(c, SELF + BP_RIDER, RIDER);
            let id = pick(r, &[0, 0, 0, 0, 1, 7]);
            put32(c, SELF + BP_ID, id);
            // The stick: the y field (bits 6..11) and the x field (bits 0..5).
            let y = stick_field(r);
            let x = stick_field(r);
            let word = (r.next_u32() & !0xfff) | (y << 6) | x;
            put32(c, PAD + PAD_STICK, word);
            // The velocity and the board direction: the sign of their dot product varies.
            let signs = [1.0f32, -1.0, 2.0, 0.5, 0.0, -3.0];
            for off in [R_VELOCITY, R_DIRECTION] {
                let v: [u32; 4] = std::array::from_fn(|_| fpick(r, &signs));
                put_vec(c, RIDER + off, v);
            }
            let lean = fpick(
                r,
                &[
                    0.0, 0.1, 0.18, 0.2, 0.21, 0.5, 0.6, 0.79, 0.8, 0.81, 0.9, -0.1, -0.3, -0.5,
                    -0.6, -0.85, -0.9, 0.15, 0.84, 0.86, -0.2,
                ],
            );
            put32(c, RIDER + R_LEAN, lean);
            let speed = fpick(r, &[0.0, 10.0, 30.0, 80.0, 200.0, -50.0, 1000.0]);
            put32(c, RIDER + R_SPEED, speed);
            let mode = pick(r, &[1, 1, 0, 2, 3]);
            put32(c, RIDER + R_PRESS_MODE, mode);
            // The script: the animation id of layer 2.
            let anim = pick(
                r,
                &[
                    0x25,
                    0x26,
                    0x1d,
                    0x1e,
                    0,
                    5,
                    0x24,
                    0x27,
                    0x1c,
                    0x1f,
                    0x1d,
                    0x1e,
                    0x25,
                    0x26,
                    u32::MAX,
                ],
            );
            put32(c, SCRIPT, anim);
            args(c, &[SELF, PAD]);
            // Half the seeds: the part's virtual-base pointer is a live typed word.
            maybe_stale::<VbPtr>(c, r, SELF + BP_RIDER);
        });
    }

    // Branches: the animation 37..38 (the lean at or under 0.5: spin with mode 1; over: flip),
    // 29..30 (the lean at or over 0.5: spin with mode 2; under: flip) and any other (nothing).
    #[test]
    fn rider_board_press_sub_finish_press_boundary() {
        run(
            a_rider_board_press_sub_finish_press,
            0x0013_1428,
            &|c, r, _seed| {
                rider_fixture(c, r);
                put32(c, SELF + BP_RIDER, RIDER);
                let lean = fpick(r, &[0.0, 0.3, 0.5, 0.7, -0.6, -0.5, -0.2, 0.9, 0.49, 0.51]);
                put32(c, RIDER + R_LEAN, lean);
                let anim = pick(
                    r,
                    &[
                        0x25,
                        0x26,
                        0x1d,
                        0x1e,
                        0x25,
                        0x26,
                        0x1d,
                        0x1e,
                        0,
                        7,
                        0x24,
                        0x27,
                        u32::MAX,
                    ],
                );
                put32(c, SCRIPT, anim);
                args(c, &[SELF]);
                // Half the seeds: the part's virtual-base pointer is a live typed word.
                maybe_stale::<VbPtr>(c, r, SELF + BP_RIDER);
            },
        );
    }

    // Branches: the entry time zero (the quotient saturates), small, large, negative and edge
    // cases; the three types of the mode 1 row.
    #[test]
    fn rider_handplant_sub_enter_boundary() {
        run(a_rider_handplant_sub_enter, 0x0013_28b0, &|c, r, _seed| {
            rider_fixture(c, r);
            put32(c, SELF + HP_RIDER, RIDER);
            let enter = fpick(r, &[0.0, 0.5, 1.0, 2.0, 3.5, -1.0, 0.01]);
            put32(c, SELF + HP_ENTER_SEC, enter);
            let ty = pick(r, &[0, 1, 2]);
            put32(c, SELF + HP_TYPE, ty);
            for t in 0..3u32 {
                let anim = r.next_u32() % 64;
                put32(c, handplant_row(1, t), anim);
                let flip = r.next_u32() % 2;
                put32(c, handplant_row(1, t) + 4, flip);
            }
            args(c, &[SELF]);
            // Half the seeds: the part's virtual-base pointer is a live typed word.
            maybe_stale::<VbPtr>(c, r, SELF + HP_RIDER);
        });
    }

    // Leaf (the VU0 length and the flag words): the velocity length under, at and over the
    // 2222.2 limit (also with the other lanes set), the flag zero and nonzero, no spline, a
    // spline with the rail bit set and clear (the other bits random).
    #[test]
    fn rider_handplant_control_init_boundary() {
        run(
            a_rider_handplant_control_init,
            0x0013_29b0,
            &|c, r, _seed| {
                fill(c, r, SELF, 8);
                put32(c, SELF + HP_RIDER, RIDER);
                put32(
                    c,
                    GP_BASE.wrapping_add(LIT_HANDPLANT_MISSED as u32),
                    2222.2222f32.to_bits(),
                );
                let speed = fpick(
                    r,
                    &[
                        0.0, 100.0, 1500.0, 2222.0, 2222.2222, 2223.0, 3000.0, -3000.0,
                    ],
                );
                let v: [u32; 4] = [
                    speed,
                    pick(r, &[0, speed, 100.0f32.to_bits()]),
                    pick(r, &[0, speed]),
                    pick(r, &[0, 0, speed]),
                ];
                put_vec(c, RIDER + R_VELOCITY, v);
                fill(c, r, HIT, 0x20);
                let spline = pick(r, &[0, SPLINE, SPLINE, SPLINE]);
                put32(c, HIT + HIT_SPLINE, spline);
                let flags = r.next_u32();
                put32(c, SPLINE + SPLINE_FLAGS, flags);
                let flag = pick(r, &[0, 1, 5, u32::MAX]);
                c.f[12] = r.edge_f32();
                args(c, &[SELF, HIT, flag]);
                // Half the seeds: the part's virtual-base pointer is a live typed word.
                maybe_stale::<VbPtr>(c, r, SELF + HP_RIDER);
            },
        );
    }

    // Branches: every mode (0..3) and type (0..1) row, with the flip flag clear and set (the
    // quaternion product with random orientations and flip vectors).
    #[test]
    fn rider_handplant_sub_play_anim_boundary() {
        run(
            a_rider_handplant_sub_play_anim,
            0x0013_2fb8,
            &|c, r, _seed| {
                rider_fixture(c, r);
                put32(c, SELF + HP_RIDER, RIDER);
                let mode = pick(r, &[0, 1, 2, 3]);
                let ty = pick(r, &[0, 1]);
                let row = handplant_row(mode, ty);
                let anim = r.next_u32() % 64;
                put32(c, row, anim);
                let flip = pick(r, &[0, 1, 0x1234]);
                put32(c, row + 4, flip);
                let signs = [1.0f32, -1.0, 0.5, -0.25, 0.0, 2.0, 0.3];
                for off in [R_FLIP_VECTOR, R_ORIENTATION] {
                    let v: [u32; 4] = std::array::from_fn(|_| fpick(r, &signs));
                    put_vec(c, RIDER + off, v);
                }
                args(c, &[SELF, mode, ty]);
                // Half the seeds: the part's virtual-base pointer is a live typed word.
                maybe_stale::<VbPtr>(c, r, SELF + HP_RIDER);
            },
        );
    }

    // Branches: the stance 4, 3, 2 and the others (0, 1, 5, negative), the table row (index
    // 0..3 and a distant one) random, the rotation vectors random and the spin angles of the
    // image.
    #[test]
    fn rider_uber_grind_sub_enter_boundary() {
        run(a_rider_uber_grind_sub_enter, 0x0013_6268, &|c, r, _seed| {
            rider_fixture(c, r);
            put32(c, SELF + UG_RIDER, RIDER);
            let index = pick(r, &[0, 1, 2, 3, 5]);
            put32(c, SELF + UG_INDEX, index);
            let stance = pick(r, &[4, 3, 2, 0, 1, 5, u32::MAX, 4, 3, 2]);
            put32(c, RIDER + R_STANCE, stance);
            for i in 0..9u32 {
                let v = r.next_u32() % 64;
                put32(c, UBER_TABLE + UBER_STRIDE * index + 4 * i, v);
            }
            let base: [u32; 4] = std::array::from_fn(|_| r.next_u32());
            put_vec(c, ROT_BASE, base);
            for (i, v) in [0.25f32, -1.0, 0.75].into_iter().enumerate() {
                put32(c, ROT_AXIS + 4 * i as u32, v.to_bits());
            }
            args(c, &[SELF]);
            // Half the seeds: the part's virtual-base pointer is a live typed word.
            maybe_stale::<VbPtr>(c, r, SELF + UG_RIDER);
        });
    }
}
