//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-7`): the input handlers of the prewind sub-state
//! (`RiderPrewindSub_HandleInput`, 0x12e9b8) and the cruise sub-state
//! (`RiderCruiseSub_HandleInput`, 0x131620).
//!
//! The sub-state object (`+0`: its rider) and the pad record (`+0`: buttons, `+4`: sticks)
//! stay in guest RAM where the register-level code reads them, through the named offsets below;
//! the rider is read and changed through the typed `Rider`. Everything the handlers call (the rider's state checks and slew setters, the animation
//! controller, `Math_SinCos`, `AIrand`) is register-level code: `gcall`s by address, so the call
//! logs match the old bodies'.
//!
//! The old bodies keep four floats in callee-saved FPRs (`f20`..`f23`); here they are Rust
//! values (`FpuF32`, PS2 rules: the stick fields are `cvt.s.w` of the sign-extended bit fields
//! times the `.lit4` scale, the clamps are `min.s` behind a `c.le.s`). The float argument
//! registers (`f12`, `f13`) are written wherever the old bodies write them: the oracle compares
//! them at every call, and the register-level callees read them.
//!
//! The cruise handler's two VU0 macro sequences (the dot product of the velocity with the rider's
//! axis quad, and the velocity's length through `SQRT`) are done lane by lane with `VuF32`, in
//! the old operation order (`MUL`, `ADDA`, `MADDA`, `MADD` with `vf0.w`).
//!
//! Not reproduced on purpose: cycle charges, the stack frames and register saves (0x80 bytes
//! and 0x60 bytes), the stale `a1`..`a3` the old bodies leave for callees that do not read them
//! (the first call gets `a1 = pad`, the board-press call the previous callee's, ...), the
//! scratch quadword the old prewind body assembles on its stack (the typed body stores its
//! words straight into the animation controller), the VU0 registers and Q after the sequences,
//! and the garbage left in the FPRs `f0`..`f5` and the GPRs.
//!
//! Uncertain: the callees' argument counts are taken from the C++ reference (the peak3 fork) and
//! the disassembly; `AIrand` (0x317810) is called with no arguments.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{read_rider, with_rider};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Rider_TryEnterFinishLine(rider)`, `Rider_CheckResetPath(rider, pressed, 0)`,
/// `Rider_TryStartRailslide(rider)`.
const TRY_ENTER_FINISH_LINE: u32 = 0x0011_6378;
const CHECK_RESET_PATH: u32 = 0x0011_6120;
const TRY_START_RAILSLIDE: u32 = 0x0010_6848;
/// `Input_QuantizeStickDirection(rider, &slew5.value, &slew0.value, f12, f13)`.
const QUANTIZE_STICK_DIRECTION: u32 = 0x0011_58b8;
/// `Rider_GetMainState(rider)`, `Rider_SetMainState(rider, state)`,
/// `Rider_SetSubState(rider, state)`.
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
const RIDER_SET_MAIN_STATE: u32 = 0x0011_fe78;
const RIDER_SET_SUB_STATE: u32 = 0x0011_fec8;
/// `Rider_LaunchIntoAir(rider, speed in f12)`, `Rider_EmptyStanceHook(rider)`.
const RIDER_LAUNCH_INTO_AIR: u32 = 0x0011_4298;
const RIDER_EMPTY_STANCE_HOOK: u32 = 0x0011_6930;
/// `SSXAudioSystem_PlayTakeoffSound(audio, rider)`.
const PLAY_TAKEOFF_SOUND: u32 = 0x0029_4170;
/// `Rider_SetSlew0Target(rider, f12)`, `Rider_SetSlew5Target(rider, f12)`,
/// `Rider_SetSlew3And4Targets(rider, f12, f13)`.
const RIDER_SET_SLEW0_TARGET: u32 = 0x0011_3e80;
const RIDER_SET_SLEW5_TARGET: u32 = 0x0011_3f38;
const RIDER_SET_SLEW3_AND4_TARGETS: u32 = 0x0011_3f88;
/// `Rider_HandleBoostInput(rider, boost, trick)`.
const RIDER_HANDLE_BOOST_INPUT: u32 = 0x0011_4130;
/// `Rider_TurnAroundIfBackward(rider)`.
const RIDER_TURN_AROUND_IF_BACKWARD: u32 = 0x0011_4cc0;
/// `RiderPrewindSub_PlayDirectionalAnim(sub, table)`.
const PREWIND_PLAY_DIRECTIONAL_ANIM: u32 = 0x0012_ee30;
/// The animation controller: `GetLayerAnimEntry(ctrl, layer)`, `GetLayerAnimId(ctrl, layer)`,
/// `PlayAnim(ctrl, anim, flags, blend in f12)`.
const ANIM_GET_LAYER_ANIM_ENTRY: u32 = 0x0031_1ae8;
const ANIM_GET_LAYER_ANIM_ID: u32 = 0x0031_2aa0;
const ANIM_PLAY_ANIM: u32 = 0x0031_28e8;
/// `Math_SinCos(angle in f12, float* sin, float* cos)`.
const MATH_SIN_COS: u32 = 0x0031_be50;
/// The cruise handler's callees: `RiderCruiseSub_CheckAirborne(sub)`,
/// `Rider_TryStartHandplant(rider, high)`, `Rider_TryEnterPrewind(rider, a, b)`,
/// `Rider_TryEnterBoardPress(rider, f12)`, `Rider_UpdateTweakLayerAnim(rider, a, b)`,
/// `Rider_UpdateTimedEventAnim(rider)`, `Rider_UpdateIdleLookAnim(rider)`, `AIrand()`.
const CRUISE_CHECK_AIRBORNE: u32 = 0x0013_1cc0;
const RIDER_TRY_START_HANDPLANT: u32 = 0x0010_7578;
const RIDER_TRY_ENTER_PREWIND: u32 = 0x0011_62c8;
const RIDER_TRY_ENTER_BOARD_PRESS: u32 = 0x0011_61d0;
const RIDER_UPDATE_TWEAK_LAYER_ANIM: u32 = 0x0011_63b0;
const RIDER_UPDATE_TIMED_EVENT_ANIM: u32 = 0x0011_5b58;
const RIDER_UPDATE_IDLE_LOOK_ANIM: u32 = 0x0011_5d48;
const AI_RAND: u32 = 0x0031_7810;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The audio system pointer (`gp + 0x410`).
const GP_AUDIO: u32 = 0x410;
/// The animation tables the prewind handler hands to `PlayDirectionalAnim` (release, steering).
const ANIM_TABLE_RELEASE: u32 = 0x0043_d840;
const ANIM_TABLE_STEER: u32 = 0x0043_d788;
/// The constant quads the release path copies and scales: the identity rotation copied to the
/// animation controller's `+0x30`, and the yaw axis the sine scales into its `+0x40`.
const ANIM_IDENTITY: u32 = 0x004f_f130;
const YAW_AXIS: u32 = 0x004f_f160;

/// The sub-state object: its rider. The pad record: the buttons (bit 12 reset, 13 prewind or
/// handplant held, 14 and 17 boost, 15 and 18 and 16 and 19 trick and tweak bits, 15..20 and
/// 21..26 the trick stick's 6-bit axes, 20..25 and 26..31 the cruise stick's, 0x8000 the cruise
/// press) and the sticks (6-bit axes at bits 0 and 6).
const SUB_RIDER: u32 = 0x0;
const PAD_BUTTONS: u32 = 0x0;
const PAD_STICKS: u32 = 0x4;

