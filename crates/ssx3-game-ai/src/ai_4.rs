//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-4`): the spin sub-state's third trick query, its HUD direction angle and
//! HUD blend, the `LoadState` thunks of the spin and uber-grind sub-states and the uber-grind
//! sub-state's input handler.
//!
//! The sub-state objects and the riders stay in guest RAM where the register-level code still
//! reads them, through the named offsets below. Calls into code that is still register-level
//! (the animation controller, the rider methods, the metrics, `Math_Atan`, the flag test, the
//! railslide sub-state, the vtable slot of `LoadState`) are `gcall`/`gvcall`s by address, so the
//! call logs match the old bodies'.
//!
//! Floats that reach RAM or a branch go through `FpuF32` in the old operation order (`cvt.w.s`
//! of the blend's floor is `to_i32`, `cvt.s.w` is `from_i32`). Float arguments are set exactly
//! where the old body set them: `f12` = -1.0 for `AnimController_PlayAnim`, the scaled stick
//! axis for `Rider_SetSlew5Target`, 0.0/0.0 (`f12`/`f13`) for `Rider_SetSlew3And4Targets`,
//! `Math_Atan`'s quotient, and `Rider_AddBoost`'s amount (`f12` = the chained metric's answer,
//! left in `f0`).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (the 0x50-byte
//! frame of the input handler, the 0x30-byte one of the angle function with its `f20`..`f22`
//! saves, all restored by the old bodies), the stale argument registers the old bodies leave
//! behind for callees that do not read them (`a2` after the first calls, `a3`), the register
//! garbage of the leaves (`f1`..`f4`, `v1`, `at`).
//!
//! Uncertain: the 64-bit compares of the old bodies (the animation entry against 0x14 and 0x15,
//! the animation ids against the record's) are done on 32 bits; the callees answer sign
//! extended words.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::with_sequence;
use ssx3_game_base::race::rider_handler::{
    RAILSLIDE_CONTROL, RAILSLIDE_MOTION, read_railslide_motion, read_spin_control,
    read_uber_grind_control, with_uber_grind_control,
};
use ssx3_game_base::race::{read_rider, with_rider};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

const ANIM_PLAY_ANIM: u32 = 0x0031_28e8;
/// `Math_Atan(x in f12)`: the angle in `f0`.
const MATH_ATAN: u32 = 0x0031_c228;
/// `Rider_CheckResetPath(rider, flag)`, `Rider_TryStartRailslide(rider, 0x24)`,
/// `Rider_HandleBoostInput(rider, bit, bit)`, `Rider_SetSlew5Target(rider)` (`f12`),
/// `Rider_SetSlew3And4Targets(rider)` (`f12`, `f13`), `Rider_GetMainState(rider)`,
/// `Rider_SetSubState(rider, state)`, `Rider_ResetGrindOrientation(rider)`,
/// `Rider_AddBoost(rider, 1)` (`f12` = amount).
const RIDER_CHECK_RESET_PATH: u32 = 0x0011_6120;
const RIDER_TRY_START_RAILSLIDE: u32 = 0x0010_6848;
const RIDER_HANDLE_BOOST_INPUT: u32 = 0x0011_4130;
const RIDER_SET_SLEW5_TARGET: u32 = 0x0011_3f38;
const RIDER_SET_SLEW3_AND4_TARGETS: u32 = 0x0011_3f88;
const RIDER_SET_SUB_STATE: u32 = 0x0011_fec8;
const RIDER_RESET_GRIND_ORIENTATION: u32 = 0x0011_5640;
const RIDER_ADD_BOOST: u32 = 0x0010_e098;
const RAILSLIDE_PLAY_ENTER_ANIM: u32 = 0x0013_26c8;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The float constants the functions load from the `.lit4` pool, as offsets from `gp`: the four
/// angles of the HUD direction (zero stick, x only up/down, the half turn added and removed for
/// a negative y), the blend's three factors, the uber-grind's axis scale and pose steps and its
/// lean threshold.
const LIT_DIR_X_NEG: i32 = -0x7318;
const LIT_DIR_X_POS: i32 = -0x7314;
const LIT_DIR_ADD: i32 = -0x7310;
const LIT_DIR_SUB: i32 = -0x730c;
const LIT_BLEND_SCALE: i32 = -0x7304;
const LIT_BLEND_STEP: i32 = -0x7300;
const LIT_BLEND_GAIN: i32 = -0x72fc;
const LIT_AXIS_SCALE: i32 = -0x72d8;
const LIT_ENTER_STEP: i32 = -0x72d4;
const LIT_GROUND_STEP: i32 = -0x72d0;
const LIT_RAIL_STEP: i32 = -0x72cc;
const LIT_LEAN_THRESHOLD: i32 = -0x72c8;
const LIT_EXIT_STEP: i32 = -0x72c4;
/// The uber-grind animation records: `0x24` bytes per kind from here (`0x460000 - 0x5fc8`).
const UBER_RECORDS: u32 = 0x0045_a038;
const UBER_RECORD_SIZE: u32 = 0x24;

