//! `src/ai/rider.cpp` and `src/ai/ai.cpp`, native (cluster n7, list `list-n7-ai-rider-13`):
//! `Rider_SetSlew3And4Targets` (`cRider::setupCrouchBrake`), `Rider_HandleBoostInput`
//! (`cRider::setupBoostWarp`), `Rider_UpdateTweakLayerAnim` (`cRider::checkForPunch`),
//! `Rider_BeginFrame` and `Rider_UpdateImpacts`.
//!
//! The rider's named fields go through the typed `Rider` (`read_rider` / `with_rider`); its
//! animation controller and the sequences stay in guest RAM at their layout, through the named
//! offsets below; every temporary of the old bodies (the FPU registers, the
//! stack scratch, the saved registers) is a Rust value.
//!
//! Floats: FPU code goes through [`FpuF32`] in the old operation order, the VU0 vector code
//! (impulse decay, side negation, the dot product of the slew) through [`VuF32`] lane by lane.
//! The `.lit4` constants are read through `gp` as the old bodies do (they follow the tick rate).
//! `Rider_SetSlew3And4Targets` keeps the rate conversion of the old port (`rate_step_60`,
//! `smoothing_60`: the identity at 60 Hz).
//!
//! `f12`/`f13`: the tweak function leaves `f12` at -1.0 / a `.lit4` value before the calls that
//! take them and `f12`/`f13` at the weight and fade time for `AnimSequence_SetWeightFade`; the
//! typed body writes them at the same points, so later calls see what the old body left.
//!
//! Not reproduced on purpose: cycle charges, the old frames and register saves, FPR/VU leftovers,
//! the stack scratch (`sq v0, sp`). Kernel services: none.