/// The slew channels of the rider (`slewed[..]`): the first (value, rate, target), the second,
/// the third, the lean slew and the pitch slew. The lean and pitch values are also handed to
/// `Input_QuantizeStickDirection` by address (`slewed[15].cur` at `+0x2a4`, `slewed[16].cur` at
/// `+0x2b0`).
const SLEW_A: usize = 1;
const SLEW_B: usize = 3;
const SLEW_C: usize = 4;
const SLEW_LEAN: usize = 15;
const SLEW_PITCH: usize = 16;
const R_SLEW0_VALUE: u32 = 0x2a4;
const R_SLEW5_VALUE: u32 = 0x2b0;
/// The animation controller: the identity quad (`+0x30`) and the yaw rotation (`+0x40`).
const ANIM_ROT_IDENTITY: u32 = 0x30;
const ANIM_ROT_YAW: u32 = 0x40;

/// The old frame of the prewind handler (the `Math_SinCos` buffer is at `+0x10`).
const PREWIND_FRAME: u32 = 0x80;
const SINCOS_SIN: u32 = 0x10;
const SINCOS_COS: u32 = 0x14;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const MINUS_HALF: FpuF32 = FpuF32(0xbf00_0000);
const MINUS_ONE: u32 = 0xbf80_0000;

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

/// A float of the `.lit4` pool at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(rd32(c, GP_BASE.wrapping_add(off as u32)))
}

/// The value of slew `i` (`cur`).
fn slew_cur(c: &mut Cpu, rider: u32, i: usize) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[i].cur))
}

/// Set a slew's rate and target (bit patterns).
fn set_slew(c: &mut Cpu, rider: u32, i: usize, rate: u32, target: u32) {
    with_rider(c, rider, |x| {
        x.slewed[i].rate = f32::from_bits(rate);
        x.slewed[i].target = f32::from_bits(target);
    });
}

/// The rider's prewind direction (`railslide_mode`, `+0x328`).
fn prewind_dir(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.railslide_mode) as u32
}

/// The rider's animation controller.
fn anim_ctrl(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.rider_anim)
}

/// Run `f` with a frame of `size` bytes below `sp` (the buffers the register-level callees fill,
/// at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Bit `n` of the word, through an arithmetic shift (`sra`, `andi 1`).
fn bit(w: u32, n: u32) -> u32 {
    ((w as i32) >> n) as u32 & 1
}

/// The signed 6-bit field of `w` whose top bit is bit `31 - shl` (`sll shl`, `sra 26`).
fn field6(w: u32, shl: u32) -> i32 {
    ((w << shl) as i32) >> 26
}

/// `cvt.s.w` of a stick field, times the scale.
fn stick(raw: i32, scale: FpuF32) -> FpuF32 {
    FpuF32::from_i32(raw) * scale
}

/// The 4-lane dot product of the VU0 macro code: `MUL`, `ADDA` of the first two products,
/// `MADDA` and `MADD` of the others by `vf0.w`.
fn dot4(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let s = p[0] + p[1];
    let s = VuF32::madd(s, VuF32::ONE, p[2]);
    VuF32::madd(s, VuF32::ONE, p[3])
}

/// `-0.5 <= v ? min(v, 0.5) : -0.5`: the clamp of the stick values (`c.le.s`, `min.s`).
fn clamp_half(v: FpuF32) -> FpuF32 {
    if MINUS_HALF.le(v) {
        v.min(HALF)
    } else {
        MINUS_HALF
    }
}

// --- RiderPrewindSub_HandleInput. ---------------------------------------------------------------

/// The released path (bit 13 clear): the stick direction is quantized into the lean and pitch
/// slews; prewind directions 3 and 4 reset the animation tilt (the identity quad, and the yaw
/// axis scaled by the sine of -0 with the cosine in `w`); the release animation plays; the
/// direction is cleared; unless already airborne (main state 1) the rider launches (speed at
/// `+0x220`, main state 1, the take-off sound); the slews are zeroed and sub-state 5 entered.
fn prewind_release(c: &mut Cpu, this: u32, buf: u32) -> R<()> {
    let rider = rd32(c, this + SUB_RIDER);
    c.f[12] = lit(c, -0x7790).0;
    c.f[13] = lit(c, -0x778c).0;
    gcall(
        c,
        QUANTIZE_STICK_DIRECTION,
        [rider, rider + R_SLEW5_VALUE, rider + R_SLEW0_VALUE],
    )?;
    let rider = rd32(c, this + SUB_RIDER);
    let dir = prewind_dir(c, rider);
    if dir.wrapping_sub(3) < 2 {
        let anim = anim_ctrl(c, rider);
        c.f[12] = 0x8000_0000;
        for i in 0..4 {
            let w = rd32(c, ANIM_IDENTITY + 4 * i);
            wr32(c, anim + ANIM_ROT_IDENTITY + 4 * i, w);
        }
        gcall(c, MATH_SIN_COS, [buf + SINCOS_SIN, buf + SINCOS_COS])?;
        let sin = rdf(c, buf + SINCOS_SIN);
        let cos = rd32(c, buf + SINCOS_COS);
        for i in 0..3 {
            let k = rdf(c, YAW_AXIS + 4 * i);
            wr32(c, anim + ANIM_ROT_YAW + 4 * i, (sin * k).0);
        }
        wr32(c, anim + ANIM_ROT_YAW + 12, cos);
    }
    gcall(c, PREWIND_PLAY_DIRECTIONAL_ANIM, [this, ANIM_TABLE_RELEASE])?;
    let rider = rd32(c, this + SUB_RIDER);
    with_rider(c, rider, |x| x.railslide_mode = 0);
    let rider = rd32(c, this + SUB_RIDER);
    gcall(c, RIDER_EMPTY_STANCE_HOOK, [rider])?;
    let rider = rd32(c, this + SUB_RIDER);
    if gcall(c, RIDER_GET_MAIN_STATE, [rider])? != 1 {
        let rider = rd32(c, this + SUB_RIDER);
        c.f[12] = read_rider(c, rider, |x| x.slewed[SLEW_C].cur.to_bits());
        gcall(c, RIDER_LAUNCH_INTO_AIR, [rider])?;
        let rider = rd32(c, this + SUB_RIDER);
        gcall(c, RIDER_SET_MAIN_STATE, [rider, 1])?;
        let audio = rd32(c, GP_BASE + GP_AUDIO);
        let rider = rd32(c, this + SUB_RIDER);
        gcall(c, PLAY_TAKEOFF_SOUND, [audio, rider])?;
    }
    let rider = rd32(c, this + SUB_RIDER);
    c.f[12] = 0;
    gcall(c, RIDER_SET_SLEW0_TARGET, [rider])?;
    c.f[12] = 0;
    let rider = rd32(c, this + SUB_RIDER);
    c.f[13] = c.f[12];
    gcall(c, RIDER_SET_SLEW3_AND4_TARGETS, [rider])?;
    let rider = rd32(c, this + SUB_RIDER);
    gcall(c, RIDER_SET_SUB_STATE, [rider, 5])?;
    Ok(())
}