/// The spin control's rider (`+0x58`, the virtual-base pointer: not a named field). Its phase
/// is `grab_state` (`+4`) and the HUD stick `cur_flip`/`cur_spin` (`+0x18`, `+0x1c`).
const SPIN_RIDER: u32 = 0x58;
/// The uber-grind control's rider (`+8`, not a named field). Its phase (`grind_state`: 0 enter,
/// 1 hold, 2 exit) and kind (`current_grind`) are named.
const UBER_RIDER: u32 = 0x8;
/// The animation record's ids: the hold, lean, interrupt and release animations.
const REC_HOLD: u32 = 0x10;
const REC_LEAN: u32 = 0x14;
const REC_INTERRUPT: u32 = 0x18;
const REC_RELEASE: u32 = 0x1c;
/// The rider's slewed channel of the pose.
const POSE_CHANNEL: usize = 6;
/// The animation sequence's completion flags (`events_set`, `+0xb0`).
const SEQ_FLAGS: u32 = 0xb0;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const MINUS_ONE: u32 = 0xbf80_0000;
/// The uber-grind timer when the level reaches 10.
const UBER_FULL_TIME: f32 = 60.0;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// A float of the `.lit4` pool at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(rd32(c, GP_BASE.wrapping_add(off as u32)))
}

/// The animation model of the rider at `rider`.
fn model_of(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |r| r.rider_anim)
}

/// Aim the rider's pose at `target`, moving by `step` a tick.
fn aim_pose(c: &mut Cpu, rider: u32, target: FpuF32, step: FpuF32) {
    with_rider(c, rider, |r| {
        let pose = &mut r.slewed[POSE_CHANNEL];
        pose.target = target.to_f32();
        pose.rate = step.to_f32();
    });
}

/// The uber-grind control's phase.
fn uber_phase(c: &mut Cpu, this: u32) -> u32 {
    read_uber_grind_control(c, this, |u| u.grind_state as u32)
}

/// The uber-grind control's kind.
fn uber_kind(c: &mut Cpu, this: u32) -> u32 {
    read_uber_grind_control(c, this, |u| u.current_grind as u32)
}

/// A `LoadState(self, iface)` thunk: the object's vtable slot 2 (`{ delta; fn }` at `+0x10`),
/// called with `this = iface + delta`, `self`, the state size and `iface` (in `a3`).
fn load_state(c: &mut Cpu, this: u32, iface: u32, size: u32) -> R<u32> {
    // The loader fills the state object at `this`.
    c.lend_span(this, size, |c| gvcall(c, iface, 0, 2, &[this, size, iface]))
}

// --- Spin. -------------------------------------------------------------------------------------

/// `bool RiderSpinSub_IsTrickAnim14(self)` (0x135f30): phase 4 and the rider's layer 2 animation
/// entry is 0x14.
pub fn rider_spin_sub_is_trick_anim14(c: &mut Cpu, this: u32) -> R<u32> {
    if read_spin_control(c, this, |s| s.grab_state) != 4 {
        return Ok(0);
    }
    let rider = rd32(c, this + SPIN_RIDER);
    let model = model_of(c, rider);
    let anim = ssx3_game_animation::root_rotation::call_layer_anim_entry(c, model, 2)?;
    Ok((anim == 0x14) as u32)
}

/// The sign of a stick axis as the old body computes it: 1.0 above zero, -1.0 below it (or not
/// ordered), exactly 0.0 otherwise.
fn axis_sign(v: FpuF32) -> FpuF32 {
    if !FpuF32::ZERO.le(v) {
        FpuF32(MINUS_ONE)
    } else if FpuF32::ZERO.lt(v) {
        FpuF32::ONE
    } else {
        FpuF32::ZERO
    }
}

/// `float RiderSpinSub_GetHUDDirAngle(input, bool* centred)` (0x135f70): the angle of the stick
/// (`+0x18`, `+0x1c`) in the HUD: the two axis signs; both zero stores 1 in `*centred` and
/// answers 0. Else `*centred` is 0 and, with y at zero, the answer is the left or right
/// constant; otherwise `Math_Atan(sx / sy)`, plus a constant for a negative y with a positive
/// x and minus another for a negative y otherwise.
pub fn rider_spin_sub_get_hud_dir_angle(c: &mut Cpu, input: u32, centred: u32) -> R<FpuF32> {
    let (x, y) = read_spin_control(c, input, |s| {
        (FpuF32::from_f32(s.cur_flip), FpuF32::from_f32(s.cur_spin))
    });
    let sx_ = axis_sign(x);
    let sy = axis_sign(y);
    let both = sx_.eq_s(FpuF32::ZERO) && sy.eq_s(FpuF32::ZERO);
    c.sw(centred, both as u64);
    c.g[V0][0] = both as u64;
    if both {
        return Ok(FpuF32::ZERO);
    }
    if sy.eq_s(FpuF32::ZERO) {
        if sx_.eq_s(FpuF32::ZERO) {
            return Ok(sx_);
        }
        return Ok(if FpuF32::ZERO.le(sx_) {
            lit(c, LIT_DIR_X_POS)
        } else {
            lit(c, LIT_DIR_X_NEG)
        });
    }
    c.f[12] = sx_.div(sy).0;
    gcall(c, MATH_ATAN, [])?;
    let mut angle = FpuF32(c.f[0]);
    if sy.lt(FpuF32::ZERO) {
        if FpuF32::ZERO.lt(sx_) {
            angle = angle + lit(c, LIT_DIR_ADD);
        } else {
            angle = angle - lit(c, LIT_DIR_SUB);
        }
    }
    c.f[12] = angle.0;
    Ok(angle)
}