use crate::abi::{arg, arg64, farg, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use crate::rider_19::rider_probe_ground_at;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::skel_bone;
use ssx3_game_base::anim::{read_sequence, with_anim, with_sequence};
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::nash::read_hash;
use ssx3_game_base::race::rider_handler::{CHEAT_FX, WIPEOUT_MOTION, read_wipeout_motion};
use ssx3_game_base::race::{GameModule, OverlapList, read_air_predictor, read_rider, with_rider};
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Rider_ProbeGround(r, &pos)`: called through its value core (the position by value); the
/// tests drop the old body's call.
#[cfg(test)]
const PROBE_GROUND: u32 = 0x0012_42b0;
const RECORD_CHEAT_CODE_INPUT: u32 = 0x002f_6ac8;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_START_BOOST_SOUND: u32 = 0x0029_8d90;
const AUDIO_PLAY_BOOST_EMPTY_SOUND: u32 = 0x0029_9368;
const AUDIO_STOP_BOOST_SOUND: u32 = 0x0029_92d8;

// --- Offsets and constants. --------------------------------------------------------------------

// Tweak animations (the controller's sequence records).
const SEQ_FLAGS: u32 = 0xb0;
const ANIM_BOTH: u32 = 0x142;
const ANIM_LEFT: u32 = 0x143;
const ANIM_RIGHT: u32 = 0x144;
const ANIM_BOTH_FROM: u32 = 0x145;
const ANIM_LEFT_OUT: u32 = 0x146;
const ANIM_RIGHT_OUT: u32 = 0x147;
const STATE_BOTH: u32 = 3;
const STATE_ONE: u32 = 0xd;
const MINUS_ONE: u32 = 0xbf80_0000;

// BeginFrame / UpdateImpacts. `BOUNDS` is handed to the overlap gather as a pointer; `0xa30` is
// in the collide-info block, which the rider struct leaves in guest RAM.
const BOUNDS: u32 = 0x400;
const COUNTER_A30: u32 = 0xa30;
const APP_MODULE: u32 = 0x84;
#[cfg(test)]
const TREE_STAMP: u32 = 0xa0;
const CONTROL_MODE: u32 = 0x70;
const DEFAULT_MODEL_OFFSET: u32 = 0x0050_0000 - 0xee0;

// `.lit4` words (`gp - n`).
const LIT_BRAKE_RELEASE_STEP: u32 = 0x7c20;
const LIT_CROUCH_RELEASE_STEP: u32 = 0x7c1c;
const LIT_CROUCH_FLOOR: u32 = 0x7c18;
const LIT_CROUCH_K: u32 = 0x7c14;
const LIT_CROUCH_FLOOR_STEP: u32 = 0x7c10;
const LIT_SMALL: u32 = 0x7c0c;
const LIT_LOW: u32 = 0x7c08;
const LIT_BRAKE_LO: u32 = 0x7c04;
const LIT_BRAKE_K: u32 = 0x7c00;
const LIT_TWO_THIRDS: u32 = 0x7bfc;
const LIT_ONE_THIRD: u32 = 0x7bf8;
const LIT_DRAIN: u32 = 0x7bf4;
const LIT_FADE_BOTH: u32 = 0x7b24;
const LIT_BLEND_STEP: u32 = 0x7b20;
const LIT_FADE_ONE: u32 = 0x7b1c;
const LIT_FINISH_STEP: u32 = 0x7920;
const LIT_IMPULSE_DECAY: u32 = 0x791c;
const LIT_ACCUM_DECAY: u32 = 0x7918;
const LIT_ACCUM2_DECAY: u32 = 0x7914;
const GP_APP: u32 = 0x848;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// The four-lane dot product the old body builds in `vf4.x` (`vmul`, `adda.x`, `madda.x`,
/// `madd.x` with `vf6.x = 1`).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

fn smoothing_60(c: &mut Cpu, a: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        a
    } else {
        let a = a.to_f32();
        FpuF32::from_f32(1.0 - (1.0 - a).powf(60.0 / hz as f32))
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_SetSlew3And4Targets. ----------------------------------------------------------------

/// `void Rider_SetSlew3And4Targets(Rider* r, float crouch /*f12*/, float brake /*f13*/)`
/// (0x113f88): crouch and brake exclude each other: while one is asked for and the other is still
/// non-zero, only the other is sent to 0. Otherwise the crouch slew gets `crouch` (0 while
/// braking) with a step proportional to the distance (floored), and the brake slew gets `brake`,
/// signed by the lean side, cleared while crouching or moving backward, with a step
/// `k * min(max(|d|, lo), 1)`.
pub fn rider_set_slew3_and4_targets(c: &mut Cpu, r: u32, crouch: FpuF32, brake: FpuF32) {
    let zero = FpuF32::ZERO;
    let mut crouch = crouch;
    let mut brake = brake;
    let (brake_cur, crouch_cur, lean, vel, forward) = read_rider(c, r, |x| {
        (
            FpuF32::from_f32(x.slewed[3].cur),
            FpuF32::from_f32(x.slewed[4].cur),
            FpuF32::from_f32(x.slewed[0].cur),
            lanes(x.velocity),
            lanes(x.ground_forward),
        )
    });

    // Crouching asked for while still braking: release the brake first.
    if zero.lt(crouch) && !brake_cur.eq_s(zero) {
        let raw = lit(c, LIT_BRAKE_RELEASE_STEP);
        let step = rate_step_60(c, raw);
        with_rider(c, r, |x| {
            x.slewed[3].target = 0.0;
            x.slewed[3].rate = step.to_f32();
        });
        return;
    }
    // Braking asked for while still crouched: stand up first.
    if zero.lt(brake) && !crouch_cur.eq_s(zero) {
        let raw = lit(c, LIT_CROUCH_RELEASE_STEP);
        let step = rate_step_60(c, raw);
        with_rider(c, r, |x| {
            x.slewed[4].target = 0.0;
            x.slewed[4].rate = step.to_f32();
        });
        return;
    }

    // Slew #4 (crouch): no crouching while the brake is still on.
    if zero.lt(crouch) && !brake_cur.eq_s(zero) {
        crouch = zero;
    }
    let delta = crouch - crouch_cur;
    let floor = lit(c, LIT_CROUCH_FLOOR);
    let dist = delta.abs();
    let step = if floor.le(dist) {
        let raw = lit(c, LIT_CROUCH_K);
        dist * smoothing_60(c, raw)
    } else {
        let raw = lit(c, LIT_CROUCH_FLOOR_STEP);
        rate_step_60(c, raw)
    };

    // Slew #3 (brake): cleared while crouching or moving backward.
    with_rider(c, r, |x| {
        x.slewed[4].target = crouch.to_f32();
        x.slewed[4].rate = step.to_f32();
    });
    if zero.lt(brake) {
        if zero.lt(crouch_cur) {
            brake = zero;
        } else if fpu_of(vdot(vel, forward)).lt(zero) {
            brake = zero;
        }
    }

    // Powerslide side: flip the target when leaning the other way.
    let small = lit(c, LIT_SMALL);
    let size = brake_cur.abs();
    let mut flip = false;
    let mut checked = false;
    if size.le(small) {
        flip = lean.lt(zero);
        checked = flip;
    }
    if !checked {
        let lo = lit(c, LIT_LOW);
        if brake_cur.lt(lo) {
            flip = lean.lt(small);
        }
    }
    if flip {
        brake = -brake;
    }
    let delta = brake - brake_cur;

    let lo = lit(c, LIT_BRAKE_LO);
    let dist = delta.abs();
    let one = FpuF32::ONE;
    let above = lo.le(dist);
    let clamped = if above { dist.min(one) } else { lo };
    let raw = lit(c, LIT_BRAKE_K);
    let step = if above && !one.lt(dist) {
        clamped * smoothing_60(c, raw)
    } else {
        rate_step_60(c, clamped * raw)
    };
    with_rider(c, r, |x| {
        x.slewed[3].target = brake.to_f32();
        x.slewed[3].rate = step.to_f32();
    });
}

fn fpu_of(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn a_rider_set_slew3_and4_targets(c: &mut Cpu) {
    let (r, crouch, brake) = (arg(c, 0), farg(c, 0), farg(c, 1));
    rider_set_slew3_and4_targets(c, r, crouch, brake);
    c.pc = c.g[RA][0] as u32;
}

// --- Rider_HandleBoostInput. -------------------------------------------------------------------

/// `void Rider_HandleBoostInput(Rider* r, int held, int pressed)` (0x114130): the boost button.
/// A press is recorded for the cheat-code reader. While boost is held with meter left, the first
/// tick picks the level from the meter (> 2/3: 1, > 1/3: 0.625, else 0.25) and starts the boost
/// sound; the meter then drains by a fixed step per tick when `+0x2e8 == 0`, `+0x304` is set and
/// `+0x2f4 < 10`. Held with an empty meter, a press plays the "empty" sound. Otherwise a running
/// boost sound is stopped and the level cleared.
pub fn rider_handle_boost_input(c: &mut Cpu, r: u32, held: bool, pressed: u64) -> R<()> {
    let zero = FpuF32::ZERO;
    if pressed != 0 {
        let pad = read_rider(c, r, |x| x.rider_handler);
        let cheat = pad.wrapping_add(CHEAT_FX);
        c.lend_at(&[cheat], |c| gcall(c, RECORD_CHEAT_CODE_INPUT, [cheat, 0]))?;
    }
    if held {
        let meter = FpuF32::from_f32(read_rider(c, r, |x| x.boost_power_bar));
        if zero.lt(meter) {
            if FpuF32::from_f32(read_rider(c, r, |x| x.boost_strength)).eq_s(zero) {
                let level = if lit(c, LIT_TWO_THIRDS).lt(meter) {
                    0x3f80_0000
                } else if lit(c, LIT_ONE_THIRD).lt(meter) {
                    0x3f20_0000
                } else {
                    0x3e80_0000
                };
                with_rider(c, r, |x| x.boost_strength = f32::from_bits(level));
                let inst = gcall(c, AUDIO_GET_INSTANCE, [0u32; 0])?;
                gcall(c, AUDIO_START_BOOST_SOUND, [inst, r, pressed as u32])?;
            }
            let (hold, on, count) = read_rider(c, r, |x| {
                (
                    FpuF32::from_f32(x.power_up_boost_timer),
                    x.boost_mode,
                    x.uber_level,
                )
            });
            if hold.eq_s(zero) && on != 0 && count < 10 {
                let d = lit(c, LIT_DRAIN);
                with_rider(c, r, |x| {
                    x.boost_power_bar = (FpuF32::from_f32(x.boost_power_bar) - d).to_f32();
                });
            }
            return Ok(());
        }
        if pressed != 0 {
            let inst = gcall(c, AUDIO_GET_INSTANCE, [0u32; 0])?;
            gcall(c, AUDIO_PLAY_BOOST_EMPTY_SOUND, [inst, r])?;
        }
    }
    // Not boosting: stop a running boost sound, clear the level.
    if zero.lt(FpuF32::from_f32(read_rider(c, r, |x| x.boost_strength))) {
        let inst = gcall(c, AUDIO_GET_INSTANCE, [0u32; 0])?;
        gcall(c, AUDIO_STOP_BOOST_SOUND, [inst, r])?;
    }
    with_rider(c, r, |x| x.boost_strength = 0.0);
    Ok(())
}

fn a_rider_handle_boost_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (r, held, pressed) = (arg(c, 0), arg64(c, 1) != 0, arg64(c, 2));
    let res = rider_handle_boost_input(c, r, held, pressed);
    done_void(c, ra, res);
}

// --- Rider_UpdateTweakLayerAnim. ---------------------------------------------------------------

fn anim(c: &mut Cpu, r: u32) -> u32 {
    read_rider(c, r, |x| x.rider_anim)
}

fn layer_entry(c: &mut Cpu, r: u32, layer: u32) -> R<u32> {
    let a = anim(c, r);
    ssx3_game_animation::root_rotation::call_layer_anim_entry(c, a, layer)
}

fn layer_seq(c: &mut Cpu, r: u32, layer: u32) -> R<u32> {
    let a = anim(c, r);
    ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, a, layer)
}

/// `Flags64_Test(layer 1's sequence flags, bit)`.
fn seq_flag(c: &mut Cpu, r: u32, bit: u32) -> R<bool> {
    let seq = layer_seq(c, r, 1)?;
    let flags = seq.wrapping_add(SEQ_FLAGS);
    Ok(c.peek_at(&[flags], |c| {
        crate::handplantcontrol_6::call_flags64_test(c, flags, bit)
    })? != 0)
}

/// The layer-1 sequence finished: bit 2 of both flag words.
fn seq_done(c: &mut Cpu, r: u32) -> R<bool> {
    let seq = layer_seq(c, r, 1)?;
    let flags = seq.wrapping_add(SEQ_FLAGS);
    if c.peek_at(&[flags], |c| {
        crate::handplantcontrol_6::call_flags64_test(c, flags, 2)
    })? != 0
    {
        Ok(c.peek_at(&[flags], |c| {
            crate::handplantcontrol_6::call_flags64_test_second(c, flags, 2)
        })? != 0)
    } else {
        Ok(false)
    }
}

/// Stamp the rider's event owner on the controller, then play `id` (f12 = -1.0).
fn play_stamped(c: &mut Cpu, r: u32, id: u32, flags: u32) -> R<()> {
    let ctrl = anim(c, r);
    let owner = read_rider(c, r, |x| x.upper_body_bone_mask);
    with_anim(c, ctrl, |a| a.graft_mask = owner);
    c.f[12] = MINUS_ONE;
    let a = anim(c, r);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, a, id, flags, c.f[12])?;
    Ok(())
}

fn clear_owner(c: &mut Cpu, r: u32) {
    let ctrl = anim(c, r);
    with_anim(c, ctrl, |a| a.graft_mask = u64::MAX);
}

/// Layer 1's sequence weight fade = 1.0, and fade layer 0 out over the time at `gp - lit_off`.
fn fade_out(c: &mut Cpu, r: u32, lit_off: u32) -> R<()> {
    let seq = layer_seq(c, r, 1)?;
    let t = lit(c, lit_off);
    c.f[12] = t.0;
    with_sequence(c, seq, |s| s.time_scale = f32::from_bits(0x3f80_0000));
    let a = anim(c, r);
    ssx3_game_animation::anim_layers::call_anim_fade_out_layer(c, a, 0, c.f[12])?;
    Ok(())
}

/// The vector negated through VU0 (`vmul` by -1.0 on every lane).
fn negate(v: V4) -> V4 {
    let m = VuF32(MINUS_ONE);
    [v[0] * m, v[1] * m, v[2] * m, v[3] * m]
}

/// Layer 1 in the "both hands" state.
fn layer_both(c: &mut Cpu, r: u32, left: bool, right: bool) -> R<()> {
    if !(left && right) {
        return fade_out(c, r, LIT_FADE_BOTH);
    }
    if !seq_done(c, r)? {
        return Ok(());
    }
    let seq = layer_seq(c, r, 1)?;
    with_sequence(c, seq, |s| s.time_scale = 0.0);
    play_stamped(c, r, ANIM_BOTH_FROM, 0)?;
    // Layer 1's weight, target and fade time, onto layer 0.
    let seq = layer_seq(c, r, 1)?;
    let weight = read_sequence(c, seq, |s| FpuF32::from_f32(s.current_weight));
    let seq = layer_seq(c, r, 1)?;
    let target = read_sequence(c, seq, |s| FpuF32::from_f32(s.target_weight));
    let seq = layer_seq(c, r, 1)?;
    let fade = read_sequence(c, seq, |s| FpuF32::from_f32(s.weight_timer));
    let seq0 = layer_seq(c, r, 0)?;
    with_sequence(c, seq0, |s| {
        s.current_weight = weight.to_f32();
        s.target_weight = weight.to_f32();
    });
    if !fade.eq_s(FpuF32::ZERO) {
        let seq0 = layer_seq(c, r, 0)?;
        ssx3_game_animation::track_blend::call_set_weight_fade(c, seq0, target.0, fade.0)?;
    }
    clear_owner(c, r);
    Ok(())
}

/// Layer 1 in the "one hand" state.
fn layer_one(c: &mut Cpu, r: u32, left: bool, right: bool) -> R<()> {
    let a = anim(c, r);
    let id = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, a, 1)?;
    let switched = read_rider(c, r, |x| x.is_riding_fakie) != 0;
    let matches = id == if switched { ANIM_LEFT } else { ANIM_RIGHT };
    let active = if left {
        !right && matches
    } else {
        right && !matches
    };
    if !active {
        return fade_out(c, r, LIT_FADE_ONE);
    }
    if seq_done(c, r)? {
        let seq = layer_seq(c, r, 1)?;
        with_sequence(c, seq, |s| s.time_scale = 0.0);
        let ctrl = anim(c, r);
        let owner = read_rider(c, r, |x| x.upper_body_bone_mask);
        with_anim(c, ctrl, |a| a.graft_mask = owner);
        let out = if id == ANIM_LEFT {
            ANIM_LEFT_OUT
        } else {
            ANIM_RIGHT_OUT
        };
        c.f[12] = MINUS_ONE;
        let a = anim(c, r);
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, a, out, 0, c.f[12])?;
        clear_owner(c, r);
    }
    // Layer 0 also one-handed: step the blend towards 1 and copy it to layer 0's weight/target.
    if layer_entry(c, r, 0)? == STATE_ONE {
        let step_lit = lit(c, LIT_BLEND_STEP);
        let (time_scale, blend) = read_rider(c, r, |x| {
            (
                FpuF32::from_f32(x.time_scale),
                FpuF32::from_f32(x.punch_strength),
            )
        });
        let step = time_scale * step_lit;
        let one = FpuF32::ONE;
        let new = if (step + one).lt(blend) {
            blend - step
        } else if blend.lt(one - step) {
            blend + step
        } else {
            one
        };
        with_rider(c, r, |x| x.punch_strength = new.to_f32());
        let seq = layer_seq(c, r, 0)?;
        let b = FpuF32::from_f32(read_rider(c, r, |x| x.punch_strength));
        with_sequence(c, seq, |s| {
            s.current_weight = b.to_f32();
            s.target_weight = b.to_f32();
        });
    }
    // Attack direction: the side vector, negated for the side's own animation.
    let mut side = read_rider(c, r, |x| lanes(x.matrix[0]));
    if matches {
        side = negate(side);
    }
    with_rider(c, r, |x| x.punch_vect = floats(side));
    Ok(())
}