/// The held path: the boost input, slews 3 and 4 to (1, 0), the stick axes (scaled, clamped to
/// +-0.5) for the lean (`sx`) and the pitch (`sy`); a kind-10 layer-2 animation or anim id 0x15
/// parks the slews (rate `.lit4`, targets 0 or the stick value); a centred rider turning around
/// plays anim 0x15 (blend -1); otherwise the trick stick's axes (+-0.2 dead zone, to -1/0/1) set
/// the slew targets with rates by the distance, and the steering animation plays.
fn prewind_held(c: &mut Cpu, this: u32, input: u32, buttons: u32) -> R<()> {
    let zero = FpuF32::ZERO;
    let rider = rd32(c, this + SUB_RIDER);
    gcall(c, RIDER_HANDLE_BOOST_INPUT, [rider, bit(buttons, 14), 0])?;
    let rider = rd32(c, this + SUB_RIDER);
    c.f[12] = 0x3f80_0000;
    c.f[13] = zero.0;
    gcall(c, RIDER_SET_SLEW3_AND4_TARGETS, [rider])?;
    // The pad sticks: lean (`sx`) and pitch (`sy`).
    let sticks = rd32(c, input + PAD_STICKS);
    let scale = lit(c, -0x7788);
    let lean = clamp_half(stick(field6(sticks, 26), scale));
    let pitch = clamp_half(stick(field6(sticks, 20), scale));
    // A kind-10 layer-2 animation: park the slews at the stick values.
    let rider = rd32(c, this + SUB_RIDER);
    let anim = anim_ctrl(c, rider);
    if gcall(c, ANIM_GET_LAYER_ANIM_ENTRY, [anim, 2])? == 0xa {
        let a0 = rd32(c, this + SUB_RIDER);
        if prewind_dir(c, a0) != 0 {
            c.f[12] = pitch.0;
            gcall(c, RIDER_SET_SLEW5_TARGET, [a0])?;
        } else {
            c.f[12] = lean.0;
            gcall(c, RIDER_SET_SLEW0_TARGET, [a0])?;
        }
        let rate = lit(c, -0x7784);
        let r1 = rd32(c, this + SUB_RIDER);
        set_slew(c, r1, SLEW_LEAN, rate.0, 0);
        let r2 = rd32(c, this + SUB_RIDER);
        set_slew(c, r2, SLEW_PITCH, rate.0, 0);
        return Ok(());
    }
    // Anim id 0x15: park the slews at zero.
    let rider = rd32(c, this + SUB_RIDER);
    let anim = anim_ctrl(c, rider);
    if gcall(c, ANIM_GET_LAYER_ANIM_ID, [anim, 2])? == 0x15 {
        let a0 = rd32(c, this + SUB_RIDER);
        c.f[12] = zero.0;
        gcall(c, RIDER_SET_SLEW0_TARGET, [a0])?;
        let rate = lit(c, -0x7780);
        let r1 = rd32(c, this + SUB_RIDER);
        set_slew(c, r1, SLEW_LEAN, rate.0, zero.0);
        let r2 = rd32(c, this + SUB_RIDER);
        set_slew(c, r2, SLEW_PITCH, rate.0, zero.0);
        return Ok(());
    }
    // A centred rider (lean selected, no turn input) turning around plays anim 0x15.
    let a0 = rd32(c, this + SUB_RIDER);
    if prewind_dir(c, a0) == 0
        && FpuF32::from_f32(read_rider(c, a0, |x| x.spin_rate)).eq_s(zero)
        && gcall(c, RIDER_TURN_AROUND_IF_BACKWARD, [a0])? != 0
    {
        let rider = rd32(c, this + SUB_RIDER);
        let anim = anim_ctrl(c, rider);
        c.f[12] = MINUS_ONE;
        gcall(c, ANIM_PLAY_ANIM, [anim, 0x15, 0])?;
        return Ok(());
    }
    // The trick stick's axes to -1/0/1, the slew targets and the rates by the distance.
    let v1 = rd32(c, this + SUB_RIDER);
    let rate = if prewind_dir(c, v1) != 0 {
        lit(c, -0x777c)
    } else {
        lit(c, -0x7778)
    };
    let w = rd32(c, input + PAD_BUTTONS);
    let k = lit(c, -0x7774);
    let neg = lit(c, -0x7770);
    let tx = stick(field6(w, 11), k);
    let ty = stick(field6(w, 5), k);
    let tx = if tx.lt(neg) {
        FpuF32(MINUS_ONE)
    } else if lit(c, -0x776c).lt(tx) {
        FpuF32::ONE
    } else {
        zero
    };
    let ty = if ty.lt(lit(c, -0x7768)) {
        FpuF32(MINUS_ONE)
    } else if lit(c, -0x7764).lt(ty) {
        FpuF32::ONE
    } else {
        zero
    };
    let value0 = slew_cur(c, v1, SLEW_LEAN);
    let k2 = lit(c, -0x7760);
    set_slew(
        c,
        v1,
        SLEW_LEAN,
        ((rate * (tx - value0).abs()) * k2).0,
        tx.0,
    );
    let r2 = rd32(c, this + SUB_RIDER);
    let value5 = slew_cur(c, r2, SLEW_PITCH);
    set_slew(
        c,
        r2,
        SLEW_PITCH,
        ((rate * (ty - value5).abs()) * k2).0,
        ty.0,
    );
    let a0 = rd32(c, this + SUB_RIDER);
    if prewind_dir(c, a0) != 0 {
        c.f[12] = pitch.0;
        gcall(c, RIDER_SET_SLEW5_TARGET, [a0])?;
    } else {
        c.f[12] = lean.0;
        gcall(c, RIDER_SET_SLEW0_TARGET, [a0])?;
    }
    gcall(c, PREWIND_PLAY_DIRECTIONAL_ANIM, [this, ANIM_TABLE_STEER])?;
    Ok(())
}

/// `void RiderPrewindSub_HandleInput(self, pad)` (0x12e9b8): the prewind sub-state's per-frame
/// input. The finish line, the reset path and the rail slide end the handler when they take the
/// rider over; then the released path (bit 13 of the buttons clear) or the held path.
pub fn rider_prewind_sub_handle_input(c: &mut Cpu, this: u32, input: u32) -> R<()> {
    framed(c, PREWIND_FRAME, |c, buf| {
        let rider = rd32(c, this + SUB_RIDER);
        if gcall(c, TRY_ENTER_FINISH_LINE, [rider])? != 0 {
            return Ok(());
        }
        let buttons = rd32(c, input + PAD_BUTTONS);
        let rider = rd32(c, this + SUB_RIDER);
        if gcall(c, CHECK_RESET_PATH, [rider, bit(buttons, 12), 0])? != 0 {
            return Ok(());
        }
        let rider = rd32(c, this + SUB_RIDER);
        if gcall(c, TRY_START_RAILSLIDE, [rider])? != 0 {
            return Ok(());
        }
        let buttons = rd32(c, input + PAD_BUTTONS);
        if buttons & 0x2000 == 0 {
            prewind_release(c, this, buf)
        } else {
            prewind_held(c, this, input, buttons)
        }
    })
}

// --- RiderCruiseSub_HandleInput. ----------------------------------------------------------------