/// `float RiderSpinSub_GetSpinHUDBlend(input)` (0x136100): the distance of the value (`+0x18`)
/// to the nearest multiple of a step (the scaled value plus a half, floored), scaled, less a
/// half, floored at zero and doubled.
pub fn rider_spin_sub_get_spin_hud_blend(c: &mut Cpu, input: u32) -> FpuF32 {
    let v = read_spin_control(c, input, |s| FpuF32::from_f32(s.cur_flip));
    let scale = lit(c, LIT_BLEND_SCALE);
    let t = v * scale + HALF;
    let mut floor = FpuF32::from_i32(t.to_i32());
    if t.lt(floor) {
        floor = floor - FpuF32::ONE;
    }
    let step = lit(c, LIT_BLEND_STEP);
    let gain = lit(c, LIT_BLEND_GAIN);
    let d = (v - floor * step).abs() * gain - HALF;
    let m = d.max(FpuF32::ZERO);
    m + m
}

/// `RiderSpinSub_LoadState(self, iface)` (0x136230): the interface's slot 2 with size 0x58.
pub fn rider_spin_sub_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<u32> {
    load_state(c, this, iface, 0x58)
}

// --- Uber grind. -------------------------------------------------------------------------------

/// Start `anim` on the rider's model (flags 0, `f12` = -1.0).
fn play_anim(c: &mut Cpu, this: u32, anim: u32) -> R<()> {
    let rider = rd32(c, this + UBER_RIDER);
    let model = model_of(c, rider);
    c.f[12] = MINUS_ONE;
    gcall(c, ANIM_PLAY_ANIM, [model, anim, 0])?;
    Ok(())
}

/// Start `anim`, run its sequence at speed 1.0 and move the sub-state to `phase`.
fn start_phase(c: &mut Cpu, this: u32, anim: u32, phase: u32) -> R<()> {
    play_anim(c, this, anim)?;
    let rider = rd32(c, this + UBER_RIDER);
    let model = model_of(c, rider);
    let seq = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, model, 2)?;
    with_sequence(c, seq, |q| q.time_scale = FpuF32::ONE.to_f32());
    with_uber_grind_control(c, this, |u| u.grind_state = phase as i32);
    Ok(())
}

/// The layer 2 animation of the rider has finished.
fn layer_finished(c: &mut Cpu, this: u32) -> R<bool> {
    let rider = rd32(c, this + UBER_RIDER);
    let model = model_of(c, rider);
    Ok(
        ssx3_game_animation::anim_pose::call_anim_controller_is_layer_anim_finished(c, model, 2)?
            != 0,
    )
}

/// Phase 0: aim the pose at zero and, once the entry animation is finished, start the holding
/// animation.
fn uber_enter(c: &mut Cpu, this: u32, rec: u32) -> R<()> {
    let rider = rd32(c, this + UBER_RIDER);
    let step = lit(c, LIT_ENTER_STEP);
    aim_pose(c, rider, FpuF32::ZERO, step);
    if layer_finished(c, this)? {
        let anim = rd32(c, rec + REC_HOLD);
        start_phase(c, this, anim, 1)?;
    }
    Ok(())
}

/// Phase 1: leave for the release animation when the input's kind changed or the rider is no
/// longer in a state the grind continues in; else steer the pose and pick the hold or lean
/// animation.
fn uber_hold(c: &mut Cpu, this: u32, rec: u32, input: u32) -> R<()> {
    let inp = rd32(c, input);
    let kind = uber_kind(c, this);
    let sel = ((inp << 9) as i32) >> 24;
    let mut release = sel as u32 != kind;
    if !release {
        let rider = rd32(c, this + UBER_RIDER);
        release = crate::rider_accessors::call_get_main_state(c, rider)? == 0;
    }
    if release {
        let anim = rd32(c, rec + REC_RELEASE);
        return start_phase(c, this, anim, 2);
    }
    let rider = rd32(c, this + UBER_RIDER);
    let model = model_of(c, rider);
    let id = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, model, 2)?;
    if id == rd32(c, rec + REC_INTERRUPT) && !layer_finished(c, this)? {
        return Ok(());
    }
    uber_pose(c, this, rec)
}