/// The input part: start the tweak animation for the held inputs unless layer 1 still plays an
/// unfinished tweak (then 1 at once). Returns whether layer 1 plays a tweak afterwards.
fn tweak_start(c: &mut Cpu, r: u32, left: bool, right: bool) -> R<u32> {
    let id;
    if left && right {
        // Both inputs: busy while a one-handed tweak plays unfinished or "both" has not ended.
        if layer_entry(c, r, 1)? == STATE_ONE && seq_flag(c, r, 0)? && !seq_flag(c, r, 1)? {
            return Ok(1);
        }
        if layer_entry(c, r, 1)? == STATE_BOTH && !seq_flag(c, r, 1)? {
            return Ok(1);
        }
        id = Some(ANIM_BOTH);
    } else if left || right {
        // One input: busy while "both" plays unfinished or a one-handed one has not ended.
        if layer_entry(c, r, 1)? == STATE_BOTH && seq_flag(c, r, 0)? && !seq_flag(c, r, 1)? {
            return Ok(1);
        }
        if layer_entry(c, r, 1)? == STATE_ONE && !seq_flag(c, r, 1)? {
            return Ok(1);
        }
        let (switched, side) = read_rider(c, r, |x| (x.is_riding_fakie != 0, lanes(x.matrix[0])));
        if left {
            with_rider(c, r, |x| x.punch_vect = floats(negate(side)));
            id = Some(if switched { ANIM_LEFT } else { ANIM_RIGHT });
        } else {
            with_rider(c, r, |x| x.punch_vect = floats(side));
            id = Some(if switched { ANIM_RIGHT } else { ANIM_LEFT });
        }
    } else {
        id = None;
    }
    if let Some(id) = id {
        play_stamped(c, r, id, 1)?;
        clear_owner(c, r);
        with_rider(c, r, |x| x.punch_strength = 0.0);
    }
    if layer_entry(c, r, 1)? == STATE_BOTH {
        return Ok(1);
    }
    Ok((layer_entry(c, r, 1)? == STATE_ONE) as u32)
}

