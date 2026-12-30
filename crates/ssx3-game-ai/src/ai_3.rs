//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-3`): the sub-state objects of the rider's control states (wipeout, prewind,
//! reset, natural air, board press, cruise, railslide, handplant, spin): their `Enter`/`Exit`
//! hooks, `LoadState` thunks, the board press stance flip, exit check and cancel, the animation
//! switches of the wipeout sub-state and the two spin trick queries.
//!
//! The sub-state objects stay in guest RAM where the register-level code still reads them,
//! through the named offsets below; the rider's fields go through the typed `Rider`
//! (`read_rider`/`with_rider`). Calls into code that is still register-level
//! (the animation controller, the transition manager, the rider methods, the audio system, the
//! vtable slot of `LoadState`) are `gcall`/`gvcall`s by address, so the call logs match the old
//! bodies'. Same-unit callees (`SettleSlew`, `FinishPress`, `IsLocalPlayer`) are `gcall`s by
//! address too.
//!
//! Floats that reach RAM or a branch go through `FpuF32` in the old operation order; `neg.s` is
//! a sign bit flip, `cvt.s.w` of a 6-bit integer is exact. Float arguments are set exactly where
//! the old body set them (`f12` = -1.0 for `AnimController_PlayAnim`, the angle for `Math_SinCos`,
//! the finished press value for `Rider_AddBoost`, `f12`/`f13`/`f14` for `cTransitionMan_Start`);
//! `f12` is not touched anywhere else, so later callees see the stale value the old body left.
//!
//! The three animation jump tables (`SelectTumbleAnim`, `SwitchToAnimSetA`, `PlayEndAnimA`) are
//! read from the image: each entry's arm stores one animation id (the tumble one two, picked by
//! the sub-state's mode), which the tables below hold directly (out-of-range indices and the
//! "join" entries keep the current animation).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (`FlipStance`'s
//! two-float buffer that `Math_SinCos` fills is lent guest memory), the stale argument
//! registers the old bodies leave behind for callees that do not read them (`a1`/`a2` after
//! the animation queries, the allocator's `a1`), the register garbage of the leaves (`v1`,
//! `a0` after `IsLocalPlayer`, `f1`/`f2` after the float code), the 16-byte unaligned
//! copies of `ResetSub_Enter` (done as four words), and the dead `f20` save/restore.
//!
//! Uncertain: the 64-bit compares of the old bodies (`SetRail`'s rail against -1 and the
//! current rail, the spin queries' `anim ^ 0x12`) are done on 32 bits; the callers pass sign
//! extended words.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{with_anim, with_sequence};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{
    UBER_GRIND_CONTROL, read_board_press_control, read_railslide_control, read_spin_control,
    read_wipeout_control, with_board_press_control, with_railslide_control, with_reset_control,
    with_uber_grind_control,
};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `GameModule_GetTransitionMan(section, player)`, `cTransitionMan_Stop(effect)`,
/// `TransitionEffect_AllocData(size)`, `TransitionEffect_ctor(effect)` and
/// `cTransitionMan_Start(effect, 1, a, b, flag)` (`t0`, `t1`, `f12`..`f14` are set too).
const GET_TRANSITION_MAN: u32 = 0x0023_0698;
const TRANSITION_START: u32 = 0x002e_4370;
/// `Math_SinCos(angle in f12, &sin, &cos)`.
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `SSXAudioSystem_GetInstance()` and `SSXAudioSystem_PlayRailChangeSound(audio, rider)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_PLAY_RAIL_CHANGE_SOUND: u32 = 0x0029_9b70;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x848`: the world pointer (its `+0x84` is the transition manager's section).
const G_WORLD: i32 = -0x848;
/// The float constants the functions load from the `.lit4` pool, as offsets from `gp`.
const LIT_RAILSLIDE_EXIT: i32 = -0x7594;
const LIT_HANDPLANT_EXIT: i32 = -0x754c;
const LIT_FLIP_ANGLE: i32 = -0x76cc;
const LIT_RELEASE_SCALE: i32 = -0x7614;
const LIT_RELEASE_STEP: i32 = -0x7610;
const LIT_RELEASE_FWD: i32 = -0x760c;
const LIT_RELEASE_BACK: i32 = -0x7608;
const LIT_RELEASE_BOOST: i32 = -0x7604;
const LIT_SLEW_LEFT: i32 = -0x7600;
const LIT_SLEW_RIGHT: i32 = -0x75fc;
const LIT_SLEW_CENTRE: i32 = -0x75f8;
/// The vector constants of the stance flip: a quad copied into the model (`0x4ff130`) and the
/// three scale factors of the second one (`0x4ff160`..).
const FLIP_QUAD: u32 = 0x004f_f130;
const FLIP_SCALE: u32 = 0x004f_f160;
/// The vtable word the transition effects get (`0x490000 - 0x7f40`).
const TRANSITION_EFFECT_VTABLE: u32 = 0x0048_80c0;

/// The sub-states' `_vb$6cRider` words (the virtual base `cRider`, read with `vbase`: typed
/// once the handler adopts them), relative to each part.
///
/// The wipeout sub-state: its rider (`+0x80`; the mode at `+0` is `WipeoutControl::rider_state`).
const WIPEOUT_RIDER: u32 = 0x80;
/// The reset sub-state: the phase (`+4`, `ResetControl::fade_percent`; its address goes to the
/// transition manager), its rider (`+8`).
const RESET_PHASE: u32 = 0x4;
const RESET_RIDER: u32 = 0x8;
/// The board press sub-state: its rider (`+0x14`); the other words are `BoardPressControl`.
const PRESS_RIDER: u32 = 0x14;
/// The cruise sub-state: its rider (`+0`).
const CRUISE_RIDER: u32 = 0x0;
/// The railslide sub-state: its rider (`+8`; the current rail at `+4` is
/// `RailslideControl::prev_grind_held`).
const RAIL_RIDER: u32 = 0x8;
/// The handplant sub-state: its rider (`+0x14`).
const HANDPLANT_RIDER: u32 = 0x14;
/// The spin sub-state: its rider (`+0x58`; the phase at `+4` is `SpinControl::grab_state`).
const SPIN_RIDER: u32 = 0x58;

/// The tumble animation arms of `SelectTumbleAnim`, indexed by `anim - 0x148`: the animation
/// when the sub-state's mode is not 1, and when it is.
const TUMBLE_ANIMS: [(u32, u32); 34] = [
    (0x16a, 0x175),
    (0x16b, 0x176),
    (0x16c, 0x177),
    (0x170, 0x17b),
    (0x16e, 0x179),
    (0x16f, 0x17a),
    (0x172, 0x17d),
    (0x173, 0x17e),
    (0x16d, 0x178),
    (0x171, 0x17c),
    (0x16a, 0x175),
    (0x16b, 0x176),
    (0x16c, 0x177),
    (0x170, 0x17b),
    (0x16e, 0x179),
    (0x173, 0x17e),
    (0x171, 0x17c),
    (0x16d, 0x178),
    (0x16f, 0x17a),
    (0x172, 0x17d),
    (0x170, 0x17b),
    (0x171, 0x17c),
    (0x16c, 0x177),
    (0x16e, 0x179),
    (0x173, 0x17e),
    (0x170, 0x17b),
    (0x170, 0x17b),
    (0x172, 0x17d),
    (0x16b, 0x176),
    (0x16a, 0x175),
    (0x170, 0x17b),
    (0x172, 0x17d),
    (0x174, 0x17f),
    (0x174, 0x17f),
];
/// The arms of `SwitchToAnimSetA`, indexed by `anim - 0x175` (0 = keep the animation).
const SET_A_ANIMS: [u32; 15] = [
    0x16a, 0x16b, 0x16c, 0x16d, 0x16e, 0x16f, 0x170, 0x171, 0x172, 0x173, 0, 0x170, 0x171, 0x172,
    0x173,
];
/// The arms of `PlayEndAnimA`, indexed by `anim - 0x16a` (0 = keep the animation).
const END_A_ANIMS: [u32; 26] = [
    0x185, 0x186, 0x187, 0x188, 0x189, 0x18a, 0x18b, 0x18c, 0x18d, 0x18e, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0x18b, 0x18c, 0x18d, 0x18e,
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

/// A float of the `.lit4` pool at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(gp_word(c, off))
}

/// A word at `gp + off`.
fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

/// The animation model of the rider at `rider`.
fn model_of(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.rider_anim)
}

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const MINUS_HALF: FpuF32 = FpuF32(0xbf00_0000);
const MINUS_ONE: u32 = 0xbf80_0000;

