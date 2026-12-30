//! `src/ai/computer.cpp` and `src/ai/rider.cpp` (the rider's boost, race-path and metric hooks, the
//! AI relation helpers and the `RiderBase` state dispatchers), native (`docs/plans/single-loop.md`,
//! cluster n7, list `list-n7-ai-computer-3`): `Rider_AddBoost`, `Rider_OnSplitMarker`,
//! `Rider_HandleRacePathEvent`, `Rider_v15`, `Rider_AwardBonusBoost`, `Rider_OnMissionCompleted`,
//! `Rider_OnItemCollected`, `AI_ResetRiderRelations_2`, `AI_CountRidersOnPath`, the five `RiderBase`
//! main/sub-state dispatchers and `RiderBase_ResetFX`.
//!
//! The rider's fields go through the typed `Rider` (`read_rider` / `with_rider`), the race-path
//! event the rider hands over by address too when it is one of the rider's `path_events_cur`; the
//! `RiderBase` owner's rider pointer (`+0x18`, the ground motion's `_vb$6cRider` word) through
//! `ssx3_game_base::vbase`; the AI manager and the rest of the owner stay in guest RAM, through
//! the named offsets below. Everything else the bodies call (the BE library, the audio system, the
//! metrics, the state objects' methods) is still register-level and stays a `gcall` / `gvcall` by
//! address, so the call logs match the old bodies' (the float arguments the old bodies set, `f12`
//! and `f13`, are set where they set them and left alone elsewhere).
//!
//! Floats: the boost meter arithmetic goes through [`FpuF32`] in the old operation order.
//!
//! Not reproduced on purpose: cycle charges, event delivery in the rider loop, stack frames,
//! scratch and callee-saved register leftovers, `f20`/`f21`/`f2` leftovers, and the stale
//! `a1`..`a3` of calls whose callee does not take them (a callee that reads them gets them: the
//! sub-state dispatcher and the update / post-update dispatchers pass on what the old body left).
//! No tick-rate conversion applies to these bodies (the boost countdown is a count of calls, not
//! of ticks).

use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{RIDER_HANDLER_STATE, read_rider_handler_state};
use ssx3_game_base::race::{Ai, GameModule, read_rider, with_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ----------------------------------------------------

/// `BELibrary_GetInstance()` (0x14dc80).
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
/// `SSXAudioSystem_GetInstance()` (0x28b180).
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `SSXAudioSystem_ResetBoostTickPitch(audio, rider, float meter in f12, float amount in f13)`.
const AUDIO_RESET_BOOST_PITCH: u32 = 0x0029_ab08;
/// `SSXAudioSystem_PlayMultiplierSfx(audio, kind, rider, float value in f12)`.
const AUDIO_PLAY_MULTIPLIER: u32 = 0x0029_ced8;
/// `AI_ResetRiderRelations(ai)` (0x10f3b8).
#[cfg(test)]
const AI_RESET_RIDER_RELATIONS: u32 = 0x0010_f3b8;
/// `AI_CountRidersOnPath(ai, path)` (0x10fc30).
const AI_COUNT_RIDERS_ON_PATH: u32 = 0x0010_fc30;
/// `Rider_OnFinishRace(rider)` (0x125108).
#[cfg(test)]
const ON_FINISH_RACE: u32 = 0x0012_5108;
/// `GameModule_GetSplashManager(holder)` (0x2306a8).
const GET_SPLASH_MANAGER: u32 = 0x0023_06a8;
/// `WorldPainterQuery_ResetAll()` (0x2c03e8).
const WORLD_PAINTER_RESET_ALL: u32 = 0x002c_03e8;

// --- Guest data. ---------------------------------------------------------------------------------

/// The value of `gp` the game runs with.
const GP_BASE: u32 = 0x004a_30f0;
/// The application pointer, at `gp - 0x848`.
const APPLICATION_PTR: u32 = GP_BASE - 0x848;
/// The game option word (`0x530000 + 0x8d0`): bit 9 turns the rider metrics off.
const GAME_OPTIONS: u32 = 0x0053_08d0;
/// The metrics-enabled byte (`0x530000 + 0x5c12`): the split marker is reported when it is 1.
const METRICS_MODE: u32 = 0x0053_5c12;
/// The race rule block (`0x530000 + 0x5bc8`): the rule byte at `+0x48` and the "always allowed"
/// byte at `+0x49`.
const RACE_RULES: u32 = 0x0053_5bc8;
const RULE_KIND: u32 = 0x48;
const RULE_ALWAYS: u32 = 0x49;

// --- Field offsets. ------------------------------------------------------------------------------

/// The rider object inside the AI actor (`RiderBase`'s owner, `+0x18`: the ground motion's
/// `_vb$6cRider` word, read through `vbase`).
const RB_RIDER: u32 = 0x18;
/// The rider's `path_events_cur` (`tPathEventNode[12]`, 0x10 bytes each: `Type`, `Arg`, ...).
const R_PATH_EVENTS: u32 = 0x4dc;
const PATH_EVENT_SIZE: u32 = 0x10;
const PATH_EVENTS: u32 = 12;
/// The motion object inside the rider (vtable pointer at its first word).
const R_MOTION: u32 = 0x6c0;
/// The motion object's virtual methods (slot = vtable byte offset / 8): the checkpoint index
/// query (`+0x38`) and the "rider is on a path" query (`+0x48`).
const SLOT_CHECKPOINT: u32 = 7;
const SLOT_ON_PATH: u32 = 9;
/// The application: the game-mode manager (`+0xc0`) and the `GameModule`
/// (`+0x84`; `race::GameModule`, its `replay` pointer is the checkpoint list's owner).
const APP_MODE_MAN: u32 = 0xc0;
const APP_GAME_MODULE: u32 = 0x84;
#[cfg(test)]
const MODE_MAN_LAST_HEAT: u32 = 0x98;
/// The splash manager's vtable pointer (`+0xc`) and its method at `+0x70` (slot 14).
const SPLASH_VTABLE: u32 = 0xc;
const SLOT_SPLASH_RESET: u32 = 14;

// --- Helpers. ------------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

// --- Rider_AddBoost. -----------------------------------------------------------------------------

/// `void Rider_AddBoost(Rider* self, uint mask /*a1*/, float amount /*f12*/)` (0x10e098): add
/// `amount` to the boost meter (clamped to 0..1), tick the boost audio and, when the meter fills,
/// start the timed boost event and the 20-second countdown.
///
/// Nothing happens while the boost state is 3 or when the amount is zero. An addition needs one of
/// the rider's boost mask bits in `mask` (the attribute factor is looked up first, its answer is
/// not used). The countdown word (`+0x2f4`) is bumped once when it is not positive.
pub fn rider_add_boost(c: &mut Cpu, this: u32, mask: u32, amount: FpuF32) -> R<()> {
    let zero = FpuF32::ZERO;
    if read_rider(c, this, |x| x.boost_mode) == 3 || amount.eq_s(zero) {
        return Ok(());
    }
    let adding = zero.lt(amount);
    if adding {
        let _be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
        let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 3)?;
        let (id, comp) = read_rider(c, this, |x| (x.ai_index as u32, x.stats_index as u32));
        ssx3_game_be::rider_attributes::call_attrib2_factor(c, id, comp)?;
        if mask & read_rider(c, this, |x| x.boost_source_mask) as u32 == 0 {
            return Ok(());
        }
    }
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    c.f[12] = FpuF32::from_f32(read_rider(c, this, |x| x.boost_power_bar)).0;
    c.f[13] = amount.0;
    gcall(c, AUDIO_RESET_BOOST_PITCH, [audio, this])?;

    // The new meter value, clamped to 0..1.
    let sum = FpuF32::from_f32(read_rider(c, this, |x| x.boost_power_bar)) + amount;
    let meter = if zero.le(sum) {
        sum.min(FpuF32::ONE)
    } else {
        zero
    };
    with_rider(c, this, |x| x.boost_power_bar = meter.to_f32());

    if meter.eq_s(FpuF32::ONE) && adding && read_rider(c, this, |x| x.uber_flags) != 0 {
        // Full: start the timed boost event once, then run the countdown.
        let timer = FpuF32::from_f32(read_rider(c, this, |x| x.uber_timer));
        c.f[12] = zero.0;
        if timer.eq_s(zero) {
            crate::computer_2::call_rider_set_timed_event(c, this, 5, c.f[12])?;
        }
        let count = read_rider(c, this, |x| x.uber_level) as u32;
        let left = if (count as i32) > 0 {
            count.wrapping_sub(1)
        } else {
            with_rider(c, this, |x| x.uber_level = count.wrapping_add(1) as i32);
            count
        };
        if left < 9 {
            let timer = FpuF32::from_f32(read_rider(c, this, |x| x.uber_timer));
            let timer = timer.max(FpuF32::from_f32(20.0));
            with_rider(c, this, |x| x.uber_timer = timer.to_f32());
        }
        return Ok(());
    }
    // Not full (or removing): removing boost clears the timer while the count is low.
    if amount.lt(zero) && read_rider(c, this, |x| x.uber_level) < 10 {
        with_rider(c, this, |x| x.uber_timer = zero.to_f32());
    }
    Ok(())
}