/// Hold with unchanged input: aim the pose at the rail's target on a railslide (main state 4),
/// else at 0, then pick the hold or lean animation by the pose's size.
fn uber_pose(c: &mut Cpu, this: u32, rec: u32) -> R<()> {
    let rider = rd32(c, this + UBER_RIDER);
    if crate::rider_accessors::call_get_main_state(c, rider)? == 4 {
        let rider = rd32(c, this + UBER_RIDER);
        let step = lit(c, LIT_RAIL_STEP);
        let handler = read_rider(c, rider, |r| r.rider_handler);
        let target = read_railslide_motion(c, handler + RAILSLIDE_MOTION, |m| m.rail_off_center);
        aim_pose(c, rider, FpuF32::from_f32(target), step);
    } else {
        let rider = rd32(c, this + UBER_RIDER);
        let step = lit(c, LIT_GROUND_STEP);
        aim_pose(c, rider, FpuF32::ZERO, step);
    }
    let rider = rd32(c, this + UBER_RIDER);
    let model = model_of(c, rider);
    let current = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, model, 2)?;
    let threshold = lit(c, LIT_LEAN_THRESHOLD);
    let rider = rd32(c, this + UBER_RIDER);
    let pose = FpuF32::from_f32(read_rider(c, rider, |r| r.slewed[POSE_CHANNEL].cur)).abs();
    let anim = if pose.lt(threshold) {
        rd32(c, rec + REC_HOLD)
    } else {
        rd32(c, rec + REC_LEAN)
    };
    if anim != current {
        play_anim(c, this, anim)?;
    }
    Ok(())
}

/// Phase 2: aim the pose at zero and, once the release animation (entry 0x15) is finished and
/// its sequence flag set, put the rider back in the railslide or the ordinary sub-state, chain
/// the metric, give the boost and count the level (a full level sets the timer).
fn uber_exit(c: &mut Cpu, this: u32) -> R<()> {
    let rider = rd32(c, this + UBER_RIDER);
    let step = lit(c, LIT_EXIT_STEP);
    aim_pose(c, rider, FpuF32::ZERO, step);
    let rider = rd32(c, this + UBER_RIDER);
    let model = model_of(c, rider);
    let entry = ssx3_game_animation::root_rotation::call_layer_anim_entry(c, model, 2)?;
    if entry == 0x15 && !layer_finished(c, this)? {
        let rider = rd32(c, this + UBER_RIDER);
        let model = model_of(c, rider);
        let seq = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, model, 2)?;
        let flags = seq + SEQ_FLAGS;
        if c.peek_at(&[flags], |c| {
            crate::handplantcontrol_6::call_flags64_test(c, flags, 0)
        })? == 0
        {
            return Ok(());
        }
    }
    let rider = rd32(c, this + UBER_RIDER);
    if crate::rider_accessors::call_get_main_state(c, rider)? == 4 {
        let rider = rd32(c, this + UBER_RIDER);
        let handler = read_rider(c, rider, |r| r.rider_handler);
        gcall(
            c,
            RAILSLIDE_PLAY_ENTER_ANIM,
            [handler + RAILSLIDE_CONTROL, 0],
        )?;
        let rider = rd32(c, this + UBER_RIDER);
        crate::rider_main_state::call_rider_set_sub_state(c, rider, 7)?;
    } else {
        let rider = rd32(c, this + UBER_RIDER);
        gcall(c, RIDER_RESET_GRIND_ORIENTATION, [rider, 0])?;
        let rider = rd32(c, this + UBER_RIDER);
        let state = crate::rider_accessors::call_get_main_state(c, rider)?;
        let rider = rd32(c, this + UBER_RIDER);
        gcall(
            c,
            RIDER_SET_SUB_STATE,
            [rider, if state == 1 { 5 } else { 0 }],
        )?;
    }
    let rider = rd32(c, this + UBER_RIDER);
    let (stance, metrix) = read_rider(c, rider, |r| (r.railslide_mode as u32, r.metrix));
    crate::ridermetrix_3::call_chain_uber_grind(c, metrix, stance)?;
    let rider = rd32(c, this + UBER_RIDER);
    c.f[12] = c.f[0];
    gcall(c, RIDER_ADD_BOOST, [rider, 1])?;
    let rider = rd32(c, this + UBER_RIDER);
    with_rider(c, rider, |r| {
        if r.uber_level < 10 {
            r.uber_level += 1;
            if r.uber_level == 10 {
                r.uber_timer = UBER_FULL_TIME;
            }
        }
    });
    Ok(())
}