/// The animation id of layer 2 of the rider's model.
fn current_anim(c: &mut Cpu, rider: u32) -> R<u32> {
    let model = model_of(c, rider);
    ssx3_game_animation::track_blend::call_get_layer_anim_id(c, model, 2)
}

/// Start `anim` on layer 2 of the rider's model when it differs from `cur` (`f12` = -1.0, flags
/// 0). Answers whether it started.
fn play_if_changed(c: &mut Cpu, rider: u32, cur: u32, anim: u32) -> R<bool> {
    if anim == cur {
        return Ok(false);
    }
    let model = model_of(c, rider);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, model, anim, 0, MINUS_ONE)?;
    Ok(true)
}

/// A `LoadState(self, iface)` thunk: the object's vtable slot 2 (`{ delta; fn }` at `+0x10`),
/// called with `this = iface + delta`, `self`, the state size and `iface` (in `a3`).
fn load_state(c: &mut Cpu, this: u32, iface: u32, size: u32) -> R<u32> {
    c.lend_span(this, size, |c| gvcall(c, iface, 0, 2, &[this, size, iface]))
}

// --- Wipeout. ----------------------------------------------------------------------------------

/// `void RiderWipeoutSub_SelectTumbleAnim(self)` (0x12da88): map the rider's current tumble
/// animation (0x148..0x169) to its twin for the mode (the arms of the jump table), and switch to
/// it when it changed, then update the animation speed.
pub fn rider_wipeout_sub_select_tumble_anim(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + WIPEOUT_RIDER);
    let mode_one = read_wipeout_control(c, this, |x| x.rider_state) == 1;
    let cur = current_anim(c, rider)?;
    let idx = cur.wrapping_sub(0x148);
    let mut anim = cur;
    if idx < TUMBLE_ANIMS.len() as u32 {
        let (plain, one) = TUMBLE_ANIMS[idx as usize];
        anim = if mode_one { one } else { plain };
    }
    if play_if_changed(c, rider, cur, anim)? {
        crate::ai_10::call_rider_wipeout_sub_update_anim_speed(c, this)?;
    }
    Ok(())
}

/// `void RiderWipeoutSub_SwitchToAnimSetA(self)` (0x12dd98): when the rider's flag (`+0x150`) is
/// 1 switch to animation 0x174, else map 0x175..0x183 through the jump table; play the new
/// animation when it changed, then update the animation speed.
pub fn rider_wipeout_sub_switch_to_anim_set_a(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + WIPEOUT_RIDER);
    let cur = current_anim(c, rider)?;
    let flag = read_rider(c, rider, |x| x.use_root_pose_override) as u32;
    let mut anim = cur;
    if flag == 1 {
        anim = 0x174;
    } else {
        let idx = cur.wrapping_sub(0x175);
        if idx < SET_A_ANIMS.len() as u32 && SET_A_ANIMS[idx as usize] != 0 {
            anim = SET_A_ANIMS[idx as usize];
        }
    }
    if play_if_changed(c, rider, cur, anim)? {
        crate::ai_10::call_rider_wipeout_sub_update_anim_speed(c, this)?;
    }
    Ok(())
}

/// `void RiderWipeoutSub_PlayEndAnimA(self)` (0x12df48): map the rider's animation 0x16a..0x183
/// to its end animation (0x185..0x18e) through the jump table and play it when it changed.
pub fn rider_wipeout_sub_play_end_anim_a(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + WIPEOUT_RIDER);
    let cur = current_anim(c, rider)?;
    let idx = cur.wrapping_sub(0x16a);
    let mut anim = cur;
    if idx < END_A_ANIMS.len() as u32 && END_A_ANIMS[idx as usize] != 0 {
        anim = END_A_ANIMS[idx as usize];
    }
    play_if_changed(c, rider, cur, anim)?;
    Ok(())
}

/// `RiderWipeoutSub_LoadState(self, iface)` (0x12e740): the interface's slot 2 with size 0x80.
pub fn rider_wipeout_sub_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<u32> {
    load_state(c, this, iface, 0x80)
}

// --- Prewind. ----------------------------------------------------------------------------------

/// `void RiderPrewindSub_Exit(self)` (0x12e9b0): nothing to tear down.
pub fn rider_prewind_sub_exit(_c: &mut Cpu) {}

// --- Reset. ------------------------------------------------------------------------------------

/// `void RiderResetSub_Enter(self)` (0x12f230): clear the phase and the layer sequence's word
/// at `+0x90`; for the local player stop the transition of the player's section when it has one
/// and start a new fade (two white effect records of 0x14 bytes, `f12`/`f14` = 0.5, `f13` = 0)
/// that keeps the phase word (`self + 4`) as its flag.
pub fn rider_reset_sub_enter(c: &mut Cpu, this: u32) -> R<()> {
    with_reset_control(c, this, |x| x.fade_percent = 0.0);
    let rider = vbase(c, this + RESET_RIDER);
    let model = model_of(c, rider);
    let sequence = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, model, 2)?;
    with_sequence(c, sequence, |s| s.time_scale = 0.0);
    if call_rider_reset_sub_is_local_player(c, this)? == 0 {
        return Ok(());
    }
    let world = gp_word(c, G_WORLD);
    let player = read_rider(c, rider, |x| x.view_index) as u32;
    let section = rd32(c, world + 0x84);
    let manager = gcall(c, GET_TRANSITION_MAN, [section, player])?;
    if rd32(c, manager + 0x44) != 0 {
        ssx3_game_visualfx::angerfx_2::call_transition_stop(c, manager)?;
    }
    let white = FpuF32::ONE.0;
    let from = ssx3_game_visualfx::transition_pool::call_transition_alloc(c)?;
    ssx3_game_visualfx::boardwakefx_4::call_transition_effect_ctor(c, from)?;
    wr32(c, from, TRANSITION_EFFECT_VTABLE);
    for i in 0..4 {
        wr32(c, from + 4 + 4 * i, white);
    }
    let to = ssx3_game_visualfx::transition_pool::call_transition_alloc(c)?;
    ssx3_game_visualfx::boardwakefx_4::call_transition_effect_ctor(c, to)?;
    wr32(c, to, TRANSITION_EFFECT_VTABLE);
    for i in 0..4 {
        wr32(c, to + 4 + 4 * i, white);
    }
    c.f[12] = HALF.0;
    c.f[13] = 0;
    c.f[14] = HALF.0;
    c.g[T0][0] = 0;
    c.g[T1][0] = sx(this + RESET_PHASE);
    c.lend_at(&[this + RESET_PHASE], |c| {
        gcall(c, TRANSITION_START, [manager, 1, from, to])
    })?;
    Ok(())
}

/// `bool RiderResetSub_IsLocalPlayer(self)` (0x12f588): false unless the rider's player record
/// (`+0x87c`) is present, else whether the player id (`+0x870`) is not negative.
pub fn rider_reset_sub_is_local_player(c: &mut Cpu, this: u32) -> u32 {
    let rider = vbase(c, this + RESET_RIDER);
    let (local, view) = read_rider(c, rider, |x| (x.is_local, x.view_index));
    if local == 0 {
        return 0;
    }
    (view >= 0) as u32
}

/// `RiderResetSub_LoadState(self, iface)` (0x12f5e8): the interface's slot 2 with size 8.
pub fn rider_reset_sub_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<u32> {
    load_state(c, this, iface, 0x8)
}

// --- Natural air. ------------------------------------------------------------------------------

/// `RiderNaturalAirSub_LoadState(self, iface)` (0x12fc28): the interface's slot 2 with size 0x14.
pub fn rider_natural_air_sub_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<u32> {
    load_state(c, this, iface, 0x14)
}

// --- Board press. ------------------------------------------------------------------------------

/// `void RiderBoardPressSub_Enter(self)` (0x12fc60): reset the phase and the four words and the
/// rider's `+0x360` word.
pub fn rider_board_press_sub_enter(c: &mut Cpu, this: u32) {
    let rider = vbase(c, this + PRESS_RIDER);
    with_board_press_control(c, this, |x| x.state = 0);
    with_rider(c, rider, |x| x.jump_held_sec = 0.0);
    with_board_press_control(c, this, |x| {
        x.is_ollie_held = 0;
        x.balance_sec = 0.0;
        x.off_balance_sec = 0.0;
        x.press_timer = 0.0;
    });
}