/// `bool Rider_UpdateTweakLayerAnim(Rider* r, int left, int right)` (0x1163b0): drive the "tweak"
/// (grab-style hand) animations on the animation layers from the two inputs: settle layer 1's
/// "both hands" (state 3) and "one hand" (state 0xd) animations, then start the animation for
/// the inputs held now. Returns whether layer 1 plays a tweak afterwards (or 1 at once while one
/// is still busy).
pub fn rider_update_tweak_layer_anim(c: &mut Cpu, r: u32, left: u64, right: u64) -> R<u32> {
    let (left, right) = (left != 0, right != 0);
    if layer_entry(c, r, 1)? == STATE_BOTH {
        layer_both(c, r, left, right)?;
    }
    if layer_entry(c, r, 1)? == STATE_ONE {
        layer_one(c, r, left, right)?;
    }
    tweak_start(c, r, left, right)
}

fn a_rider_update_tweak_layer_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (r, left, right) = (arg(c, 0), arg64(c, 1), arg64(c, 2));
    if let Ok(v) = rider_update_tweak_layer_anim(c, r, left, right) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_BeginFrame. -------------------------------------------------------------------------

/// `void Rider_BeginFrame(Rider* r)` (0x120f20): per-tick setup of a rider. Clears two counters;
/// re-gathers the overlap list and finds the nearby lights on the rider's turn (frame counter
/// modulo 3 against the AI index modulo 3), when the list's stamp differs from the world tree's,
/// or while the camera control is in mode 3 or 1; in a scripted scene probes the ground; resets
/// the model offset and the visited ids, updates the target speed, and advances the finish clock
/// once the rider has finished.
pub fn rider_begin_frame(c: &mut Cpu, r: u32) -> R<()> {
    with_rider(c, r, |x| {
        x.in_tunnel = 0;
        x.shadow_rendered = 0;
    });
    let counter = crate::rider_roster::call_frame_counter(c)? as i32;
    let index = read_rider(c, r, |x| x.ai_index);
    let gather = if counter.wrapping_rem(3) == index.wrapping_rem(3) {
        true
    } else {
        let gp = c.g[GP][0] as u32;
        let app = rd32(c, gp.wrapping_sub(GP_APP));
        let list = read_rider(c, r, |x| x.overlap_list);
        let module = rd32(c, app + APP_MODULE);
        let list_stamp = c.read_object::<OverlapList, _>(list, |l| l.deletions);
        let tree = c.read_object::<GameModule, _>(module, |g| g.nash);
        let tree_stamp = read_hash(c, tree, |h| h.removals);
        if list_stamp != tree_stamp {
            true
        } else {
            let control = c.read_object::<GameModule, _>(module, |g| g.playback_man);
            if crate::handplantcontrol_6::call_rider_is_control_mode3(c, control)? != 0 {
                true
            } else {
                rd32(c, control + CONTROL_MODE) ^ 1 == 0
            }
        }
    };
    if gather {
        let list = read_rider(c, r, |x| x.overlap_list);
        ssx3_game_intersect::overlap_gather::call_overlap_list_gather_all(c, list, r + BOUNDS)?;
        crate::rider_frame::call_rider_find_nearby_lights(c, r)?;
    }
    // A scripted scene: probe the ground, from the rider's position or the board root bone (by
    // value: the probe's core reads no pointer).
    if read_rider(c, r, |x| x.is_in_nis) != 0 {
        let at = if read_rider(c, r, |x| x.nis_show_board_visual_fx) != 0 {
            let (model, bone) = read_rider(c, r, |x| (x.anim_model, x.bone_board_root as u32));
            board_bone_pos(c, model, bone)
        } else {
            lanes(read_rider(c, r, |x| x.position))
        };
        rider_probe_ground_at(c, r, at)?;
    }
    // Resets, then the target speed.
    let q = c.bus.read128(DEFAULT_MODEL_OFFSET);
    wr32(c, r + COUNTER_A30, 0);
    let offset = [
        q as u32,
        (q >> 32) as u32,
        (q >> 64) as u32,
        (q >> 96) as u32,
    ]
    .map(f32::from_bits);
    with_rider(c, r, |x| {
        x.model_offset = offset;
        x.visited_ids[0] = u32::MAX;
    });
    crate::ridermetrix_3::call_update_target_speed(c, r)?;
    // The finish clock runs once the line is crossed.
    let t = FpuF32::from_f32(read_rider(c, r, |x| x.finish_time));
    if FpuF32::ZERO.le(t) {
        let step = lit(c, LIT_FINISH_STEP);
        with_rider(c, r, |x| x.finish_time = (t + step).to_f32());
    }
    Ok(())
}

/// Bone `bone`'s position quad of the model's skeleton: the typed record, or (a pointer in no
/// live block, a bone past it) the words at `bones + bone * 32`, as the old raw read.
fn board_bone_pos(c: &mut Cpu, model: u32, bone: u32) -> V4 {
    let rec = match skel_bone(c, model, bone) {
        Some(rec) => [rec[0], rec[1], rec[2], rec[3]],
        None => {
            let at = read_model(c, model, |m| m.bones).wrapping_add(bone << 5);
            [0, 4, 8, 12].map(|o| rd32(c, at.wrapping_add(o)))
        }
    };
    rec.map(VuF32)
}

fn a_rider_begin_frame(c: &mut Cpu) {
    adapt(c, e_rider_begin_frame)
}