/// `void RiderUberGrindSub_HandleInput(self, input)` (0x136508): the input word (`*input`) has
/// the reset-path flag (bit 12), the boost bits (13, 14), the signed 6-bit axis (bits 23..28)
/// and the signed 8-bit kind (bits 15..22). Returns on a reset path, or on a new railslide
/// (playing the interrupt animation if the phase was the hold); else applies the boost and
/// steering input and runs the phases in order (enter, then hold if it is now the hold, then
/// exit if it is now the exit).
pub fn rider_uber_grind_sub_handle_input(c: &mut Cpu, this: u32, input: u32) -> R<()> {
    let rider = rd32(c, this + UBER_RIDER);
    let inp = rd32(c, input);
    if gcall(
        c,
        RIDER_CHECK_RESET_PATH,
        [rider, ((inp as i32) >> 12) as u32 & 1],
    )? != 0
    {
        return Ok(());
    }
    let kind = uber_kind(c, this);
    let rec = kind
        .wrapping_mul(UBER_RECORD_SIZE)
        .wrapping_add(UBER_RECORDS);
    let rider = rd32(c, this + UBER_RIDER);
    if gcall(c, RIDER_TRY_START_RAILSLIDE, [rider, 0x24])? != 0 {
        if uber_phase(c, this) == 1 {
            let anim = rd32(c, rec + REC_INTERRUPT);
            play_anim(c, this, anim)?;
        }
        return Ok(());
    }
    let inp = rd32(c, input);
    let rider = rd32(c, this + UBER_RIDER);
    gcall(
        c,
        RIDER_HANDLE_BOOST_INPUT,
        [
            rider,
            ((inp as i32) >> 14) as u32 & 1,
            ((inp as i32) >> 13) as u32 & 1,
        ],
    )?;
    let inp = rd32(c, input);
    let axis = ((inp << 3) as i32) >> 26;
    let scale = lit(c, LIT_AXIS_SCALE);
    let rider = rd32(c, this + UBER_RIDER);
    c.f[12] = (FpuF32::from_i32(axis) * scale).0;
    gcall(c, RIDER_SET_SLEW5_TARGET, [rider])?;
    let rider = rd32(c, this + UBER_RIDER);
    c.f[12] = 0;
    c.f[13] = 0;
    gcall(c, RIDER_SET_SLEW3_AND4_TARGETS, [rider])?;
    if uber_phase(c, this) == 0 {
        uber_enter(c, this, rec)?;
    }
    if uber_phase(c, this) == 1 {
        uber_hold(c, this, rec, input)?;
    }
    if uber_phase(c, this) == 2 {
        uber_exit(c, this)?;
    }
    Ok(())
}