// --- Rider_OnSplitMarker. ------------------------------------------------------------------------

/// `void Rider_OnSplitMarker(Rider* self, int* marker)` (0x10e558): copy the current split word
/// over the previous one, then (unless the metrics are off in the option word, bit 9) report the
/// marker to the rider's metrics when the metrics mode byte is 1. The BE library lookup is made
/// either way (its answers are not used).
pub fn rider_on_split_marker(c: &mut Cpu, this: u32, marker: u32) -> R<()> {
    with_rider(c, this, |x| x.prev_ranking = x.race_ranking);
    if (rd32(c, GAME_OPTIONS) as i32 >> 9) & 1 != 0 {
        return Ok(());
    }
    let _be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    if c.lb(METRICS_MODE) as i8 == 1 {
        let metrix = read_rider(c, this, |x| x.metrix);
        let id = rd32(c, marker);
        crate::ridermetrix_3::call_on_split_marker(c, metrix, id)?;
    }
    Ok(())
}

// --- Rider_HandleRacePathEvent. ------------------------------------------------------------------

/// Whether the race rules let the event act (the `t1` flag of the old body): the rule byte 0..3
/// always, rules 5 and 6 in the last heat, then by the race mode (5..13 and
/// 1), otherwise the "always" byte.
fn race_event_allowed(c: &mut Cpu, rule: i8, mode: u32, manager: u32) -> bool {
    if matches!(rule, 0..=3) {
        return true;
    }
    if (rule == 5 || rule == 6) && read_game_mode_man(c, manager, |m| m.is_last_heat) != 0 {
        return true;
    }
    if mode == 1 || (5..=13).contains(&mode) {
        return true;
    }
    c.lb(RACE_RULES + RULE_ALWAYS) as i8 != 0
}

/// `void Rider_HandleRacePathEvent(Rider* self, int* event /*a1*/)` (0x10e5d8): a race-path
/// event for a rider. `event[0]` is the code, `event[1]` its index. Event 1 finishes a rider whose
/// path distance is negative when the race rules allow it; event 11 forwards the index to the
/// replay's checkpoint list together with the rider's checkpoint query answer.
pub fn rider_handle_race_path_event(c: &mut Cpu, this: u32, event: u32) -> R<()> {
    handle_race_path_event(c, this, event)
}

/// Word `word` (0: `Type`, 1: `Arg`) of the event at `event`: the typed `path_events_cur` entry
/// when it is one of the rider's own (where the event usually comes from), else the guest word
/// through a window.
fn event_word(c: &mut Cpu, this: u32, event: u32, word: u32) -> u32 {
    let rel = event.wrapping_sub(this.wrapping_add(R_PATH_EVENTS));
    if rel.is_multiple_of(PATH_EVENT_SIZE) && rel / PATH_EVENT_SIZE < PATH_EVENTS {
        let k = (rel / PATH_EVENT_SIZE) as usize;
        let v = read_rider(c, this, |x| {
            let node = &x.path_events_cur[k];
            if word == 0 { node.kind } else { node.arg }
        });
        return v as u32;
    }
    let at = event.wrapping_add(4 * word);
    c.peek_at(&[at], |c| rd32(c, at))
}

fn handle_race_path_event(c: &mut Cpu, this: u32, event: u32) -> R<()> {
    let _be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let mgr = rd32(c, APPLICATION_PTR);
    let manager = rd32(c, mgr + APP_MODE_MAN);
    let track = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let mode = rd32(c, track);
    let rule = c.lb(RACE_RULES + RULE_KIND) as i8;
    let allowed = race_event_allowed(c, rule, mode, manager);

    if event_word(c, this, event, 0) == 1 && allowed {
        let dist = FpuF32::from_f32(read_rider(c, this, |x| x.finish_time));
        if !FpuF32::ZERO.le(dist) {
            crate::rider_28::call_rider_on_finish_race(c, this)?;
        }
    }
    if event_word(c, this, event, 0) == 11 {
        let mgr = rd32(c, APPLICATION_PTR);
        let holder = rd32(c, mgr + APP_GAME_MODULE);
        let replay = c.read_object::<GameModule, _>(holder, |g| g.replay);
        let checkpoint = gvcall(c, this + R_MOTION, 0, SLOT_CHECKPOINT, &[])?;
        let index = event_word(c, this, event, 1);
        ssx3_game_replay::replaycache::call_on_rider_checkpoint(c, replay, checkpoint, index)?;
    }
    Ok(())
}

// --- Rider_v15. ----------------------------------------------------------------------------------

/// `void Rider_v15(Rider* self, float height /*f12*/)` (0x10e830): when the rider's main state is
/// 1 or 4, record the best jump (its answer becomes the boost amount's `f12`), give the boost
/// (mask 4), then play the multiplier sound with `height`.
pub fn rider_v15(c: &mut Cpu, this: u32, height: FpuF32) -> R<()> {
    let state = crate::rider_accessors::call_get_main_state(c, this)?;
    if state != 1 {
        let state = crate::rider_accessors::call_get_main_state(c, this)?;
        if state != 4 {
            return Ok(());
        }
    }
    let metrix = read_rider(c, this, |x| x.metrix);
    crate::ridermetrix_3::call_record_best_jump(c, metrix, height.0)?;
    call_rider_add_boost(c, this, 4, c.f[0])?;
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    c.f[12] = height.0;
    gcall(c, AUDIO_PLAY_MULTIPLIER, [audio, 2, this])?;
    Ok(())
}

// --- Rider_AwardBonusBoost. ----------------------------------------------------------------------

/// `void Rider_AwardBonusBoost(Rider* self)` (0x10e8b8): award the bonus points of the rider's
/// metrics (the amount comes back in `f0`), add that much boost with mask 0x10, then play the
/// multiplier sound (kind 3, value 1.0).
/// `a1` is the caller's, passed on untouched to `AwardBonusPoints`, which reads it.
pub fn rider_award_bonus_boost(c: &mut Cpu, this: u32, a1: u32) -> R<()> {
    let metrix = read_rider(c, this, |x| x.metrix);
    crate::ridermetrix_6::call_award_bonus_points(c, metrix, a1)?;
    call_rider_add_boost(c, this, 0x10, c.f[0])?;
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    c.f[12] = FpuF32::ONE.0;
    gcall(c, AUDIO_PLAY_MULTIPLIER, [audio, 3, this])?;
    Ok(())
}

// --- Rider_OnMissionCompleted / Rider_OnItemCollected. -------------------------------------------