/// `void RiderCruiseSub_HandleInput(self, pad)` (0x131620): the cruise sub-state's per-frame
/// input.
///
/// - The stick values: `x` (buttons bits 20..25), `y` (bits 26..31) and `c` (sticks bits 0..5),
///   each times the scale; `c` is zeroed when the velocity quad's dot product with the rider's
///   axis quad is negative.
/// - The finish line, the reset path and the airborne check end the handler when they take
///   over. With bit 13 held: the handplant (flag: `0.5 < y`) may take over, then `x` is clamped
///   to +-0.5, `y` = 1, `c` = 0; else the rail slide may take over.
/// - The prewind entry (bits 15 and 14), bit 15 sets `y` = 1 and `c` = 0, the board press (the
///   sticks' bits 6..11 as a float in `f12`), the tweak layer animation (bits 18 and 19; taken:
///   `x` clamped again).
/// - The boost input (bits 17 and 16) and the slew targets (`x` to slew 0, `y` and `c` to slews
///   3 and 4), the timed event and idle look animations.
/// - The animation of the layer-2 id: 0x16 and 0x15 (or a turn-around when the turn input is
///   zero) and kinds 10 and 5 park the slews, else by the speed and steering values an
///   animation from 5..0x11 is picked (0xb..0xd while sliding); a different animation plays
///   (blend -1).
pub fn rider_cruise_sub_handle_input(c: &mut Cpu, this: u32, input: u32) -> R<()> {
    let zero = FpuF32::ZERO;
    let scale = lit(c, -0x75f4);
    let buttons = rd32(c, input + PAD_BUTTONS);
    let sticks = rd32(c, input + PAD_STICKS);
    let rider = rd32(c, this + SUB_RIDER);
    let mut x = stick(field6(buttons, 6), scale);
    let mut y = stick(buttons as i32 >> 26, scale);
    let mut cc = stick(field6(sticks, 26), scale);
    let (velocity, axis) = read_rider(c, rider, |x| (lanes(x.velocity), lanes(x.ground_forward)));
    if FpuF32(dot4(velocity, axis).0).lt(zero) {
        cc = zero;
    }

    if gcall(c, TRY_ENTER_FINISH_LINE, [rider])? != 0 {
        return Ok(());
    }
    let buttons = rd32(c, input + PAD_BUTTONS);
    let rider = rd32(c, this + SUB_RIDER);
    if gcall(c, CHECK_RESET_PATH, [rider, bit(buttons, 12), 0])? != 0 {
        return Ok(());
    }
    if gcall(c, CRUISE_CHECK_AIRBORNE, [this])? != 0 {
        return Ok(());
    }
    if rd32(c, input + PAD_BUTTONS) & 0x2000 != 0 {
        // The handplant, then the clamped lean with the pitch pinned.
        let rider = rd32(c, this + SUB_RIDER);
        let high = HALF.lt(y) as u32;
        if gcall(c, RIDER_TRY_START_HANDPLANT, [rider, high])? != 0 {
            return Ok(());
        }
        x = clamp_half(x);
        y = FpuF32::ONE;
        cc = zero;
    } else {
        let rider = rd32(c, this + SUB_RIDER);
        if gcall(c, TRY_START_RAILSLIDE, [rider])? != 0 {
            return Ok(());
        }
    }

    let buttons = rd32(c, input + PAD_BUTTONS);
    let rider = rd32(c, this + SUB_RIDER);
    if gcall(
        c,
        RIDER_TRY_ENTER_PREWIND,
        [rider, bit(buttons, 15), bit(buttons, 14)],
    )? != 0
    {
        return Ok(());
    }
    let buttons = rd32(c, input + PAD_BUTTONS);
    let sticks = rd32(c, input + PAD_STICKS);
    if buttons & 0x8000 != 0 {
        y = FpuF32::ONE;
        cc = zero;
    }
    let press_scale = lit(c, -0x75f0);
    let rider = rd32(c, this + SUB_RIDER);
    c.f[12] = stick(field6(sticks, 20), press_scale).0;
    if gcall(c, RIDER_TRY_ENTER_BOARD_PRESS, [rider])? != 0 {
        return Ok(());
    }
    let buttons = rd32(c, input + PAD_BUTTONS);
    let rider = rd32(c, this + SUB_RIDER);
    if gcall(
        c,
        RIDER_UPDATE_TWEAK_LAYER_ANIM,
        [rider, bit(buttons, 18), bit(buttons, 19)],
    )? != 0
    {
        x = clamp_half(x);
    }

    let buttons = rd32(c, input + PAD_BUTTONS);
    let rider = rd32(c, this + SUB_RIDER);
    gcall(
        c,
        RIDER_HANDLE_BOOST_INPUT,
        [rider, bit(buttons, 17), bit(buttons, 16)],
    )?;
    let rider = rd32(c, this + SUB_RIDER);
    c.f[12] = x.0;
    gcall(c, RIDER_SET_SLEW0_TARGET, [rider])?;
    let rider = rd32(c, this + SUB_RIDER);
    c.f[13] = cc.0;
    c.f[12] = y.0;
    gcall(c, RIDER_SET_SLEW3_AND4_TARGETS, [rider])?;
    let rider = rd32(c, this + SUB_RIDER);
    gcall(c, RIDER_UPDATE_TIMED_EVENT_ANIM, [rider])?;
    let rider = rd32(c, this + SUB_RIDER);
    gcall(c, RIDER_UPDATE_IDLE_LOOK_ANIM, [rider])?;

    // The animation of the layer-2 id.
    let rider = rd32(c, this + SUB_RIDER);
    let ctrl = anim_ctrl(c, rider);
    let cur = gcall(c, ANIM_GET_LAYER_ANIM_ID, [ctrl, 2])?;
    let mut target = cur;
    if cur == 0x16 {
        let rate = lit(c, -0x75ec).0;
        let r1 = rd32(c, this + SUB_RIDER);
        set_slew(c, r1, SLEW_A, rate, 0);
        let r2 = rd32(c, this + SUB_RIDER);
        set_slew(c, r2, SLEW_B, rate, 0);
        let r3 = rd32(c, this + SUB_RIDER);
        set_slew(c, r3, SLEW_C, rate, 0);
    } else {
        let mut turn = cur == 0x15;
        if !turn {
            let a0 = rd32(c, this + SUB_RIDER);
            if FpuF32::from_f32(read_rider(c, a0, |x| x.spin_rate)).eq_s(zero) {
                turn = gcall(c, RIDER_TURN_AROUND_IF_BACKWARD, [a0])? != 0;
            }
        }
        if turn {
            target = 0x15;
            let rate = lit(c, -0x75e8).0;
            let r1 = rd32(c, this + SUB_RIDER);
            set_slew(c, r1, SLEW_A, rate, 0);
            let r2 = rd32(c, this + SUB_RIDER);
            set_slew(c, r2, SLEW_B, rate, 0);
        } else {
            let rider = rd32(c, this + SUB_RIDER);
            let ctrl = anim_ctrl(c, rider);
            let kind = gcall(c, ANIM_GET_LAYER_ANIM_ENTRY, [ctrl, 2])?;
            if kind == 0xa {
                let rate = lit(c, -0x75e4).0;
                let r1 = rd32(c, this + SUB_RIDER);
                set_slew(c, r1, SLEW_A, rate, 0);
            } else {
                let rider = rd32(c, this + SUB_RIDER);
                let ctrl = anim_ctrl(c, rider);
                let kind = gcall(c, ANIM_GET_LAYER_ANIM_ENTRY, [ctrl, 2])?;
                if kind == 5 {
                    let rate = lit(c, -0x75e0).0;
                    let r1 = rd32(c, this + SUB_RIDER);
                    let steer = slew_cur(c, r1, 0).0;
                    set_slew(c, r1, SLEW_A, rate, steer);
                    let r2 = rd32(c, this + SUB_RIDER);
                    set_slew(c, r2, SLEW_B, rate, 0);
                } else {
                    target = cruise_pick(c, this, cur, x, y)?;
                }
            }
        }
    }
    if target != cur {
        let rider = rd32(c, this + SUB_RIDER);
        let ctrl = anim_ctrl(c, rider);
        c.f[12] = MINUS_ONE;
        gcall(c, ANIM_PLAY_ANIM, [ctrl, target, 0])?;
    }
    Ok(())
}

