//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-2`): the AI manager's end-of-race and sync helpers, the computer rider
//! settings, and the gate, finish-line and wipeout sub-states of the rider.
//!
//! The riders are the typed `Rider` (`read_rider`/`with_rider`); the AI manager and the
//! sub-state objects stay in guest RAM where the register-level code still reads them, through
//! the named offsets below. Calls into code that
//! is still register-level (the rider methods, the animation controller, the replay, the random
//! number generator, the vtable slot of the load-state interface) are `gcall`/`gvcall`s by
//! address, so the call logs match the old bodies'.
//!
//! Floats: every value that reaches RAM or a branch goes through `FpuF32` (compares, add, sub,
//! mul, `max`, `cvt.s.w`, `cvt.w.s`) or `VuF32` (the velocity scale and the length, as the old
//! bodies' VU0 macro code), in the old operation order. The float arguments of the register
//! level callees (`f12`, `f13`) are written where the old bodies write them and nowhere else,
//! because the callees read them and the boundary oracle compares them at every call; the float
//! results of `Rider_GetGateChargeAngle` and `AnimController_GetLayerProgress` are read from
//! `f0` after the call.
//!
//! Tick rate: the gate launch's charge ramp is `0.015` per 60 Hz tick (`gp - 0x7808`, not a
//! `1/60` entry); it is scaled by `60 / rate` (exact at 60), as the old body did. The other
//! `.lit4` constants (the finish-line damping, the slew steps, the gate step) follow the rate
//! through `tick.rs` and are loaded as they are.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers, the stale argument registers the old bodies leave behind for callees that do
//! not read them, `v0` leftovers of void functions, the FPU condition bit and the VU0 scratch
//! registers the old bodies leave behind, and the scratch copies of the velocity vectors the old
//! bodies bounce through their stack frames.

use crate::abi::{arg, ret, set_ret};
use crate::ai::{RiderList, list_count, list_get};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::race::rider_handler::{
    read_finish_line_control, read_gate_control, read_wipeout_control, with_finish_line_control,
    with_gate_control,
};
use ssx3_game_base::race::{Ai, GameModule, read_rider, with_rider};
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