/// `void Rider_OnMissionCompleted(Rider* self, void* what /*a1*/, int result /*a2*/)` (0x10f2d8):
/// forward the result to the rider's metrics, then to the reward interface (BE interface 13) with
/// the character slot and `what`.
pub fn rider_on_mission_completed(c: &mut Cpu, this: u32, what: u32, result: u32) -> R<()> {
    let metrix = read_rider(c, this, |x| x.metrix);
    crate::ridermetrix_3::call_on_mission_completed(c, metrix, result)?;
    let _be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    let iface = ssx3_game_be::library::call_be_library_get_interface(c, 0xd)?;
    let id = read_rider(c, this, |x| x.ai_index as u32);
    ssx3_game_be::beintreward_2::call_be_reward_int_on_mission_completed(c, iface, id, what)?;
    Ok(())
}

/// `void Rider_OnItemCollected(Rider* self, void* item /*a1*/)` (0x10f338): award the collectible
/// points (kind 3) to the rider's metrics and tell the reward interface (BE interface 13).
/// `a2` is the caller's, passed on untouched to `AwardPoints`, which reads it.
pub fn rider_on_item_collected(c: &mut Cpu, this: u32, item: u32, a2: u32) -> R<()> {
    let metrix = read_rider(c, this, |x| x.metrix);
    crate::ridermetrix_7::call_award_points(c, metrix, 3, a2, 0)?;
    let _be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    let iface = ssx3_game_be::library::call_be_library_get_interface(c, 0xd)?;
    let id = read_rider(c, this, |x| x.ai_index as u32);
    ssx3_game_be::beintreward_2::call_be_reward_int_on_collectible_collected(c, iface, id, item)?;
    Ok(())
}

// --- AI_ResetRiderRelations_2. -------------------------------------------------------------------

/// `void AI_ResetRiderRelations_2(AI* self)` (0x10f398): a tail wrapper around
/// `AI_ResetRiderRelations` (which takes `self` only).
pub fn ai_reset_rider_relations_2(c: &mut Cpu, this: u32) -> R<()> {
    crate::computer_13::call_ai_reset_rider_relations(c, this)?;
    Ok(())
}

// --- AI_CountRidersOnPath. -----------------------------------------------------------------------

/// The rider at `index` of the AI's rider table (a halt when the index is past it).
fn ai_rider(c: &mut Cpu, ai: u32, index: i32) -> R<u32> {
    match c.read_object::<Ai, _>(ai, |a| a.riders.get(index as usize).copied()) {
        Some(r) => Ok(r),
        None => {
            (c.hooks.fatal)(
                c,
                AI_COUNT_RIDERS_ON_PATH,
                "AI_CountRidersOnPath: rider index past the AI's table",
            );
            Err(Unwound)
        }
    }
}

/// `int AI_CountRidersOnPath(AI* ai, int path)` (0x10fc30): count the riders (the `ai->+0x78`
/// pointers at `ai->+0x28`) whose "on a path" query (slot 9 of the motion object at `+0x6c0`)
/// answers non-null and whose path id (`+0xab8`) equals `path`. The rider count is read again
/// after every rider.
pub fn ai_count_riders_on_path(c: &mut Cpu, ai: u32, path: u32) -> R<u32> {
    let mut count = 0u32;
    if c.read_object::<Ai, _>(ai, |a| a.riders_allocated) <= 0 {
        return Ok(count);
    }
    let mut i = 0i32;
    loop {
        let rider = ai_rider(c, ai, i)?;
        let on_path = gvcall(c, rider + R_MOTION, 0, SLOT_ON_PATH, &[])?;
        if on_path != 0 {
            let rider = ai_rider(c, ai, i)?;
            if read_rider(c, rider, |x| x.ai_path) == path {
                count = count.wrapping_add(1);
            }
        }
        i = i.wrapping_add(1);
        if i >= c.read_object::<Ai, _>(ai, |a| a.riders_allocated) {
            break;
        }
    }
    Ok(count)
}

// --- RiderBase state dispatchers. ----------------------------------------------------------------

/// The state methods of the five rider states (ground, air, wipeout, static, railslide,
/// handplant are the states 0, 1, 2, 3, 4, 5 of `+0xde0`): the object the state's method gets is
/// `self + offset`.
const STATE_OFFSETS: [u32; 6] = [0, 0x20, 0x30, 0xa0, 0xb0, 0x110];

/// `Exit` of main state 0..5 (state 3 has none).
const EXIT_METHODS: [u32; 6] = [
    0x0013_f410,
    0x0013_9a18,
    0x0013_6f28,
    0,
    0x0013_c5a0,
    0x0013_9178,
];
/// `Enter` of main state 0..5 (state 3 has none).
const ENTER_METHODS: [u32; 6] = [
    0x0013_c7a8,
    0x0013_99e0,
    0x0013_6c40,
    0,
    0x0013_ad20,
    0x0013_8b48,
];
/// `Update` of main state 0..5.
const UPDATE_METHODS: [u32; 6] = [
    0x0013_d818,
    0x0013_9a20,
    0x0013_6e98,
    0x0013_6958,
    0x0013_af28,
    0x0013_91a8,
];
/// `PostUpdate` of main state 0..5.
const POST_UPDATE_METHODS: [u32; 6] = [
    0x0013_f178,
    0x0013_9c88,
    0x0013_6ee0,
    0x0013_6978,
    0x0013_bfa8,
    0x0013_9528,
];

/// The sub-state input handlers by sub-state 0..12 (13 and above have none) and the offset of the
/// sub-state object in the rider base.
const SUB_STATE_METHODS: [(u32, u32); 13] = [
    (0x0013_1620, 0x1c0),
    (0x0012_fc80, 0x1d0),
    (0x0012_e9b8, 0x1f0),
    (0x0012_e778, 0x200),
    (0x0012_f730, 0x210),
    (0x0013_3308, 0x230),
    (0x0012_bf68, 0x290),
    (0x0013_1d30, 0x2b0),
    (0x0012_cb68, 0x2c0),
    (0x0012_f398, 0x350),
    (0x0012_c678, 0x360),
    (0x0013_2a30, 0x370),
    (0x0013_6508, 0x390),
];

/// Call the method of the current main state (`methods[state]`, nothing for a state of 6 or more or
/// an entry of 0) on the state object at `self + STATE_OFFSETS[state]`, with `a1` as the second
/// argument.
fn call_state_method(c: &mut Cpu, this: u32, methods: &[u32; 6], a1: u32) -> R<()> {
    let state =
        read_rider_handler_state(c, this + RIDER_HANDLER_STATE, |h| h.motion_state) as u32 as usize;
    if state < 6 && methods[state] != 0 {
        gcall(
            c,
            methods[state],
            [this.wrapping_add(STATE_OFFSETS[state]), a1],
        )?;
    }
    Ok(())
}

/// `void RiderBase_ExitMainState(RiderBase* self)` (0x1112f8): the `Exit` of the current main
/// state.
pub fn rider_base_exit_main_state(c: &mut Cpu, this: u32) -> R<()> {
    call_state_method(c, this, &EXIT_METHODS, 0)
}

/// `void RiderBase_EnterMainState(RiderBase* self, unsigned previous)` (0x111380).
pub fn rider_base_enter_main_state(c: &mut Cpu, this: u32, previous: u32) -> R<()> {
    call_state_method(c, this, &ENTER_METHODS, previous)
}

/// `void RiderBase_UpdateMainState(RiderBase* self)` (0x111408): the `Update` of the current main
/// state (the old body leaves `a1 = self` for the callee).
pub fn rider_base_update_main_state(c: &mut Cpu, this: u32) -> R<()> {
    call_state_method(c, this, &UPDATE_METHODS, this)
}

/// `void RiderBase_PostUpdateMainState(RiderBase* self)` (0x1114a0): the `PostUpdate` of the
/// current main state (`a1 = self` as in the update).
pub fn rider_base_post_update_main_state(c: &mut Cpu, this: u32) -> R<()> {
    call_state_method(c, this, &POST_UPDATE_METHODS, this)
}