/// `void RiderBoardPressSub_FlipStance(self)` (0x12fec8): flip the rider's press side, copy the
/// constant quad into the model, rotate the model's second quad by half the angle of the side
/// (`sin` scales the three constants, `cos` is the fourth lane), copy the side into the model,
/// toggle the stance between 1 and 2, negate the two steering words and call the empty hook.
pub fn rider_board_press_sub_flip_stance(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + PRESS_RIDER);
    let side = with_rider(c, rider, |x| {
        x.is_riding_fakie ^= 1;
        x.is_riding_fakie
    }) as u32;
    let angle = if side == 0 {
        -FpuF32::ZERO
    } else {
        -lit(c, LIT_FLIP_ANGLE)
    };
    let angle = angle * HALF;
    let model = model_of(c, rider);
    let quad: [f32; 4] = std::array::from_fn(|i| f32::from_bits(rd32(c, FLIP_QUAD + 4 * i as u32)));
    with_anim(c, model, |a| a.orientation_offset[0] = quad);
    c.f[12] = angle.0;
    // `Math_SinCos` writes the two results through pointers: lent guest memory.
    let (sin, cos) = ssx3_game_base::scratch::lend(c, 8, |c, out| -> R<(FpuF32, FpuF32)> {
        gcall(c, MATH_SIN_COS, [out, out + 4])?;
        Ok((rdf(c, out), rdf(c, out + 4)))
    })?;
    let k0 = rdf(c, FLIP_SCALE);
    let k1 = rdf(c, FLIP_SCALE + 4);
    let k2 = rdf(c, FLIP_SCALE + 8);
    let (x, y, z) = (sin * k0, sin * k1, sin * k2);
    let rotation = [x, y, z, cos].map(|v| f32::from_bits(v.0));
    with_anim(c, model, |a| a.orientation_offset[1] = rotation);
    let model = model_of(c, rider);
    with_anim(c, model, |a| a.is_flipped = side as i32);
    with_rider(c, rider, |x| {
        match x.railslide_mode {
            1 => x.railslide_mode = 2,
            2 => x.railslide_mode = 1,
            _ => {}
        }
        let flip = |v: f32| f32::from_bits(v.to_bits() ^ 0x8000_0000);
        x.slewed[12].cur = flip(x.slewed[12].cur);
        x.slewed[12].target = flip(x.slewed[12].target);
    });
    crate::rider_5::call_rider_empty_stance_hook(c, rider)?;
    Ok(())
}

/// `void RiderBoardPressSub_UpdatePhase2(self)` (0x1304d0): set the phase to 1.
pub fn rider_board_press_sub_update_phase2(c: &mut Cpu, this: u32) {
    with_board_press_control(c, this, |x| x.state = 1);
}

/// `bool RiderBoardPressSub_CheckRelease(self, state)` (0x131200): the stick is a pair of signed
/// 6-bit fields of the input word (`state + 4`: bits 0..5 and 6..11), scaled. A centred first
/// field with a small second one adds the rider's speed (scaled) to the slew value (`+0xc`), any
/// other input clears it. The press then ends when the slew passes 0.5, or, by the rider's
/// phase (2: the forward constant against the first field, 1: the first field against the
/// back constant). Ending stores the speed-scaled values in the rider (`+0x278`, `+0x27c`) and
/// answers 1 when its timer (`+0x274`) is below 0.5; any other path answers whether the timer is
/// zero.
pub fn rider_board_press_sub_check_release(c: &mut Cpu, this: u32, state: u32) -> u32 {
    let rider = vbase(c, this + PRESS_RIDER);
    let flags = rd32(c, state + 4);
    let lo = ((flags << 26) as i32) >> 26;
    let hi = ((flags << 20) as i32) >> 26;
    let scale = lit(c, LIT_RELEASE_SCALE);
    let f_lo = FpuF32::from_i32(lo) * scale;
    let f_hi = FpuF32::from_i32(hi) * scale;
    if !f_lo.eq_s(FpuF32::ZERO) || !f_hi.abs().lt(HALF) {
        with_board_press_control(c, this, |x| x.press_timer = 0.0);
    } else {
        let step = lit(c, LIT_RELEASE_STEP);
        let speed = FpuF32::from_f32(read_rider(c, rider, |x| x.time_scale));
        let delta = speed * step;
        with_board_press_control(c, this, |x| {
            x.press_timer = (FpuF32::from_f32(x.press_timer) + delta).to_f32();
        });
    }
    let slew = FpuF32::from_f32(read_board_press_control(c, this, |x| x.press_timer));
    let finish = if HALF.lt(slew) {
        true
    } else {
        match read_rider(c, rider, |x| x.press_mode) as u32 {
            2 => lit(c, LIT_RELEASE_FWD).lt(f_lo),
            1 => f_lo.lt(lit(c, LIT_RELEASE_BACK)),
            _ => false,
        }
    };
    if finish {
        let speed = FpuF32::from_f32(read_rider(c, rider, |x| x.time_scale));
        let boost = lit(c, LIT_RELEASE_BOOST);
        let value = (speed + speed) * boost;
        let timer = with_rider(c, rider, |x| {
            x.slewed[11].target = 0.0;
            x.slewed[11].rate = value.to_f32();
            FpuF32::from_f32(x.slewed[11].cur)
        });
        if timer.lt(HALF) {
            return 1;
        }
    }
    let timer = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[11].cur));
    timer.eq_s(FpuF32::ZERO) as u32
}

/// `void RiderBoardPressSub_Cancel(self)` (0x131348): settle the slew, finish the press and,
/// when the press was in phase 1 or 2, finish the metric and grant the boost (`f12` = the
/// metric's answer, left in `f0`).
pub fn rider_board_press_sub_cancel(c: &mut Cpu, this: u32) -> R<()> {
    call_rider_board_press_sub_settle_slew(c, this)?;
    crate::ai_18::call_rider_board_press_sub_finish_press(c, this)?;
    let rider = vbase(c, this + PRESS_RIDER);
    let (phase, metrix) = read_rider(c, rider, |x| (x.press_mode as u32, x.metrix));
    if phase.wrapping_sub(1) < 2 {
        crate::ridermetrix_3::call_finish_board_press(c, metrix)?;
        crate::computer_3::call_rider_add_boost(c, rider, 1, c.f[0])?;
    }
    Ok(())
}

/// `void RiderBoardPressSub_SettleSlew(self)` (0x1313a8): the rider's steering (`+0x280`) picks
/// the slew output: below -0.5 it is -1 with the speed scaled by the left constant, above 0.5 it
/// is 1 with the right constant, else 0 with the centre one. The constants are per 60 Hz frame.
pub fn rider_board_press_sub_settle_slew(c: &mut Cpu, this: u32) {
    let rider = vbase(c, this + PRESS_RIDER);
    let (steer, speed) = read_rider(c, rider, |x| {
        (
            FpuF32::from_f32(x.slewed[12].cur),
            FpuF32::from_f32(x.time_scale),
        )
    });
    let (side, k) = if steer.lt(MINUS_HALF) {
        (MINUS_ONE, lit(c, LIT_SLEW_LEFT))
    } else if HALF.lt(steer) {
        (FpuF32::ONE.0, lit(c, LIT_SLEW_RIGHT))
    } else {
        (0, lit(c, LIT_SLEW_CENTRE))
    };
    let value = speed * ssx3_game_base::tick::step_from_frame60(c, k);
    with_rider(c, rider, |x| {
        x.slewed[12].target = f32::from_bits(side);
        x.slewed[12].rate = value.to_f32();
    });
}

/// `RiderBoardPressSub_LoadState(self, iface)` (0x1315d0): the interface's slot 2 with size 0x14.
pub fn rider_board_press_sub_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<u32> {
    load_state(c, this, iface, 0x14)
}

// --- Cruise. -----------------------------------------------------------------------------------

/// `void RiderCruiseSub_Enter(self)` (0x131608): clear the two board press words of the rider.
pub fn rider_cruise_sub_enter(c: &mut Cpu, this: u32) {
    let rider = vbase(c, this + CRUISE_RIDER);
    with_rider(c, rider, |x| {
        x.proximity_action_delay = 0.0;
        x.jump_held_sec = 0.0;
    });
}

// --- Railslide. --------------------------------------------------------------------------------

/// `void RiderRailslideSub_Exit(self)` (0x132048): clear the rider's railslide word and put its
/// pitch constant back (the float is copied as a word; `f0` keeps it, as in the old body).
pub fn rider_railslide_sub_exit(c: &mut Cpu, this: u32) {
    let rider = vbase(c, this + RAIL_RIDER);
    let pitch = gp_word(c, LIT_RAILSLIDE_EXIT);
    c.f[0] = pitch;
    with_rider(c, rider, |x| {
        x.slewed[6].target = 0.0;
        x.slewed[6].rate = f32::from_bits(pitch);
    });
}