/// The animation by the speed and the slew values, when no parking animation applies: the
/// speed (the velocity's length through `SQRT`), the second slew's value (0: steering on the
/// ground; else sliding, 0xb..0xd) and the mode. Updates the first slew's rate and target (the
/// steering value on the ground, zero while sliding).
fn cruise_pick(c: &mut Cpu, this: u32, cur: u32, x: FpuF32, y: FpuF32) -> R<u32> {
    let zero = FpuF32::ZERO;
    let r = rd32(c, this + SUB_RIDER);
    let velocity = read_rider(c, r, |x| lanes(x.velocity));
    let spd = FpuF32(VuF32::sqrt(dot4(velocity, velocity)).0);
    let slide = slew_cur(c, r, SLEW_B);
    if !slide.eq_s(zero) {
        // Sliding: the first slew's target is zero.
        let rate = lit(c, -0x75c0).0;
        set_slew(c, r, SLEW_A, rate, 0);
        let limit = if cur.wrapping_sub(0xc) < 2 {
            lit(c, -0x75b8)
        } else {
            lit(c, -0x75bc)
        };
        if limit.lt(spd) {
            return Ok(0xb);
        }
        let r2 = rd32(c, this + SUB_RIDER);
        let t = slew_cur(c, r2, SLEW_B);
        if t.abs().lt(lit(c, -0x75b4)) {
            return Ok(0xb);
        }
        let flag = read_rider(c, r2, |x| x.is_riding_fakie) != 0;
        return Ok(if zero.lt(t) == flag { 0xc } else { 0xd });
    }
    // On the ground: the first slew follows the steering value.
    let steer = slew_cur(c, r, 0).0;
    let rate = lit(c, -0x75d8).0;
    set_slew(c, r, SLEW_A, rate, steer);
    if spd.lt(lit(c, -0x75dc)) && (zero.lt(y) || lit(c, -0x75d4).lt(x.abs())) {
        return Ok(0x16);
    }
    let r2 = rd32(c, this + SUB_RIDER);
    if read_rider(c, r2, |x| x.surface_type) == 4 {
        let a = slew_cur(c, r2, 0).abs();
        let bound = (FpuF32::ONE - a) * HALF;
        let value = slew_cur(c, r2, SLEW_C);
        if value.le(bound) {
            return Ok(0xe);
        }
        if zero.lt(FpuF32::from_f32(read_rider(c, r2, |x| x.boost_strength)))
            && a.lt(lit(c, -0x75d0))
        {
            return Ok(8);
        }
        return Ok(0xf);
    }
    // A hard lean at a high trick value, half the time (the random bit clear): the lean's
    // direction (flipped by the flag) picks 0x10 or 0x11.
    let lean = slew_cur(c, r2, SLEW_A).abs();
    if lit(c, -0x75cc).lt(lean) {
        let trick = FpuF32::from_f32(read_rider(c, r2, |x| x.ground_side[2])).abs();
        if lit(c, -0x75c8).lt(trick) && gcall(c, AI_RAND, [0u32; 0])? & 1 == 0 {
            let r3 = rd32(c, this + SUB_RIDER);
            let flag = read_rider(c, r3, |x| x.is_riding_fakie) != 0;
            let mut v = slew_cur(c, r3, SLEW_A);
            if flag {
                v = -v;
            }
            return Ok(if v.lt(zero) { 0x10 } else { 0x11 });
        }
    }
    let r3 = rd32(c, this + SUB_RIDER);
    let a = slew_cur(c, r3, 0).abs();
    let bound = (FpuF32::ONE - a) * HALF;
    let value = slew_cur(c, r3, SLEW_C);
    if value.le(bound) {
        return Ok(5);
    }
    if zero.lt(FpuF32::from_f32(read_rider(c, r3, |x| x.boost_strength))) {
        return Ok(8);
    }
    if spd.lt(lit(c, -0x75c4)) {
        return Ok(7);
    }
    let mode = read_rider(c, r3, |x| x.surface_type) as u32;
    Ok(if mode.wrapping_sub(2) < 2 { 7 } else { 6 })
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

fn a_rider_prewind_sub_handle_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, input) = (arg(c, 0), arg(c, 1));
    let r = rider_prewind_sub_handle_input(c, this, input);
    done_void(c, ra, r);
}