/// `void RiderBase_HandleSubStateInput(RiderBase* self, ...)` (0x111728): hand the input to the
/// handler of the current sub-state (`+0xde4`, 0..12), on the sub-state object at its offset in
/// `self`. The old body copies `self` into `a2` and leaves `a1` (the input block) and `a3`
/// alone: the handler gets `(object, a1, self, a3)`.
pub fn rider_base_handle_sub_state_input(c: &mut Cpu, this: u32, a1: u32, a3: u32) -> R<()> {
    let state = read_rider_handler_state(c, this + RIDER_HANDLER_STATE, |h| h.control_state) as u32
        as usize;
    if let Some(&(f, off)) = SUB_STATE_METHODS.get(state) {
        gcall(c, f, [this.wrapping_add(off), a1, this, a3])?;
    }
    Ok(())
}

// --- RiderBase_ResetFX. --------------------------------------------------------------------------

/// The FX sub-objects of the rider base, in the order they are reset: the offset and the
/// `Reset` method.
const FX_RESETS: [(u32, u32); 11] = [
    (0x3b0, 0x002d_cf28),
    (0x470, 0x002d_aa78),
    (0x520, 0x002e_8560),
    (0x610, 0x002e_6640),
    (0x9c0, 0x002e_adc0),
    (0xad0, 0x002e_f6a0),
    (0xaf0, 0x002d_4be0),
    (0xb00, 0x002e_3930),
    (0xb40, 0x002d_f3b0),
    (0xc70, 0x002f_1148),
    (0xd20, 0x002f_64e8),
];

/// `void RiderBase_ResetFX(RiderBase* self)` (0x111890): reset every FX sub-object hanging off the
/// rider base and the world painter query, then (when the rider's `+0x870` word is not negative)
/// ask the game module for the splash manager and, if there is one, call its reset method (slot
/// 14 of the object at `+0xc`).
pub fn rider_base_reset_fx(c: &mut Cpu, this: u32) -> R<()> {
    for (off, f) in FX_RESETS {
        gcall(c, f, [this.wrapping_add(off)])?;
    }
    gcall(c, WORLD_PAINTER_RESET_ALL, NO_ARGS)?;
    let rider = vbase(c, this + RB_RIDER);
    let slot = read_rider(c, rider, |x| x.view_index);
    if slot < 0 {
        return Ok(());
    }
    let mgr = rd32(c, APPLICATION_PTR);
    let holder = rd32(c, mgr + APP_GAME_MODULE);
    // The second argument is the rider's attack slot, as the old body loads it into `a1`.
    let slot = slot as u32;
    // The callee reads the game module through its typed view, so the holder needs no write-back.
    let splash = gcall(c, GET_SPLASH_MANAGER, [holder, slot])?;
    if splash != 0 {
        gvcall(c, splash, SPLASH_VTABLE, SLOT_SPLASH_RESET, &[])?;
    }
    Ok(())
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Put the caller's return address back (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_add_boost(c: &mut Cpu) {
    adapt(c, e_rider_add_boost)
}

fn e_rider_add_boost(c: &mut Cpu, a: &Args) -> Done {
    rider_add_boost(c, a.w(0), a.w(1), a.f(0))?;
    Ok(Out::VOID)
}

fn a_rider_on_split_marker(c: &mut Cpu) {
    adapt(c, e_rider_on_split_marker)
}