/// `bool RiderRailslideSub_SetRail(self, rail)` (0x132620): `rail` -1 only stores it. Otherwise,
/// when the rider's speed (`+0x2f0`) is positive and bit 1 of its flags (`+0xb2c`) is set, store
/// the rail in the state record, set the rider's sub-state 0xc and answer 1. Else, a rail that
/// differs from the current one plays the rail change sound; the rail is stored and the answer
/// is 0.
pub fn rider_railslide_sub_set_rail(c: &mut Cpu, this: u32, rail: u32) -> R<u32> {
    if rail != u32::MAX {
        let rider = vbase(c, this + RAIL_RIDER);
        let (speed, flags, handler) = read_rider(c, rider, |x| {
            (
                FpuF32::from_f32(x.uber_timer),
                x.uber_flags as u32,
                x.rider_handler,
            )
        });
        if FpuF32::ZERO.lt(speed) && (flags >> 1) & 1 != 0 {
            with_uber_grind_control(c, handler + UBER_GRIND_CONTROL, |x| {
                x.current_grind = rail as i32
            });
            crate::rider_main_state::call_rider_set_sub_state(c, rider, 0xc)?;
            return Ok(1);
        }
        if rail as i32 != read_railslide_control(c, this, |x| x.prev_grind_held) {
            let audio = gcall(c, AUDIO_GET_INSTANCE, [])?;
            gcall(c, AUDIO_PLAY_RAIL_CHANGE_SOUND, [audio, rider])?;
        }
    }
    with_railslide_control(c, this, |x| x.prev_grind_held = rail as i32);
    Ok(0)
}

/// `RiderRailslideSub_LoadState(self, iface)` (0x132878): the interface's slot 2 with size 8.
pub fn rider_railslide_sub_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<u32> {
    load_state(c, this, iface, 0x8)
}

// --- Handplant. --------------------------------------------------------------------------------

/// `void RiderHandplantSub_Exit(self)` (0x132f98): clear the rider's handplant words and put
/// its pitch constant back (`f0` keeps the float, as in the old body).
pub fn rider_handplant_sub_exit(c: &mut Cpu, this: u32) {
    let rider = vbase(c, this + HANDPLANT_RIDER);
    let pitch = gp_word(c, LIT_HANDPLANT_EXIT);
    c.f[0] = pitch;
    with_rider(c, rider, |x| {
        x.handplant_mode = 0;
        x.slewed[7].rate = f32::from_bits(pitch);
        x.slewed[7].target = 0.0;
    });
}

/// `RiderHandplantSub_LoadState(self, iface)` (0x1330f0): the interface's slot 2 with size 0x14.
pub fn rider_handplant_sub_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<u32> {
    load_state(c, this, iface, 0x14)
}

// --- Spin. -------------------------------------------------------------------------------------

/// Whether the sub-state's phase is `phase` and the rider's layer 2 animation entry is `entry`.
fn spin_trick_anim(c: &mut Cpu, this: u32, phase: u32, entry: u32) -> R<u32> {
    if read_spin_control(c, this, |x| x.grab_state) as u32 != phase {
        return Ok(0);
    }
    let rider = vbase(c, this + SPIN_RIDER);
    let model = model_of(c, rider);
    let anim = ssx3_game_animation::root_rotation::call_layer_anim_entry(c, model, 2)?;
    Ok((anim == entry) as u32)
}

/// `bool RiderSpinSub_IsTrickAnim12(self)` (0x135eb0): phase 2 and animation entry 0x12.
pub fn rider_spin_sub_is_trick_anim12(c: &mut Cpu, this: u32) -> R<u32> {
    spin_trick_anim(c, this, 2, 0x12)
}

/// `bool RiderSpinSub_IsTrickAnim13(self)` (0x135ef0): phase 4 and animation entry 0x13.
pub fn rider_spin_sub_is_trick_anim13(c: &mut Cpu, this: u32) -> R<u32> {
    spin_trick_anim(c, this, 4, 0x13)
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

fn a_rider_prewind_sub_exit(c: &mut Cpu) {
    adapt(c, e_rider_prewind_sub_exit)
}

fn e_rider_prewind_sub_exit(c: &mut Cpu, _: &Args) -> Done {
    rider_prewind_sub_exit(c);
    Ok(Out::VOID)
}

fn a_rider_reset_sub_is_local_player(c: &mut Cpu) {
    adapt(c, e_rider_reset_sub_is_local_player)
}

fn e_rider_reset_sub_is_local_player(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::word(rider_reset_sub_is_local_player(c, this)))
}

fn a_rider_board_press_sub_check_release(c: &mut Cpu) {
    let (this, state) = (arg(c, 0), arg(c, 1));
    let v = rider_board_press_sub_check_release(c, this, state);
    set_ret(c, v);
    ret(c);
}

fn a_rider_wipeout_sub_select_tumble_anim(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_select_tumble_anim)
}

fn e_rider_wipeout_sub_select_tumble_anim(c: &mut Cpu, a: &Args) -> Done {
    rider_wipeout_sub_select_tumble_anim(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_wipeout_sub_switch_to_anim_set_a(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_switch_to_anim_set_a)
}

fn e_rider_wipeout_sub_switch_to_anim_set_a(c: &mut Cpu, a: &Args) -> Done {
    rider_wipeout_sub_switch_to_anim_set_a(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_wipeout_sub_play_end_anim_a(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_play_end_anim_a)
}

fn e_rider_wipeout_sub_play_end_anim_a(c: &mut Cpu, a: &Args) -> Done {
    rider_wipeout_sub_play_end_anim_a(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_wipeout_sub_load_state(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_load_state)
}

fn e_rider_wipeout_sub_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_wipeout_sub_load_state(c, a.w(0), a.w(1))?))
}

fn a_rider_reset_sub_enter(c: &mut Cpu) {
    adapt(c, e_rider_reset_sub_enter)
}

fn e_rider_reset_sub_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_reset_sub_enter(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_reset_sub_load_state(c: &mut Cpu) {
    adapt(c, e_rider_reset_sub_load_state)
}

fn e_rider_reset_sub_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_reset_sub_load_state(c, a.w(0), a.w(1))?))
}

fn a_rider_natural_air_sub_load_state(c: &mut Cpu) {
    adapt(c, e_rider_natural_air_sub_load_state)
}

fn e_rider_natural_air_sub_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_natural_air_sub_load_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_board_press_sub_enter(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_enter)
}

fn e_rider_board_press_sub_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_board_press_sub_enter(c, a.w(0));
    Ok(Out::VOID)
}

fn a_rider_board_press_sub_flip_stance(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_flip_stance)
}

fn e_rider_board_press_sub_flip_stance(c: &mut Cpu, a: &Args) -> Done {
    rider_board_press_sub_flip_stance(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_board_press_sub_update_phase2(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_update_phase2)
}

fn e_rider_board_press_sub_update_phase2(c: &mut Cpu, a: &Args) -> Done {
    rider_board_press_sub_update_phase2(c, a.w(0));
    Ok(Out::VOID)
}

fn a_rider_board_press_sub_cancel(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_cancel)
}

fn e_rider_board_press_sub_cancel(c: &mut Cpu, a: &Args) -> Done {
    rider_board_press_sub_cancel(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_board_press_sub_settle_slew(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_settle_slew)
}

fn e_rider_board_press_sub_settle_slew(c: &mut Cpu, a: &Args) -> Done {
    rider_board_press_sub_settle_slew(c, a.w(0));
    Ok(Out::VOID)
}

fn a_rider_board_press_sub_load_state(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_load_state)
}

fn e_rider_board_press_sub_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_board_press_sub_load_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_cruise_sub_enter(c: &mut Cpu) {
    adapt(c, e_rider_cruise_sub_enter)
}

fn e_rider_cruise_sub_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_cruise_sub_enter(c, a.w(0));
    Ok(Out::VOID)
}

fn a_rider_railslide_sub_exit(c: &mut Cpu) {
    adapt(c, e_rider_railslide_sub_exit)
}

fn e_rider_railslide_sub_exit(c: &mut Cpu, a: &Args) -> Done {
    rider_railslide_sub_exit(c, a.w(0));
    Ok(Out::VOID)
}

fn a_rider_railslide_sub_set_rail(c: &mut Cpu) {
    adapt(c, e_rider_railslide_sub_set_rail)
}

fn e_rider_railslide_sub_set_rail(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_railslide_sub_set_rail(c, a.w(0), a.w(1))?))
}

fn a_rider_railslide_sub_load_state(c: &mut Cpu) {
    adapt(c, e_rider_railslide_sub_load_state)
}

fn e_rider_railslide_sub_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_railslide_sub_load_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_handplant_sub_exit(c: &mut Cpu) {
    adapt(c, e_rider_handplant_sub_exit)
}

fn e_rider_handplant_sub_exit(c: &mut Cpu, a: &Args) -> Done {
    rider_handplant_sub_exit(c, a.w(0));
    Ok(Out::VOID)
}