fn a_rider_cruise_sub_handle_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, input) = (arg(c, 0), arg(c, 1));
    let r = rider_cruise_sub_handle_input(c, this, input);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_e9b8,
        a_rider_prewind_sub_handle_input,
        "RiderPrewindSub_HandleInput",
    ),
    (
        0x0013_1620,
        a_rider_cruise_sub_handle_input,
        "RiderCruiseSub_HandleInput",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_floats};

    // The rider's fields the fixtures fill.
    const R_VELOCITY: u32 = 0x1e0;
    const R_STEER: u32 = 0x1f0;
    const R_SLEWA_VALUE: u32 = 0x1fc;
    const R_SLEWB_VALUE: u32 = 0x214;
    const R_SLEWC_VALUE: u32 = 0x220;
    const R_TURN_INPUT: u32 = 0x2dc;
    const R_FLAG: u32 = 0x320;
    const R_PREWIND_DIR: u32 = 0x328;
    const R_VALUE_2FC: u32 = 0x2fc;
    const R_AXIS: u32 = 0x3a0;
    const R_TRICK_VALUE: u32 = 0x3b8;
    const R_MODE: u32 = 0x438;
    const R_ANIM_CTRL: u32 = 0x784;

    const SEEDS: u32 = 400;
    /// More `RiderPrewindSub_HandleInput` seeds, each unwinding at one of its calls (at most 12
    /// on a path).
    const SEEDS_PREWIND_UNWIND: u32 = 2400;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6210;
    const MAGIC: u32 = 0x5e07_0021;
    /// The call counter and the script of random words the scripted callees answer from.
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    /// Fixture data: the prewind sub-state, pad, rider and animation controller; the cruise
    /// ones (quadword aligned).
    const PW_SELF: u32 = DATA + 0x10000;
    const PW_INPUT: u32 = DATA + 0x10100;
    const PW_RIDER: u32 = DATA + 0x11000;
    const PW_ANIM: u32 = DATA + 0x12000;
    const CR_SELF: u32 = DATA + 0x10400;
    const CR_INPUT: u32 = DATA + 0x10500;
    const CR_RIDER: u32 = DATA + 0x14000;
    const CR_ANIM: u32 = DATA + 0x13000;
    /// The audio system pointer the take-off call is given.
    const AUDIO: u32 = DATA + 0x15000;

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

    /// A float of magnitude 0.25..2 with a random sign (mostly), else an edge case.
    fn rnd_float(r: &mut Rng) -> u32 {
        match r.next_u32() % 12 {
            0 => r.edge_f32(),
            _ => {
                let w = r.next_u32();
                let m = 0.25 + (w & 0xffff) as f32 / 65536.0 * 1.75;
                if w & 0x10000 != 0 {
                    (-m).to_bits()
                } else {
                    m.to_bits()
                }
            }
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Counts a machine's fake calls; the one numbered `fakes::LOG_UNWIND_AT` unwinds.
    fn unwinds(c: &mut Cpu) -> bool {
        let n = c.bus.read32(fakes::LOG_COUNT);
        c.bus.write32(fakes::LOG_COUNT, n + 1);
        if n == c.bus.read32(fakes::LOG_UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
            return true;
        }
        false
    }

    /// The next word of the script.
    fn scripted(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        c.bus.read32(SCRIPT + 4 * (n % 16))
    }

    /// A normal float from a word (sign and fraction of the word, exponent 0).
    fn normal(w: u32) -> u32 {
        0x3f00_0000 | (w & 0x8000_0000) | (w & 0x007f_ffff)
    }

    /// Mostly 0 (the handler goes on), sometimes 1 (a take-over ends it).
    fn rare(c: &mut Cpu) -> u32 {
        (scripted(c) % 7 == 0) as u32
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    if unwinds(c) {
                        return;
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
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
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (p, q) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let w = c.f[12].wrapping_mul(0x9e37_79b1) ^ 0x1357_9bdf;
            c.bus.write32(p, normal(w));
            c.bus.write32(q, normal(w.rotate_left(13)));
            0
        };
        fake_finish_line s00 OVERRIDE_00116378 f_00116378__generated rare;
        fake_reset_path s00 OVERRIDE_00116120 f_00116120__generated rare;
        fake_railslide s00 OVERRIDE_00106848 f_00106848__generated rare;
        fake_quantize s00 OVERRIDE_001158B8 f_001158b8__generated scripted;
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| scripted(c) % 3;
        fake_launch s00 OVERRIDE_00114298 f_00114298__generated scripted;
        fake_set_main_state s00 OVERRIDE_0011FE78 f_0011fe78__generated scripted;
        fake_takeoff s07 OVERRIDE_00294170 f_00294170__generated scripted;
        fake_slew0 s00 OVERRIDE_00113E80 f_00113e80__generated scripted;
        fake_slew34 s00 OVERRIDE_00113F88 f_00113f88__generated scripted;
        fake_sub_state s00 OVERRIDE_0011FEC8 f_0011fec8__generated scripted;
        fake_boost s00 OVERRIDE_00114130 f_00114130__generated scripted;
        fake_slew5 s00 OVERRIDE_00113F38 f_00113f38__generated scripted;
        fake_layer_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            const KINDS: [u32; 8] = [0xa, 5, 0, 3, 0xa, 5, 0, 7];
            KINDS[(scripted(c) % 8) as usize]
        };
        fake_layer_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| {
            const IDS: [u32; 8] = [0x16, 0x15, 0xc, 0xd, 1, 3, 0x15, 7];
            IDS[(scripted(c) % 8) as usize]
        };
        fake_turn_around s00 OVERRIDE_00114CC0 f_00114cc0__generated |c| scripted(c) % 2;
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated scripted;
        fake_directional s00 OVERRIDE_0012EE30 f_0012ee30__generated scripted;
        fake_stance s00 OVERRIDE_00116930 f_00116930__generated scripted;
        fake_airborne s00 OVERRIDE_00131CC0 f_00131cc0__generated rare;
        fake_handplant s00 OVERRIDE_00107578 f_00107578__generated rare;
        fake_enter_prewind s00 OVERRIDE_001162C8 f_001162c8__generated rare;
        fake_board_press s00 OVERRIDE_001161D0 f_001161d0__generated rare;
        fake_tweak s00 OVERRIDE_001163B0 f_001163b0__generated |c| scripted(c) % 2;
        fake_timed_event s00 OVERRIDE_00115B58 f_00115b58__generated scripted;
        fake_idle_look s00 OVERRIDE_00115D48 f_00115d48__generated scripted;
        fake_rand s10 OVERRIDE_00317810 f_00317810__generated scripted;
    }

    /// A scrambled machine at `entry`, the fakes armed with a script of random words, the stack
    /// window zeroed (the old body reads stack words it never wrote), then `fix`.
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
                let mut r = fakes::machine(c, seed, 0x5e07_0021 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, SCRIPT + 4 * i, w);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn arg_regs(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    /// Write the `.lit4` words at `gp + offset`.
    fn lits(c: &mut Cpu, table: &[(i32, f32)]) {
        let at = |(offset, value): &(i32, f32)| (GAME_GP.wrapping_add_signed(*offset), *value);
        put_floats(c, &table.iter().map(at).collect::<Vec<_>>());
    }

    /// The pad: random buttons (the bits the handlers test are random) and sticks.
    fn pad(c: &mut Cpu, r: &mut Rng, at: u32) {
        let buttons = r.next_u32();
        put32(c, at + PAD_BUTTONS, buttons);
        let sticks = r.next_u32();
        put32(c, at + PAD_STICKS, sticks);
    }

    // --- Prewind. ------------------------------------------------------------------------------

    /// The fixture: the sub-state with its rider, a random pad, the rider's slews, direction
    /// (0..4), turn input and launch speed, the animation controller, the constant quads of the
    /// release path, the audio pointer and the `.lit4` words (the real values).
    fn prewind_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, PW_SELF, 0x10);
        fill(c, r, PW_RIDER, 0x200);
        put32(c, PW_SELF + SUB_RIDER, PW_RIDER);
        pad(c, r, PW_INPUT);
        put32(c, PW_RIDER + R_ANIM_CTRL, PW_ANIM);
        let dir = pick(r, &[0, 0, 1, 2, 3, 4, 3]);
        put32(c, PW_RIDER + R_PREWIND_DIR, dir);
        let turn = fpick(r, &[0.0, 0.0, 0.3, -0.0, -0.4]);
        put32(c, PW_RIDER + R_TURN_INPUT, turn);
        for off in [R_SLEW0_VALUE, R_SLEW5_VALUE, R_SLEWC_VALUE] {
            let w = rnd_float(r);
            put32(c, PW_RIDER + off, w);
        }
        for base in [ANIM_IDENTITY, YAW_AXIS] {
            for i in 0..4 {
                let w = rnd_float(r);
                put32(c, base + 4 * i, w);
            }
        }
        fill(c, r, PW_ANIM, 0x40);
        put32(c, GAME_GP + GP_AUDIO, AUDIO);
        lits(
            c,
            &[
                (-0x7790, 0.785_398_24),
                (-0x778c, 0.2),
                (-0x7788, 0.032_258_064),
                (-0x7784, 0.083_333_79),
                (-0x7780, 0.083_333_79),
                (-0x777c, 5.000_09),
                (-0x7778, 5.000_027),
                (-0x7774, 0.032_258_064),
                (-0x7770, -0.2),
                (-0x776c, 0.2),
                (-0x7768, -0.2),
                (-0x7764, 0.2),
                (-0x7760, 0.016_666_668),
            ],
        );
        arg_regs(c, &[PW_SELF, PW_INPUT]);
    }

    // Branches: the finish line, the reset path and the rail slide taking over (each about one
    // seed in seven); released (bit 13 clear: the quantize call; directions 3 and 4 with the
    // tilt reset through `Math_SinCos`; the main state 1 or not: the launch and take-off
    // sound; the slews zeroed and sub-state 5); held (random 6-bit stick fields: the clamps to
    // +-0.5 and the -1/0/1 steps at both thresholds; layer entry kind 10 with the lean or the
    // pitch selected; anim id 0x15; the turn-around taken or not; the lean or the pitch
    // selected for the final target call).
    #[test]
    fn rider_prewind_sub_handle_input_boundary() {
        run(
            ssx3_ee::s00::f_0012e9b8__generated,
            a_rider_prewind_sub_handle_input,
            0x0012_e9b8,
            SEEDS + SEEDS_PREWIND_UNWIND,
            &|c, r, seed| {
                prewind_fixture(c, r);
                // The later seeds unwind at a call.
                if seed >= SEEDS {
                    put32(c, fakes::LOG_UNWIND_AT, seed % 12);
                }
            },
        );
    }

    // --- Cruise. -------------------------------------------------------------------------------

    /// The constants of the cruise state, by their offset from `gp`.
    const CRUISE_LITERALS: [(i32, f32); 17] = [
        (-0x75f4, 0.032_258_064),
        (-0x75f0, 0.032_258_064),
        (-0x75ec, 0.033_333_335),
        (-0x75e8, 0.033_333_335),
        (-0x75e4, 0.033_333_335),
        (-0x75e0, 0.033_333_335),
        (-0x75dc, 833.333_37),
        (-0x75d8, 0.033_333_335),
        (-0x75d4, 0.2),
        (-0x75d0, 0.3),
        (-0x75cc, 0.6),
        (-0x75c8, 0.7),
        (-0x75c4, 1_666.666_7),
        (-0x75c0, 0.033_333_335),
        (-0x75bc, 694.444_46),
        (-0x75b8, 972.222_2),
        (-0x75b4, 0.8),
    ];

    /// The fixture: the sub-state with its rider, a random pad, the rider's velocity (speeds
    /// around the thresholds) and axis quads (a negative dot product about half the time), the
    /// steering and slew values around the thresholds, the flag and mode, the animation
    /// controller and the `.lit4` words (the real values).
    fn cruise_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, CR_SELF, 0x10);
        fill(c, r, CR_RIDER, 0x200);
        put32(c, CR_SELF + SUB_RIDER, CR_RIDER);
        pad(c, r, CR_INPUT);
        put32(c, CR_RIDER + R_ANIM_CTRL, CR_ANIM);
        for i in 0..4 {
            let lane = if i == 3 {
                fpick(r, &[0.0, 0.0, 10.0])
            } else {
                fpick(
                    r,
                    &[0.0, 300.0, -450.0, 600.0, 900.0, -1200.0, 2000.0, 20.0],
                )
            };
            put32(c, CR_RIDER + R_VELOCITY + 4 * i, lane);
            let w = rnd_float(r);
            put32(c, CR_RIDER + R_AXIS + 4 * i, w);
        }
        let v = fpick(r, &[0.0, 0.3, -0.5, 0.9, 1.0]);
        put32(c, CR_RIDER + R_STEER, v);
        let v = fpick(r, &[0.0, 0.7, -0.8, 0.5, -0.2, 0.9]);
        put32(c, CR_RIDER + R_SLEWA_VALUE, v);
        let v = fpick(r, &[0.0, 0.8, -0.9, 0.5, 0.75]);
        put32(c, CR_RIDER + R_TRICK_VALUE, v);
        let v = fpick(r, &[0.0, 0.0, 0.5, -0.5, 0.9, -0.95, 0.79]);
        put32(c, CR_RIDER + R_SLEWB_VALUE, v);
        let v = fpick(r, &[0.0, 0.1, 0.3, 0.6, 1.0]);
        put32(c, CR_RIDER + R_SLEWC_VALUE, v);
        let v = fpick(r, &[0.0, 0.5, -0.5]);
        put32(c, CR_RIDER + R_VALUE_2FC, v);
        let v = fpick(r, &[0.0, 0.0, 0.3, -0.0]);
        put32(c, CR_RIDER + R_TURN_INPUT, v);
        let v = pick(r, &[0, 1]);
        put32(c, CR_RIDER + R_FLAG, v);
        let v = pick(r, &[0, 1, 2, 3, 4, 4, 5]);
        put32(c, CR_RIDER + R_MODE, v);
        fill(c, r, CR_ANIM, 0x40);
        lits(c, &CRUISE_LITERALS);
        arg_regs(c, &[CR_SELF, CR_INPUT]);
    }

    // Branches: the stick fields; the dot product negative or not (c zeroed); the finish line,
    // reset path, airborne check, handplant (high flag 0.5 < y or not), rail slide, prewind
    // entry and board press taking over (one in seven each); bit 13 held (the clamp, y = 1,
    // c = 0) or released; bit 15 (y = 1, c = 0); the tweak result (the second clamp); the layer
    // id 0x16, 0x15, a turn-around (turn input zero), kind 10, kind 5; the on-ground picks (the
    // speed thresholds 833 and 1666, y > 0, |x| > 0.2, mode 4: 0xe, 8, 0xf; the random lean
    // 0x10/0x11 with the flag; 5, 8, 7, 6) and the sliding picks (the limit 694 or 972 for
    // the ids 0xc and 0xd, 0xb, 0xc, 0xd by the flag and the sign); the play call or none.
    #[test]
    fn rider_cruise_sub_handle_input_boundary() {
        run(
            ssx3_ee::s00::f_00131620__generated,
            a_rider_cruise_sub_handle_input,
            0x0013_1620,
            SEEDS + 200,
            &|c, r, seed| {
                cruise_fixture(c, r);
                // The later seeds boost on surface 4, fast and past the slew's bound, with the
                // steering on both sides of 0.3.
                if seed >= SEEDS {
                    put32(c, CR_RIDER + R_VELOCITY, 1200.0f32.to_bits());
                    put32(c, CR_RIDER + R_MODE, 4);
                    put32(c, CR_RIDER + R_SLEWB_VALUE, 0);
                    put32(c, CR_RIDER + R_SLEWC_VALUE, 1.0f32.to_bits());
                    put32(c, CR_RIDER + R_VALUE_2FC, 0.5f32.to_bits());
                    let steer = fpick(r, &[0.0, 0.2, -0.29, 0.31, -0.5]);
                    put32(c, CR_RIDER + R_STEER, steer);
                }
            },
        );
    }
    pub(crate) mod cruise_input {
        use super::*;
        use crate::difftest::fakes::{FAKE, fake_call, machine};
        use crate::difftest::{DATA, GAME_GP, Rng, elf_image, put_vec};

        const THIS: u32 = DATA + 0x5_0000;
        const PAD: u32 = DATA + 0x5_0100;
        const RIDER: u32 = DATA + 0x5_1000;
        const STATE: u32 = DATA + 0x5_2000;
        const CTRL: u32 = DATA + 0x5_3000;
        const CTRL_VT: u32 = DATA + 0x5_3100;
        const SEQ_LISTS: u32 = DATA + 0x5_3200;
        const SEQ: u32 = DATA + 0x5_3300;
        const ANIM_STATE: u32 = DATA + 0x5_4000;
        const METRIX: u32 = DATA + 0x5_5000;
        const OVERLAPS: u32 = DATA + 0x5_6000;
        const BE_LIBRARY: u32 = DATA + 0x5_7000;
        const BE_OBJ: u32 = DATA + 0x5_7100;
        const BE_VT: u32 = DATA + 0x5_7200;
        const WORLD: u32 = DATA + 0x5_8000;
        const WORLD_84: u32 = DATA + 0x5_8100;
        const WORLD_TABLE: u32 = DATA + 0x5_8200;
        /// The static animation table (28-byte entries; `+0` the kind
        /// `AnimController_GetLayerAnimEntry` returns).
        const ANIM_TABLE: u32 = 0x0044_6990;
        const BE_INTERFACES: u32 = 0x0053_08a8;
        /// "No animation" (kind 0 without a table lookup).
        const NO_ANIM: u32 = 0x1b6;
        const FAKE_BE: u32 = FAKE;
        /// The controller's "current animation kind": 0x207 makes
        /// `AnimController_PlayAnim` stop early.
        const FAKE_ANIM_KIND: u32 = FAKE + 0x10;

        fn f(x: f32) -> u32 {
            x.to_bits()
        }

        fn miss(c: &mut Cpu, target: u32) {
            fake_call(c, target);
            if target == FAKE_ANIM_KIND {
                c.g[V0][0] = 0x207;
            }
        }

        /// A 6-bit signed stick field: centred a third of the time.
        fn axis(r: &mut Rng) -> u32 {
            if r.next_u32() % 3 == 0 {
                0
            } else {
                r.next_u32() & 0x3f
            }
        }

        /// A float that is 0 a third of the time.
        fn maybe0(r: &mut Rng, range: f32) -> u32 {
            if r.next_u32() % 3 == 0 {
                0
            } else {
                r.f32(range)
            }
        }

        fn setup(c: &mut Cpu, seed: u32) {
            let mut r = machine(c, seed, 0x0013_1620, 0);
            let r = &mut r;
            c.hooks.miss = miss;
            elf_image(c);
            lits(c, &CRUISE_LITERALS);
            // The backward speed that turns the rider around.
            put_floats(c, &[(GAME_GP - 0x7b98, 111.11)]);
            let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
            // The behaviour library and the world chain (as in the spin
            // sub-state's fixture).
            w(c, GAME_GP - 0x1f04, BE_LIBRARY);
            w(c, GAME_GP - 0x1efc, 0);
            w(c, BE_INTERFACES, BE_OBJ);
            w(c, BE_OBJ + 4, BE_VT);
            w(c, BE_VT + 0xc, FAKE_BE);
            w(c, GAME_GP - 0x848, WORLD);
            w(c, WORLD + 0x84, WORLD_84);
            w(c, WORLD_84 + 0x44, WORLD_TABLE);

            // The pad: never reset (12) or the cheat jump (14); the other
            // buttons and the axes at random.
            let buttons = (r.next_u32() & !0xfff0_5000) | axis(r) << 20 | axis(r) << 26;
            let sticks = axis(r) | axis(r) << 6 | (r.next_u32() & 0xffff_f000);
            w(c, PAD, buttons);
            w(c, PAD + 4, sticks);
            w(c, THIS, RIDER);

            // The rider: main state 2 (not in the air: no airborne switch,
            // no rail search), racing (finish timer -1), jump re-armed (no
            // prewind), board-press blocked (+0x328 = 3), no timed event,
            // the idle clock at 0.
            w(c, RIDER + 0x77c, STATE);
            w(c, STATE + 0xde0, 2);
            w(c, RIDER + 0x470, f(-1.0));
            w(c, RIDER + 0x360, f(1.0));
            w(c, RIDER + 0x328, 3 + r.next_u32() % 2);
            w(c, RIDER + 0x358, 0);
            w(c, RIDER + 0x35c, 0);
            w(c, RIDER + 0x784, CTRL);
            w(c, RIDER + 0x788, ANIM_STATE);
            w(c, RIDER + 0x790, METRIX);
            w(c, RIDER + 0x860, OVERLAPS);
            w(c, RIDER + 0x304, 3);
            w(c, RIDER + 0x2f4, r.next_u32() % 10);
            w(c, RIDER + 0x86c, 0);
            w(c, RIDER + 0x28c, maybe0(r, 1.0));
            w(c, RIDER + 0x298, maybe0(r, 1.0));
            // The fields the animation choice reads.
            let speed = (r.next_u32() % 2600) as f32;
            // Every third seed takes the rare choices on the ground: not sliding, and the third
            // slew past its bound.
            let ground = seed % 3 == 0;
            let turn = if ground { 0 } else { maybe0(r, 1.6) };
            let spin = maybe0(r, 1.0);
            // Backwards only when `Rider_TurnAroundIfBackward` (spin speed 0)
            // gives up on its own (turn != 0): it would rebuild the matrix.
            let backwards = (turn != 0 || spin != 0) && r.next_u32() % 3 == 0;
            put_vec(c, RIDER + 0x1e0, [f(speed * 0.6), f(speed * 0.8), 0, 0]);
            let s = if backwards { -1.0 } else { 1.0 };
            put_vec(
                c,
                RIDER + 0x3a0,
                [f(0.6 * s), f(0.8 * s), 0, f(r.next_u32() as f32 * 1e-9)],
            );
            w(c, RIDER + 0x214, turn);
            w(c, RIDER + 0x2dc, spin);
            w(c, RIDER + 0x1f0, maybe0(r, 1.0));
            w(c, RIDER + 0x1fc, maybe0(r, 1.0));
            w(
                c,
                RIDER + 0x220,
                if ground { f(1.0) } else { maybe0(r, 1.0) },
            );
            w(c, RIDER + 0x3b8, maybe0(r, 1.0));
            w(
                c,
                RIDER + R_VALUE_2FC,
                if ground { maybe0(r, 1.0) } else { 0 },
            );
            w(c, RIDER + 0x320, r.next_u32() % 2);
            w(
                c,
                RIDER + 0x438,
                [2, 3, 4, 4, 0, 1][(r.next_u32() % 6) as usize],
            );
            put_vec(c, RIDER + 0x180, [f(1.0), 0, 0, 0]);
            put_vec(c, ANIM_STATE + 0x20, [f(-1.0), 0, 0, 0]);
            w(c, METRIX + 0x14, r.f32(1.0));

            // The animation controller: layers 0/1 idle ("no animation"),
            // layer 2 on 0x16, 0x15, a choice result (0x5..0x11) or another
            // id, whose table kind is 10, 5 or other.
            let id = match r.next_u32() % 5 {
                0 => 0x16,
                1 => 0x15,
                2 => 0x200,
                // Sliding already.
                3 if turn != 0 => 0xc + r.next_u32() % 2,
                _ => 0x5 + r.next_u32() % 0xd,
            };
            w(c, CTRL, NO_ANIM);
            w(c, CTRL + 4, NO_ANIM);
            w(c, CTRL + 8, id);
            const KINDS: [u32; 5] = [10, 5, 0, 2, 0];
            w(
                c,
                ANIM_TABLE + id * 0x1c,
                KINDS[(r.next_u32() % 5) as usize],
            );
            w(c, CTRL + 0x1c, f(1.0));
            w(c, CTRL + 0x50, SEQ_LISTS);
            w(c, CTRL + 0x58, CTRL_VT);
            w(c, CTRL_VT + 0x24, FAKE_ANIM_KIND);
            for layer in 0..3 {
                w(c, SEQ_LISTS + 8 * layer + 4, SEQ);
            }
            w(c, SEQ + 0xc0, r.next_u32() % 2);

            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(PAD);
            // The generated body (no override slot yet) dispatches on `pc`.
            c.pc = 0x0013_1620;
        }

        /// `RiderCruiseSub_HandleInput` against the generated body: random
        /// pad input (handplant attempts, jumps, tweaks, boosts), moving
        /// forward or backwards at speeds around every threshold, turning or
        /// not, every surface class and layer-2 animation (0x16, 0x15, kinds
        /// 10 and 5, the choice results), with the real callees on short
        /// paths (no state change: the rider is never airborne, re-armed,
        /// board-press blocked, racing).
        #[test]
        fn rider_cruise_sub_handle_input_moved_fixture() {
            crate::difftest::fakes::boundary(
                ssx3_ee::s00::f_00131620__generated,
                a_rider_cruise_sub_handle_input,
                600,
                &setup,
            );
        }
    }
}