fn e_rider_on_split_marker(c: &mut Cpu, a: &Args) -> Done {
    rider_on_split_marker(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_handle_race_path_event(c: &mut Cpu) {
    adapt(c, e_rider_handle_race_path_event)
}

fn e_rider_handle_race_path_event(c: &mut Cpu, a: &Args) -> Done {
    rider_handle_race_path_event(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_v15(c: &mut Cpu) {
    adapt(c, e_rider_v15)
}

fn e_rider_v15(c: &mut Cpu, a: &Args) -> Done {
    rider_v15(c, a.w(0), a.f(0))?;
    Ok(Out::VOID)
}

fn a_rider_award_bonus_boost(c: &mut Cpu) {
    adapt(c, e_rider_award_bonus_boost)
}

fn e_rider_award_bonus_boost(c: &mut Cpu, a: &Args) -> Done {
    rider_award_bonus_boost(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_on_mission_completed(c: &mut Cpu) {
    adapt(c, e_rider_on_mission_completed)
}

fn e_rider_on_mission_completed(c: &mut Cpu, a: &Args) -> Done {
    rider_on_mission_completed(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_rider_on_item_collected(c: &mut Cpu) {
    adapt(c, e_rider_on_item_collected)
}

fn e_rider_on_item_collected(c: &mut Cpu, a: &Args) -> Done {
    rider_on_item_collected(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_ai_reset_rider_relations_2(c: &mut Cpu) {
    adapt(c, e_ai_reset_rider_relations_2)
}

fn e_ai_reset_rider_relations_2(c: &mut Cpu, a: &Args) -> Done {
    ai_reset_rider_relations_2(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_count_riders_on_path(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = ai_count_riders_on_path(c, arg(c, 0), arg(c, 1)) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_base_exit_main_state(c: &mut Cpu) {
    adapt(c, e_rider_base_exit_main_state)
}

fn e_rider_base_exit_main_state(c: &mut Cpu, a: &Args) -> Done {
    rider_base_exit_main_state(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_base_enter_main_state(c: &mut Cpu) {
    adapt(c, e_rider_base_enter_main_state)
}

fn e_rider_base_enter_main_state(c: &mut Cpu, a: &Args) -> Done {
    rider_base_enter_main_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_base_update_main_state(c: &mut Cpu) {
    adapt(c, e_rider_base_update_main_state)
}

fn e_rider_base_update_main_state(c: &mut Cpu, a: &Args) -> Done {
    rider_base_update_main_state(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_base_post_update_main_state(c: &mut Cpu) {
    adapt(c, e_rider_base_post_update_main_state)
}

fn e_rider_base_post_update_main_state(c: &mut Cpu, a: &Args) -> Done {
    rider_base_post_update_main_state(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_base_handle_sub_state_input(c: &mut Cpu) {
    adapt(c, e_rider_base_handle_sub_state_input)
}

fn e_rider_base_handle_sub_state_input(c: &mut Cpu, a: &Args) -> Done {
    rider_base_handle_sub_state_input(c, a.w(0), a.w(1), a.w(3))?;
    Ok(Out::VOID)
}

fn a_rider_base_reset_fx(c: &mut Cpu) {
    adapt(c, e_rider_base_reset_fx)
}

fn e_rider_base_reset_fx(c: &mut Cpu, a: &Args) -> Done {
    rider_base_reset_fx(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_OnSplitMarker called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_on_split_marker(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010e558;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_on_split_marker)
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
        let r = rider_on_split_marker(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_CountRidersOnPath called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_count_riders_on_path(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010fc30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_count_riders_on_path)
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
        if let Ok(v) = ai_count_riders_on_path(c, x0, x1) {
            set_ret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// func_00111408 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_update_main_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111408;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_update_main_state)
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
        let r = rider_base_update_main_state(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// func_001114A0 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_post_update_main_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001114a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_post_update_main_state)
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
        let r = rider_base_post_update_main_state(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// func_00111728 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_handle_sub_state_input(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111728;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_handle_sub_state_input)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, 0, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_base_handle_sub_state_input(c, x0, x1, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBase_ResetFX called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_reset_fx(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111890;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_reset_fx)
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
        let r = rider_base_reset_fx(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_OnItemCollected called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_on_item_collected(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010f338;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_on_item_collected)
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
        let r = rider_on_item_collected(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_AddBoost called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_add_boost(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010e098;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_add_boost)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_add_boost(c, x0, x1, ssx3_game_base::ps2f::FpuF32(f0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_HandleRacePathEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_handle_race_path_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010e5d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_handle_race_path_event)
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
        let r = rider_handle_race_path_event(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_AwardBonusBoost called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_award_bonus_boost(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010e8b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_award_bonus_boost)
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
        let r = rider_award_bonus_boost(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_OnMissionCompleted called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_on_mission_completed(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010f2d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_on_mission_completed)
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
        let r = rider_on_mission_completed(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_ResetRiderRelations_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_reset_rider_relations_2(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010f398;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_reset_rider_relations_2)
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
        let r = ai_reset_rider_relations_2(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0010_e098, a_rider_add_boost, "Rider_AddBoost"),
    (0x0010_e558, a_rider_on_split_marker, "Rider_OnSplitMarker"),
    (
        0x0010_e5d8,
        a_rider_handle_race_path_event,
        "Rider_HandleRacePathEvent",
    ),
    (0x0010_e830, a_rider_v15, "Rider_v15"),
    (
        0x0010_e8b8,
        a_rider_award_bonus_boost,
        "Rider_AwardBonusBoost",
    ),
    (
        0x0010_f2d8,
        a_rider_on_mission_completed,
        "Rider_OnMissionCompleted",
    ),
    (
        0x0010_f338,
        a_rider_on_item_collected,
        "Rider_OnItemCollected",
    ),
    (
        0x0010_f398,
        a_ai_reset_rider_relations_2,
        "AI_ResetRiderRelations_2",
    ),
    (
        0x0010_fc30,
        a_ai_count_riders_on_path,
        "AI_CountRidersOnPath",
    ),
    (
        0x0011_12f8,
        a_rider_base_exit_main_state,
        "RiderBase_ExitMainState",
    ),
    (
        0x0011_1380,
        a_rider_base_enter_main_state,
        "RiderBase_EnterMainState",
    ),
    (0x0011_1408, a_rider_base_update_main_state, "func_00111408"),
    (
        0x0011_14a0,
        a_rider_base_post_update_main_state,
        "func_001114A0",
    ),
    (
        0x0011_1728,
        a_rider_base_handle_sub_state_input,
        "func_00111728",
    ),
    (0x0011_1890, a_rider_base_reset_fx, "RiderBase_ResetFX"),
];

#[cfg(test)]
mod tests {
    // The guest layouts the fixtures write (the code reads `race::Ai`/`race::GameModule`).
    const AI_RIDER_COUNT: u32 = 0x78;
    const AI_RIDERS: u32 = 0x28;
    const HOLDER_REPLAY: u32 = 0x28;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, SP as STACK, fill};
    use ssx3_ee_rt::cpu::sx;

    const R_BOOST_TIMER: u32 = 0x2f0;
    const R_BOOST_COUNT: u32 = 0x2f4;
    const R_BOOST_METER: u32 = 0x2f8;
    const R_BOOST_STATE: u32 = 0x304;
    const R_BOOST_MASK: u32 = 0xb28;
    const R_BOOST_FLAG: u32 = 0xb2c;
    const R_PATH_SIGNED: u32 = 0x470;
    const R_PATH_ID: u32 = 0xab8;
    const RIDER_ATTACK_SLOT: u32 = 0x870;

    const SEEDS: u32 = 400;
    /// The gate word of this unit's fakes (the real bodies run when it is off), the word where the
    /// wrapper stores `v0`, and the call counters of the fakes.
    const GATE: u32 = DATA + 0x6290;
    const MAGIC: u32 = 0x5e07_0029;
    const RES: u32 = DATA + 0x6298;
    const CNT: u32 = DATA + 0x62c0;
    /// Fixture data (`DATA + 0x10000..0x40000`): the answers the fakes give, and the tables they
    /// index by their call counter.
    const ANS: u32 = DATA + 0x30000;
    const A_BEST: u32 = ANS;
    const A_BONUS: u32 = ANS + 4;
    const A_VT_RESULT: u32 = ANS + 8;
    const A_SPLASH: u32 = ANS + 12;
    const T_STATE: u32 = ANS + 0x10;
    const ENTER_PREVIOUS: u32 = ANS + 0x30;
    const T_Q: u32 = ANS + 0x40;
    /// The objects.
    const F: u32 = DATA + 0x10000;
    const RIDER: u32 = F;
    const MODEL: u32 = F + 0x1000;
    const EV: u32 = F + 0x2000;
    const AIMGR: u32 = F + 0x2100;
    const HOLDER: u32 = F + 0x2200;
    const S1OBJ: u32 = F + 0x2300;
    const TRACK: u32 = F + 0x2400;
    const VT: u32 = F + 0x2500;
    const VT2: u32 = F + 0x2600;
    const SPLASH: u32 = F + 0x2700;
    const MARKER: u32 = F + 0x2800;
    const AI: u32 = F + 0x2900;
    const VTR: u32 = F + 0x2d00;
    const REPLAY: u32 = F + 0x2e00;
    const INST: u32 = F + 0x3000;
    const IFACE: u32 = F + 0x3100;
    const AUDIO: u32 = F + 0x3200;
    const RIDERS: u32 = F + 0x4000;
    /// Guest functions the fixtures' vtables point at (both are faked here): `AI_ResetRiderRelations`
    /// (answers `A_VT_RESULT`) and `Rider_OnFinishRace` (answers `T_Q` by call index).
    const FN_A: u32 = AI_RESET_RIDER_RELATIONS;
    const FN_B: u32 = ON_FINISH_RACE;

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

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i].to_bits()
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            pickf(
                r,
                &[
                    0.0, 0.25, 0.5, 1.0, -1.0, 0.3, -0.3, 0.7, -2.0, 2.0, 0.0001, 0.1, -0.1, 3.0,
                ],
            )
        }
    }

    /// A vtable slot's `short delta` (word aligned, any sign).
    fn delta(r: &mut Rng) -> u16 {
        (r.next_u32() as i16 as i32 & !3) as u16
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed (words the old body reads but never writes), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &Fixture) {
        let setup = |c: &mut Cpu, seed: u32| boundary_machine(c, seed, entry, fix);
        fakes::boundary_mapped(typed, seeds, &setup, fakes::kernel_map, &[]);
    }

    /// [`run`] over 60 seeds in which the first call of the function unwinds.
    fn run_unwinding(typed: fn(&mut Cpu), entry: u32, fix: &Fixture) {
        let setup = |c: &mut Cpu, seed: u32| boundary_machine(c, seed, entry, fix);
        fakes::boundary_mapped_unwinding(typed, 60, 1, &setup, fakes::kernel_map, &[]);
    }

    type Fixture = dyn Fn(&mut Cpu, &mut Rng, u32);

    fn boundary_machine(c: &mut Cpu, seed: u32, entry: u32, fix: &Fixture) {
        let mut r = fakes::machine(c, seed, 0x5e07_0029_0000 ^ entry as u64, 0);
        c.pc = entry;
        for a in (STACK - 0x400..STACK).step_by(4) {
            c.bus.write32(a, 0);
        }
        c.bus.write64(RES, 0);
        fix(c, &mut r, seed);
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ---------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// The next call index of fake counter `k`.
    fn next_call(c: &mut Cpu, k: u32) -> u32 {
        let n = c.bus.read32(CNT + 4 * k);
        c.bus.write32(CNT + 4 * k, n + 1);
        n
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
                for k in 0..8 {
                    c.bus.write32(CNT + 4 * k, 0);
                }
            }
        };
    }

    gated_fakes! {
        fake_inst s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| answer(c, INST);
        fake_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| answer(c, IFACE);
        fake_attrib s01 OVERRIDE_00149690 f_00149690__generated |c| answer(c, 0);
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated |c| answer(c, AUDIO);
        fake_reset_pitch s08 OVERRIDE_0029AB08 f_0029ab08__generated |c| answer(c, 0);
        fake_timed s00 OVERRIDE_0010E028 f_0010e028__generated |c| answer(c, 0);
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated |c| answer(c, 0);
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let n = next_call(c, 0);
            let v = c.bus.read32(T_STATE + 4 * (n % 4));
            answer(c, v)
        };
        fake_best_jump s00 OVERRIDE_00119448 f_00119448__generated |c| {
            let v = c.bus.read32(A_BEST);
            answer_f(c, v)
        };
        fake_play_mult s08 OVERRIDE_0029CED8 f_0029ced8__generated |c| answer(c, 0);
        fake_on_split s00 OVERRIDE_001194C0 f_001194c0__generated |c| answer(c, 0);
        fake_bonus_pts s00 OVERRIDE_00119608 f_00119608__generated |c| {
            let v = c.bus.read32(A_BONUS);
            answer_f(c, v)
        };
        fake_mission s00 OVERRIDE_0011A110 f_0011a110__generated |c| answer(c, 0);
        fake_points s00 OVERRIDE_00119EF8 f_00119ef8__generated |c| answer(c, 0);
        fake_reward_mission s01 OVERRIDE_00159B08 f_00159b08__generated |c| answer(c, 0);
        fake_reward_item s01 OVERRIDE_001599A0 f_001599a0__generated |c| answer(c, 0);
        fake_relations s00 OVERRIDE_0010F3B8 f_0010f3b8__generated |c| {
            let v = c.bus.read32(A_VT_RESULT);
            answer(c, v)
        };
        fake_track s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| answer(c, TRACK);
        fake_finish s00 OVERRIDE_00125108 f_00125108__generated |c| {
            let n = next_call(c, 1);
            let v = c.bus.read32(T_Q + 4 * (n % 8));
            answer(c, v)
        };
        fake_checkpoint s07 OVERRIDE_00270AB0 f_00270ab0__generated |c| answer(c, 0);
        fake_splash s06 OVERRIDE_002306A8 f_002306a8__generated |c| {
            let v = c.bus.read32(A_SPLASH);
            answer(c, v)
        };
        fake_world_painter s08 OVERRIDE_002C03E8 f_002c03e8__generated |c| answer(c, 0);
        fake_fx_2dcf28 s09 OVERRIDE_002DCF28 f_002dcf28__generated |c| answer(c, 0);
        fake_fx_2daa78 s09 OVERRIDE_002DAA78 f_002daa78__generated |c| answer(c, 0);
        fake_fx_2e8560 s09 OVERRIDE_002E8560 f_002e8560__generated |c| answer(c, 0);
        fake_fx_2e6640 s09 OVERRIDE_002E6640 f_002e6640__generated |c| answer(c, 0);
        fake_fx_2eadc0 s09 OVERRIDE_002EADC0 f_002eadc0__generated |c| answer(c, 0);
        fake_fx_2ef6a0 s09 OVERRIDE_002EF6A0 f_002ef6a0__generated |c| answer(c, 0);
        fake_fx_2d4be0 s09 OVERRIDE_002D4BE0 f_002d4be0__generated |c| answer(c, 0);
        fake_fx_2e3930 s09 OVERRIDE_002E3930 f_002e3930__generated |c| answer(c, 0);
        fake_fx_2df3b0 s09 OVERRIDE_002DF3B0 f_002df3b0__generated |c| answer(c, 0);
        fake_fx_2f1148 s09 OVERRIDE_002F1148 f_002f1148__generated |c| answer(c, 0);
        fake_fx_2f64e8 s09 OVERRIDE_002F64E8 f_002f64e8__generated |c| answer(c, 0);
        fake_st_13f410 s01 OVERRIDE_0013F410 f_0013f410__generated |c| answer(c, 0);
        // Three of these methods are empty. With one answer the compiler merges their fakes, and
        // `hook` then hooks only the first.
        fake_st_139a18 s01 OVERRIDE_00139A18 f_00139a18__generated |c| answer(c, 1);
        fake_st_136f28 s01 OVERRIDE_00136F28 f_00136f28__generated |c| answer(c, 2);
        fake_st_13c5a0 s01 OVERRIDE_0013C5A0 f_0013c5a0__generated |c| answer(c, 0);
        fake_st_139178 s01 OVERRIDE_00139178 f_00139178__generated |c| answer(c, 0);
        fake_st_13c7a8 s01 OVERRIDE_0013C7A8 f_0013c7a8__generated |c| answer(c, 0);
        fake_st_1399e0 s01 OVERRIDE_001399E0 f_001399e0__generated |c| {
            put32(c, ENTER_PREVIOUS, c.g[A1][0] as u32);
            answer(c, 0)
        };
        fake_st_136c40 s01 OVERRIDE_00136C40 f_00136c40__generated |c| {
            put32(c, ENTER_PREVIOUS, c.g[A1][0] as u32);
            answer(c, 0)
        };
        fake_st_13ad20 s01 OVERRIDE_0013AD20 f_0013ad20__generated |c| answer(c, 0);
        fake_st_138b48 s01 OVERRIDE_00138B48 f_00138b48__generated |c| answer(c, 0);
        fake_st_13d818 s01 OVERRIDE_0013D818 f_0013d818__generated |c| answer(c, 0);
        fake_st_139a20 s01 OVERRIDE_00139A20 f_00139a20__generated |c| answer(c, 0);
        fake_st_136e98 s01 OVERRIDE_00136E98 f_00136e98__generated |c| answer(c, 0);
        fake_st_136958 s01 OVERRIDE_00136958 f_00136958__generated |c| answer(c, 0);
        fake_st_13af28 s01 OVERRIDE_0013AF28 f_0013af28__generated |c| answer(c, 0);
        fake_st_1391a8 s01 OVERRIDE_001391A8 f_001391a8__generated |c| answer(c, 0);
        fake_st_13f178 s01 OVERRIDE_0013F178 f_0013f178__generated |c| answer(c, 0);
        fake_st_139c88 s01 OVERRIDE_00139C88 f_00139c88__generated |c| answer(c, 0);
        fake_st_136ee0 s01 OVERRIDE_00136EE0 f_00136ee0__generated |c| answer(c, 0);
        fake_st_136978 s01 OVERRIDE_00136978 f_00136978__generated |c| answer(c, 3);
        fake_st_13bfa8 s01 OVERRIDE_0013BFA8 f_0013bfa8__generated |c| answer(c, 0);
        fake_st_139528 s01 OVERRIDE_00139528 f_00139528__generated |c| answer(c, 0);
        fake_st_131620 s00 OVERRIDE_00131620 f_00131620__generated |c| answer(c, 0);
        fake_st_12fc80 s00 OVERRIDE_0012FC80 f_0012fc80__generated |c| answer(c, 0);
        fake_st_12e9b8 s00 OVERRIDE_0012E9B8 f_0012e9b8__generated |c| answer(c, 0);
        fake_st_12e778 s00 OVERRIDE_0012E778 f_0012e778__generated |c| answer(c, 0);
        fake_st_12f730 s00 OVERRIDE_0012F730 f_0012f730__generated |c| answer(c, 0);
        fake_st_133308 s01 OVERRIDE_00133308 f_00133308__generated |c| answer(c, 0);
        fake_st_12bf68 s00 OVERRIDE_0012BF68 f_0012bf68__generated |c| answer(c, 0);
        fake_st_131d30 s00 OVERRIDE_00131D30 f_00131d30__generated |c| answer(c, 0);
        fake_st_12cb68 s00 OVERRIDE_0012CB68 f_0012cb68__generated |c| answer(c, 0);
        fake_st_12f398 s00 OVERRIDE_0012F398 f_0012f398__generated |c| answer(c, 0);
        fake_st_12c678 s00 OVERRIDE_0012C678 f_0012c678__generated |c| answer(c, 0);
        fake_st_132a30 s01 OVERRIDE_00132A30 f_00132a30__generated |c| answer(c, 0);
        fake_st_136508 s01 OVERRIDE_00136508 f_00136508__generated |c| answer(c, 0);
    }

    // --- Rider_AddBoost. ---------------------------------------------------------------------------

    /// Every branch of the boost step: the state 3 and zero-amount early returns, an addition
    /// (mask passing or not), a removal, the meter below zero / inside / clamped to 1, full with the
    /// flag on or off, the timer running or not (the timed event), the countdown positive, zero,
    /// negative, in range or past it, and the removal clearing the timer while the count is low.
    fn boost_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        fill(c, r, RIDER, 0x400);
        let v = pick(r, &[3, 0, 1, 2, 0, 0, 0, 0]);
        put32(c, RIDER + R_BOOST_STATE, v);
        let v = pickf(r, &[0.0, 0.25, 0.5, 0.9, 1.0, -0.5, 0.75, 1.5, 3.0, 0.1]);
        put32(c, RIDER + R_BOOST_METER, v);
        let v = pickf(r, &[0.0, 0.0, 5.0, 25.0, 19.0, -1.0, 20.0]);
        put32(c, RIDER + R_BOOST_TIMER, v);
        let v = pick(r, &[0, 1, 5, 9, 10, 11, 0xffff_ffff, 0xffff_fffe, 8, 2]);
        put32(c, RIDER + R_BOOST_COUNT, v);
        let v = pick(r, &[0, 0xffff_ffff, 4, 0x10, 1]);
        put32(c, RIDER + R_BOOST_MASK, v);
        let v = pick(r, &[0, 1, 1]);
        put32(c, RIDER + R_BOOST_FLAG, v);
        let mask = pick(r, &[0, 1, 2, 4, 0xff, 0x10]);
        c.f[12] = rf(r);
        args(c, &[RIDER, mask]);
    }

    #[test]
    fn rider_add_boost_boundary() {
        run(a_rider_add_boost, 0x0010_e098, 3000, &|c, r, _| {
            boost_fixture(c, r)
        });
    }

    #[test]
    fn an_unwound_call_unwinds_add_boost() {
        run_unwinding(a_rider_add_boost, 0x0010_e098, &|c, r, _| {
            boost_fixture(c, r)
        });
    }

    // --- Rider_OnSplitMarker. ----------------------------------------------------------------------

    /// The metrics bit on or off, the metrics mode byte 1 or not; the previous split word is
    /// overwritten either way.
    #[test]
    fn rider_on_split_marker_boundary() {
        run(a_rider_on_split_marker, 0x0010_e558, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, RIDER, 0x400);
            fill(c, r, MARKER, 4);
            let v = r.next_u32();
            put32(c, GAME_OPTIONS, v);
            let mode = pick(r, &[1, 1, 0, 2, 0xff]);
            put32(c, METRICS_MODE & !3, mode << 16);
            args(c, &[RIDER, MARKER]);
        });
    }

    // --- Rider_HandleRacePathEvent. ----------------------------------------------------------------

    /// Every rule byte (0..3, 5, 6 with the race state flag on and off, others), every race mode
    /// (1, 5..13 and the rest) with the "always" byte on and off, the event codes 1 (the path
    /// distance negative, zero or positive: `Rider_OnFinishRace` or not), 11 (the checkpoint query
    /// through the motion object's slot, then the replay) and others.
    fn race_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        fill(c, r, RIDER, 0x400);
        fill(c, r, EV, 4);
        put32(c, APPLICATION_PTR, AIMGR);
        put32(c, AIMGR + APP_MODE_MAN, S1OBJ);
        put32(c, AIMGR + APP_GAME_MODULE, HOLDER);
        put32(c, HOLDER + HOLDER_REPLAY, REPLAY);
        let v = pick(r, &[0, 1]);
        put32(c, S1OBJ + MODE_MAN_LAST_HEAT, v);
        crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, S1OBJ);
        let mode = pick(
            r,
            &[
                0,
                1,
                2,
                3,
                4,
                5,
                6,
                7,
                8,
                9,
                10,
                11,
                12,
                13,
                14,
                0xffff_ffff,
                5,
                1,
            ],
        );
        put32(c, TRACK, mode);
        let rule = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 0xff, 0x80, 5, 6]);
        let always = pick(r, &[0, 1, 0xff]);
        let up = r.next_u32() & 0xffff_0000;
        put32(c, RACE_RULES + RULE_KIND, rule | always << 8 | up);
        let code = pick(r, &[1, 11, 11, 1, 0, 2, 12, 1]);
        put32(c, EV, code);
        let dist = pickf(r, &[0.0, 1.0, -1.0, -0.0, 0.5, -300.0]);
        put32(c, RIDER + R_PATH_SIGNED, dist);
        put32(c, RIDER + R_MOTION, VT);
        c.bus.write16(VT + 0x38, delta(r));
        put32(c, VT + 0x3c, FN_A);
        let v = r.next_u32();
        put32(c, A_VT_RESULT, v);
        args(c, &[RIDER, EV]);
    }

    /// Seeds 1 and 2 (mod 4) hand over one of the rider's own `path_events_cur` (a copy of the
    /// event, at a random index) and odd seeds adopt the rider as a live typed object with wrong
    /// bytes behind it (after every raw write): the typed event reads and the window.
    #[test]
    fn rider_handle_race_path_event_boundary() {
        run(
            a_rider_handle_race_path_event,
            0x0010_e5d8,
            3000,
            &|c, r, seed| {
                race_fixture(c, r);
                if matches!(seed % 4, 1 | 2) {
                    let k = r.next_u32() % PATH_EVENTS;
                    let node = RIDER + R_PATH_EVENTS + PATH_EVENT_SIZE * k;
                    for w in 0..4 {
                        let v = c.bus.read32(EV + 4 * w);
                        put32(c, node + 4 * w, v);
                    }
                    args(c, &[RIDER, node]);
                }
                if seed % 2 == 1 {
                    crate::difftest::adopt_stale::<ssx3_game_base::race::rider::Rider>(c, RIDER);
                }
            },
        );
    }

    // --- Rider_v15 / Rider_AwardBonusBoost. --------------------------------------------------------

    /// The main state 1 straight away, 4 on the second query, or neither (nothing else happens);
    /// the best-jump answer reaches the boost's `f12`, the height the sound's.
    #[test]
    fn rider_v15_boundary() {
        run(a_rider_v15, 0x0010_e830, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, RIDER, 0x400);
            for i in 0..4 {
                let v = pick(r, &[1, 4, 0, 2, 4, 1]);
                put32(c, T_STATE + 4 * i, v);
            }
            let v = rf(r);
            put32(c, A_BEST, v);
            c.f[12] = rf(r);
            args(c, &[RIDER]);
        });
    }

    /// The bonus points answer (`f0`) becomes the boost amount.
    #[test]
    fn rider_award_bonus_boost_boundary() {
        run(a_rider_award_bonus_boost, 0x0010_e8b8, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, RIDER, 0x400);
            let v = rf(r);
            put32(c, A_BONUS, v);
            args(c, &[RIDER]);
        });
    }

    // --- Rider_OnMissionCompleted / Rider_OnItemCollected. -----------------------------------------

    #[test]
    fn rider_on_mission_completed_boundary() {
        run(
            a_rider_on_mission_completed,
            0x0010_f2d8,
            SEEDS,
            &|c, r, _| {
                arm(c);
                fill(c, r, RIDER, 0x400);
                let (a1, a2) = (r.next_u32(), r.next_u32());
                args(c, &[RIDER, a1, a2]);
            },
        );
    }

    #[test]
    fn rider_on_item_collected_boundary() {
        run(a_rider_on_item_collected, 0x0010_f338, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, RIDER, 0x400);
            let a1 = r.next_u32();
            args(c, &[RIDER, a1]);
        });
    }

    // --- AI_ResetRiderRelations_2. -----------------------------------------------------------------

    /// The tail wrapper: the callee gets `self` (and the other argument registers, which the
    /// callee ignores).
    #[test]
    fn ai_reset_rider_relations_2_boundary() {
        run(
            a_ai_reset_rider_relations_2,
            0x0010_f398,
            100,
            &|c, r, _| {
                arm(c);
                let this = pick(r, &[RIDER, AI, MODEL]);
                args(c, &[this]);
            },
        );
    }

    // --- AI_CountRidersOnPath. ---------------------------------------------------------------------

    /// Zero, one and up to six riders (and a negative count), every rider's query answering null /
    /// non-null by call index, ids equal to the path, off by one or other; the path is positive,
    /// zero or negative.
    #[test]
    fn ai_count_riders_on_path_boundary() {
        store_v0!(t, a_ai_count_riders_on_path);
        run(t, 0x0010_fc30, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, AI, 0x40);
            let n = pick(r, &[0, 1, 2, 4, 6, 6, 0xffff_ffff]);
            put32(c, AI + AI_RIDER_COUNT, n);
            let path = pick(r, &[0, 5, 7, 0xffff_ffff]);
            put32(c, VTR + 0x4c, FN_B);
            c.bus.write16(VTR + 0x48, delta(r));
            for i in 0..6 {
                let rider = RIDERS + 0x1000 * i;
                put32(c, AI + AI_RIDERS + 4 * i, rider);
                put32(c, rider + R_MOTION, VTR);
                let id = pick(r, &[path, path, path ^ 1, 3]);
                put32(c, rider + R_PATH_ID, id);
            }
            for i in 0..8 {
                let v = pick(r, &[0, 1, 0x8000, 0xffff_ffff]);
                put32(c, T_Q + 4 * i, v);
            }
            args(c, &[AI, path]);
        });
    }

    // --- The RiderBase dispatchers. ----------------------------------------------------------------

    /// The old bodies' jump tables (`.rodata` is zero in the test machine): exit, enter, update,
    /// post-update (6 words each) and the sub-state table (14 words).
    fn put_tables(c: &mut Cpu) {
        let tables: [(u32, &[u32]); 5] = [
            (
                0x0045_6b10,
                &[
                    0x0011_132c,
                    0x0011_133c,
                    0x0011_134c,
                    0x0011_1374,
                    0x0011_135c,
                    0x0011_136c,
                ],
            ),
            (
                0x0045_6b30,
                &[
                    0x0011_13b4,
                    0x0011_13c4,
                    0x0011_13d4,
                    0x0011_13fc,
                    0x0011_13e4,
                    0x0011_13f4,
                ],
            ),
            (
                0x0045_6b50,
                &[
                    0x0011_143c,
                    0x0011_144c,
                    0x0011_145c,
                    0x0011_146c,
                    0x0011_147c,
                    0x0011_148c,
                ],
            ),
            (
                0x0045_6b70,
                &[
                    0x0011_14d4,
                    0x0011_14e4,
                    0x0011_14f4,
                    0x0011_1504,
                    0x0011_1514,
                    0x0011_1524,
                ],
            ),
            (
                0x0045_6c10,
                &[
                    0x0011_175c,
                    0x0011_176c,
                    0x0011_177c,
                    0x0011_178c,
                    0x0011_179c,
                    0x0011_17ac,
                    0x0011_17bc,
                    0x0011_17cc,
                    0x0011_17dc,
                    0x0011_17ec,
                    0x0011_17fc,
                    0x0011_180c,
                    0x0011_181c,
                    0x0011_1824,
                ],
            ),
        ];
        for (base, words) in tables {
            for (i, w) in words.iter().enumerate() {
                put32(c, base + 4 * i as u32, *w);
            }
        }
    }

    /// A main-state dispatcher fixture: every state 0..5 (3 has no exit / enter method) and the
    /// ones past the table (6, 100, -1).
    fn main_state_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        put_tables(c);
        fill(c, r, RIDER, 0x400);
        let state = match seed % 12 {
            s @ 0..=5 => s,
            6 => 6,
            7 => 0xffff_ffff,
            8 => 100,
            s => s - 9,
        };
        put32(c, RIDER + RIDER_HANDLER_STATE, state);
        args(c, &[RIDER]);
    }

    fn enter_main_state_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        main_state_fixture(c, r, seed);
        put32(c, ENTER_PREVIOUS, 0);
        let previous = [0, 5, r.next_u32(), 1][(seed / 12 % 4) as usize];
        args(c, &[RIDER, previous]);
    }

    #[test]
    fn rider_base_exit_main_state_boundary() {
        run(
            a_rider_base_exit_main_state,
            0x0011_12f8,
            SEEDS,
            &main_state_fixture,
        );
    }

    #[test]
    fn rider_base_enter_main_state_boundary() {
        run(
            a_rider_base_enter_main_state,
            0x0011_1380,
            SEEDS,
            &enter_main_state_fixture,
        );
    }

    #[test]
    fn rider_base_update_main_state_boundary() {
        run(
            a_rider_base_update_main_state,
            0x0011_1408,
            SEEDS,
            &main_state_fixture,
        );
    }

    #[test]
    fn rider_base_post_update_main_state_boundary() {
        run(
            a_rider_base_post_update_main_state,
            0x0011_14a0,
            SEEDS,
            &main_state_fixture,
        );
    }

    /// Every sub-state 0..12, 13 (no handler), 14, 100 and -1; the input pointer and the other
    /// argument registers are random words the handlers must get as they are.
    fn sub_state_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        put_tables(c);
        fill(c, r, RIDER, 0x400);
        let state = match seed % 20 {
            s @ 0..=13 => s,
            14 => 14,
            15 => 0xffff_ffff,
            16 => 100,
            s => s - 17,
        };
        put32(c, RIDER + RIDER_HANDLER_STATE + 4, state);
        let (a1, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
        args(c, &[RIDER, a1, a2, a3]);
    }

    #[test]
    fn rider_base_handle_sub_state_input_boundary() {
        run(
            a_rider_base_handle_sub_state_input,
            0x0011_1728,
            SEEDS,
            &sub_state_fixture,
        );
    }

    /// The handler of every state unwinds: the dispatcher must hand that on.
    #[test]
    fn an_unwound_handler_unwinds_its_dispatcher() {
        run_unwinding(
            a_rider_base_update_main_state,
            0x0011_1408,
            &main_state_fixture,
        );
        run_unwinding(
            a_rider_base_post_update_main_state,
            0x0011_14a0,
            &main_state_fixture,
        );
        run_unwinding(
            a_rider_base_handle_sub_state_input,
            0x0011_1728,
            &sub_state_fixture,
        );
    }

    // --- RiderBase_ResetFX. ------------------------------------------------------------------------

    /// The attack slot word negative or not (sign bit, zero, max), the splash manager there or
    /// not, its reset method through the vtable's slot 14.
    #[test]
    fn rider_base_reset_fx_boundary() {
        run(a_rider_base_reset_fx, 0x0011_1890, SEEDS, &|c, r, seed| {
            arm(c);
            fill(c, r, RIDER, 0x400);
            fill(c, r, MODEL, 0x400);
            put32(c, RIDER + RB_RIDER, MODEL);
            let v = pick(r, &[0, 5, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff]);
            put32(c, MODEL + RIDER_ATTACK_SLOT, v);
            put32(c, APPLICATION_PTR, AIMGR);
            put32(c, AIMGR + APP_GAME_MODULE, HOLDER);
            let splash = pick(r, &[0, SPLASH, SPLASH]);
            put32(c, A_SPLASH, splash);
            put32(c, SPLASH + SPLASH_VTABLE, VT2);
            c.bus.write16(VT2 + 0x70, delta(r));
            put32(c, VT2 + 0x74, FN_A);
            // Odd seeds: the `_vb$6cRider` word and the rider it names are live typed
            // objects with wrong bytes behind them (after every raw write).
            if seed % 2 == 1 {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, RIDER + RB_RIDER);
                crate::difftest::adopt_stale::<ssx3_game_base::race::rider::Rider>(c, MODEL);
            }
            args(c, &[RIDER]);
        });
    }
}