fn e_rider_begin_frame(c: &mut Cpu, a: &Args) -> Done {
    rider_begin_frame(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_UpdateImpacts. ----------------------------------------------------------------------

/// `void Rider_UpdateImpacts(Rider* r)` (0x1210b0): decays the impulse vector (VU0 `vmul` by
/// 0.98) and the two impact accumulators, then puts the rider back on the course
/// (`Rider_CheckResetPath(r, 0, 2)`) after a hard impact (`+0x3f0 > 4.5`), or, when riding (main
/// state 1, or 2 with the handler in state 1), after a fall of more than 45 units in air modes 1
/// and 3 or a second accumulator above 5. Always ends with the boost timers and the leg IK blend.
pub fn rider_update_impacts(c: &mut Cpu, r: u32) -> R<()> {
    let decay = VuF32(lit(c, LIT_IMPULSE_DECAY).0);
    let d1 = lit(c, LIT_ACCUM_DECAY);
    let d2 = lit(c, LIT_ACCUM2_DECAY);
    let a1 = with_rider(c, r, |x| {
        let q = lanes(x.impulse);
        x.impulse = floats([q[0] * decay, q[1] * decay, q[2] * decay, q[3] * decay]);
        let a1 = FpuF32::from_f32(x.impact_accum) * d1;
        let a2 = FpuF32::from_f32(x.impact_accum2) * d2;
        x.impact_accum = a1.to_f32();
        x.impact_accum2 = a2.to_f32();
        a1
    });
    if FpuF32(0x4090_0000).lt(a1) {
        crate::race_state::call_rider_check_reset_path(c, r, 0, 2)?;
    } else {
        let riding = if crate::rider_accessors::call_get_main_state(c, r)? == 1 {
            true
        } else if crate::rider_accessors::call_get_main_state(c, r)? != 2 {
            false
        } else {
            let owner = read_rider(c, r, |x| x.rider_handler);
            read_wipeout_motion(c, owner + WIPEOUT_MOTION, |m| m.wipeout_motion_state) == 1
        };
        if riding {
            let air = read_rider(c, r, |x| x.air_predictor);
            let (mode, cur, total) =
                read_air_predictor(c, air, |a| (a.sim_state, a.cur_air_time, a.total_air_time));
            let mut reset = false;
            if mode == 1 || mode == 3 {
                let h0 = FpuF32::from_f32(cur);
                let h1 = FpuF32::from_f32(total);
                reset = FpuF32(0x4234_0000).lt(h1 - h0);
            }
            if !reset {
                reset =
                    FpuF32(0x40a0_0000).lt(FpuF32::from_f32(read_rider(c, r, |x| x.impact_accum2)));
            }
            if reset {
                crate::race_state::call_rider_check_reset_path(c, r, 0, 2)?;
            }
        }
    }
    crate::rider_9::call_rider_update_boost_timers(c, r)?;
    crate::rider_10::call_rider_update_leg_ik_blend(c, r)?;
    Ok(())
}

fn a_rider_update_impacts(c: &mut Cpu) {
    adapt(c, e_rider_update_impacts)
}

fn e_rider_update_impacts(c: &mut Cpu, a: &Args) -> Done {
    rider_update_impacts(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_HandleBoostInput called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_handle_boost_input(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00114130;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_handle_boost_input)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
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
        let (r, held, pressed) = (x0, ssx3_ee_rt::cpu::sx(x1) != 0, ssx3_ee_rt::cpu::sx(x2));
        let res = rider_handle_boost_input(c, r, held, pressed);
        done_void(c, ra, res);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_UpdateTweakLayerAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_tweak_layer_anim(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001163b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_tweak_layer_anim)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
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
        let (r, left, right) = (x0, ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2));
        if let Ok(v) = rider_update_tweak_layer_anim(c, r, left, right) {
            set_ret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_SetSlew3And4Targets called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_set_slew3_and4_targets(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113f88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_set_slew3_and4_targets)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, 0, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (r, crouch, brake) = (
            x0,
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        rider_set_slew3_and4_targets(c, r, crouch, brake);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_3f88,
        a_rider_set_slew3_and4_targets,
        "Rider_SetSlew3And4Targets",
    ),
    (
        0x0011_4130,
        a_rider_handle_boost_input,
        "Rider_HandleBoostInput",
    ),
    (
        0x0011_63b0,
        a_rider_update_tweak_layer_anim,
        "Rider_UpdateTweakLayerAnim",
    ),
    (0x0012_0f20, a_rider_begin_frame, "Rider_BeginFrame"),
    (0x0012_10b0, a_rider_update_impacts, "Rider_UpdateImpacts"),
];

#[cfg(test)]
mod tests {
    use ssx3_game_animation::animmodel::MODEL_BONES;
    // Sequence offsets the fixtures write raw.
    const SEQ_WEIGHT: u32 = 0x94;
    const SEQ_TARGET: u32 = 0x98;
    const SEQ_FADE_TIME: u32 = 0x9c;
    // Rider offsets the fixtures write raw.
    const BRAKE_CUR: u32 = 0x214;
    const BRAKE_STEP: u32 = 0x218;
    const CROUCH_CUR: u32 = 0x220;
    const VEL: u32 = 0x1e0;
    const GROUND_FORWARD: u32 = 0x3a0;
    const LEAN: u32 = 0x1f0;
    const BOOST_METER: u32 = 0x2f8;
    const BOOST_LEVEL: u32 = 0x2fc;
    const BOOST_DRAIN_HOLD: u32 = 0x2e8;
    const BOOST_DRAIN_ON: u32 = 0x304;
    const BOOST_DRAIN_COUNT: u32 = 0x2f4;
    const R_PAD: u32 = 0x77c;
    const R_ANIM: u32 = 0x784;
    const T_SIDE: u32 = 0x1a0;
    const T_TIME_SCALE: u32 = 0x300;
    const T_SWITCH_SIDE: u32 = 0x320;
    const T_BLEND: u32 = 0x350;
    const T_EVENT_OWNER: u32 = 0x8c0;
    const FINISH_TIME: u32 = 0x470;
    const R_MODEL: u32 = 0x780;
    const OVERLAPS: u32 = 0x860;
    const AI_INDEX: u32 = 0x86c;
    const BOARD_ROOT_BONE: u32 = 0x8a0;
    const IN_NIS: u32 = 0xac4;
    const PROBE_AT_BONE: u32 = 0xafc;
    const IMPULSE: u32 = 0x3e0;
    const ACCUM: u32 = 0x3f0;
    const ACCUM2: u32 = 0x3f4;
    const AIR: u32 = 0x788;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, put_floats};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x6420;
    const MAGIC: u32 = 0x5e07_0042;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x30000;
    const CTRL: u32 = DATA + 0x31000;
    const SEQS: u32 = DATA + 0x32000; // 0x100 a layer
    const APP: u32 = DATA + 0x33000;
    const MODULE: u32 = DATA + 0x33100;
    const TREE: u32 = DATA + 0x33200;
    const CONTROL: u32 = DATA + 0x33300;
    const LIST: u32 = DATA + 0x38000;
    const OWNER: u32 = DATA + 0x33500;
    const AIRP: u32 = DATA + 0x33600;
    const MODEL: u32 = DATA + 0x33700;
    /// The skeleton (four bones), and what the ground probe's velocity slot answers: its
    /// method table and the velocity it points at.
    const BONES: u32 = DATA + 0x36000;
    const PROBE_VTABLE: u32 = DATA + 0x36800;
    const PROBE_VELOCITY: u32 = DATA + 0x36900;
    /// The ground probe's raw rider and model offsets: the physics base's method table, the
    /// model's half width.
    const R_BASE_VTABLE: u32 = 0x6c0;
    const M_HALF_WIDTH: u32 = 0x140;
    /// The function the rider's velocity slot points at (faked, to answer the velocity).
    const GET_VELOCITY: u32 = 0x0011_fee8;
    /// Scripts of the answering fakes: 0x100 bytes each (words 0..0x30 answers, `+0xf8` the
    /// call counter).
    const FX: u32 = DATA + 0x34000;
    const RES: u32 = DATA + 0x37000;

    const K_FRAME: u32 = 0;
    const K_MODE3: u32 = 1;
    const K_MAIN: u32 = 2;
    const K_ENTRY: u32 = 3;
    const K_ID: u32 = 4;
    const K_TEST: u32 = 5;
    const K_TEST2: u32 = 6;
    const K_DIST: u32 = 7;

    fn answer(c: &mut Cpu, k: u32) -> u32 {
        let base = FX + 0x100 * k;
        let n = c.bus.read32(base + 0xf8);
        c.bus.write32(base + 0xf8, n + 1);
        c.bus.read32(base + 4 * n.min(0x2f))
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

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    if unwinds($c) {
                        return;
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // The fakes only answer; the oracle compares every call (target, a0-a3, f12, f13) itself.
    gated_fakes! {
        fake_frame s00 OVERRIDE_001298C8 f_001298c8__generated |c| { answer(c, K_FRAME) }
        fake_mode3 s01 OVERRIDE_001448A8 f_001448a8__generated |c| { answer(c, K_MODE3) }
        fake_gather s11 OVERRIDE_00332DB8 f_00332db8__generated |c| { let _ = c; 0 }
        fake_lights s00 OVERRIDE_00122088 f_00122088__generated |c| { let _ = c; 0 }
        // The ground probe runs its real port on both sides; its callees answer here.
        fake_velocity s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| { let _ = c; PROBE_VELOCITY }
        fake_segment s11 OVERRIDE_0032E100 f_0032e100__generated |c| { c.g[A0][0] as u32 }
        fake_closest s11 OVERRIDE_003342D0 f_003342d0__generated |c| {
            c.f[0] = answer(c, K_DIST);
            0
        }
        fake_spray s00 OVERRIDE_00111AA0 f_00111aa0__generated |c| { let _ = c; 0 }
        fake_target s00 OVERRIDE_0011B3F8 f_0011b3f8__generated |c| { let _ = c; 0 }
        fake_reset s00 OVERRIDE_00116120 f_00116120__generated |c| { let _ = c; 0 }
        fake_main s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| { answer(c, K_MAIN) }
        fake_timers s00 OVERRIDE_001200D0 f_001200d0__generated |c| { let _ = c; 0 }
        fake_leg s00 OVERRIDE_00120D90 f_00120d90__generated |c| { let _ = c; 0 }
        fake_cheat s09 OVERRIDE_002F6AC8 f_002f6ac8__generated |c| { let _ = c; 0 }
        fake_inst s07 OVERRIDE_0028B180 f_0028b180__generated |c| { let _ = c; 0x0080_1230 }
        fake_start s08 OVERRIDE_00298D90 f_00298d90__generated |c| { let _ = c; 0 }
        fake_empty s08 OVERRIDE_00299368 f_00299368__generated |c| { let _ = c; 0 }
        fake_stop s08 OVERRIDE_002992D8 f_002992d8__generated |c| { let _ = c; 0 }
        fake_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| { answer(c, K_ENTRY) }
        fake_seq s10 OVERRIDE_00311B20 f_00311b20__generated |c| {
            SEQS + 0x100 * (c.g[A1][0] as u32 & 3)
        }
        fake_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| { answer(c, K_ID) }
        fake_play s10 OVERRIDE_003128E8 f_003128e8__generated |c| { let _ = c; 0 }
        fake_fadeout s10 OVERRIDE_00311E88 f_00311e88__generated |c| { let _ = c; 0 }
        fake_setw s10 OVERRIDE_00313A10 f_00313a10__generated |c| { let _ = c; 0 }
        fake_test s01 OVERRIDE_001446A0 f_001446a0__generated |c| { answer(c, K_TEST) }
        fake_test2 s01 OVERRIDE_001446B8 f_001446b8__generated |c| { answer(c, K_TEST2) }
    }

    fn setup_rider(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = fakes::machine(c, seed, salt, 0);
        elf_image(c);
        arm(c);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        for off in (0..0xb00).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(RIDER + off, w);
        }
        c.g[A0][0] = sx(RIDER);
        r
    }

    fn script(c: &mut Cpu, k: u32, r: &mut Rng, choices: &[u32]) {
        for i in 0..0x30u32 {
            let v = choices[(r.next_u32() as usize) % choices.len()];
            c.bus.write32(FX + 0x100 * k + 4 * i, v);
        }
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RES, v);
    }

    fn fl(r: &mut Rng, zero_pct: u32) -> u32 {
        match r.next_u32() % 100 {
            x if x < zero_pct => 0,
            x if x < zero_pct + 20 => r.f32(0.01),
            x if x < zero_pct + 40 => r.f32(1.0),
            x if x < zero_pct + 45 => 1.0f32.to_bits(),
            x if x < zero_pct + 50 => r.edge_f32(),
            _ => r.f32(3.0),
        }
    }

    fn new_slew(c: &mut Cpu) {
        a_rider_set_slew3_and_4_targets_wrap(c);
    }
    fn a_rider_set_slew3_and_4_targets_wrap(c: &mut Cpu) {
        a_rider_set_slew3_and4_targets(c);
    }

    /// `Rider_SetSlew3And4Targets`. By seed: crouch and brake asked for (positive), zero,
    /// negative or edge, the other slew still on (non-zero current) or settled (the two early
    /// returns, the crouch zeroed while braking), the crouch distance above and below the floor,
    /// the brake cleared while crouching, moving backward (dot product negative) or forward, the
    /// brake settled or not with both lean signs (flip), the brake distance below, inside and
    /// above the clamps (the `min(.., 1)`). Not reachable: none.
    #[test]
    fn rider_set_slew3_and4_targets_boundary() {
        fakes::boundary_mapped(
            new_slew,
            2400,
            &|c, seed| {
                c.pc = 0x0011_3f88;
                let mut r = setup_rider(c, seed, 0x5e07_0042_0000 ^ 0x113f88);
                c.f[12] = fl(&mut r, 30);
                c.f[13] = fl(&mut r, 30);
                for off in [BRAKE_CUR, CROUCH_CUR, LEAN] {
                    let v = fl(&mut r, 40);
                    c.bus.write32(RIDER + off, v);
                }
                for k in 0..4 {
                    let a = r.f32(20.0);
                    let b = r.f32(1.0);
                    c.bus.write32(RIDER + VEL + 4 * k, a);
                    c.bus.write32(RIDER + GROUND_FORWARD + 4 * k, b);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Typed only: at 120 Hz the fixed per-tick step of the release paths is halved.
    #[test]
    fn rider_set_slew3_and4_targets_follows_the_rate() {
        let run = |hz: u32| -> f32 {
            let mut c = crate::difftest::fresh();
            let _ = setup_rider(&mut c, 1, 0x5e07_0042_0000 ^ 0x113f89);
            tick::set_for_test(&mut c, hz);
            c.bus.write32(RIDER + BRAKE_CUR, 0.5f32.to_bits());
            rider_set_slew3_and4_targets(
                &mut c,
                RIDER,
                FpuF32::from_f32(1.0),
                FpuF32::from_f32(0.0),
            );
            f32::from_bits(c.bus.read32(RIDER + BRAKE_STEP))
        };
        let (a, b) = (run(60), run(120));
        assert!((a - 2.0 * b).abs() < 1e-6, "{a} vs {b}");
    }

    fn new_boost(c: &mut Cpu) {
        a_rider_handle_boost_input(c);
    }

    /// `Rider_HandleBoostInput`. By seed: held or not, pressed or not (the cheat-code record,
    /// the empty sound with an empty meter, the stop with a positive level), the meter empty,
    /// below 1/3, between the thresholds and above 2/3 (levels 0.25, 0.625, 1), the level zero
    /// (first tick: start sound) or running, the drain hold zero or not, the drain flag, the
    /// count below and at 10 (the meter drains). Not reachable: none.
    #[test]
    fn rider_handle_boost_input_boundary() {
        fakes::boundary_mapped(
            new_boost,
            1200,
            &|c, seed| {
                c.pc = 0x0011_4130;
                let mut r = setup_rider(c, seed, 0x5e07_0042_0000 ^ 0x114130);
                c.bus.write32(RIDER + R_PAD, CTRL);
                let meter = match r.next_u32() % 6 {
                    0 => 0,
                    1 => r.f32(0.3).abs_bits(),
                    2 => 0.5f32.to_bits(),
                    3 => 0.9f32.to_bits(),
                    4 => 1.0f32.to_bits(),
                    _ => (-0.5f32).to_bits(),
                };
                c.bus.write32(RIDER + BOOST_METER, meter);
                let level = match r.next_u32() % 3 {
                    0 => 0,
                    1 => 0.25f32.to_bits(),
                    _ => (-1.0f32).to_bits(),
                };
                c.bus.write32(RIDER + BOOST_LEVEL, level);
                let hold = if r.next_u32() % 3 == 0 { r.f32(1.0) } else { 0 };
                c.bus.write32(RIDER + BOOST_DRAIN_HOLD, hold);
                let on = r.next_u32() % 3;
                c.bus.write32(RIDER + BOOST_DRAIN_ON, on);
                let count = (r.next_u32() % 14) as i32 - 2;
                c.bus.write32(RIDER + BOOST_DRAIN_COUNT, count as u32);
                let held = (r.next_u32() % 3 != 0) as i64;
                let pressed = (r.next_u32() % 2) as i64;
                c.g[A1][0] = held as u64;
                c.g[A2][0] = pressed as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// A full meter must last as long at every rate: half a second of ticks drains the same.
    #[test]
    fn the_boost_meter_drains_at_the_same_speed_at_every_rate() {
        const DRAIN: u32 = crate::difftest::GAME_GP - 0x7bf4;
        const DRAIN_AT_60: f32 = 0.001_506_799_4;
        let drained = |hz: u32| -> f32 {
            let mut c = crate::difftest::fresh();
            let _ = setup_rider(&mut c, 1, 0x5e07_0042_0000 ^ 0x114130);
            c.bus.write32(RIDER + R_PAD, CTRL);
            c.bus.write32(RIDER + BOOST_METER, 1.0f32.to_bits());
            c.bus.write32(RIDER + BOOST_LEVEL, 0);
            c.bus.write32(RIDER + BOOST_DRAIN_HOLD, 0);
            c.bus.write32(RIDER + BOOST_DRAIN_ON, 1);
            c.bus.write32(RIDER + BOOST_DRAIN_COUNT, 0);
            c.bus.write32(DRAIN, DRAIN_AT_60.to_bits());
            tick::set_for_test(&mut c, hz);
            tick::patch_per_tick(&mut c, hz);
            for _ in 0..hz / 2 {
                c.g[A0][0] = u64::from(RIDER);
                c.g[A1][0] = 1; // held
                c.g[A2][0] = 0; // not just pressed
                a_rider_handle_boost_input(&mut c);
            }
            1.0 - f32::from_bits(c.bus.read32(RIDER + BOOST_METER))
        };
        for hz in [60, 120, 240] {
            let got = drained(hz);
            assert!((got - 30.0 * DRAIN_AT_60).abs() < 1e-5, "{hz} Hz: {got}");
        }
    }

    trait AbsBits {
        fn abs_bits(self) -> u32;
    }
    impl AbsBits for u32 {
        fn abs_bits(self) -> u32 {
            self & 0x7fff_ffff
        }
    }

    fn new_tweak(c: &mut Cpu) {
        a_rider_update_tweak_layer_anim(c);
        store_v0(c);
    }

    /// `Rider_UpdateTweakLayerAnim`. By seed: left/right input every combination; the layer
    /// entry answers from {3, 0xd, 0, 5} per call (the both-hands and one-hand settle paths,
    /// the busy returns, the final result); the sequence-flag tests from {0, 1, 2} (done or not,
    /// started or not); the animation id from {0x143, 0x144, 0x142, other} with the switch flag
    /// both ways (matches, active or fading out, the out animation of each side); the weight
    /// fade time zero or not (`SetWeightFade`); the blend around both edges of the step; the
    /// side vector with zero and edge lanes (negated or not). Not reachable: none.
    #[test]
    fn rider_update_tweak_layer_anim_boundary() {
        fakes::boundary_mapped(
            new_tweak,
            4000,
            &|c, seed| {
                c.pc = 0x0011_63b0;
                let mut r = setup_rider(c, seed, 0x5e07_0042_0000 ^ 0x1163b0);
                c.bus.write32(RIDER + R_ANIM, CTRL);
                let state_pick: &[u32] = if seed % 2 == 0 {
                    &[3, 0xd, 0, 5, 3, 0xd]
                } else {
                    &[0xd, 3, 0xd, 0]
                };
                script(c, K_ENTRY, &mut r, state_pick);
                script(c, K_ID, &mut r, &[0x143, 0x144, 0x143, 0x144, 0x142, 0x77]);
                script(c, K_TEST, &mut r, &[0, 1, 1, 2]);
                script(c, K_TEST2, &mut r, &[0, 1, 2, 1]);
                for layer in 0..4u32 {
                    for off in [SEQ_WEIGHT, SEQ_TARGET] {
                        let v = r.f32(1.0);
                        c.bus.write32(SEQS + 0x100 * layer + off, v);
                    }
                    let fade = if r.next_u32() % 3 == 0 { 0 } else { r.f32(2.0) };
                    c.bus.write32(SEQS + 0x100 * layer + SEQ_FADE_TIME, fade);
                }
                let sw = r.next_u32() % 2;
                c.bus.write32(RIDER + T_SWITCH_SIDE, sw);
                let ts = if r.next_u32() % 4 == 0 { 0 } else { r.f32(3.0) };
                c.bus.write32(RIDER + T_TIME_SCALE, ts);
                let step = 0.0111f32 * f32::from_bits(ts);
                let blend = match r.next_u32() % 5 {
                    0 => (1.0 + step + 0.01).to_bits(),
                    1 => (1.0 - step - 0.01).to_bits(),
                    2 => 1.0f32.to_bits(),
                    3 => 0,
                    _ => r.f32(2.0),
                };
                c.bus.write32(RIDER + T_BLEND, blend);
                for k in 0..4 {
                    let w = match r.next_u32() % 5 {
                        0 => 0,
                        1 => r.edge_f32(),
                        _ => r.f32(5.0),
                    };
                    c.bus.write32(RIDER + T_SIDE + 4 * k, w);
                }
                let lv = r.next_u32() % 2;
                let rv = r.next_u32() % 2;
                c.g[A1][0] = lv as u64;
                c.g[A2][0] = rv as u64;
                let owner = r.next_u32();
                c.bus.write32(RIDER + T_EVENT_OWNER, owner);
                c.bus.write32(RIDER + T_EVENT_OWNER + 4, owner ^ 0x55);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_begin(c: &mut Cpu) {
        a_rider_begin_frame(c);
    }

    /// The old body's `Rider_ProbeGround` call runs the real port (its callees are compared);
    /// the typed body calls its value core, so the call itself is not compared.
    fn begin_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == PROBE_GROUND {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    /// `Rider_BeginFrame`. By seed: the frame counter (negative too) against the AI index modulo
    /// 3 (the rider's turn or not), the list stamp equal to the tree's or not, the camera
    /// control in mode 3, 1 or another (gather or not), the scripted scene on or off with the
    /// probe at the position or at the board root bone (the probe hitting ground or not), the
    /// finish time negative, zero or positive (the clock); odd seeds with a typed skeleton. Not
    /// reachable: none.
    #[test]
    fn rider_begin_frame_boundary() {
        fakes::boundary_mapped(
            new_begin,
            1600 + 300,
            &|c, seed| {
                c.pc = 0x0012_0f20;
                let mut r = setup_rider(c, seed, 0x5e07_0042_0000 ^ 0x120f20);
                let gp = c.g[GP][0] as u32;
                c.bus.write32(gp - GP_APP, APP);
                c.bus.write32(APP + APP_MODULE, MODULE);
                c.bus.write32(MODULE + 0x20, TREE);
                c.bus.write32(MODULE + 0x34, CONTROL);
                c.bus.write32(RIDER + OVERLAPS, LIST);
                let stamp = r.next_u32();
                c.bus.write32(TREE + TREE_STAMP, stamp);
                let ls = if r.next_u32() % 2 == 0 {
                    stamp
                } else {
                    stamp ^ 1
                };
                c.object::<OverlapList>(LIST).deletions = ls;
                let mode = [0u32, 1, 3, 2][(r.next_u32() % 4) as usize];
                c.bus.write32(CONTROL + CONTROL_MODE, mode);
                script(
                    c,
                    K_FRAME,
                    &mut r,
                    &[0, 1, 2, 3, 4, 5, 7, u32::MAX, (-5i32) as u32],
                );
                script(c, K_MODE3, &mut r, &[0, 1]);
                c.bus.write32(RIDER + AI_INDEX, r.next_u32() % 7);
                let nis = r.next_u32() % 2;
                c.bus.write32(RIDER + IN_NIS, nis);
                c.bus.write32(RIDER + R_MODEL, MODEL);
                c.bus.write32(MODEL + MODEL_BONES, BONES);
                c.note_block(BONES, 32 * 4);
                for off in (0..32 * 4).step_by(4) {
                    let w = r.f32(50.0);
                    c.bus.write32(BONES + off, w);
                }
                c.bus.write32(RIDER + BOARD_ROOT_BONE, r.next_u32() % 4);
                // The ground probe: the velocity slot (delta 0), its velocity, the half width
                // and where the ray lands (ahead, missed, or exactly 0).
                c.bus.write32(RIDER + R_BASE_VTABLE, PROBE_VTABLE);
                c.bus.write16(PROBE_VTABLE + 0x10, 0);
                c.bus.write32(PROBE_VTABLE + 0x14, GET_VELOCITY);
                for k in 0..3 {
                    let v = r.f32(100.0);
                    c.bus.write32(PROBE_VELOCITY + 4 * k, v);
                }
                c.bus.write32(PROBE_VELOCITY + 0xc, 0);
                let half = r.f32(2.0);
                c.bus.write32(MODEL + M_HALF_WIDTH, half);
                // Nothing stale on the stack window the probe's hit record is read from (the
                // fake leaves it as it is; the two sides' frames lie at different depths).
                for a in (crate::difftest::SP - 0x800..crate::difftest::SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                script(
                    c,
                    K_DIST,
                    &mut r,
                    &[3.0f32.to_bits(), (-2.0f32).to_bits(), 0, 0.5f32.to_bits()],
                );
                let ft = [0u32, 0x8000_0000, 0x3f80_0000, 0xbf80_0000, r.f32(10.0)]
                    [(r.next_u32() % 5) as usize];
                c.bus.write32(RIDER + FINISH_TIME, ft);
                let at_bone = r.next_u32() % 2;
                c.bus.write32(RIDER + PROBE_AT_BONE, at_bone);
                // The seeds past 1600 unwind at one of the first six calls.
                if seed >= 1600 {
                    c.bus.write32(fakes::LOG_UNWIND_AT, seed % 6);
                }
                // Odd seeds: the skeleton is typed (after every raw write).
                if seed % 2 == 1 {
                    c.array::<ssx3_game_animation::animmodel::SkelPoses>(BONES)
                        .expect("the fixture's skeleton block");
                }
            },
            begin_map,
            &[],
        );
    }

    fn new_impacts(c: &mut Cpu) {
        a_rider_update_impacts(c);
    }

    /// `Rider_UpdateImpacts`. By seed: the first accumulator around 4.5 / 0.956 (hard impact),
    /// the main state 1, 2 (owner state 1 or not) or other (twice answered), the air mode 1, 3
    /// or other, the fall height above and below 45, the second accumulator around 5 / 0.9783.
    /// Not reachable: none.
    #[test]
    fn rider_update_impacts_boundary() {
        fakes::boundary_mapped(
            new_impacts,
            1600,
            &|c, seed| {
                c.pc = 0x0012_10b0;
                let mut r = setup_rider(c, seed, 0x5e07_0042_0000 ^ 0x1210b0);
                put_floats(
                    c,
                    &[
                        (GAME_GP - LIT_IMPULSE_DECAY, 0.98),
                        (GAME_GP - LIT_ACCUM_DECAY, 0.956),
                        (GAME_GP - LIT_ACCUM2_DECAY, 0.9783),
                    ],
                );
                c.bus.write32(RIDER + R_PAD, OWNER);
                c.bus.write32(RIDER + AIR, AIRP);
                let o = r.next_u32() % 2;
                c.bus.write32(OWNER + 0x30, o);
                let mode = [1u32, 3, 0, 2][(r.next_u32() % 4) as usize];
                c.bus.write32(AIRP + 0xac, mode);
                let h0 = r.f32(100.0);
                let drop = [44.0f32, 46.0, 10.0, 100.0][(r.next_u32() % 4) as usize];
                c.bus.write32(AIRP + 0xa0, h0);
                c.bus
                    .write32(AIRP + 0x98, (f32::from_bits(h0) + drop).to_bits());
                let a1 =
                    [4.5f32 / 0.956 + 0.01, 4.4 / 0.956, 0.0, 2.0][(r.next_u32() % 4) as usize];
                let a2 = [5.2f32 / 0.9783, 4.8 / 0.9783, 0.0, 1.0][(r.next_u32() % 4) as usize];
                c.bus.write32(RIDER + ACCUM, a1.to_bits());
                c.bus.write32(RIDER + ACCUM2, a2.to_bits());
                script(c, K_MAIN, &mut r, &[1, 2, 0, 1, 2]);
                for k in 0..4 {
                    let v = r.f32(5.0);
                    c.bus.write32(RIDER + IMPULSE + 4 * k, v);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}