const RIDER_SET_SLEW0_TARGET: u32 = 0x0011_3e80;
const RIDER_TURN_AROUND_IF_BACKWARD: u32 = 0x0011_4cc0;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x848`: the game module (its `+0x84` is the world, whose `+0xc` is the race manager).
const G_GAME: i32 = -0x848;
/// `gp - 0x204`: the object `cGameComm_OnRaceStartReset` resets.
const G_COMM: i32 = -0x204;
/// The AI option block (`D_005308B8`): the first word (`+0`) holds the per-player option bits,
/// the word at `+0x18` the global ones.
const OPTIONS: u32 = 0x0053_08b8;
const OPT_PLAYER_BITS: u32 = 0x0;
const OPT_GLOBAL_BITS: u32 = 0x18;
/// The zero velocity vector (a quadword at `0x4ff120`).
const ZERO_VECTOR: u32 = 0x004f_f120;

/// `.lit4` constants (offsets from `gp`) the bodies load.
const LIT_GATE_CLOCK_STEP: i32 = -0x7840;
const LIT_WAIT_PUSH_STEP: i32 = -0x783c;
const LIT_PUSH_SCALE: i32 = -0x7838;
const LIT_LAUNCH_LOW: i32 = -0x780c;
const LIT_LAUNCH_STEP: i32 = -0x7808;
const LIT_LAUNCH_HIGH: i32 = -0x7804;
const LIT_LAUNCH_MIN: i32 = -0x7800;
const LIT_FINISH_BRAKE_COMPONENT: i32 = -0x77fc;
const LIT_FINISH_RETURN_STEP: i32 = -0x77f8;
const LIT_STEER_NEGATIVE: i32 = -0x77f4;
const LIT_STEER_POSITIVE: i32 = -0x77f0;
const LIT_BRAKE_COMPONENT_MIN: i32 = -0x77ec;
const LIT_BRAKE_RETENTION: i32 = -0x77e8;
const LIT_SETTLE_RETENTION: i32 = -0x77e4;
const LIT_SETTLE_BRAKE_MAX: i32 = -0x77e0;
/// A mutable global (not a literal-pool entry): the speed below which the rider counts as
/// stopped (`gp + 0x1b9c`).
const G_STOP_SPEED: i32 = 0x1b9c;

/// The AI manager (`cAI`) is the typed `Ai`: the state (5 is the end of the race), the two sync
/// words (`podium_actors`), the roster of riders (`riders`) and the list of controllers
/// (`players`).
const AI_STATE_RACE_END: i32 = 5;
#[cfg(test)]
const AI_STATE: u32 = 0x00;
#[cfg(test)]
const AI_ROSTER: u32 = 0x28;
#[cfg(test)]
const AI_ROSTER_COUNT: u32 = 0x78;
#[cfg(test)]
const AI_CONTROLLERS: u32 = 0x40;
#[cfg(test)]
const AI_CONTROLLER_COUNT: u32 = 0x7c;
/// A rider object (`cPlayer`/`cComputer`, the rider handler): its ground motion's
/// `_vb$6cRider` (`+0x18`), the virtual base `cRider`.
const CTRL_RIDER: u32 = 0x18;

/// The rider fields the boundary tests write raw (the body reads them through `Rider`).
#[cfg(test)]
mod rider_off {
    pub const SELECTOR: u32 = 0x100;
    pub const POSE_VECTOR: u32 = 0x1b0;
    pub const VELOCITY: u32 = 0x1e0;
    pub const SLEW0: u32 = 0x1f0;
    pub const BRAKE: u32 = 0x214;
    pub const SPIN_RATE: u32 = 0x2dc;
    pub const LEAN_COMPONENT: u32 = 0x378;
    pub const FINISH_TIME: u32 = 0x470;
    pub const ANIM: u32 = 0x784;
    pub const METRIX: u32 = 0x790;
    pub const FINISHED: u32 = 0x87c;
    pub const HANDICAP: u32 = 0xb30;
}
#[cfg(test)]
use rider_off::{
    ANIM as RIDER_ANIM, BRAKE as RIDER_BRAKE, FINISH_TIME as RIDER_FINISH_TIME,
    FINISHED as RIDER_FINISHED, HANDICAP as RIDER_HANDICAP, LEAN_COMPONENT as RIDER_LEAN_COMPONENT,
    METRIX as RIDER_METRIX, POSE_VECTOR as RIDER_POSE_VECTOR, SELECTOR as RIDER_SELECTOR,
    SLEW0 as RIDER_SLEW0, SPIN_RATE as RIDER_SPIN_RATE, VELOCITY as RIDER_VELOCITY,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// The rider gate sub-state: the state (`+0`), a scale (`+0xc`), the launch charge (`+0x10`)
/// and its `_vb$6cRider` (`+0x14`, handler `+0x2a4`); the finish line's is at `+4` (handler
/// `+0x364`). The vbase words are read with `vbase` (typed once the handler adopts them).
#[cfg(test)]
const GATE_STATE: u32 = 0x00;
#[cfg(test)]
const GATE_SCALE: u32 = 0x0c;
#[cfg(test)]
const GATE_CHARGE: u32 = 0x10;
const GATE_RIDER: u32 = 0x14;
const FINISH_RIDER: u32 = 0x04;
/// The wipeout sub-state: the recovery meter (`+0x70`) and its `_vb$6cRider` (`+0x80`, handler
/// `+0x340`).
#[cfg(test)]
const WIPEOUT_METER: u32 = 0x70;
const WIPEOUT_RIDER: u32 = 0x80;

/// The app (`gp - 0x848`) `+0x84` is the typed `GameModule`; its `ai` is the race manager (its
/// `state` is the race state, 5 while racing; `event_timer_tick` the frame counter) and its
/// `replay` the replay (`ForceFinishRiders` reads it through the same `+0x84` link).
const GAME_WORLD: u32 = 0x84;
#[cfg(test)]
const WORLD_RACE: u32 = 0x0c;
#[cfg(test)]
const WORLD_REPLAY: u32 = 0x28;
#[cfg(test)]
const RACE_STATE: u32 = 0x00;
const RACE_STATE_RACING: i32 = 5;
#[cfg(test)]
const RACE_FRAMES: u32 = 0x0c;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A word at `gp + off`.
fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

/// A `.lit4` constant or global float at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(gp_word(c, off))
}

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// `vmulx.xyzw`: every lane times a scalar; the old bodies load the vector, scale it by the
/// float `s` (moved to `vf3.x` through `qmtc2`) and store the product.
fn vscale(q: [f32; 4], s: u32) -> [f32; 4] {
    let q = lanes(q);
    let s = VuF32(s);
    floats([q[0] * s, q[1] * s, q[2] * s, q[3] * s])
}

/// The rider's pose vector (`matrix[1]`) scaled into its velocity.
fn pose_into_velocity(c: &mut Cpu, rider: u32, s: u32) {
    let pose = read_rider(c, rider, |r| r.matrix[1]);
    let v = vscale(pose, s);
    with_rider(c, rider, |r| r.velocity = v);
}

/// The rider's velocity scaled in place.
fn scale_velocity(c: &mut Cpu, rider: u32, s: u32) {
    let v = read_rider(c, rider, |r| r.velocity);
    let v = vscale(v, s);
    with_rider(c, rider, |r| r.velocity = v);
}

fn fl(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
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

/// An amount per 60 Hz tick as the amount per tick at the game's rate (`x * 60 / rate`); at 60
/// the value is returned unchanged.
fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

/// Set the float argument `f12` / `f13` of the next register-level call.
fn set_f12(c: &mut Cpu, bits: u32) {
    c.f[12] = bits;
}

fn set_f13(c: &mut Cpu, bits: u32) {
    c.f[13] = bits;
}

const ONE_BITS: u32 = 0x3f80_0000;
const MINUS_ONE_BITS: u32 = 0xbf80_0000;

// --- The AI manager. ---------------------------------------------------------------------------

/// `void AI_ForceFinishRiders(cAI *ai)` (0x12b340): when the AI state is 5 (end of the race),
/// reset the comm object, then walk the controllers: a rider that has not finished and is less
/// than 10 seconds from the finish line gets the replay recording stopped, its force-finish
/// word set and its finish handler run; the first rider that is 10 or more away ends the walk.
pub fn ai_force_finish_riders(c: &mut Cpu, ai: u32) -> R<()> {
    if c.read_object::<Ai, _>(ai, |a| a.state) != AI_STATE_RACE_END {
        return Ok(());
    }
    let comm = gp_word(c, G_COMM);
    ssx3_game_dirtysock::gamecomm_3::call_c_game_comm_on_race_start_reset(c, comm)?;
    let far = FpuF32::from_f32(10.0);
    let mut i = 0u32;
    while (i as i32) < list_count(c, ai, RiderList::Players) {
        let ctrl = list_get(c, ai, RiderList::Players, i);
        let rider = vbase(c, ctrl + CTRL_RIDER);
        if read_rider(c, rider, |r| r.is_local) == 0 {
            let remaining = fl(read_rider(c, rider, |r| r.finish_time));
            if far.le(remaining) {
                return Ok(());
            }
            let game = gp_word(c, G_GAME);
            let module = rd32(c, game + GAME_WORLD);
            let replay = c.read_object::<GameModule, _>(module, |g| g.replay);
            ssx3_game_replay::snapshot_control::call_stop_recording(c, replay)?;
            with_rider(c, rider, |r| r.did_not_finish = 1);
            crate::rider_28::call_rider_on_finish_race(c, rider)?;
        }
        i += 1;
    }
    Ok(())
}

/// `int AI_GetSyncChecksum(cAI *ai)` (0x12b420): the AI's random value plus the sync checksum
/// of each rider of the roster.
pub fn ai_get_sync_checksum(c: &mut Cpu, ai: u32) -> R<u32> {
    let mut sum = ssx3_game_bx::bxrandom::call_rand_next_game(c)?;
    let mut i = 0u32;
    while (i as i32) < list_count(c, ai, RiderList::Roster) {
        let rider = list_get(c, ai, RiderList::Roster, i);
        let v = crate::rider_12::call_rider_get_sync_checksum(c, rider)?;
        sum = sum.wrapping_add(v);
        i += 1;
    }
    Ok(sum)
}

/// `void AI_ApplyComputerRiderSettings(cAI *ai, AIController *ctrl)` (0x12b698): the boost
/// setting from the option bits (global bit 3: 3; else global bit 0: 0; else player bit 5: 2;
/// else 1), the boost meter reset, the meter and boost mode from global bits 3 and 4, the boost
/// enable from bit 1, and the computer handicap last.
pub fn ai_apply_computer_rider_settings(c: &mut Cpu, _ai: u32, ctrl: u32) -> R<()> {
    let global = rd32(c, OPTIONS + OPT_GLOBAL_BITS);
    let mut setting = 1u32;
    if (global as i32 >> 3) & 1 != 0 {
        setting = 3;
    } else if global & 1 != 0 {
        setting = 0;
    } else {
        let player = rd32(c, OPTIONS + OPT_PLAYER_BITS);
        if player >> 5 & 1 != 0 {
            setting = 2;
        }
    }
    let rider = vbase(c, ctrl + CTRL_RIDER);
    with_rider(c, rider, |r| r.boost_mode = setting as i32);
    crate::rider_accessors::call_reset_boost_meter(c, rider)?;
    // The meter test reads the per-player word (`+0`), not the global one.
    let player = rd32(c, OPTIONS + OPT_PLAYER_BITS);
    if player >> 3 & 1 != 0 {
        with_rider(c, rider, |r| r.boost_meter_start = 1.0);
    }
    let global = rd32(c, OPTIONS + OPT_GLOBAL_BITS);
    if (global as i32 >> 4) & 1 != 0 {
        with_rider(c, rider, |r| r.boost_source_mask = 2);
    }
    let global = rd32(c, OPTIONS + OPT_GLOBAL_BITS);
    if (global as i32 >> 1) & 1 != 0 {
        crate::rider_12::call_rider_set_boost_enabled(c, rider, 1)?;
    }
    let handicap = ssx3_game_be::beintoption::call_be_option_int_get_computer_handicap(c)?;
    with_rider(c, rider, |r| r.start_handicap = handicap as i32);
    Ok(())
}

/// `void AI_RefreshRiderOverlaps(cAI *ai)` (0x12b788): refresh the overlap sets of every rider
/// of the roster.
pub fn ai_refresh_rider_overlaps(c: &mut Cpu, ai: u32) -> R<()> {
    let mut i = 0u32;
    while (i as i32) < list_count(c, ai, RiderList::Roster) {
        let rider = list_get(c, ai, RiderList::Roster, i);
        crate::rider_10::call_rider_refresh_overlaps(c, rider)?;
        i += 1;
    }
    Ok(())
}

/// `void AI_SetSyncWords(cAI *ai, int *src)` (0x12bac0): copy two words into the AI's sync block
/// (word by word, read then write, as the old loop did).
pub fn ai_set_sync_words(c: &mut Cpu, ai: u32, src: u32) {
    for i in 0..2u32 {
        // `src` may point into the AI block itself: read it from the written-back block.
        c.release_object(ai);
        let v = rd32(c, src.wrapping_add(4 * i));
        c.object::<Ai>(ai).podium_actors[i as usize] = v;
    }
}

/// `void AI_GetSyncWords(cAI *ai, int *dst)` (0x12baf0): copy the AI's sync block out.
pub fn ai_get_sync_words(c: &mut Cpu, ai: u32, dst: u32) {
    for i in 0..2u32 {
        let v = c.read_object::<Ai, _>(ai, |a| a.podium_actors[i as usize]);
        // `dst` may point into the AI block itself: write the block, not a stale view.
        c.release_object(ai);
        wr32(c, dst.wrapping_add(4 * i), v);
    }
}

// --- The rider gate. ---------------------------------------------------------------------------

/// The race manager: the app's game module's AI.
fn race_manager(c: &mut Cpu) -> u32 {
    let game = gp_word(c, G_GAME);
    let module = rd32(c, game + GAME_WORLD);
    c.read_object::<GameModule, _>(module, |g| g.ai)
}

/// `bool RiderGateSub_IsStartTimeReached(RiderGateSub *gate)` (0x12c028): only while the race is
/// running (state 5), true when the race clock (frames times the `1/60` step, truncated) has
/// reached the gate rider's start time (`+0xb30`).
pub fn ridergate_sub_is_start_time_reached(c: &mut Cpu, gate: u32) -> bool {
    let race = race_manager(c);
    if c.read_object::<Ai, _>(race, |a| a.state) != RACE_STATE_RACING {
        return false;
    }
    let frames = c.read_object::<Ai, _>(race, |a| a.event_timer_tick);
    let step = lit(c, LIT_GATE_CLOCK_STEP);
    let rider = vbase(c, gate + GATE_RIDER);
    let seconds = (FpuF32::from_i32(frames) * step).to_i32();
    let start = read_rider(c, rider, |r| r.start_handicap);
    seconds >= start
}

/// `bool RiderGateSub_CanStart(RiderGateSub *gate)` (0x12c078): true while the race is in
/// state 5; otherwise true when the gate rider's timer (`+0x470`) is not negative.
pub fn rider_gate_sub_can_start(c: &mut Cpu, gate: u32) -> bool {
    let race = race_manager(c);
    if c.read_object::<Ai, _>(race, |a| a.state) == RACE_STATE_RACING {
        return true;
    }
    let rider = vbase(c, gate + GATE_RIDER);
    let timer = fl(read_rider(c, rider, |r| r.finish_time));
    FpuF32::ZERO.le(timer)
}

/// `void RiderGateSub_UpdateWaitPush(RiderGateSub *gate, AiBits *bits)` (0x12c0c0): when the
/// signed 6-bit field at bit 12 of the first word of `bits`, scaled, is positive, play the
/// landing animation (id 2, blend -1) and go to state 3.
pub fn rider_gate_sub_update_wait_push(c: &mut Cpu, gate: u32, bits: u32) -> R<()> {
    let step = lit(c, LIT_WAIT_PUSH_STEP);
    let word = rd32(c, bits);
    let field = ((word << 14) as i32) >> 26;
    let value = FpuF32::from_i32(field) * step;
    if FpuF32::ZERO.lt(value) {
        let rider = vbase(c, gate + GATE_RIDER);
        set_f12(c, MINUS_ONE_BITS);
        let anim = read_rider(c, rider, |r| r.rider_anim);
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim, 2, 0, c.f[12])?;
        with_gate_control(c, gate, |g| g.gate_state = 3);
    }
    Ok(())
}

/// The sub-state `Rider_SetSubState` takes after a gate animation: 4 from main state 1, else 0.
fn leave_sub_state(c: &mut Cpu, rider: u32) -> R<()> {
    let main = crate::rider_accessors::call_get_main_state(c, rider)?;
    crate::rider_main_state::call_rider_set_sub_state(c, rider, if main == 1 { 4 } else { 0 })?;
    Ok(())
}

/// `void RiderGateSub_UpdatePush(RiderGateSub *gate)` (0x12c130): snap the slew targets to 1 and
/// 0, then either the gate animation finished (leave the push) or, in main state 3 and once the
/// push animation is past halfway, scale the rider's pose vector into its velocity and go to
/// main state 0.
pub fn rider_gate_sub_update_push(c: &mut Cpu, gate: u32) -> R<()> {
    set_f12(c, ONE_BITS);
    set_f13(c, 0);
    let rider = vbase(c, gate + GATE_RIDER);
    crate::rider_13::call_rider_set_slew3_and4_targets(c, rider, c.f[12], c.f[13])?;
    let anim = read_rider(c, rider, |r| r.rider_anim);
    let id = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, anim, 2)?;
    if id != 2 {
        leave_sub_state(c, rider)?;
        with_gate_control(c, gate, |g| g.gate_state = 0);
        return Ok(());
    }
    if crate::rider_accessors::call_get_main_state(c, rider)? != 3 {
        return Ok(());
    }
    let anim = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::rideranimbase::call_anim_controller_get_layer_progress(c, anim, 2)?;
    let progress = FpuF32(c.f[0]);
    if FpuF32::from_f32(0.5).lt(progress) {
        let scale = gp_word(c, LIT_PUSH_SCALE);
        pose_into_velocity(c, rider, scale);
        crate::rider_main_state::call_rider_set_main_state(c, rider, 0)?;
    }
    Ok(())
}

/// `void RiderGateSub_UpdateLaunch(RiderGateSub *gate)` (0x12c408): per-frame launch charge.
/// The rider's gate angle words get the current charge angle; the charge (`+0x10`) falls by one
/// step while it is above the low limit, rises by a step while below the high limit and
/// otherwise snaps to 1.0; the slew targets are set; in main state 3 with the charge at the
/// minimum the rider's pose vector, scaled by the gate's `+0xc`, becomes its velocity and the
/// main state 0 is entered; at exactly 1.0 the launch animation (id 6) plays and the sub-state
/// follows the main state (4 from main state 1, else 0). The step is `0.015` per 60 Hz tick.
pub fn rider_gate_sub_update_launch(c: &mut Cpu, gate: u32) -> R<()> {
    let rider = vbase(c, gate + GATE_RIDER);
    crate::rider_29::call_rider_get_gate_charge_angle(c, rider)?;
    let angle = c.f[0];
    let low = lit(c, LIT_LAUNCH_LOW);
    with_rider(c, rider, |r| {
        r.slewed[18].cur = f32::from_bits(angle);
        r.slewed[18].rate = 0.0;
        r.slewed[18].target = f32::from_bits(angle);
    });
    let step = lit(c, LIT_LAUNCH_STEP);
    let step = rate_step_60(c, step);
    let charge = FpuF32::from_f32(read_gate_control(c, gate, |g| g.gate_anticipate));
    let next = if low.lt(charge) {
        charge - step
    } else {
        let high = lit(c, LIT_LAUNCH_HIGH);
        if charge.lt(high) {
            charge + step
        } else {
            FpuF32::ONE
        }
    };
    set_f12(c, ONE_BITS);
    set_f13(c, 0);
    with_gate_control(c, gate, |g| g.gate_anticipate = next.to_f32());
    crate::rider_13::call_rider_set_slew3_and4_targets(c, rider, c.f[12], c.f[13])?;
    let main = crate::rider_accessors::call_get_main_state(c, rider)?;
    let mut charge = FpuF32::from_f32(read_gate_control(c, gate, |g| g.gate_anticipate));
    if main == 3 {
        let min = lit(c, LIT_LAUNCH_MIN);
        if min.le(charge) {
            let scale = read_gate_control(c, gate, |g| g.cur_thrust_max.to_bits());
            pose_into_velocity(c, rider, scale);
            crate::rider_main_state::call_rider_set_main_state(c, rider, 0)?;
            charge = FpuF32::from_f32(read_gate_control(c, gate, |g| g.gate_anticipate));
        }
    }
    if charge.eq_s(FpuF32::ONE) {
        set_f12(c, MINUS_ONE_BITS);
        let anim = read_rider(c, rider, |r| r.rider_anim);
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim, 6, 0, c.f[12])?;
        leave_sub_state(c, rider)?;
    }
    Ok(())
}

/// `RiderGateSub_LoadState(self, iface)` (0x12c590): slot 2 of the interface object,
/// `iface->v02(self, 0x14, iface)` (the interface also rides in `a3`).
pub fn rider_gate_sub_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<u32> {
    gvcall(c, iface, 0, 2, &[this, 0x14, iface])
}

// --- The rider finish line. --------------------------------------------------------------------

/// `void RiderFinishLineSub_Enter(RiderFinishLineSub *sub)` (0x12c5c8): bank the rider's
/// metrics, then store 1 in the state when the rider is stopped well enough to count as having
/// crossed the finish line: its speed (the length of the velocity vector) not above the stop
/// speed, no spin, and the lean component not below the brake limit; otherwise 0.
pub fn rider_finish_line_sub_enter(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + FINISH_RIDER);
    let metrix = read_rider(c, rider, |r| r.metrix);
    crate::ridermetrix_3::call_on_rider_reset(c, metrix, 1)?;
    let stop_speed = FpuF32(gp_word(c, G_STOP_SPEED));
    let (velocity, spin, component) =
        read_rider(c, rider, |r| (r.velocity, r.spin_rate, r.ground_normal[2]));
    let speed = fp(vlength(lanes(velocity)));
    let mut crossed = 0u32;
    if !stop_speed.lt(speed) {
        let spin = fl(spin);
        if spin.eq_s(FpuF32::ZERO) {
            let component = fl(component);
            let limit = lit(c, LIT_FINISH_BRAKE_COMPONENT);
            if !component.lt(limit) {
                crossed = 1;
            }
        }
    }
    with_finish_line_control(c, this, |f| f.finish_state = crossed as i32);
    Ok(())
}

/// `RiderFinishLineSub_LoadState(self, iface)` (0x12c9f8): `iface->v02(self, 4, iface)`.
pub fn rider_finish_line_sub_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<u32> {
    gvcall(c, iface, 0, 2, &[this, 0x4, iface])
}

/// Copy the zero velocity vector into the rider's velocity.
fn clear_velocity(c: &mut Cpu, rider: u32) {
    let q = c.bus.read128(ZERO_VECTOR);
    let v = [
        f32::from_bits(q as u32),
        f32::from_bits((q >> 32) as u32),
        f32::from_bits((q >> 64) as u32),
        f32::from_bits((q >> 96) as u32),
    ];
    with_rider(c, rider, |r| r.velocity = v);
}

/// State 0 of the finish line: pick the turn-around or braking, steer toward level, apply the
/// first damping stage until the stop condition is reached. Returns the animation id the state
/// leaves.
fn finish_line_brake(c: &mut Cpu, this: u32, rider: u32, mut id: u32) -> R<u32> {
    let mut turn = id == 0x15;
    if !turn {
        let spin = fl(read_rider(c, rider, |r| r.spin_rate));
        if spin.eq_s(FpuF32::ZERO) {
            turn = gcall(c, RIDER_TURN_AROUND_IF_BACKWARD, [rider])? != 0;
        }
    }
    if turn {
        set_f12(c, 0);
        id = 0x15;
        let f12 = c.f[12];
        set_f13(c, f12);
        crate::rider_13::call_rider_set_slew3_and4_targets(c, rider, c.f[12], c.f[13])?;
        return Ok(id);
    }
    if crate::rider_accessors::call_get_main_state(c, rider)? != 0 {
        return Ok(id);
    }
    let slew = fl(read_rider(c, rider, |r| r.slewed[0].cur));
    let steer = gp_word(c, LIT_STEER_NEGATIVE);
    set_f12(c, steer);
    if FpuF32::ZERO.lt(slew) {
        let steer = gp_word(c, LIT_STEER_POSITIVE);
        set_f12(c, steer);
    }
    id = 0xb;
    gcall(c, RIDER_SET_SLEW0_TARGET, [rider])?;
    crate::rider_13::call_rider_handle_boost_input(c, rider, 0, 0)?;
    let component_min = lit(c, LIT_BRAKE_COMPONENT_MIN);
    with_rider(c, rider, |r| r.spin_rate = 0.0);
    let component = fl(read_rider(c, rider, |r| r.ground_normal[2]));
    set_f12(c, 0);
    if component.lt(component_min) {
        let f12 = c.f[12];
        set_f13(c, f12);
        crate::rider_13::call_rider_set_slew3_and4_targets(c, rider, c.f[12], c.f[13])?;
        return Ok(id);
    }
    // Apply the velocity decay, then test the brake and the speed before settling.
    let retention = gp_word(c, LIT_BRAKE_RETENTION);
    scale_velocity(c, rider, retention);
    set_f13(c, ONE_BITS);
    let brake = fl(read_rider(c, rider, |r| r.slewed[3].cur)).abs();
    let mut stopped = brake.eq_s(FpuF32::ONE);
    if !stopped {
        let stop_speed = FpuF32(gp_word(c, G_STOP_SPEED));
        let velocity = read_rider(c, rider, |r| r.velocity);
        let speed = fp(vlength(lanes(velocity)));
        stopped = speed.lt(stop_speed);
    }
    if stopped {
        with_finish_line_control(c, this, |f| f.finish_state = 1);
    } else {
        crate::rider_13::call_rider_set_slew3_and4_targets(c, rider, c.f[12], c.f[13])?;
    }
    Ok(id)
}

/// State 1 of the finish line: level the slews and damp the velocity, then, once the brake is
/// small and the slew is level, go to state 2 and start the finish event (1 for a rider whose
/// selector is 1, else 4). Returns the animation id the state leaves.
fn finish_line_settle(c: &mut Cpu, this: u32, rider: u32, state: u32, mut id: u32) -> R<u32> {
    set_f12(c, 0);
    set_f13(c, 0);
    crate::rider_13::call_rider_set_slew3_and4_targets(c, rider, c.f[12], c.f[13])?;
    gcall(c, RIDER_SET_SLEW0_TARGET, [rider])?;
    let retention = gp_word(c, LIT_SETTLE_RETENTION);
    scale_velocity(c, rider, retention);
    let max = lit(c, LIT_SETTLE_BRAKE_MAX);
    let brake = fl(read_rider(c, rider, |r| r.slewed[3].cur)).abs();
    if !brake.lt(max) {
        return Ok(id);
    }
    let slew = fl(read_rider(c, rider, |r| r.slewed[0].cur));
    if !slew.eq_s(FpuF32::ZERO) {
        return Ok(id);
    }
    with_finish_line_control(c, this, |f| f.finish_state = 2);
    let selector = read_rider(c, rider, |r| r.should_celebrate_at_finish) as u32;
    id = 4;
    crate::computer_2::call_rider_set_timed_event(
        c,
        rider,
        if selector == state { 1 } else { 4 },
        c.f[12],
    )?;
    Ok(id)
}

/// State 2 of the finish line: advance the timed event at 3/4 animation speed, then at full
/// speed wait for layer 1 to stop playing; then record at least 10 seconds as the finish time
/// and go to state 3.
fn finish_line_event(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    clear_velocity(c, rider);
    let ctrl = read_rider(c, rider, |r| r.rider_anim);
    with_anim(c, ctrl, |a| {
        a.frame_rate_factor = f32::from_bits(0x3f40_0000)
    });
    crate::rider_4::call_rider_update_timed_event_anim(c, rider)?;
    let ctrl = read_rider(c, rider, |r| r.rider_anim);
    with_anim(c, ctrl, |a| a.frame_rate_factor = f32::from_bits(ONE_BITS));
    let ctrl = read_rider(c, rider, |r| r.rider_anim);
    let playing = ssx3_game_animation::root_rotation::call_layer_anim_entry(c, ctrl, 1)?;
    if playing == 0 {
        let time = fl(read_rider(c, rider, |r| r.finish_time)).max(FpuF32::from_f32(10.0));
        with_rider(c, rider, |r| r.finish_time = time.to_f32());
        with_finish_line_control(c, this, |f| f.finish_state = 3);
    }
    Ok(())
}

/// `void RiderFinishLineSub_HandleInput(RiderFinishLineSub *sub)` (0x12c678): settle the rider
/// by state (0 brake, 1 settle, 2 play the finish event, 3 hold still) and play the animation
/// the state chose when it differs from the one that was playing. The slew return step and the
/// damping factors are `.lit4` entries that follow the tick rate.
pub fn rider_finish_line_sub_handle_input(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + FINISH_RIDER);
    let ctrl = read_rider(c, rider, |r| r.rider_anim);
    let before = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, ctrl, 2)?;
    let return_step = lit(c, LIT_FINISH_RETURN_STEP);
    with_rider(c, rider, |r| {
        r.slewed[1].rate = return_step.to_f32();
        r.slewed[1].target = r.slewed[0].cur;
    });
    let state = read_finish_line_control(c, this, |f| f.finish_state) as u32;
    let mut id = before;
    if state == 1 {
        id = finish_line_settle(c, this, rider, state, id)?;
    } else if (state as i32) < 2 {
        if state == 0 {
            id = finish_line_brake(c, this, rider, id)?;
        }
    } else if state == 2 {
        finish_line_event(c, this, rider)?;
    } else if state == 3 {
        clear_velocity(c, rider);
    }
    if id != before {
        set_f12(c, MINUS_ONE_BITS);
        let ctrl = read_rider(c, rider, |r| r.rider_anim);
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, ctrl, id, 0, c.f[12])?;
    }
    Ok(())
}

// --- The rider wipeout. ------------------------------------------------------------------------

/// `void RiderWipeoutSub_UpdatePhase4(RiderWipeoutSub *sub)` (0x12d9d8): when the recovery meter
/// (`+0x70`) has reached 1.0 or the rider's timer is not negative, the recovery is strong; when
/// layer 2's animation has finished (or it is strong) apply the recovery boost and check the
/// reset path.
pub fn rider_wipeout_sub_update_phase4(c: &mut Cpu, this: u32) -> R<()> {
    let meter = FpuF32::from_f32(read_wipeout_control(c, this, |w| w.recover_percent));
    let rider = vbase(c, this + WIPEOUT_RIDER);
    let mut strong = 0u32;
    if FpuF32::ONE.le(meter) {
        strong = 1;
    } else {
        let timer = fl(read_rider(c, rider, |r| r.finish_time));
        if FpuF32::ZERO.le(timer) {
            strong = 1;
        }
    }
    let ctrl = read_rider(c, rider, |r| r.rider_anim);
    let finished =
        ssx3_game_animation::anim_pose::call_anim_controller_is_layer_anim_finished(c, ctrl, 2)?;
    if finished != 0 || strong != 0 {
        crate::computer_8::call_rider_add_wipeout_recovery_boost(c, rider, strong)?;
        crate::race_state::call_rider_check_reset_path(c, rider, 0, 2)?;
    }
    Ok(())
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

fn a_ai_force_finish_riders(c: &mut Cpu) {
    adapt(c, e_ai_force_finish_riders)
}

fn e_ai_force_finish_riders(c: &mut Cpu, a: &Args) -> Done {
    ai_force_finish_riders(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_get_sync_checksum(c: &mut Cpu) {
    adapt(c, e_ai_get_sync_checksum)
}

fn e_ai_get_sync_checksum(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ai_get_sync_checksum(c, a.w(0))?))
}

fn a_ai_apply_computer_rider_settings(c: &mut Cpu) {
    adapt(c, e_ai_apply_computer_rider_settings)
}

fn e_ai_apply_computer_rider_settings(c: &mut Cpu, a: &Args) -> Done {
    ai_apply_computer_rider_settings(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ai_refresh_rider_overlaps(c: &mut Cpu) {
    adapt(c, e_ai_refresh_rider_overlaps)
}

fn e_ai_refresh_rider_overlaps(c: &mut Cpu, a: &Args) -> Done {
    ai_refresh_rider_overlaps(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_set_sync_words(c: &mut Cpu) {
    let (ai, src) = (arg(c, 0), arg(c, 1));
    ai_set_sync_words(c, ai, src);
    ret(c);
}

fn a_ai_get_sync_words(c: &mut Cpu) {
    let (ai, dst) = (arg(c, 0), arg(c, 1));
    ai_get_sync_words(c, ai, dst);
    ret(c);
}

fn a_ridergate_sub_is_start_time_reached(c: &mut Cpu) {
    adapt(c, e_ridergate_sub_is_start_time_reached)
}

fn e_ridergate_sub_is_start_time_reached(c: &mut Cpu, a: &Args) -> Done {
    let gate = a.w(0);
    Ok(Out::word(
        ridergate_sub_is_start_time_reached(c, gate) as u32
    ))
}

fn a_rider_gate_sub_can_start(c: &mut Cpu) {
    adapt(c, e_rider_gate_sub_can_start)
}

fn e_rider_gate_sub_can_start(c: &mut Cpu, a: &Args) -> Done {
    let gate = a.w(0);
    Ok(Out::word(rider_gate_sub_can_start(c, gate) as u32))
}

fn a_rider_gate_sub_update_wait_push(c: &mut Cpu) {
    adapt(c, e_rider_gate_sub_update_wait_push)
}

fn e_rider_gate_sub_update_wait_push(c: &mut Cpu, a: &Args) -> Done {
    rider_gate_sub_update_wait_push(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_gate_sub_update_push(c: &mut Cpu) {
    adapt(c, e_rider_gate_sub_update_push)
}

fn e_rider_gate_sub_update_push(c: &mut Cpu, a: &Args) -> Done {
    rider_gate_sub_update_push(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_gate_sub_update_launch(c: &mut Cpu) {
    adapt(c, e_rider_gate_sub_update_launch)
}

fn e_rider_gate_sub_update_launch(c: &mut Cpu, a: &Args) -> Done {
    rider_gate_sub_update_launch(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_gate_sub_load_state(c: &mut Cpu) {
    adapt(c, e_rider_gate_sub_load_state)
}

fn e_rider_gate_sub_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_gate_sub_load_state(c, a.w(0), a.w(1))?))
}

fn a_rider_finish_line_sub_enter(c: &mut Cpu) {
    adapt(c, e_rider_finish_line_sub_enter)
}

fn e_rider_finish_line_sub_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_finish_line_sub_enter(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_finish_line_sub_handle_input(c: &mut Cpu) {
    adapt(c, e_rider_finish_line_sub_handle_input)
}

fn e_rider_finish_line_sub_handle_input(c: &mut Cpu, a: &Args) -> Done {
    rider_finish_line_sub_handle_input(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_finish_line_sub_load_state(c: &mut Cpu) {
    adapt(c, e_rider_finish_line_sub_load_state)
}

fn e_rider_finish_line_sub_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_finish_line_sub_load_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_wipeout_sub_update_phase4(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_update_phase4)
}

fn e_rider_wipeout_sub_update_phase4(c: &mut Cpu, a: &Args) -> Done {
    rider_wipeout_sub_update_phase4(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// AI_GetSyncChecksum called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_get_sync_checksum(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012b420;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_get_sync_checksum)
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
        let r = ai_get_sync_checksum(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_ApplyComputerRiderSettings called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_apply_computer_rider_settings(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012b698;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_apply_computer_rider_settings)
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
        let r = ai_apply_computer_rider_settings(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_SetSyncWords called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_set_sync_words(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012bac0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_set_sync_words)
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
        let (ai, src) = (x0, x1);
        ai_set_sync_words(c, ai, src);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_b340,
        a_ai_force_finish_riders,
        "AI_ForceFinishRiders",
    ),
    (0x0012_b420, a_ai_get_sync_checksum, "AI_GetSyncChecksum"),
    (
        0x0012_b698,
        a_ai_apply_computer_rider_settings,
        "AI_ApplyComputerRiderSettings",
    ),
    (
        0x0012_b788,
        a_ai_refresh_rider_overlaps,
        "AI_RefreshRiderOverlaps",
    ),
    (0x0012_bac0, a_ai_set_sync_words, "AI_SetSyncWords"),
    (0x0012_baf0, a_ai_get_sync_words, "AI_GetSyncWords"),
    (
        0x0012_c028,
        a_ridergate_sub_is_start_time_reached,
        "RiderGateSub_IsStartTimeReached",
    ),
    (
        0x0012_c078,
        a_rider_gate_sub_can_start,
        "RiderGateSub_CanStart",
    ),
    (
        0x0012_c0c0,
        a_rider_gate_sub_update_wait_push,
        "RiderGateSub_UpdateWaitPush",
    ),
    (
        0x0012_c130,
        a_rider_gate_sub_update_push,
        "RiderGateSub_UpdatePush",
    ),
    (
        0x0012_c408,
        a_rider_gate_sub_update_launch,
        "RiderGateSub_UpdateLaunch",
    ),
    (
        0x0012_c590,
        a_rider_gate_sub_load_state,
        "RiderGateSub_LoadState",
    ),
    (
        0x0012_c5c8,
        a_rider_finish_line_sub_enter,
        "RiderFinishLineSub_Enter",
    ),
    (
        0x0012_c678,
        a_rider_finish_line_sub_handle_input,
        "RiderFinishLineSub_HandleInput",
    ),
    (
        0x0012_c9f8,
        a_rider_finish_line_sub_load_state,
        "RiderFinishLineSub_LoadState",
    ),
    (
        0x0012_d9d8,
        a_rider_wipeout_sub_update_phase4,
        "RiderWipeoutSub_UpdatePhase4",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    const SEEDS: u32 = 150;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x61a0;
    const MAGIC: u32 = 0x5e07_001a;
    /// The call counter and the scripts of results the faked callees answer from: integer
    /// results (`v0`) and float results (`f0`).
    const COUNTER: u32 = DATA + 0x61b0;
    const SCRIPT: u32 = DATA + 0x61e0;
    const FSCRIPT: u32 = DATA + 0x6240;
    /// Where the wrappers store `v0`.
    const RESULT: u32 = DATA + 0x61c0;
    /// Fixture data.
    const AI: u32 = DATA + 0x10000;
    const CTRLS: u32 = DATA + 0x11000;
    const RIDERS: u32 = DATA + 0x12000;
    const RIDER_STRIDE: u32 = 0x1000;
    const ANIMS: u32 = DATA + 0x1a000;
    const SUB: u32 = DATA + 0x20000;
    const BITS: u32 = DATA + 0x20800;
    const IFACE: u32 = DATA + 0x21000;
    const VT_IFACE: u32 = DATA + 0x21200;
    const MODULE: u32 = DATA + 0x22000;
    const WORLD: u32 = DATA + 0x22200;
    const RACE: u32 = DATA + 0x22400;
    const COMM: u32 = DATA + 0x22600;
    const REPLAY: u32 = DATA + 0x22800;
    const SRC: u32 = DATA + 0x29000;
    const DST: u32 = DATA + 0x29100;
    const METRIX: u32 = DATA + 0x2a000;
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

    fn ctrl(k: u32) -> u32 {
        CTRLS + 0x40 * (k % 6)
    }

    fn rider(k: u32) -> u32 {
        RIDERS + RIDER_STRIDE * (k % 6)
    }

    /// Half the seeds: the `_vb$6cRider` words at `words` are live typed words with wrong bytes
    /// behind them (after every raw write), so a raw read of one fails the test.
    fn stale_vbases(c: &mut Cpu, r: &mut Rng, words: &[u32]) {
        if r.next_u32() % 2 == 1 {
            for &w in words {
                adopt_stale::<VbPtr>(c, w);
            }
        }
    }

    /// The controllers' words.
    fn ctrl_vbases(c: &mut Cpu, r: &mut Rng) {
        let words: Vec<u32> = (0..6).map(|k| ctrl(k) + CTRL_RIDER).collect();
        stale_vbases(c, r, &words);
    }

    /// A float from a pool of the values the bodies compare against: zeros of both signs, a
    /// denormal, halves, ones, ten and its neighbours, the launch limits.
    fn fpool(r: &mut Rng) -> u32 {
        pick(
            r,
            &[
                0,
                0x8000_0000,
                0x0000_0001,
                0x3f80_0000,
                0xbf80_0000,
                0x3f00_0000,
                0xbf00_0000,
                0x3f1e_b852,
                0x3c75_c291,
                0x3f7c_28f6,
                0x3f81_eb85,
                0x4120_0000,
                0x411f_ffff,
                0x4130_0000,
                0x4000_0000,
                0x3dcc_cccd,
                0x3c88_8889,
            ],
        )
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Every faked callee answers the next word of the script.
    fn scripted(c: &mut Cpu) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let v = c.bus.read32(SCRIPT + 4 * (n % 16));
        answer(c, v)
    }

    /// The callees with a float result also answer `f0` from the float script.
    fn scripted_f(c: &mut Cpu) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let v = c.bus.read32(SCRIPT + 4 * (n % 16));
        c.f[0] = c.bus.read32(FSCRIPT + 4 * (n % 16));
        answer(c, v)
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    $body(c)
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
        fake_rand scripted s10 OVERRIDE_00317810 f_00317810__generated;
        fake_checksum scripted s00 OVERRIDE_00125AD8 f_00125ad8__generated;
        fake_overlaps scripted s00 OVERRIDE_00120E50 f_00120e50__generated;
        fake_finish_race scripted s00 OVERRIDE_00125108 f_00125108__generated;
        fake_comm_reset scripted s06 OVERRIDE_00258950 f_00258950__generated;
        fake_stop_recording scripted s07 OVERRIDE_0026FA50 f_0026fa50__generated;
        fake_reset_boost scripted s00 OVERRIDE_00120D58 f_00120d58__generated;
        fake_boost_enabled scripted s00 OVERRIDE_00125958 f_00125958__generated;
        fake_handicap scripted s01 OVERRIDE_0014F7E8 f_0014f7e8__generated;
        fake_play_anim scripted s10 OVERRIDE_003128E8 f_003128e8__generated;
        fake_layer_anim_id scripted s10 OVERRIDE_00312AA0 f_00312aa0__generated;
        fake_layer_progress scripted_f s10 OVERRIDE_00312AB0 f_00312ab0__generated;
        fake_layer_finished scripted s10 OVERRIDE_00312AE8 f_00312ae8__generated;
        fake_layer_entry scripted s10 OVERRIDE_00311AE8 f_00311ae8__generated;
        fake_slew34 scripted s00 OVERRIDE_00113F88 f_00113f88__generated;
        fake_slew0 scripted s00 OVERRIDE_00113E80 f_00113e80__generated;
        fake_boost_input scripted s00 OVERRIDE_00114130 f_00114130__generated;
        fake_turn_around scripted s00 OVERRIDE_00114CC0 f_00114cc0__generated;
        fake_charge_angle scripted_f s00 OVERRIDE_00115AB0 f_00115ab0__generated;
        fake_timed_anim scripted s00 OVERRIDE_00115B58 f_00115b58__generated;
        fake_timed_event scripted s00 OVERRIDE_0010E028 f_0010e028__generated;
        fake_wipeout_boost scripted s00 OVERRIDE_0010F280 f_0010f280__generated;
        fake_reset_path scripted s00 OVERRIDE_00116120 f_00116120__generated;
        fake_set_main scripted s00 OVERRIDE_0011FE78 f_0011fe78__generated;
        fake_get_main scripted s00 OVERRIDE_0011FE98 f_0011fe98__generated;
        fake_set_sub scripted s00 OVERRIDE_0011FEC8 f_0011fec8__generated;
        fake_metrix_reset scripted s00 OVERRIDE_00119368 f_00119368__generated;
        fake_vmeth scripted s00 OVERRIDE_0011D660 f_0011d660__generated;
    }

    /// A scrambled machine at `entry` (the dispatcher-shaped twins need `pc`), the fakes armed
    /// with scripts of results, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_001a ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                script(c, &mut r);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The results the faked callees answer: about a third zero, the rest the values the bodies
    /// compare against (1, 2, 3, 0x15, -1) and a sign bit; the float results from the pool.
    fn script(c: &mut Cpu, r: &mut Rng) {
        for i in 0..16 {
            let v = if r.next_u32() % 3 == 0 {
                0
            } else {
                pick(r, &[1, 2, 3, 0x15, 0xffff_ffff, 0x8000_0000, 1, 2, 3])
            };
            put32(c, SCRIPT + 4 * i, v);
            let f = fpool(r);
            put32(c, FSCRIPT + 4 * i, f);
        }
    }

    /// A random multiple of 4 that fits an `i16` (a vtable `this` delta).
    fn delta(r: &mut Rng) -> u32 {
        (r.next_u32() as i16 as i32 & !3) as u32
    }

    /// A vector of four floats, mostly moderate, sometimes edge cases.
    fn vector(c: &mut Cpu, r: &mut Rng, a: u32) {
        for i in 0..4 {
            let v = if r.next_u32() % 4 == 0 {
                r.edge_f32()
            } else {
                r.f32(2.0)
            };
            put32(c, a + 4 * i, v);
        }
    }

    /// The whole world of the fixtures: the AI object with counts that fit its lists (sometimes
    /// -1), the roster and the controllers, the riders with the fields the bodies read, the
    /// sub-state objects, the interface with its vtable, the module/world/race chain, the option
    /// words, the `.lit4` constants and the zero vector.
    fn world(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, AI, 0x60);
        put32(c, AI + AI_STATE, pick(r, &[5, 5, 5, 0, 3, 0xffff_ffff]));
        let cnt = |r: &mut Rng, max: u32| {
            if r.next_u32() % 9 == 0 {
                0xffff_ffffu32
            } else {
                r.next_u32() % (max + 1)
            }
        };
        let n = cnt(r, 3);
        put32(c, AI + AI_ROSTER_COUNT, n);
        let n = cnt(r, 2);
        put32(c, AI + AI_CONTROLLER_COUNT, n);
        for i in 0..3 {
            let k = i + r.next_u32() % 3;
            put32(c, AI + AI_ROSTER + 4 * i, rider(k));
            let k = i + r.next_u32() % 3;
            put32(c, AI + AI_CONTROLLERS + 4 * i, ctrl(k));
        }
        for k in 0..6 {
            let p = rider(k);
            fill(c, r, p, 0x300);
            put32(c, ctrl(k) + CTRL_RIDER, p);
            let v = pick(r, &[0, 0, 1, 5]);
            put32(c, p + RIDER_FINISHED, v);
            let t = fpool(r);
            put32(c, p + RIDER_FINISH_TIME, t);
            put32(c, p + RIDER_ANIM, ANIMS + 0x100 * k);
            put32(c, p + RIDER_METRIX, METRIX);
            let v = pick(r, &[0, 1, 2, 60, 0xffff_ffff, 3600]);
            put32(c, p + RIDER_HANDICAP, v);
            let v = pick(r, &[0, 1, 4, 1]);
            put32(c, p + RIDER_SELECTOR, v);
            for off in [
                RIDER_SLEW0,
                RIDER_BRAKE,
                RIDER_SPIN_RATE,
                RIDER_LEAN_COMPONENT,
            ] {
                let v = fpool(r);
                put32(c, p + off, v);
            }
            vector(c, r, p + RIDER_VELOCITY);
            vector(c, r, p + RIDER_POSE_VECTOR);
            fill(c, r, ANIMS + 0x100 * k, 0x20);
        }
        // The sub-state objects: one object serves the gate (rider `+0x14`), the finish line
        // (`+4`) and the wipeout (`+0x80`).
        fill(c, r, SUB, 0x40);
        let v = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 4, 7, 1, 2, 3]);
        put32(c, SUB + GATE_STATE, v);
        let k = r.next_u32() % 6;
        for off in [GATE_RIDER, FINISH_RIDER, WIPEOUT_RIDER] {
            put32(c, SUB + off, rider(k));
        }
        for off in [GATE_CHARGE, GATE_SCALE, WIPEOUT_METER] {
            let v = fpool(r);
            put32(c, SUB + off, v);
        }
        fill(c, r, BITS, 4);
        // The load-state interface: a vtable whose slot 2 is `{ delta; fn }`.
        put32(c, IFACE, VT_IFACE);
        let d = delta(r);
        c.bus.write16(VT_IFACE + 0x10, d as u16);
        put32(c, VT_IFACE + 0x14, VMETH);
        // The module chain: module `+0x84` is the world, world `+0xc` the race manager (state,
        // frame counter) and `+0x28` of the world the replay.
        put32(c, GAME_GP.wrapping_sub(0x848), MODULE);
        put32(c, MODULE + GAME_WORLD, WORLD);
        put32(c, WORLD + WORLD_RACE, RACE);
        put32(c, WORLD + WORLD_REPLAY, REPLAY);
        let v = pick(r, &[5, 5, 0, 3, 5]);
        put32(c, RACE + RACE_STATE, v);
        let v = pick(r, &[0, 59, 60, 61, 100, 3600, 0xffff_ffff, 600]);
        put32(c, RACE + RACE_FRAMES, v);
        put32(c, GAME_GP.wrapping_sub(0x204), COMM);
        // The option words.
        let v = pick(r, &[0, 1, 2, 3, 8, 9, 0x10, 0x1a, 0x1b, 0x12, 0x8, 0x4]);
        put32(c, OPTIONS + OPT_GLOBAL_BITS, v);
        let v = pick(r, &[0, 0x20, 0x21, 0xffff_ffff, 0x1f]);
        put32(c, OPTIONS + OPT_PLAYER_BITS, v);
        // The `.lit4` constants and the stop-speed global.
        for off in [
            LIT_GATE_CLOCK_STEP,
            LIT_WAIT_PUSH_STEP,
            LIT_PUSH_SCALE,
            LIT_LAUNCH_LOW,
            LIT_LAUNCH_STEP,
            LIT_LAUNCH_HIGH,
            LIT_LAUNCH_MIN,
            LIT_FINISH_BRAKE_COMPONENT,
            LIT_FINISH_RETURN_STEP,
            LIT_STEER_NEGATIVE,
            LIT_STEER_POSITIVE,
            LIT_BRAKE_COMPONENT_MIN,
            LIT_BRAKE_RETENTION,
            LIT_SETTLE_RETENTION,
            LIT_SETTLE_BRAKE_MAX,
            G_STOP_SPEED,
        ] {
            let v = fpool(r);
            put32(c, GAME_GP.wrapping_add(off as u32), v);
        }
        // The launch constants are realistic about half the time, so the charge ramp and the
        // snap to 1.0 both happen.
        if r.next_u32() % 2 == 0 {
            put32(c, GAME_GP.wrapping_add(LIT_LAUNCH_LOW as u32), 0x3f81_eb85);
            put32(c, GAME_GP.wrapping_add(LIT_LAUNCH_STEP as u32), 0x3c75_c291);
            put32(c, GAME_GP.wrapping_add(LIT_LAUNCH_HIGH as u32), 0x3f7c_28f6);
            put32(c, GAME_GP.wrapping_add(LIT_LAUNCH_MIN as u32), 0x3f1e_b852);
            let charge = pick(
                r,
                &[
                    0x3f80_0000,
                    0x3f7f_ffff,
                    0x3f1e_b852,
                    0x3f00_0000,
                    0x3f7c_28f6,
                ],
            );
            put32(c, SUB + GATE_CHARGE, charge);
        }
        vector(c, r, ZERO_VECTOR);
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
        ($test:ident, $addr:expr, $gen:ident, $adapter:ident, |$c:ident, $r:ident| $fix:expr) => {
            #[test]
            fn $test() {
                run($adapter, $addr, SEEDS, &|$c, $r| $fix);
            }
        };
    }

    // --- The AI manager. ---------------------------------------------------------------------

    // Branches: the state is 5 or not (nothing), no controllers or a negative count, a rider
    // that has finished (skipped), one that has not and is far (the walk ends) or near (replay
    // stop, force-finish word, finish handler).
    boundary_test!(
        ai_force_finish_riders_boundary,
        0x0012_b340,
        f_0012b340__generated,
        a_ai_force_finish_riders,
        |c, r| {
            world(c, r);
            ctrl_vbases(c, r);
            args(c, &[AI]);
        }
    );

    wrapped_v0!(new_sync_checksum, a_ai_get_sync_checksum);

    // Branches: no roster / a negative count (just the random value), riders summed (the
    // result goes to RAM for comparison).
    #[test]
    fn ai_get_sync_checksum_boundary() {
        run(new_sync_checksum, 0x0012_b420, SEEDS, &|c, r| {
            world(c, r);
            args(c, &[AI]);
        });
    }

    // Branches: each boost setting (global bit 3 -> 3, global bit 0 -> 0, player bit 5 -> 2,
    // none -> 1), the meter reset on global bit 3, the boost mode on bit 4, the boost enable on
    // bit 1, with and without each.
    boundary_test!(
        ai_apply_computer_rider_settings_boundary,
        0x0012_b698,
        f_0012b698__generated,
        a_ai_apply_computer_rider_settings,
        |c, r| {
            world(c, r);
            let k = r.next_u32() % 6;
            ctrl_vbases(c, r);
            args(c, &[AI, ctrl(k)]);
        }
    );

    // Branches: no roster / negative count, one or more riders refreshed in order.
    boundary_test!(
        ai_refresh_rider_overlaps_boundary,
        0x0012_b788,
        f_0012b788__generated,
        a_ai_refresh_rider_overlaps,
        |c, r| {
            world(c, r);
            args(c, &[AI]);
        }
    );

    // The source words are distinct from the block, or overlap it (`ai + 0x1c`, `ai + 0x24`).
    boundary_test!(
        ai_set_sync_words_boundary,
        0x0012_bac0,
        f_0012bac0__generated,
        a_ai_set_sync_words,
        |c, r| {
            world(c, r);
            fill(c, r, SRC, 4);
            let src = pick(r, &[SRC, AI + 0x24, SRC, AI + 0x1c]);
            args(c, &[AI, src]);
        }
    );

    boundary_test!(
        ai_get_sync_words_boundary,
        0x0012_baf0,
        f_0012baf0__generated,
        a_ai_get_sync_words,
        |c, r| {
            world(c, r);
            let dst = pick(r, &[DST, AI + 0x24, DST, AI + 0x1c]);
            args(c, &[AI, dst]);
        }
    );

    // --- The rider gate. ---------------------------------------------------------------------

    wrapped_v0!(new_is_start, a_ridergate_sub_is_start_time_reached);
    wrapped_v0!(new_can_start, a_rider_gate_sub_can_start);

    // Branches: the race state is 5 or not; reached or not (the clock against the rider's
    // start time: both signs and the exact value).
    #[test]
    fn ridergate_sub_is_start_time_reached_boundary() {
        run(new_is_start, 0x0012_c028, SEEDS, &|c, r| {
            world(c, r);
            let rd = rider(r.next_u32() % 6);
            put32(c, SUB + GATE_RIDER, rd);
            // The step is 1/60 half the time, so `frames / 60` meets small start times.
            if r.next_u32() % 2 == 0 {
                put32(
                    c,
                    GAME_GP.wrapping_add(LIT_GATE_CLOCK_STEP as u32),
                    0x3c88_8889,
                );
            }
            let v = pick(r, &[0, 1, 2, 10, 59, 60, 0xffff_ffff, 100]);
            put32(c, rd + RIDER_HANDICAP, v);
            stale_vbases(c, r, &[SUB + GATE_RIDER]);
            args(c, &[SUB]);
        });
    }

    // Branches: race state 5 (true), otherwise the rider's timer negative (false), zero or
    // positive (true).
    #[test]
    fn rider_gate_sub_can_start_boundary() {
        run(new_can_start, 0x0012_c078, SEEDS, &|c, r| {
            world(c, r);
            stale_vbases(c, r, &[SUB + GATE_RIDER]);
            args(c, &[SUB]);
        });
    }

    // Branches: the scaled field positive (play the landing animation, state 3) or not (zero,
    // negative).
    boundary_test!(
        rider_gate_sub_update_wait_push_boundary,
        0x0012_c0c0,
        f_0012c0c0__generated,
        a_rider_gate_sub_update_wait_push,
        |c, r| {
            world(c, r);
            // The field is bits 12..17 of the word: positive, zero and negative values.
            let field = pick(r, &[0, 1, 5, 31, 32, 63, 0x20, 2]);
            let word = field << 12 | (r.next_u32() & 0xfff) | (r.next_u32() & 0xfff0_0000);
            put32(c, BITS, word);
            stale_vbases(c, r, &[SUB + GATE_RIDER]);
            args(c, &[SUB, BITS]);
        }
    );

    // Branches: the layer animation is 2 or not (leave: main state 1 -> sub-state 4, else 0);
    // main state 3 or not; the push past halfway (scale the pose vector, main state 0) or not.
    boundary_test!(
        rider_gate_sub_update_push_boundary,
        0x0012_c130,
        f_0012c130__generated,
        a_rider_gate_sub_update_push,
        |c, r| {
            world(c, r);
            stale_vbases(c, r, &[SUB + GATE_RIDER]);
            args(c, &[SUB]);
        }
    );

    // Branches: the charge ramp down (above the low limit), up (below the high limit) and the
    // snap to 1.0; main state 3 with and without the minimum charge; the exact 1.0 (animation,
    // sub-state 4 from main state 1, else 0) and not.
    boundary_test!(
        rider_gate_sub_update_launch_boundary,
        0x0012_c408,
        f_0012c408__generated,
        a_rider_gate_sub_update_launch,
        |c, r| {
            world(c, r);
            stale_vbases(c, r, &[SUB + GATE_RIDER]);
            args(c, &[SUB]);
        }
    );

    wrapped_v0!(new_gate_load, a_rider_gate_sub_load_state);
    wrapped_v0!(new_finish_load, a_rider_finish_line_sub_load_state);

    // The slot call with tag 0x14 and the interface in `a3` (the result goes to RAM).
    #[test]
    fn rider_gate_sub_load_state_boundary() {
        run(new_gate_load, 0x0012_c590, SEEDS, &|c, r| {
            world(c, r);
            args(c, &[SUB, IFACE]);
        });
    }

    // --- The rider finish line. --------------------------------------------------------------

    // Branches: the speed above the stop speed (0), the spin nonzero (0), the lean component
    // below the limit (0) and not (1).
    boundary_test!(
        rider_finish_line_sub_enter_boundary,
        0x0012_c5c8,
        f_0012c5c8__generated,
        a_rider_finish_line_sub_enter,
        |c, r| {
            world(c, r);
            // The spin is zero most of the time and the stop speed large half the time, so the
            // last compares are reached.
            let p = rider(r.next_u32() % 6);
            put32(c, SUB + FINISH_RIDER, p);
            if r.next_u32() % 3 != 0 {
                let v = pick(r, &[0, 0x8000_0000, 0x0000_0001]);
                put32(c, p + RIDER_SPIN_RATE, v);
            }
            if r.next_u32() % 2 == 0 {
                put32(c, GAME_GP.wrapping_add(G_STOP_SPEED as u32), 0x4120_0000);
            }
            stale_vbases(c, r, &[SUB + FINISH_RIDER]);
            args(c, &[SUB]);
        }
    );

    // Every state: 0 (turn-around via the spin test or the animation id 0x15, the main state
    // gate, the steer sign, the lean component test: slew call or the velocity decay with the
    // brake test and the speed test), 1 (settle: brake and slew tests, the finish event 1 or 4),
    // 2 (the timed event, layer entry playing or not), 3 (hold still), other states (nothing),
    // and the final animation change or not. The layer animation id answers 0x15 and others.
    boundary_test!(
        rider_finish_line_sub_handle_input_boundary,
        0x0012_c678,
        f_0012c678__generated,
        a_rider_finish_line_sub_handle_input,
        |c, r| {
            world(c, r);
            // The brake and the stop condition: make `|brake| == 1` and a small speed
            // frequent, and the settle limit large half the time.
            let p = rider(r.next_u32() % 6);
            put32(c, SUB + FINISH_RIDER, p);
            let v = pick(r, &[0x3f80_0000, 0xbf80_0000, 0, 0x3dcc_cccd, 0x3f00_0000]);
            put32(c, p + RIDER_BRAKE, v);
            let v = pick(r, &[0, 0x8000_0000, 0x3f80_0000]);
            put32(c, p + RIDER_SPIN_RATE, v);
            let v = pick(r, &[0, 0x8000_0000, 0x3f80_0000, 0xbf80_0000]);
            put32(c, p + RIDER_SLEW0, v);
            if r.next_u32() % 2 == 0 {
                put32(c, GAME_GP.wrapping_add(G_STOP_SPEED as u32), 0x4120_0000);
            }
            if r.next_u32() % 2 == 0 {
                put32(
                    c,
                    GAME_GP.wrapping_add(LIT_SETTLE_BRAKE_MAX as u32),
                    0x3f80_0001,
                );
                put32(
                    c,
                    GAME_GP.wrapping_add(LIT_BRAKE_COMPONENT_MIN as u32),
                    0x3f80_0001,
                );
            }
            stale_vbases(c, r, &[SUB + FINISH_RIDER]);
            args(c, &[SUB]);
        }
    );

    // The slot call with tag 4 and the interface in `a3`.
    #[test]
    fn rider_finish_line_sub_load_state_boundary() {
        run(new_finish_load, 0x0012_c9f8, SEEDS, &|c, r| {
            world(c, r);
            args(c, &[SUB, IFACE]);
        });
    }

    // --- The rider wipeout. ------------------------------------------------------------------

    // Branches: the meter at or above 1.0 (strong), below it with the rider's timer not
    // negative (strong) or negative; the layer animation finished or not; the boost and the
    // reset path called when finished or strong, skipped otherwise.
    boundary_test!(
        rider_wipeout_sub_update_phase4_boundary,
        0x0012_d9d8,
        f_0012d9d8__generated,
        a_rider_wipeout_sub_update_phase4,
        |c, r| {
            world(c, r);
            stale_vbases(c, r, &[SUB + WIPEOUT_RIDER]);
            args(c, &[SUB]);
        }
    );

    // --- Typed only: the launch charge follows the rate. -------------------------------------

    /// `RiderGateSub_UpdateLaunch` steps the charge 0.015 per 60 Hz tick: `hz / 60` calls at a
    /// higher rate move it as far as one at 60.
    #[test]
    fn rider_gate_sub_update_launch_follows_the_rate() {
        let run = |hz: u32, start: f32| -> f32 {
            let mut c = crate::difftest::fresh();
            c.g[GP][0] = GAME_GP as u64;
            let p = rider(0);
            put32(&mut c, SUB + GATE_RIDER, p);
            put32(&mut c, SUB + GATE_SCALE, ONE_BITS);
            put32(&mut c, SUB + GATE_CHARGE, start.to_bits());
            // The game's constants (gp-0x780c..-0x7800: 1.015, 0.015, 0.985, 0.62).
            for (off, v) in [
                (LIT_LAUNCH_LOW, 0x3f81_eb85u32),
                (LIT_LAUNCH_STEP, 0x3c75_c291),
                (LIT_LAUNCH_HIGH, 0x3f7c_28f6),
                (LIT_LAUNCH_MIN, 0x3f1e_b852),
            ] {
                put32(&mut c, GAME_GP.wrapping_add(off as u32), v);
            }
            tick::set_for_test(&mut c, hz);
            // The register-level callees answer from the (all zero) scripts: main state 0, no
            // animation.
            arm(&mut c);
            for _ in 0..hz / 60 {
                rider_gate_sub_update_launch(&mut c, SUB).unwrap();
            }
            f32::from_bits(c.bus.read32(SUB + GATE_CHARGE))
        };
        for start in [0.31f32, 0.62] {
            let want = run(60, start);
            assert!(
                (want - (start + 0.015)).abs() < 1e-6,
                "60 Hz from {start}: {want}"
            );
            for hz in [120, 240] {
                let got = run(hz, start);
                assert!(
                    (got - want).abs() < 1e-5,
                    "{hz} Hz from {start}: {got} vs {want}"
                );
            }
        }
    }
}