fn a_rider_handplant_sub_load_state(c: &mut Cpu) {
    adapt(c, e_rider_handplant_sub_load_state)
}

fn e_rider_handplant_sub_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_handplant_sub_load_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_spin_sub_is_trick_anim12(c: &mut Cpu) {
    adapt(c, e_rider_spin_sub_is_trick_anim12)
}

fn e_rider_spin_sub_is_trick_anim12(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_spin_sub_is_trick_anim12(c, a.w(0))?))
}

fn a_rider_spin_sub_is_trick_anim13(c: &mut Cpu) {
    adapt(c, e_rider_spin_sub_is_trick_anim13)
}

fn e_rider_spin_sub_is_trick_anim13(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_spin_sub_is_trick_anim13(c, a.w(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// RiderResetSub_IsLocalPlayer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_reset_sub_is_local_player(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012f588;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_reset_sub_is_local_player)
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
        let this = x0;
        let v = rider_reset_sub_is_local_player(c, this);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderWipeoutSub_SelectTumbleAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_wipeout_sub_select_tumble_anim(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012da88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_wipeout_sub_select_tumble_anim)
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
        let r = rider_wipeout_sub_select_tumble_anim(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderWipeoutSub_SwitchToAnimSetA called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_wipeout_sub_switch_to_anim_set_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012dd98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_wipeout_sub_switch_to_anim_set_a)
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
        let r = rider_wipeout_sub_switch_to_anim_set_a(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderWipeoutSub_PlayEndAnimA called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_wipeout_sub_play_end_anim_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012df48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_wipeout_sub_play_end_anim_a)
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
        let r = rider_wipeout_sub_play_end_anim_a(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBoardPressSub_SettleSlew called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_board_press_sub_settle_slew(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001313a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_board_press_sub_settle_slew)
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
        rider_board_press_sub_settle_slew(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderRailslideSub_SetRail called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_railslide_sub_set_rail(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00132620;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_railslide_sub_set_rail)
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
        let r = rider_railslide_sub_set_rail(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBoardPressSub_FlipStance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_board_press_sub_flip_stance(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012fec8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_board_press_sub_flip_stance)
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
        let r = rider_board_press_sub_flip_stance(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBoardPressSub_Cancel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_board_press_sub_cancel(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00131348;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_board_press_sub_cancel)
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
        let r = rider_board_press_sub_cancel(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBoardPressSub_UpdatePhase2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_board_press_sub_update_phase2(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001304d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_board_press_sub_update_phase2)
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
        rider_board_press_sub_update_phase2(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_da88,
        a_rider_wipeout_sub_select_tumble_anim,
        "RiderWipeoutSub_SelectTumbleAnim",
    ),
    (
        0x0012_dd98,
        a_rider_wipeout_sub_switch_to_anim_set_a,
        "RiderWipeoutSub_SwitchToAnimSetA",
    ),
    (
        0x0012_df48,
        a_rider_wipeout_sub_play_end_anim_a,
        "RiderWipeoutSub_PlayEndAnimA",
    ),
    (
        0x0012_e740,
        a_rider_wipeout_sub_load_state,
        "RiderWipeoutSub_LoadState",
    ),
    (
        0x0012_e9b0,
        a_rider_prewind_sub_exit,
        "RiderPrewindSub_Exit",
    ),
    (0x0012_f230, a_rider_reset_sub_enter, "RiderResetSub_Enter"),
    (
        0x0012_f588,
        a_rider_reset_sub_is_local_player,
        "RiderResetSub_IsLocalPlayer",
    ),
    (
        0x0012_f5e8,
        a_rider_reset_sub_load_state,
        "RiderResetSub_LoadState",
    ),
    (
        0x0012_fc28,
        a_rider_natural_air_sub_load_state,
        "RiderNaturalAirSub_LoadState",
    ),
    (
        0x0012_fc60,
        a_rider_board_press_sub_enter,
        "RiderBoardPressSub_Enter",
    ),
    (
        0x0012_fec8,
        a_rider_board_press_sub_flip_stance,
        "RiderBoardPressSub_FlipStance",
    ),
    (
        0x0013_04d0,
        a_rider_board_press_sub_update_phase2,
        "RiderBoardPressSub_UpdatePhase2",
    ),
    (
        0x0013_1200,
        a_rider_board_press_sub_check_release,
        "RiderBoardPressSub_CheckRelease",
    ),
    (
        0x0013_1348,
        a_rider_board_press_sub_cancel,
        "RiderBoardPressSub_Cancel",
    ),
    (
        0x0013_13a8,
        a_rider_board_press_sub_settle_slew,
        "RiderBoardPressSub_SettleSlew",
    ),
    (
        0x0013_15d0,
        a_rider_board_press_sub_load_state,
        "RiderBoardPressSub_LoadState",
    ),
    (
        0x0013_1608,
        a_rider_cruise_sub_enter,
        "RiderCruiseSub_Enter",
    ),
    (
        0x0013_2048,
        a_rider_railslide_sub_exit,
        "RiderRailslideSub_Exit",
    ),
    (
        0x0013_2620,
        a_rider_railslide_sub_set_rail,
        "RiderRailslideSub_SetRail",
    ),
    (
        0x0013_2878,
        a_rider_railslide_sub_load_state,
        "RiderRailslideSub_LoadState",
    ),
    (
        0x0013_2f98,
        a_rider_handplant_sub_exit,
        "RiderHandplantSub_Exit",
    ),
    (
        0x0013_30f0,
        a_rider_handplant_sub_load_state,
        "RiderHandplantSub_LoadState",
    ),
    (
        0x0013_5eb0,
        a_rider_spin_sub_is_trick_anim12,
        "RiderSpinSub_IsTrickAnim12",
    ),
    (
        0x0013_5ef0,
        a_rider_spin_sub_is_trick_anim13,
        "RiderSpinSub_IsTrickAnim13",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::race::rider_handler::{
        BoardPressControl, HandplantControl, NaturalAirControl, RailslideControl, ResetControl,
        SpinControl, UberGrindControl, WipeoutControl,
    };
    use ssx3_game_base::vbase::VbPtr;

    const SEEDS: u32 = 150;
    /// Sub-state words the fixtures write raw: the wipeout mode, the press slew, the current rail.
    const WIPEOUT_MODE: u32 = 0x0;
    const PRESS_SLEW: u32 = 0xc;
    const RAIL_CURRENT: u32 = 0x4;
    /// The spin sub-state's phase (`SpinControl::grab_state`).
    const SPIN_PHASE: u32 = 0x4;
    /// Rider offsets the fixtures write raw: the animation model, the state record, the metrics,
    /// the player record and id, the rail speed and flags, and the board press words.
    const RIDER_MODEL: u32 = 0x784;
    const RIDER_STATE_RECORD: u32 = 0x77c;
    const RIDER_METRIX: u32 = 0x790;
    const RIDER_TUMBLE_FLAG: u32 = 0x150;
    const RIDER_PLAYER_RECORD: u32 = 0x87c;
    const RIDER_PLAYER_ID: u32 = 0x870;
    const RIDER_RAIL_SPEED: u32 = 0x2f0;
    const RIDER_RAIL_FLAGS: u32 = 0xb2c;
    const RIDER_PRESS_SIDE: u32 = 0x320;
    const RIDER_PRESS_STANCE: u32 = 0x328;
    const RIDER_PRESS_PHASE: u32 = 0x330;
    const RIDER_PRESS_STEER: u32 = 0x280;
    const RIDER_PRESS_SPEED: u32 = 0x300;
    const RIDER_PRESS_TIMER: u32 = 0x274;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x61d0;
    const MAGIC: u32 = 0x5e07_001d;
    /// Where the wrappers store `v0`, the call counter and the script of results the scripted
    /// callees answer from, the animation id the animation queries answer, the answer of
    /// `IsLocalPlayer`, the allocator's counter and the two floats `Math_SinCos` stores.
    const RESULT: u32 = DATA + 0x61f0;
    const COUNTER: u32 = DATA + 0x61e0;
    const ANSWER: u32 = DATA + 0x61f8;
    const LOCAL: u32 = DATA + 0x61fc;
    const ALLOC_N: u32 = DATA + 0x61e8;
    const SCRIPT: u32 = DATA + 0x6200;
    const SINCOS: u32 = DATA + 0x6180;
    /// Fixture data: the sub-state object, the rider, the animation model, the state record,
    /// the interface and its vtable, the input state, the allocator's area, the transition
    /// manager, the layer sequence and the world with its section.
    const SELF: u32 = DATA + 0x10000;
    const RIDER: u32 = DATA + 0x12000;
    const MODEL: u32 = DATA + 0x14000;
    const RECORD: u32 = DATA + 0x15000;
    const IFACE: u32 = DATA + 0x16000;
    const VT: u32 = DATA + 0x16100;
    const STATE: u32 = DATA + 0x17000;
    const ALLOC: u32 = DATA + 0x18000;
    const OBJ: u32 = DATA + 0x19000;
    const SEQ: u32 = DATA + 0x1a000;
    const WORLD: u32 = DATA + 0x1b000;
    const SECTION: u32 = DATA + 0x1b200;
    /// A guest function with an override slot, used as the vtable method.
    const VMETH: u32 = 0x0011_d660;

    const TUMBLE_TABLE: [u32; 34] = [
        0x0012dae8, 0x0012daf4, 0x0012db00, 0x0012db0c, 0x0012db18, 0x0012db24, 0x0012db30,
        0x0012db3c, 0x0012db48, 0x0012db54, 0x0012db60, 0x0012db6c, 0x0012db78, 0x0012db84,
        0x0012db90, 0x0012db9c, 0x0012dba8, 0x0012dbb4, 0x0012dbc0, 0x0012dbcc, 0x0012dbd8,
        0x0012dbe4, 0x0012dbf0, 0x0012dbfc, 0x0012dc08, 0x0012dc14, 0x0012dc20, 0x0012dc2c,
        0x0012dc38, 0x0012dc44, 0x0012dc50, 0x0012dc5c, 0x0012dc68, 0x0012dc68,
    ];
    const SET_A_TABLE: [u32; 15] = [
        0x0012ddf8, 0x0012de00, 0x0012de08, 0x0012de10, 0x0012de18, 0x0012de20, 0x0012de28,
        0x0012de30, 0x0012de38, 0x0012de40, 0x0012de4c, 0x0012de28, 0x0012de30, 0x0012de38,
        0x0012de40,
    ];
    const END_A_TABLE: [u32; 26] = [
        0x0012df98, 0x0012dfa0, 0x0012dfa8, 0x0012dfb0, 0x0012dfb8, 0x0012dfc0, 0x0012dfc8,
        0x0012dfd0, 0x0012dfd8, 0x0012dfe0, 0x0012dfe4, 0x0012dfe4, 0x0012dfe4, 0x0012dfe4,
        0x0012dfe4, 0x0012dfe4, 0x0012dfe4, 0x0012dfe4, 0x0012dfe4, 0x0012dfe4, 0x0012dfe4,
        0x0012dfe4, 0x0012dfc8, 0x0012dfd0, 0x0012dfd8, 0x0012dfe0,
    ];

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

    /// A float: mostly one of the given values, sometimes an edge case or random.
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

    /// The allocator: the next 0x20-byte block of the area.
    fn alloc(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(ALLOC_N);
        c.bus.write32(ALLOC_N, n + 1);
        ALLOC + 0x20 * n
    }

    /// `Math_SinCos`: store the two fixture floats through the two pointers.
    fn sincos(c: &mut Cpu) -> u32 {
        let (p, q) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let (x, y) = (c.bus.read32(SINCOS), c.bus.read32(SINCOS + 4));
        c.bus.write32(p, x);
        c.bus.write32(q, y);
        0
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

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_update_speed s00 OVERRIDE_0012E528 f_0012e528__generated scripted;
        fake_anim_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| c.bus.read32(ANSWER);
        fake_anim_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| c.bus.read32(ANSWER);
        fake_sequence s10 OVERRIDE_00311B20 f_00311b20__generated |_| SEQ;
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated scripted;
        fake_is_local s00 OVERRIDE_0012F588 f_0012f588__generated |c| c.bus.read32(LOCAL);
        fake_transition_man s06 OVERRIDE_00230698 f_00230698__generated |_| OBJ;
        fake_transition_stop s09 OVERRIDE_002E4578 f_002e4578__generated scripted;
        fake_alloc s09 OVERRIDE_002E4CE8 f_002e4ce8__generated alloc;
        fake_ctor s09 OVERRIDE_002E4D70 f_002e4d70__generated scripted;
        fake_start s09 OVERRIDE_002E4370 f_002e4370__generated scripted;
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated sincos;
        fake_stance_hook s00 OVERRIDE_00116930 f_00116930__generated scripted;
        fake_finish_press s00 OVERRIDE_00131428 f_00131428__generated scripted;
        fake_settle_slew s00 OVERRIDE_001313A8 f_001313a8__generated scripted;
        fake_finish_board_press s00 OVERRIDE_00119A38 f_00119a38__generated scripted;
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated scripted;
        fake_set_sub_state s00 OVERRIDE_0011FEC8 f_0011fec8__generated scripted;
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated scripted;
        fake_rail_sound s08 OVERRIDE_00299B70 f_00299b70__generated scripted;
        fake_vmeth s00 OVERRIDE_0011D660 f_0011d660__generated |c| {
            crate::difftest::load_words(c);
            scripted(c)
        };
    }

    /// A scrambled machine at `entry` (the dispatcher-shaped twins need `pc`), the fakes armed
    /// with a script of results, the stack window zeroed (the old body reads stack words it
    /// never wrote), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_001d ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                script(c, &mut r);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The results the scripted callees answer: about half zero, the rest small or -1.
    fn script(c: &mut Cpu, r: &mut Rng) {
        for i in 0..16 {
            let v = if r.next_u32() % 2 == 0 {
                0
            } else {
                pick(r, &[1, 2, 0xffff_ffff, 3, 0x8000_0000, 7])
            };
            put32(c, SCRIPT + 4 * i, v);
        }
    }

    macro_rules! wrapped_v0 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    macro_rules! boundary_test {
        ($test:ident, $addr:expr, $shard:ident, $gen:ident, $adapter:ident, |$c:ident, $r:ident, $s:tt| $fix:expr) => {
            #[test]
            fn $test() {
                run($adapter, $addr, SEEDS, &|$c, $r, $s| $fix);
            }
        };
    }

    /// Half the seeds: the sub-state's `_vb$6cRider` word at `at` is a live typed word with wrong
    /// bytes behind it (after every raw write), so a raw read of it fails the test.
    fn stale_vbase(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 1 {
            adopt_stale::<VbPtr>(c, at);
        }
    }

    /// The common world of the sub-state fixtures: the object at `SELF` with the rider pointer
    /// at `rider_off`, the rider with its model, the state record and the metrics.
    fn world(c: &mut Cpu, r: &mut Rng, rider_off: u32) {
        fill(c, r, SELF, 0x60);
        fill(c, r, RIDER, 0x400);
        fill(c, r, MODEL, 0x40);
        put32(c, SELF + rider_off, RIDER);
        put32(c, RIDER + RIDER_MODEL, MODEL);
        put32(c, RIDER + RIDER_STATE_RECORD, RECORD);
        put32(c, RIDER + RIDER_METRIX, DATA + 0x1c000);
    }

    // --- Wipeout. ------------------------------------------------------------------------------

    // Branches: the animation 0x146..0x16b (every table index 0x148..0x169 and one below and
    // above), the mode 0, 1 and other, the animation unchanged (no play) or changed (play and
    // speed update).
    boundary_test!(
        rider_wipeout_sub_select_tumble_anim_boundary,
        0x0012_da88,
        s00,
        f_0012da88__generated,
        a_rider_wipeout_sub_select_tumble_anim,
        |c, r, seed| {
            world(c, r, WIPEOUT_RIDER);
            for (i, t) in TUMBLE_TABLE.iter().enumerate() {
                put32(c, 0x0045_7fa0 + 4 * i as u32, *t);
            }
            put32(c, ANSWER, 0x146 + seed % 38);
            put32(c, SELF + WIPEOUT_MODE, (seed / 38) % 3);
            stale_vbase(c, r, SELF + WIPEOUT_RIDER);
            args(c, &[SELF]);
        }
    );

    // Branches: the flag 1 (0x174) or not, the animation 0x173..0x185 (every table index
    // 0x175..0x183 including the join entry 0x17f and the repeated tail, one below and above),
    // changed or not.
    boundary_test!(
        rider_wipeout_sub_switch_to_anim_set_a_boundary,
        0x0012_dd98,
        s00,
        f_0012dd98__generated,
        a_rider_wipeout_sub_switch_to_anim_set_a,
        |c, r, seed| {
            world(c, r, WIPEOUT_RIDER);
            for (i, t) in SET_A_TABLE.iter().enumerate() {
                put32(c, 0x0045_80a0 + 4 * i as u32, *t);
            }
            put32(c, ANSWER, 0x173 + seed % 19);
            let flag = if (seed / 19) % 3 == 0 {
                1
            } else {
                (seed / 19) % 3 + 1
            };
            put32(c, RIDER + RIDER_TUMBLE_FLAG, flag);
            stale_vbase(c, r, SELF + WIPEOUT_RIDER);
            args(c, &[SELF]);
        }
    );

    // Branches: the animation 0x168..0x185 (every table index 0x16a..0x183: the first ten arms,
    // the twelve join entries, the four repeated arms, and below/above), changed or not.
    boundary_test!(
        rider_wipeout_sub_play_end_anim_a_boundary,
        0x0012_df48,
        s00,
        f_0012df48__generated,
        a_rider_wipeout_sub_play_end_anim_a,
        |c, r, seed| {
            world(c, r, WIPEOUT_RIDER);
            for (i, t) in END_A_TABLE.iter().enumerate() {
                put32(c, 0x0045_8110 + 4 * i as u32, *t);
            }
            put32(c, ANSWER, 0x168 + seed % 30);
            stale_vbase(c, r, SELF + WIPEOUT_RIDER);
            args(c, &[SELF]);
        }
    );

    /// A `LoadState` fixture: the interface object whose vtable slot 2 is a fake method with a
    /// random `this` delta (sometimes negative), the object and an interface pointer.
    fn load_state_fixture(c: &mut Cpu, r: &mut Rng) {
        put32(c, IFACE, VT);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VT + 0x10, delta as u16);
        put32(c, VT + 0x14, VMETH);
        args(c, &[SELF, IFACE]);
    }

    wrapped_v0!(new_wipeout_load_state, a_rider_wipeout_sub_load_state);
    wrapped_v0!(new_reset_load_state, a_rider_reset_sub_load_state);
    wrapped_v0!(new_air_load_state, a_rider_natural_air_sub_load_state);
    wrapped_v0!(new_press_load_state, a_rider_board_press_sub_load_state);
    wrapped_v0!(new_rail_load_state, a_rider_railslide_sub_load_state);
    wrapped_v0!(new_hand_load_state, a_rider_handplant_sub_load_state);

    // The `LoadState` thunks: the vtable call with `this = iface + delta`, `self`, the size and
    // `iface`; the callee's answer (through RAM). One branch (a tail call).
    macro_rules! load_state_test {
        ($test:ident, $addr:expr, $old:ident, $new:ident, $state:ident) => {
            #[test]
            fn $test() {
                run($new, $addr, SEEDS, &|c, r, _| {
                    fill(c, r, SELF, $state::SIZE / 4);
                    load_state_fixture(c, r);
                    hold_live::<$state>(c, SELF);
                });
            }
        };
    }

    load_state_test!(
        rider_wipeout_sub_load_state_boundary,
        0x0012_e740,
        old_wipeout_load_state,
        new_wipeout_load_state,
        WipeoutControl
    );
    load_state_test!(
        rider_reset_sub_load_state_boundary,
        0x0012_f5e8,
        old_reset_load_state,
        new_reset_load_state,
        ResetControl
    );
    load_state_test!(
        rider_natural_air_sub_load_state_boundary,
        0x0012_fc28,
        old_air_load_state,
        new_air_load_state,
        NaturalAirControl
    );
    load_state_test!(
        rider_board_press_sub_load_state_boundary,
        0x0013_15d0,
        old_press_load_state,
        new_press_load_state,
        BoardPressControl
    );
    load_state_test!(
        rider_railslide_sub_load_state_boundary,
        0x0013_2878,
        old_rail_load_state,
        new_rail_load_state,
        RailslideControl
    );
    load_state_test!(
        rider_handplant_sub_load_state_boundary,
        0x0013_30f0,
        old_hand_load_state,
        new_hand_load_state,
        HandplantControl
    );

    // --- Prewind. ------------------------------------------------------------------------------

    // The empty exit: no calls, no writes.
    #[test]
    fn rider_prewind_sub_exit_boundary() {
        run(a_rider_prewind_sub_exit, 0x0012_e9b0, SEEDS, &|c, r, _| {
            world(c, r, 0);
            args(c, &[SELF]);
        });
    }

    // --- Reset. --------------------------------------------------------------------------------

    // Branches: the player is local (the answer is zero or not) or not; the transition manager
    // has a running transition (`+0x44`: stop it) or not; both effect records and the start
    // call with the float arguments.
    boundary_test!(
        rider_reset_sub_enter_boundary,
        0x0012_f230,
        s00,
        f_0012f230__generated,
        a_rider_reset_sub_enter,
        |c, r, _| {
            world(c, r, RESET_RIDER);
            put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
            put32(c, WORLD + 0x84, SECTION);
            put32(c, SEQ + 0x90, r.next_u32());
            put32(c, OBJ + 0x44, pick(r, &[0, 0, 0x1234]));
            put32(c, LOCAL, pick(r, &[0, 1, 1, 2, 0xffff_ffff]));
            put32(c, ALLOC_N, 0);
            stale_vbase(c, r, SELF + RESET_RIDER);
            args(c, &[SELF]);
        }
    );

    wrapped_v0!(new_is_local, a_rider_reset_sub_is_local_player);

    // Branches: no player record (0), a record with a negative player id (0) and a
    // non-negative one (1).
    #[test]
    fn rider_reset_sub_is_local_player_boundary() {
        run(new_is_local, 0x0012_f588, SEEDS, &|c, r, _| {
            world(c, r, RESET_RIDER);
            put32(c, RIDER + RIDER_PLAYER_RECORD, pick(r, &[0, 1, 5]));
            put32(
                c,
                RIDER + RIDER_PLAYER_ID,
                pick(r, &[0, 5, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff]),
            );
            stale_vbase(c, r, SELF + RESET_RIDER);
            args(c, &[SELF]);
        });
    }

    // --- Board press. --------------------------------------------------------------------------

    // The four resets, through the rider pointer at `+0x14`.
    boundary_test!(
        rider_board_press_sub_enter_boundary,
        0x0012_fc60,
        s00,
        f_0012fc60__generated,
        a_rider_board_press_sub_enter,
        |c, r, _| {
            world(c, r, PRESS_RIDER);
            stale_vbase(c, r, SELF + PRESS_RIDER);
            args(c, &[SELF]);
        }
    );

    // Branches: the side after the flip is 0 (angle -0) or not (angle -constant); the stance 1
    // (to 2), 2 (to 1) or other (unchanged); random constants and sine/cosine words.
    boundary_test!(
        rider_board_press_sub_flip_stance_boundary,
        0x0012_fec8,
        s00,
        f_0012fec8__generated,
        a_rider_board_press_sub_flip_stance,
        |c, r, _| {
            world(c, r, PRESS_RIDER);
            put32(
                c,
                RIDER + RIDER_PRESS_SIDE,
                pick(r, &[0, 1, 0, 1, 3, 0xffff_ffff]),
            );
            put32(c, RIDER + RIDER_PRESS_STANCE, pick(r, &[0, 1, 2, 3]));
            fill(c, r, FLIP_QUAD, 4);
            fill(c, r, FLIP_SCALE, 3);
            put32(c, GAME_GP.wrapping_add(LIT_FLIP_ANGLE as u32), r.edge_f32());
            put32(c, SINCOS, r.edge_f32());
            put32(c, SINCOS + 4, r.edge_f32());
            stale_vbase(c, r, SELF + PRESS_RIDER);
            args(c, &[SELF]);
        }
    );

    boundary_test!(
        rider_board_press_sub_update_phase2_boundary,
        0x0013_04d0,
        s00,
        f_001304d0__generated,
        a_rider_board_press_sub_update_phase2,
        |c, r, _| {
            world(c, r, PRESS_RIDER);
            stale_vbase(c, r, SELF + PRESS_RIDER);
            args(c, &[SELF]);
        }
    );

    wrapped_v0!(new_check_release, a_rider_board_press_sub_check_release);

    // Branches (the fields and constants are drawn so that each combination turns up over the
    // seeds): the first field nonzero or zero, the second one small (< 0.5 scaled) or large,
    // the slew above 0.5 or not, the phase 2 (forward constant against the first field), 1 (back
    // constant) or other, the finishing path with the timer below 0.5 (1) or not, and the
    // final timer-is-zero answer.
    #[test]
    fn rider_board_press_sub_check_release_boundary() {
        run(new_check_release, 0x0013_1200, SEEDS, &|c, r, _| {
            world(c, r, PRESS_RIDER);
            let field = |r: &mut Rng| match r.next_u32() % 4 {
                0 => 0,
                _ => r.next_u32() & 0x3f,
            };
            let lo = field(r);
            let hi = field(r);
            let noise = r.next_u32() & 0xf_ffff;
            put32(c, STATE + 4, lo | hi << 6 | noise << 12);
            let scale = [0.03125f32, 0.0078125, 1.0, 0.5, 0.0];
            let signed = [0.4f32, -0.4, 0.0, 0.1, -0.1, 2.0, -2.0];
            let lits = [
                (LIT_RELEASE_SCALE, fpick(r, &scale)),
                (LIT_RELEASE_STEP, fpick(r, &[0.5, -0.25, 1.0])),
                (LIT_RELEASE_FWD, fpick(r, &signed)),
                (LIT_RELEASE_BACK, fpick(r, &signed)),
                (LIT_RELEASE_BOOST, fpick(r, &[0.0166667, 2.0, -1.0])),
            ];
            for (off, v) in lits {
                put32(c, GAME_GP.wrapping_add(off as u32), v);
            }
            let slews = [0.0f32, 0.4, 0.6, -0.7, 5.0];
            put32(c, SELF + PRESS_SLEW, fpick(r, &slews));
            put32(
                c,
                RIDER + RIDER_PRESS_SPEED,
                fpick(r, &[1.0, 12.5, -3.0, 0.0]),
            );
            put32(c, RIDER + RIDER_PRESS_PHASE, pick(r, &[0, 1, 2, 2, 1, 3]));
            put32(
                c,
                RIDER + RIDER_PRESS_TIMER,
                fpick(r, &[0.0, 0.3, 0.7, -0.2, 1.5]),
            );
            stale_vbase(c, r, SELF + PRESS_RIDER);
            args(c, &[SELF, STATE]);
        });
    }

    // Branches: the phase 1, 2 and others (the metric and boost only for 1 and 2, with `f12`
    // taken from `f0`).
    boundary_test!(
        rider_board_press_sub_cancel_boundary,
        0x0013_1348,
        s00,
        f_00131348__generated,
        a_rider_board_press_sub_cancel,
        |c, r, _| {
            world(c, r, PRESS_RIDER);
            put32(
                c,
                RIDER + RIDER_PRESS_PHASE,
                pick(r, &[0, 1, 2, 3, 0xffff_ffff, 1, 2]),
            );
            stale_vbase(c, r, SELF + PRESS_RIDER);
            args(c, &[SELF]);
        }
    );

    /// Typed only: the lean's slew step is 0.025 per 60 Hz frame on either side and back.
    #[test]
    fn rider_board_press_sub_settle_slew_follows_the_rate() {
        for steer in [-1.0f32, 0.0, 1.0] {
            for hz in [60u32, 120, 240] {
                let mut c = crate::difftest::fresh();
                world(&mut c, &mut Rng(1), PRESS_RIDER);
                ssx3_game_base::tick::set_for_test(&mut c, hz);
                for off in [LIT_SLEW_LEFT, LIT_SLEW_RIGHT, LIT_SLEW_CENTRE] {
                    put32(&mut c, GAME_GP.wrapping_add(off as u32), 0.025f32.to_bits());
                }
                with_rider(&mut c, RIDER, |x| {
                    x.slewed[12].cur = steer;
                    x.time_scale = 1.0;
                });
                rider_board_press_sub_settle_slew(&mut c, SELF);
                let step = read_rider(&mut c, RIDER, |x| x.slewed[12].rate);
                let expected = 0.025 * 60.0 / hz as f32;
                assert!((step - expected).abs() < 1e-8, "{steer} at {hz} Hz: {step}");
            }
        }
    }

    // Branches: steering below -0.5, above 0.5 and in between (also exactly +-0.5 and edge
    // floats), with random constants.
    boundary_test!(
        rider_board_press_sub_settle_slew_boundary,
        0x0013_13a8,
        s00,
        f_001313a8__generated,
        a_rider_board_press_sub_settle_slew,
        |c, r, _| {
            world(c, r, PRESS_RIDER);
            put32(
                c,
                RIDER + RIDER_PRESS_STEER,
                fpick(r, &[-1.0, -0.5, -0.7, 0.0, 0.5, 0.7, 2.0]),
            );
            for off in [LIT_SLEW_LEFT, LIT_SLEW_RIGHT, LIT_SLEW_CENTRE] {
                put32(c, GAME_GP.wrapping_add(off as u32), r.edge_f32());
            }
            stale_vbase(c, r, SELF + PRESS_RIDER);
            args(c, &[SELF]);
        }
    );

    // --- Cruise. -------------------------------------------------------------------------------

    boundary_test!(
        rider_cruise_sub_enter_boundary,
        0x0013_1608,
        s00,
        f_00131608__generated,
        a_rider_cruise_sub_enter,
        |c, r, _| {
            world(c, r, CRUISE_RIDER);
            stale_vbase(c, r, SELF + CRUISE_RIDER);
            args(c, &[SELF]);
        }
    );

    // --- Railslide. ----------------------------------------------------------------------------

    boundary_test!(
        rider_railslide_sub_exit_boundary,
        0x0013_2048,
        s01,
        f_00132048__generated,
        a_rider_railslide_sub_exit,
        |c, r, _| {
            world(c, r, RAIL_RIDER);
            put32(
                c,
                GAME_GP.wrapping_add(LIT_RAILSLIDE_EXIT as u32),
                r.edge_f32(),
            );
            stale_vbase(c, r, SELF + RAIL_RIDER);
            args(c, &[SELF]);
        }
    );

    wrapped_v0!(new_set_rail, a_rider_railslide_sub_set_rail);

    // Branches: the rail -1 (store only); the rider's speed positive with bit 1 of the flags
    // (sub-state call, answer 1) or not; the rail equal to the current one (no sound) or not
    // (instance and sound calls).
    #[test]
    fn rider_railslide_sub_set_rail_boundary() {
        run(new_set_rail, 0x0013_2620, SEEDS, &|c, r, _| {
            world(c, r, RAIL_RIDER);
            let current = pick(r, &[0, 3, 0xffff_ffff, 7]);
            put32(c, SELF + RAIL_CURRENT, current);
            let rail = pick(r, &[0xffff_ffff, current, 0, 3, 9, current]);
            put32(
                c,
                RIDER + RIDER_RAIL_SPEED,
                fpick(r, &[0.0, 1.0, -1.0, 0.5, 100.0]),
            );
            put32(
                c,
                RIDER + RIDER_RAIL_FLAGS,
                pick(r, &[0, 2, 3, 1, 0xfff0_0002, 4]),
            );
            hold_live::<Rider>(c, RIDER);
            hold_live::<UberGrindControl>(c, RECORD + UBER_GRIND_CONTROL);
            stale_vbase(c, r, SELF + RAIL_RIDER);
            args(c, &[SELF, rail]);
        });
    }

    // --- Handplant. ----------------------------------------------------------------------------

    boundary_test!(
        rider_handplant_sub_exit_boundary,
        0x0013_2f98,
        s01,
        f_00132f98__generated,
        a_rider_handplant_sub_exit,
        |c, r, _| {
            world(c, r, HANDPLANT_RIDER);
            put32(
                c,
                GAME_GP.wrapping_add(LIT_HANDPLANT_EXIT as u32),
                r.edge_f32(),
            );
            stale_vbase(c, r, SELF + HANDPLANT_RIDER);
            args(c, &[SELF]);
        }
    );

    // --- Spin. ---------------------------------------------------------------------------------

    wrapped_v0!(new_trick12, a_rider_spin_sub_is_trick_anim12);
    wrapped_v0!(new_trick13, a_rider_spin_sub_is_trick_anim13);

    /// A spin fixture: the phase and the animation entry the query answers around the two
    /// interesting values.
    fn spin_fixture(c: &mut Cpu, r: &mut Rng) {
        world(c, r, SPIN_RIDER);
        put32(c, SELF + SPIN_PHASE, pick(r, &[2, 4, 2, 4, 0, 3]));
        put32(
            c,
            ANSWER,
            pick(r, &[0x12, 0x13, 0x12, 0x13, 0, 0x112, 0xffff_ffff]),
        );
        if r.next_u32() % 2 == 1 {
            hold_live::<SpinControl>(c, SELF);
        }
        stale_vbase(c, r, SELF + SPIN_RIDER);
        args(c, &[SELF]);
    }

    // Branches: the phase 2 (query, answer 1 for entry 0x12) or not (0).
    #[test]
    fn rider_spin_sub_is_trick_anim12_boundary() {
        run(new_trick12, 0x0013_5eb0, SEEDS, &|c, r, _| {
            spin_fixture(c, r)
        });
    }

    // Branches: the phase 4 (query, answer 1 for entry 0x13) or not (0).
    #[test]
    fn rider_spin_sub_is_trick_anim13_boundary() {
        run(new_trick13, 0x0013_5ef0, SEEDS, &|c, r, _| {
            spin_fixture(c, r)
        });
    }
}