/// `RiderUberGrindSub_LoadState(self, iface)` (0x136920): the interface's slot 2 with size 8.
pub fn rider_uber_grind_sub_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<u32> {
    load_state(c, this, iface, 0x8)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_spin_sub_is_trick_anim14(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_spin_sub_is_trick_anim14(c, arg(c, 0));
    done(c, ra, r);
}

/// The HUD angle answers its float in `f0`.
fn a_rider_spin_sub_get_hud_dir_angle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (input, centred) = (arg(c, 0), arg(c, 1));
    if let Ok(v) = rider_spin_sub_get_hud_dir_angle(c, input, centred) {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_spin_sub_get_spin_hud_blend(c: &mut Cpu) {
    let input = arg(c, 0);
    c.f[0] = rider_spin_sub_get_spin_hud_blend(c, input).0;
    ret(c);
}

fn a_rider_spin_sub_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_spin_sub_load_state(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_rider_uber_grind_sub_handle_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_uber_grind_sub_handle_input(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_rider_uber_grind_sub_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_uber_grind_sub_load_state(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// RiderSpinSub_GetSpinHUDBlend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_spin_sub_get_spin_hud_blend(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00136100;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_spin_sub_get_spin_hud_blend)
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
        let input = x0;
        c.f[0] = rider_spin_sub_get_spin_hud_blend(c, input).0;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderSpinSub_GetHUDDirAngle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_spin_sub_get_hud_dir_angle(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00135f70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_spin_sub_get_hud_dir_angle)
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
        let (input, centred) = (x0, x1);
        if let Ok(v) = rider_spin_sub_get_hud_dir_angle(c, input, centred) {
            c.f[0] = v.0;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_5f30,
        a_rider_spin_sub_is_trick_anim14,
        "RiderSpinSub_IsTrickAnim14",
    ),
    (
        0x0013_5f70,
        a_rider_spin_sub_get_hud_dir_angle,
        "RiderSpinSub_GetHUDDirAngle",
    ),
    (
        0x0013_6100,
        a_rider_spin_sub_get_spin_hud_blend,
        "RiderSpinSub_GetSpinHUDBlend",
    ),
    (
        0x0013_6230,
        a_rider_spin_sub_load_state,
        "RiderSpinSub_LoadState",
    ),
    (
        0x0013_6508,
        a_rider_uber_grind_sub_handle_input,
        "RiderUberGrindSub_HandleInput",
    ),
    (
        0x0013_6920,
        a_rider_uber_grind_sub_load_state,
        "RiderUberGrindSub_LoadState",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::{Rider, rider_handler::RailslideMotion, with_rider};

    // The control fields the fixtures write raw.
    const SPIN_PHASE: u32 = 0x4;
    const HUD_X: u32 = 0x18;
    const HUD_Y: u32 = 0x1c;
    const UBER_PHASE: u32 = 0x0;
    const UBER_KIND: u32 = 0x4;

    // The offsets of typed fields, to fill the block.
    const RIDER_POSE: u32 = 0x238;
    const RIDER_UBER_LEVEL: u32 = 0x2f4;
    const RIDER_STATE_RECORD: u32 = 0x77c;
    const RIDER_MODEL: u32 = 0x784;
    const RIDER_METRIX: u32 = 0x790;
    const RECORD_RAIL_POSE_TARGET: u32 = 0xc8;

    const SEEDS: u32 = 150;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x61e0;
    const MAGIC: u32 = 0x5e07_001e;
    /// Where the wrappers store `v0` / `f0`, the call counter, the animation id and entry the
    /// animation queries answer, and the script of random words the scripted callees answer
    /// from.
    const RESULT: u32 = DATA + 0x6280;
    const COUNTER: u32 = DATA + 0x6288;
    const ANSWER_ID: u32 = DATA + 0x628c;
    const ANSWER_ENTRY: u32 = DATA + 0x6290;
    const SCRIPT: u32 = DATA + 0x62a0;
    /// The pose the animation id query leaves the rider with; the one before goes here.
    const OTHER_POSE: u32 = DATA + 0x6294;
    /// Fixture data: the sub-state object, the rider, the animation model, the state record,
    /// the metrics, the sequence, the interface and its vtable, the input word and the output.
    const SELF: u32 = DATA + 0x10000;
    const RIDER: u32 = DATA + 0x12000;
    const MODEL: u32 = DATA + 0x14000;
    const RECORD: u32 = DATA + 0x15000;
    const METRIX: u32 = DATA + 0x16000;
    const SEQ: u32 = DATA + 0x17000;
    const IFACE: u32 = DATA + 0x18000;
    const VT: u32 = DATA + 0x18100;
    const INPUT: u32 = DATA + 0x19000;
    const OUT: u32 = DATA + 0x1a000;
    /// A guest function with an override slot, used as the vtable method.
    const VMETH: u32 = 0x0011_d660;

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

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 6 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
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

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name));
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_anim_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| {
            // Swap the pose: a value read before this call is not the one after it.
            let other = f32::from_bits(c.bus.read32(OTHER_POSE));
            let before = with_rider(c, RIDER, |r| {
                std::mem::replace(&mut r.slewed[POSE_CHANNEL].cur, other)
            });
            put32(c, OTHER_POSE, before.to_bits());
            c.bus.read32(ANSWER_ID)
        };
        fake_anim_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| c.bus.read32(ANSWER_ENTRY);
        fake_sequence s10 OVERRIDE_00311B20 f_00311b20__generated |_| SEQ;
        fake_finished s10 OVERRIDE_00312AE8 f_00312ae8__generated |c| scripted(c) % 2;
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated scripted;
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let w = c.f[12].wrapping_mul(0x9e37_79b1) ^ 0x1357_9bdf;
            c.f[0] = normal(w);
            0
        };
        fake_reset_path s00 OVERRIDE_00116120 f_00116120__generated |c| (scripted(c) % 5 == 0) as u32;
        fake_try_rail s00 OVERRIDE_00106848 f_00106848__generated |c| (scripted(c) % 3 == 0) as u32;
        fake_boost_input s00 OVERRIDE_00114130 f_00114130__generated scripted;
        fake_slew5 s00 OVERRIDE_00113F38 f_00113f38__generated scripted;
        fake_slew34 s00 OVERRIDE_00113F88 f_00113f88__generated scripted;
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            [0, 1, 4, 4, 2, 5, 0, 4][scripted(c) as usize % 8]
        };
        fake_set_sub_state s00 OVERRIDE_0011FEC8 f_0011fec8__generated scripted;
        fake_reset_orient s00 OVERRIDE_00115640 f_00115640__generated scripted;
        fake_chain s00 OVERRIDE_00119958 f_00119958__generated |c| {
            let w = scripted(c) ^ c.g[A1][0] as u32;
            c.f[0] = normal(w);
            0
        };
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated scripted;
        fake_flags_test s01 OVERRIDE_001446A0 f_001446a0__generated |c| scripted(c) % 2;
        fake_play_enter s01 OVERRIDE_001326C8 f_001326c8__generated scripted;
        fake_vmeth s00 OVERRIDE_0011D660 f_0011d660__generated scripted;
    }

    /// A scrambled machine at `entry`, the fakes armed with a script of random words, the
    /// stack window zeroed (the old body reads stack words it never wrote), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_001e ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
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

    /// Wrap a register body so its `v0` or `f0` reaches RAM (the oracle compares RAM).
    macro_rules! wrapped_v0 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }
    macro_rules! wrapped_f0 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    wrapped_v0!(new_trick14, a_rider_spin_sub_is_trick_anim14);
    wrapped_f0!(new_hud_angle, a_rider_spin_sub_get_hud_dir_angle);
    wrapped_f0!(new_hud_blend, a_rider_spin_sub_get_spin_hud_blend);
    wrapped_v0!(new_spin_load_state, a_rider_spin_sub_load_state);
    wrapped_v0!(new_uber_load_state, a_rider_uber_grind_sub_load_state);

    /// The world of the sub-state fixtures: the object at `SELF` with the rider pointer at
    /// `rider_off`, the rider with its model, state record and metrics.
    fn world(c: &mut Cpu, r: &mut Rng, rider_off: u32) {
        fill(c, r, SELF, 0x60);
        fill(c, r, RIDER, 0x900);
        fill(c, r, MODEL, 0x40);
        fill(c, r, RECORD, 0x300);
        put32(c, SELF + rider_off, RIDER);
        put32(c, RIDER + RIDER_MODEL, MODEL);
        put32(c, RIDER + RIDER_STATE_RECORD, RECORD);
        put32(c, RIDER + RIDER_METRIX, METRIX);
    }

    // --- Spin. ---------------------------------------------------------------------------------

    // Branches: the phase 4 (query, answer 1 for entry 0x14) or not (0).
    #[test]
    fn rider_spin_sub_is_trick_anim14_boundary() {
        run(new_trick14, 0x0013_5f30, SEEDS, &|c, r, _| {
            world(c, r, SPIN_RIDER);
            put32(c, SELF + SPIN_PHASE, pick(r, &[4, 2, 4, 4, 0, 3]));
            put32(
                c,
                ANSWER_ENTRY,
                pick(r, &[0x14, 0x13, 0x14, 0x14, 0, 0x114, 0xffff_ffff]),
            );
            args(c, &[SELF]);
        });
    }

    /// The HUD fixture: the stick at `INPUT`, the output word at `OUT`, the angle constants.
    fn hud_fixture(c: &mut Cpu, r: &mut Rng) {
        let axis = [0.0, -0.0, 1.5, -2.5, 0.25, -0.75, 3.0, 1.0e-40, -1.0e-40];
        put32(c, INPUT + HUD_X, fpick(r, &axis));
        put32(c, INPUT + HUD_Y, fpick(r, &axis));
        for off in [LIT_DIR_X_NEG, LIT_DIR_X_POS, LIT_DIR_ADD, LIT_DIR_SUB] {
            put32(
                c,
                GAME_GP.wrapping_add(off as u32),
                fpick(r, &[1.5707964, -1.5707964, 3.1415927, 0.5]),
            );
        }
        put32(c, OUT, 0xdead_beef);
        args(c, &[INPUT, OUT]);
    }

    // Branches: x and y each positive, negative (or not ordered: NaN edge case), zero or a
    // denormal (zero); both zero (flag 1, answer 0); y zero with x positive and negative
    // (constants); y nonzero with `Math_Atan` and y negative with x positive (added), x
    // negative or zero (subtracted), y positive (plain).
    #[test]
    fn rider_spin_sub_get_hud_dir_angle_boundary() {
        run(new_hud_angle, 0x0013_5f70, 300, &|c, r, _| {
            hud_fixture(c, r)
        });
    }

    // Branches: the value's scaled half-shifted sum positive, negative with a fraction (the
    // floor steps down), integral or an edge case; the maximum picks the difference or zero.
    #[test]
    fn rider_spin_sub_get_spin_hud_blend_boundary() {
        run(new_hud_blend, 0x0013_6100, 300, &|c, r, _| {
            put32(
                c,
                INPUT + HUD_X,
                fpick(r, &[0.0, 0.3, -0.3, 1.7, -1.7, 2.0, -2.0, 7.25, -0.5, 0.5]),
            );
            put32(
                c,
                GAME_GP.wrapping_add(LIT_BLEND_SCALE as u32),
                fpick(r, &[1.0, 2.0, 0.5, -1.0, 0.31830987]),
            );
            put32(
                c,
                GAME_GP.wrapping_add(LIT_BLEND_STEP as u32),
                fpick(r, &[1.0, 0.5, 3.1415927, 2.0]),
            );
            put32(
                c,
                GAME_GP.wrapping_add(LIT_BLEND_GAIN as u32),
                fpick(r, &[1.0, 2.0, 4.0, 0.318]),
            );
            args(c, &[INPUT]);
        });
    }

    /// A `LoadState` fixture: the interface object whose vtable slot 2 is a fake method with a
    /// random `this` delta (sometimes negative), the object and an interface pointer.
    fn load_state_fixture(c: &mut Cpu, r: &mut Rng) {
        put32(c, IFACE, VT);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VT + 0x10, delta as u16);
        put32(c, VT + 0x14, VMETH);
        args(c, &[SELF, IFACE]);
    }

    // The thunk: the vtable call with `this = iface + delta`, `self`, the size and `iface`;
    // the callee's answer (through RAM). One branch (a tail call).
    #[test]
    fn rider_spin_sub_load_state_boundary() {
        run(new_spin_load_state, 0x0013_6230, SEEDS, &|c, r, _| {
            load_state_fixture(c, r)
        });
    }

    #[test]
    fn rider_uber_grind_sub_load_state_boundary() {
        run(new_uber_load_state, 0x0013_6920, SEEDS, &|c, r, _| {
            load_state_fixture(c, r)
        });
    }

    // --- Uber grind. ---------------------------------------------------------------------------

    /// The input handler's fixture: the phase 0, 1, 2 or other, the kind 0..2 with its animation
    /// record (ids drawn from a small set so the animation queries sometimes equal them), the
    /// input word (the signed kind field equal to the kind or not, random axis and flag bits),
    /// the rider's level, pose and the record's rail target.
    fn uber_fixture(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        world(c, r, UBER_RIDER);
        fill(c, r, SEQ, 0x100);
        let phase = pick(r, &[0, 1, 1, 2, 2, 3, 1, 0]);
        let kind = pick(r, &[0, 1, 2]);
        put32(c, SELF + UBER_PHASE, phase);
        put32(c, SELF + UBER_KIND, kind);
        let ids = [0x20, 0x21, 0x22, 0x23, 0x24];
        let rec = UBER_RECORDS + kind * UBER_RECORD_SIZE;
        let mut rec_ids = [0u32; 4];
        for (i, off) in [REC_HOLD, REC_LEAN, REC_INTERRUPT, REC_RELEASE]
            .into_iter()
            .enumerate()
        {
            rec_ids[i] = pick(r, &ids);
            put32(c, rec + off, rec_ids[i]);
        }
        put32(c, ANSWER_ID, pick(r, &rec_ids));
        put32(
            c,
            ANSWER_ENTRY,
            pick(r, &[0x15, 0x15, 0x14, 0x12, 0xffff_ffff]),
        );
        let sel = if r.next_u32() % 4 == 0 {
            r.next_u32() & 0xff
        } else {
            kind
        };
        let word = (r.next_u32() & !(0xff << 15)) | (sel << 15);
        put32(c, INPUT, word);
        put32(
            c,
            RIDER + RIDER_UBER_LEVEL,
            pick(r, &[0, 5, 8, 9, 10, 11, 0xffff_fffe]),
        );
        put32(
            c,
            RIDER + RIDER_POSE,
            fpick(r, &[0.0, 0.05, -0.05, 0.5, -0.5, 1.0]),
        );
        put32(c, OTHER_POSE, fpick(r, &[0.0, 0.05, -0.05, 0.5, -0.5, 1.0]));
        put32(c, RECORD + RECORD_RAIL_POSE_TARGET, r.edge_f32());
        for (off, vals) in [
            (LIT_AXIS_SCALE, &[0.032258064f32, 1.0, -0.5][..]),
            (LIT_ENTER_STEP, &[0.058333337, 0.1]),
            (LIT_GROUND_STEP, &[0.058333337, 0.2]),
            (LIT_RAIL_STEP, &[0.058333337, 0.3]),
            (LIT_LEAN_THRESHOLD, &[0.1, 0.0, 0.5]),
            (LIT_EXIT_STEP, &[0.058333337, 0.4]),
        ] {
            put32(c, GAME_GP.wrapping_add(off as u32), fpick(r, vals));
        }
        hold_live::<Rider>(c, RIDER);
        hold_live::<RailslideMotion>(c, RECORD + RAILSLIDE_MOTION);
        args(c, &[SELF, INPUT]);
    }

    // Branches: the reset path (return); a new railslide in phase 1 (interrupt animation) or
    // another phase; the boost and steering calls; enter (phase 0: finished or not, falling into
    // the hold); hold (the kind changed, or the main state gone: release; the interrupt
    // animation finished or not; the pose on a railslide or not, hold or lean by the pose size
    // after the animation query, which moves it, animation changed or not); exit (entry 0x15 unfinished with the flag set or not; railslide
    // or the ordinary sub-state, airborne or not; the level below 10, reaching 10 or not).
    #[test]
    fn rider_uber_grind_sub_handle_input_boundary() {
        run(
            a_rider_uber_grind_sub_handle_input,
            0x0013_6508,
            400,
            &|c, r, seed| uber_fixture(c, r, seed),
        );
    }
}
