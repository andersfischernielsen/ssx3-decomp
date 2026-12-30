//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-8`): the AI manager's race time limit (`AI_UpdateRaceTimeLimit`, 0x12bb20) and
//! the spin sub-state's grab-trick state machine (`RiderSpinSub_UpdateTrick`, 0x1352a8).
//!
//! The manager and the animation sequences stay in guest RAM where the register-level code
//! still reads them, through the named offsets below; the sub-state is the handler's typed
//! `SpinControl`; the rider is the typed
//! `Rider` (`read_rider`, `with_rider`). Everything the old
//! bodies call (the BE library, the animation controller, the BAGT trick interface, the rider
//! metrix, the replay, the game comm) is still register-level: `gcall` by address, so the call
//! logs match the old bodies'.
//!
//! The time limit's countdown, hard limit and sync-check cadence are plain Rust control flow
//! over the manager's words; the two loops (force every unfinished rider to finish, start the
//! countdown from the first finisher) walk the actor array directly.
//!
//! The trick machine keeps the argument registers the old body leaves for its callees where the
//! oracle (or a callee) sees them: `f12` is tracked as a value (`Trk::f12`: the float argument of
//! `PlayAnim`/`FadeOutLayer`/`Rider_AddBoost`, left stale between calls exactly as the old body
//! leaves it), `a3` carries the uber flag to the four BAGT getters that take it, and the
//! results the old body compares as 64-bit values (`GetLayerAnimEntry`, `Flags64_Test`, the
//! `0x1b6` "no animation" answers) are read from the full `v0`.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (the 0x70 and
//! 0x90 byte frames with their `s0`..`s6`/`f20`/`f21` saves, all restored by the old bodies),
//! the stale argument registers the old bodies leave behind for callees that do not read them
//! (`a1`..`a3` of the BE library, `a1` of `AI_GetSyncChecksum`, `Rider_OnFinishRace` and
//! `Rider_GetTrickSkillFactor`, the argument registers of the argument-less
//! `BELibrary_GetInstance`/`SSXAudioSystem_GetInstance`), the event delivery inside the loops
//! (`c.next_event`), and the FPU leftovers (`f0`, `f1`, `f20`, `f21`).
//!
//! Uncertain: whether `Rider_AddBoost` reads its `a2`/`a3` (the old body leaves stale values
//! there); the decompiler shows it taking the float, the rider and the constant 1.

use crate::abi::{arg, farg, set_ret};
use crate::ai::{RiderList, list_count, list_get};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::with_sequence;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{read_spin_control, with_spin_control};
use ssx3_game_base::race::{Ai, GameModule, read_rider, with_rider};
use ssx3_game_base::replay::{is_playback, replay_state};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `BELibrary_GetInstance()` and `BELibrary_GetInterface(library, id)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const AI_ALL_PLAYERS_FINISHED: u32 = 0x0012_a250;

/// `Rider_GetTrickSkillFactor(rider)` (answers a float in `f0`).
const RIDER_GET_TRICK_SKILL_FACTOR: u32 = 0x0012_0038;
/// `AnimController_GetLayerSequence(ctrl, layer)`, `GetLayerAnimEntry(ctrl, layer)` (a 64-bit
/// answer), `PlayAnim(ctrl, anim, flag)` and `FadeOutLayer(ctrl, layer)` (both with `f12`).
const GET_LAYER_SEQUENCE: u32 = 0x0031_1b20;
const GET_LAYER_ANIM_ENTRY: u32 = 0x0031_1ae8;
const PLAY_ANIM: u32 = 0x0031_28e8;
const FADE_OUT_LAYER: u32 = 0x0031_1e88;
/// `Flags64_Test(flags, bit)` (a 64-bit answer).
const FLAGS64_TEST: u32 = 0x0014_46a0;
/// The BAGT trick interface: `GetTrickFieldN(iface, rider_index, trick)` and the four getters
/// that also take the uber flag in `a3`.
const TRICK_FIELD0: u32 = 0x0015_00d8;
const TRICK_FIELD2: u32 = 0x0015_00f8;
const TRICK_FIELD4: u32 = 0x0015_0118;
const TRICK_FIELD6: u32 = 0x0015_0138;
const TRICK_FIELD8: u32 = 0x0015_0158;
const TRICK_FIELD_A: u32 = 0x0015_0178;
const TRICK_ANIM: u32 = 0x0015_0198;
const TRICK_ANIM2: u32 = 0x0015_02c8;
const TRICK_VALUE: u32 = 0x0015_03f8;
/// `RiderMetrix_AddTrick(metrix, value)` and `CompleteTrick(metrix, value)` (both answer a
/// float in `f0`), `Rider_AddBoost(rider, 1)` with the float in `f12`.
const METRIX_ADD_TRICK: u32 = 0x0011_9708;
const METRIX_COMPLETE_TRICK: u32 = 0x0011_97d8;
const RIDER_ADD_BOOST: u32 = 0x0010_e098;
/// `SSXAudioSystem_GetInstance()` and `PlayGrabTrickSound(audio, rider)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_PLAY_GRAB_TRICK_SOUND: u32 = 0x0029_a530;

// --- Guest data. -------------------------------------------------------------------------------

/// The world slot (`gp - 0x848`) and the game comm slot (`gp - 0x204`).
const GP_WORLD: u32 = 0x848;
const GP_GAME_COMM: u32 = 0x204;
/// The world: the BE library handle (`+0x78`) and the session (`+0x84`, the `GameModule`).
const WORLD_BE: u32 = 0x78;
const WORLD_SESSION: u32 = 0x84;
/// The race-active flag and the race mode byte.
const RACE_ACTIVE: u32 = 0x0053_4b30;
const RACE_MODE: u32 = 0x0053_5c12;

/// The AI manager is a typed object (`ssx3_game_base::race::Ai`): its state (5: racing, 3:
/// waiting for the session), the race ticks, the countdown after the first finisher (-1: done)
/// and the player list with its count. An entry points at its rider at `+0x18`; the rider holds
/// its finish time (`+0x470`, negative: not finished) and the forced-finish flag (`+0x480`).
#[cfg(test)]
const AI_STATE: u32 = 0x0;
#[cfg(test)]
const AI_TIMER: u32 = 0x8;
#[cfg(test)]
const AI_COUNTDOWN: u32 = 0x18;
#[cfg(test)]
const AI_RIDERS: u32 = 0x40;
#[cfg(test)]
const AI_RIDER_COUNT: u32 = 0x7c;
/// An actor's ground motion `_vb$6cRider` (`+0x18`), read with `vbase`.
const ACTOR_RIDER: u32 = 0x18;
/// The last tick at which a first finisher starts a countdown, the hard time limit, the longest
/// countdown (2 minutes) and the sync-check period.
const LAST_COUNTDOWN_START: i32 = 0xd32b;
const TIME_LIMIT: u32 = 0xd3a4;
const MAX_COUNTDOWN: i32 = 0x1c20;
const SYNC_PERIOD: i32 = 60;

/// The spin sub-state's `_vb$6cRider` (`+0x58`, read once per call with `vbase`). Its trick state
/// (`+4`, `grab_state`) and requested trick (`+8`, `current_grab`, -1: none) are `SpinControl`
/// fields.
const SPIN_RIDER: u32 = 0x58;
/// An animation sequence's flag word (`+0xb0`, `events_set`): the flag test reads it through the
/// pointer.
const SEQ_FLAGS: u32 = 0xb0;
/// The `.lit4` fade times (`gp - off`): the "completed by another trick" fade, the "held" fade
/// (both layers), the "released" fade and the "chained" fade.
const LIT_FADE_DONE: u32 = 0x735c;
const LIT_FADE_HELD: u32 = 0x7358;
const LIT_FADE_RELEASED: u32 = 0x7354;
const LIT_FADE_CHAIN: u32 = 0x7350;
/// `-1.0f`, the playback speed `PlayAnim` is given.
const MINUS_ONE: u32 = 0xbf80_0000;
/// The BAGT "no animation" answer.
const NO_ANIM: u64 = 0x1b6;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// The playback speed (`TimeScale`) of the sequence `seq`, given as float bits.
fn set_speed(c: &mut Cpu, seq: u32, bits: u32) {
    with_sequence(c, seq, |s| s.time_scale = f32::from_bits(bits));
}

/// A call that answers the full `v0` (the old body compares some answers as 64-bit values).
fn gcall64(c: &mut Cpu, f: u32, a: &[u32]) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

// --- AI_UpdateRaceTimeLimit. -------------------------------------------------------------------

/// What the time-limit checks end with.
#[derive(Clone, Copy, PartialEq)]
enum Limit {
    /// The unfinished riders were forced to finish: stop the replay recording.
    Stop,
    /// Nothing more to do.
    Join,
    /// Straight to the sync check.
    Tail,
}

/// Force every rider that has not finished (finish time below zero) to finish
/// (`Rider_OnFinishRace` with the forced flag set).
fn force_finish_all(c: &mut Cpu, this: u32) -> R<()> {
    let mut i = 0i32;
    loop {
        let actor = list_get(c, this, RiderList::Players, i as u32);
        let rider = vbase(c, actor + ACTOR_RIDER);
        let time = FpuF32::from_f32(read_rider(c, rider, |r| r.finish_time));
        if !FpuF32(0).le(time) {
            with_rider(c, rider, |r| r.did_not_finish = 1);
            crate::rider_28::call_rider_on_finish_race(c, rider)?;
        }
        let count = list_count(c, this, RiderList::Players);
        i = i.wrapping_add(1);
        if i >= count {
            return Ok(());
        }
    }
}

/// For each finished rider (while the game comm is neither in a menu nor paused: `+0x8c` and
/// `+0x48` both zero) set the countdown to the time left until the limit, at most 2 minutes.
fn start_countdown(c: &mut Cpu, this: u32, count: i32) {
    let gp = c.g[GP][0] as u32;
    let comm = rd32(c, gp.wrapping_sub(GP_GAME_COMM));
    let mut left = count;
    let mut i = 0u32;
    loop {
        let actor = list_get(c, this, RiderList::Players, i);
        let rider = vbase(c, actor + ACTOR_RIDER);
        let finished = FpuF32(0).le(FpuF32::from_f32(read_rider(c, rider, |r| r.finish_time)));
        left = left.wrapping_sub(1);
        if finished && rd32(c, comm + 0x8c) == 0 && rd32(c, comm + 0x48) == 0 {
            let timer = c.read_object::<Ai, _>(this, |a| a.tick as u32);
            let remaining = TIME_LIMIT.wrapping_sub(timer) as i32;
            let v = if remaining < 7201 {
                remaining
            } else {
                MAX_COUNTDOWN
            };
            c.object::<Ai>(this).end_of_race_timer = v;
        }
        i += 1;
        if left == 0 {
            return;
        }
    }
}

/// The running countdown: count it down; at zero force everyone to finish.
fn countdown_step(c: &mut Cpu, this: u32, countdown: i32) -> R<Limit> {
    if countdown <= 0 {
        return Ok(Limit::Join);
    }
    let left = countdown.wrapping_sub(1);
    c.object::<Ai>(this).end_of_race_timer = left;
    if left > 0 {
        return Ok(Limit::Join);
    }
    let count = list_count(c, this, RiderList::Players);
    if count > 0 {
        force_finish_all(c, this)?;
    }
    Ok(Limit::Stop)
}

/// No countdown yet: start one when someone has finished before tick 0xd32b; at the hard limit
/// force everyone to finish.
fn time_limit_step(c: &mut Cpu, this: u32) -> R<Limit> {
    let mut timer = c.read_object::<Ai, _>(this, |a| a.tick);
    if timer <= LAST_COUNTDOWN_START {
        let all = gcall64(c, AI_ALL_PLAYERS_FINISHED, &[this])?;
        if all == 0 {
            let count = list_count(c, this, RiderList::Players);
            if count > 0 {
                start_countdown(c, this, count);
            }
        }
        timer = c.read_object::<Ai, _>(this, |a| a.tick);
    }
    if timer < TIME_LIMIT as i32 {
        return Ok(Limit::Tail);
    }
    if gcall64(c, AI_ALL_PLAYERS_FINISHED, &[this])? != 0 {
        return Ok(Limit::Tail);
    }
    let count = list_count(c, this, RiderList::Players);
    if count > 0 {
        force_finish_all(c, this)?;
    }
    Ok(Limit::Stop)
}

/// `void AI_UpdateRaceTimeLimit(AI* self)` (0x12bb20): the race time limit. Every second (60
/// ticks) a sync checksum is taken. While racing (state 5, or 3 with the session in state 3) in
/// race modes 0 and 4: once someone finishes before tick 0xd32b a countdown starts (up to 2
/// minutes, never past the limit); when it runs out, or at the hard limit 0xd3a4 (if not
/// everyone has finished), every unfinished rider is forced to finish, the replay stops
/// recording and the countdown is marked done (-1). Then, unless the replay is in states 1-9,
/// the sync check is sent every second.
pub fn ai_update_race_time_limit(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let world = rd32(c, gp.wrapping_sub(GP_WORLD));
    let _library = rd32(c, world + WORLD_BE);
    ssx3_game_be::library::call_be_library_get_interface(c, 7)?;
    if rd32(c, RACE_ACTIVE) == 0 {
        return Ok(());
    }
    let timer = c.read_object::<Ai, _>(this, |a| a.tick);
    let mut checksum = 0u32;
    if timer % SYNC_PERIOD == 0 {
        checksum = crate::ai_2::call_ai_get_sync_checksum(c, this)?;
    }
    let state = c.read_object::<Ai, _>(this, |a| a.state as u32);
    if state != 5 {
        if state != 3 {
            return Ok(());
        }
        let world = rd32(c, gp.wrapping_sub(GP_WORLD));
        let session = rd32(c, world + WORLD_SESSION);
        if c.read_object::<GameModule, _>(session, |g| g.current_state_id) as u32 != state {
            return Ok(());
        }
    }
    let _instance = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let mode = c.lb(RACE_MODE) as u8;
    let limit = if mode == 0 || mode == 4 {
        let countdown = c.read_object::<Ai, _>(this, |a| a.end_of_race_timer);
        if countdown >= 0 {
            countdown_step(c, this, countdown)?
        } else {
            time_limit_step(c, this)?
        }
    } else {
        Limit::Tail
    };
    if limit == Limit::Stop {
        // Time is up: stop the replay, countdown done.
        let world = rd32(c, gp.wrapping_sub(GP_WORLD));
        let session = rd32(c, world + WORLD_SESSION);
        let replay = c.read_object::<GameModule, _>(session, |g| g.replay);
        ssx3_game_replay::snapshot_control::call_stop_recording(c, replay)?;
        c.object::<Ai>(this).end_of_race_timer = -1;
    }
    // Send the sync check every second unless the replay is busy (states 1-9).
    let world = rd32(c, gp.wrapping_sub(GP_WORLD));
    let session = rd32(c, world + WORLD_SESSION);
    let replay = c.read_object::<GameModule, _>(session, |g| g.replay);
    if is_playback(replay_state(c, replay)) {
        return Ok(());
    }
    let timer = c.read_object::<Ai, _>(this, |a| a.tick as u32);
    if (timer as i32) % SYNC_PERIOD != 0 {
        return Ok(());
    }
    let comm = rd32(c, gp.wrapping_sub(GP_GAME_COMM));
    ssx3_game_dirtysock::gamecomm_4::call_c_game_comm_send_sync_check(c, comm, timer, checksum)?;
    Ok(())
}

// --- RiderSpinSub_UpdateTrick. -----------------------------------------------------------------

/// The trick machine's registers: the sub-state, its rider (the `_vb$6cRider` word, constant
/// after construction: read once), the BAGT interface (`s2`), the trick skill factor (`f21`), the
/// uber flag (`s5`) and the `f12` the old body leaves for its callees.
struct Trk {
    this: u32,
    rider: u32,
    iface: u32,
    skill: u32,
    hi: u32,
    f12: u32,
}

impl Trk {
    /// Call `f` with the current `f12`; the full `v0`.
    fn call(&self, c: &mut Cpu, f: u32, a: &[u32]) -> R<u64> {
        c.f[12] = self.f12;
        gcall64(c, f, a)
    }

    fn cur(&self, c: &mut Cpu) -> u32 {
        read_spin_control(c, self.this, |s| s.current_grab) as u32
    }

    fn set_state(&self, c: &mut Cpu, v: u32) {
        with_spin_control(c, self.this, |s| s.grab_state = v as i32);
    }

    /// The animation sequence of `layer` of the rider's controller.
    fn seq(&self, c: &mut Cpu, rider: u32, layer: u32) -> R<u32> {
        let ctrl = read_rider(c, rider, |r| r.rider_anim);
        Ok(self.call(c, GET_LAYER_SEQUENCE, &[ctrl, layer])? as u32)
    }

    /// Whether `bit` of the flags of layer 2's sequence is set.
    fn flag(&self, c: &mut Cpu, rider: u32, bit: u32) -> R<bool> {
        let seq = self.seq(c, rider, 2)?;
        let flags = seq + SEQ_FLAGS;
        Ok(c.peek_at(&[flags], |c| self.call(c, FLAGS64_TEST, &[flags, bit]))? != 0)
    }

    /// Store the trick skill factor as the playback speed of `layer`.
    fn set_skill(&self, c: &mut Cpu, rider: u32, layer: u32) -> R<()> {
        let seq = self.seq(c, rider, layer)?;
        set_speed(c, seq, self.skill);
        Ok(())
    }

    /// The animation entry of layer 2.
    fn entry(&self, c: &mut Cpu, rider: u32) -> R<u64> {
        let ctrl = read_rider(c, rider, |r| r.rider_anim);
        self.call(c, GET_LAYER_ANIM_ENTRY, &[ctrl, 2])
    }

    /// `GetTrickFieldN(iface, rider index, trick)` of the current trick (full `v0`).
    fn field(&self, c: &mut Cpu, f: u32, rider: u32) -> R<u64> {
        let index = read_rider(c, rider, |r| r.ai_index) as u32;
        let cur = self.cur(c);
        self.call(c, f, &[self.iface, index, cur])
    }

    /// The getters that also take the uber flag, for the current trick.
    fn field_hi(&self, c: &mut Cpu, f: u32, rider: u32) -> R<u64> {
        let trick = self.cur(c);
        self.field_for(c, f, rider, trick)
    }

    /// The same for an explicit trick (`a2`).
    fn field_for(&self, c: &mut Cpu, f: u32, rider: u32, trick: u32) -> R<u64> {
        let index = read_rider(c, rider, |r| r.ai_index) as u32;
        self.call(c, f, &[self.iface, index, trick, self.hi])
    }

    /// `PlayAnim(controller of `rider`, anim, flag)` at speed -1.
    fn play(&mut self, c: &mut Cpu, rider: u32, anim: u64, flag: u32) -> R<()> {
        let ctrl = read_rider(c, rider, |r| r.rider_anim);
        self.f12 = MINUS_ONE;
        self.call(c, PLAY_ANIM, &[ctrl, anim as u32, flag])?;
        Ok(())
    }

    /// `FadeOutLayer(controller of `rider`, layer)` with the fade time `time`.
    fn fade(&mut self, c: &mut Cpu, rider: u32, layer: u32, time: u32) -> R<()> {
        let ctrl = read_rider(c, rider, |r| r.rider_anim);
        self.f12 = time;
        self.call(c, FADE_OUT_LAYER, &[ctrl, layer])?;
        Ok(())
    }

    /// Score (`AddTrick`) or complete (`CompleteTrick`) a trick value on the metrix of
    /// `rider`, then add the boost it answered to the sub-state's rider.
    fn score(&mut self, c: &mut Cpu, f: u32, rider: u32, value: u64) -> R<()> {
        let metrix = read_rider(c, rider, |r| r.metrix);
        self.call(c, f, &[metrix, value as u32])?;
        self.f12 = c.f[0];
        self.call(c, RIDER_ADD_BOOST, &[self.rider, 1])?;
        Ok(())
    }

    /// Play the hold animation `f` (`GetTrickField6` or `GetTrickAnim`) on the rider.
    fn play_hold(&mut self, c: &mut Cpu, rider: u32, f: u32) -> R<()> {
        let v = if f == TRICK_ANIM {
            self.field_hi(c, f, rider)?
        } else {
            self.field(c, f, rider)?
        };
        self.play(c, rider, v, 0)
    }
}

/// `bool RiderSpinSub_UpdateTrick(RiderSpinSub* this, int trick, int held)` (0x1352a8): the
/// grab-trick state machine of an airborne rider, once per tick. `trick` is the requested trick
/// index (-1 none), `held` whether the trick button is held.
///
/// - Reads the rider's trick skill factor (the playback speed of the trick layer) and the BAGT
///   trick interface; the uber flag is the rider's uber level >= 5.
/// - State 0: a new trick starts its wind-up animation on layer 2 (on top of a playing kind-0x12
///   trick: blended), no trick stops the layer (anim 0x11f, speed -1); once the wind-up has
///   started (flag 0), 1.
/// - State 1: at the hold point (flag 1) the trick is scored (`RiderMetrix_AddTrick`,
///   `Rider_AddBoost`), the layer is stopped and the "held" animation, if any, starts on layer
///   1; 2.
/// - State 2: a different trick completes this one and fades layer 1 (5); holding fades both
///   layers, plays the hold pose (the uber variant when the rider's scale is nonzero and the
///   flag allows), the grab sound; 3.
/// - State 3: still held at the hold point scores again and plays the loop pose (kind 0x13:
///   fields 8/A, else the uber value/anim2 tables); 4. Otherwise once the layer reached a hold,
///   loop or end point the trick is scored and completed; 5.
/// - State 4: released or changed: completed, layer 1 faded; 5.
/// - State 5: when layer 2 ends (anim kind 2 or flag 3), a held new trick on a kind-0x14 layer
///   chains (3), else back to 0 with no trick.
///
/// Returns whether layer 2 plays a trick animation (kind 0x12..0x14).
pub fn rider_spin_sub_update_trick(
    c: &mut Cpu,
    this: u32,
    trick: i32,
    held: bool,
    f12: FpuF32,
) -> R<bool> {
    let gp = c.g[GP][0] as u32;
    let rider = vbase(c, this + SPIN_RIDER);
    let mut u = Trk {
        this,
        rider,
        iface: 0,
        skill: 0,
        hi: 0,
        f12: f12.0,
    };
    u.call(c, RIDER_GET_TRICK_SKILL_FACTOR, &[rider])?;
    u.skill = c.f[0];
    let library = u.call(c, BE_GET_INSTANCE, &[])? as u32;
    u.iface = u.call(c, BE_GET_INTERFACE, &[library, 6])? as u32;
    let mut state = read_spin_control(c, this, |s| s.grab_state) as u32;
    let level = read_rider(c, rider, |r| r.uber_level);
    u.hi = (level >= 5) as u32;

    // State 0.
    if state == 0 {
        let cur = u.cur(c) as i32;
        if trick != -1 {
            if cur == trick {
                let seq = u.seq(c, rider, 2)?;
                let flags = seq + SEQ_FLAGS;
                if c.peek_at(&[flags], |c| u.call(c, FLAGS64_TEST, &[flags, 0]))? != 0 {
                    u.set_state(c, 1);
                }
            } else {
                with_spin_control(c, this, |s| s.current_grab = trick);
                let entry = u.entry(c, rider)?;
                let anim = u.field(c, TRICK_FIELD0, rider)?;
                u.play(c, rider, anim, (entry == 0x12) as u32)?;
                u.set_skill(c, rider, 2)?;
            }
        } else if cur != -1 {
            let seq = u.seq(c, rider, 2)?;
            u.f12 = MINUS_ONE;
            set_speed(c, seq, MINUS_ONE);
            u.play(c, rider, 0x11f, 0)?;
            with_spin_control(c, this, |s| s.current_grab = trick);
        }
        state = read_spin_control(c, this, |s| s.grab_state) as u32;
    }

    // State 1: the hold point scores the trick and starts the "held" animation.
    if state == 1 {
        if u.flag(c, rider, 1)? {
            let value = u.field(c, TRICK_FIELD4, rider)?;
            u.score(c, METRIX_ADD_TRICK, rider, value)?;
            let seq = u.seq(c, rider, 2)?;
            set_speed(c, seq, 0);
            if u.field(c, TRICK_FIELD2, rider)? != NO_ANIM {
                let anim = u.field(c, TRICK_FIELD2, rider)?;
                u.play(c, rider, anim, 0)?;
                u.set_skill(c, rider, 1)?;
            }
            u.set_state(c, 2);
        }
        state = read_spin_control(c, this, |s| s.grab_state) as u32;
    }

    // State 2: a different trick completes this one; holding plays the hold pose.
    if state == 2 {
        let a2 = u.cur(c);
        if trick == a2 as i32 {
            if held {
                let fade = rd32(c, gp.wrapping_sub(LIT_FADE_HELD));
                u.fade(c, rider, 1, fade)?;
                u.fade(c, rider, 2, fade)?;
                let (scale, hold_flags) =
                    read_rider(c, rider, |r| (FpuF32::from_f32(r.uber_timer), r.uber_flags));
                let mut uber_anim = false;
                if !scale.eq_s(FpuF32(0)) && hold_flags & 1 != 0 {
                    let anim = u.field_hi(c, TRICK_ANIM, rider)?;
                    uber_anim = anim != NO_ANIM;
                }
                if uber_anim {
                    u.play_hold(c, rider, TRICK_ANIM)?;
                } else {
                    u.play_hold(c, rider, TRICK_FIELD6)?;
                }
                let audio = u.call(c, AUDIO_GET_INSTANCE, &[])? as u32;
                u.call(c, AUDIO_PLAY_GRAB_TRICK_SOUND, &[audio, rider])?;
                u.set_skill(c, rider, 2)?;
                u.set_state(c, 3);
            }
        } else {
            let index = read_rider(c, rider, |r| r.ai_index) as u32;
            let value = u.call(c, TRICK_FIELD4, &[u.iface, index, a2])?;
            u.score(c, METRIX_COMPLETE_TRICK, rider, value)?;
            let fade = rd32(c, gp.wrapping_sub(LIT_FADE_DONE));
            u.fade(c, rider, 1, fade)?;
            u.set_skill(c, rider, 2)?;
            u.set_state(c, 5);
        }
        state = read_spin_control(c, this, |s| s.grab_state) as u32;
    }

    // State 3: scored again at the hold point, else completed once the layer reached a hold,
    // loop or end point.
    if state == 3 {
        let cur = u.cur(c) as i32;
        let at_hold = if trick != cur || !held {
            false
        } else {
            u.flag(c, rider, 1)?
        };
        if at_hold {
            let seq = u.seq(c, rider, 2)?;
            set_speed(c, seq, 0);
            let entry = u.entry(c, rider)?;
            if entry == 0x13 {
                let value = u.field(c, TRICK_FIELD_A, rider)?;
                u.score(c, METRIX_ADD_TRICK, rider, value)?;
                if u.field(c, TRICK_FIELD8, rider)? != NO_ANIM {
                    let anim = u.field(c, TRICK_FIELD8, rider)?;
                    u.play(c, rider, anim, 0)?;
                    u.set_skill(c, rider, 1)?;
                }
            } else {
                let value = u.field_hi(c, TRICK_VALUE, rider)?;
                u.score(c, METRIX_ADD_TRICK, rider, value)?;
                if u.field_hi(c, TRICK_ANIM2, rider)? != NO_ANIM {
                    let anim = u.field_hi(c, TRICK_ANIM2, rider)?;
                    u.play(c, rider, anim, 0)?;
                    u.set_skill(c, rider, 1)?;
                }
            }
            u.set_state(c, 4);
        } else {
            let mut done = u.flag(c, rider, 1)?;
            if !done {
                done = u.flag(c, rider, 3)?;
            }
            if !done {
                done = u.flag(c, rider, 2)?;
            }
            if done {
                let entry = u.entry(c, rider)?;
                if entry == 0x13 {
                    let value = u.field(c, TRICK_FIELD_A, rider)?;
                    u.score(c, METRIX_ADD_TRICK, rider, value)?;
                    let value = u.field(c, TRICK_FIELD_A, rider)?;
                    u.score(c, METRIX_COMPLETE_TRICK, rider, value)?;
                } else {
                    let value = u.field_hi(c, TRICK_VALUE, rider)?;
                    u.score(c, METRIX_ADD_TRICK, rider, value)?;
                    let value = u.field_hi(c, TRICK_VALUE, rider)?;
                    u.score(c, METRIX_COMPLETE_TRICK, rider, value)?;
                }
                u.set_state(c, 5);
            }
        }
        state = read_spin_control(c, this, |s| s.grab_state) as u32;
    }

    // State 4: released or changed: completed, layer 1 faded.
    if state == 4 {
        let cur = u.cur(c) as i32;
        if trick != cur || !held {
            let entry = u.entry(c, rider)?;
            if entry == 0x13 {
                let value = u.field(c, TRICK_FIELD_A, rider)?;
                u.score(c, METRIX_COMPLETE_TRICK, rider, value)?;
            } else {
                let value = u.field_hi(c, TRICK_VALUE, rider)?;
                u.score(c, METRIX_COMPLETE_TRICK, rider, value)?;
            }
            let fade = rd32(c, gp.wrapping_sub(LIT_FADE_RELEASED));
            u.fade(c, rider, 1, fade)?;
            u.set_skill(c, rider, 2)?;
            u.set_state(c, 5);
        }
    }

    // State 5: when layer 2 ends, a held new trick on a kind-0x14 layer chains, else reset.
    let entry = u.entry(c, rider)?;
    if read_spin_control(c, this, |s| s.grab_state) as u32 == 5 {
        let mut ended = entry == 2;
        if !ended {
            ended = u.flag(c, rider, 3)?;
        }
        if ended {
            let mut chained = false;
            if entry == 0x14 && held && trick != -1 {
                chained = u.field_for(c, TRICK_ANIM, rider, trick as u32)? != NO_ANIM;
            }
            if chained {
                with_spin_control(c, this, |s| s.current_grab = trick);
                let fade = rd32(c, gp.wrapping_sub(LIT_FADE_CHAIN));
                u.fade(c, rider, 1, fade)?;
                let anim = u.field_hi(c, TRICK_ANIM, rider)?;
                u.play(c, rider, anim, 1)?;
                u.set_skill(c, rider, 2)?;
                u.set_state(c, 3);
            } else {
                u.set_state(c, 0);
                with_spin_control(c, this, |s| s.current_grab = -1);
            }
        }
    }
    Ok((entry as u32).wrapping_sub(0x12) < 3)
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

fn a_ai_update_race_time_limit(c: &mut Cpu) {
    adapt(c, e_ai_update_race_time_limit)
}

fn e_ai_update_race_time_limit(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    ai_update_race_time_limit(c, this)?;
    Ok(Out::VOID)
}

fn a_rider_spin_sub_update_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let trick = arg(c, 1) as i32;
    let held = ssx3_game_base::abi::arg64(c, 2) != 0;
    let f12 = farg(c, 0);
    if let Ok(v) = rider_spin_sub_update_trick(c, this, trick, held, f12) {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// AI_UpdateRaceTimeLimit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_update_race_time_limit(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012bb20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_update_race_time_limit)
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
        let this = x0;
        let r = ai_update_race_time_limit(c, this);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderSpinSub_UpdateTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_spin_sub_update_trick(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001352a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_spin_sub_update_trick)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, ssx3_ee_rt::cpu::sx(x2), 0, 0, 0, 0, 0],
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
        let this = x0;
        let trick = x1 as i32;
        let held = ssx3_ee_rt::cpu::sx(x2) != 0;
        let f12 = ssx3_game_base::ps2f::FpuF32(f0);
        if let Ok(v) = rider_spin_sub_update_trick(c, this, trick, held, f12) {
            set_ret(c, v as u32);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_bb20,
        a_ai_update_race_time_limit,
        "AI_UpdateRaceTimeLimit",
    ),
    (
        0x0013_52a8,
        a_rider_spin_sub_update_trick,
        "RiderSpinSub_UpdateTrick",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    const SPIN_STATE: u32 = 0x4;
    const SPIN_TRICK: u32 = 0x8;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::replay::adopt_replay;
    use ssx3_game_base::vbase::VbPtr;

    const RIDER_FINISH_TIME: u32 = 0x470;
    const RIDER_UBER_LEVEL: u32 = 0x2f4;
    const RIDER_HOLD_SCALE: u32 = 0x2f0;
    const RIDER_HOLD_FLAGS: u32 = 0xb2c;
    const RIDER_ANIM: u32 = 0x784;
    const RIDER_METRIX: u32 = 0x790;
    const SESSION_STATE: u32 = 0x214;
    const SESSION_REPLAY: u32 = 0x28;

    const SEEDS_LIMIT: u32 = 600;
    const SEEDS_TRICK: u32 = 1200;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6220;
    const MAGIC: u32 = 0x5e07_0022;
    /// The call counter and the script of random words the scripted callees answer from.
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    /// The time limit: the manager, the actors (0x40 apart), the riders (0x1000 apart), the
    /// world, its session, the replay and the game comm.
    const MANAGER: u32 = DATA + 0x10000;
    const ACTORS: u32 = DATA + 0x11000;
    const RIDERS: u32 = DATA + 0x12000;
    const WORLD: u32 = DATA + 0x1a000;
    const SESSION: u32 = DATA + 0x1a100;
    const REPLAY: u32 = DATA + 0x14000;
    const COMM: u32 = DATA + 0x1a300;
    /// The trick machine: the sub-state, the rider, the controller, the metrix, the sequences
    /// (0x200 apart, one per layer 0..3).
    const SELF: u32 = DATA + 0x20000;
    const RIDER: u32 = DATA + 0x21000;
    const CTRL: u32 = DATA + 0x22000;
    const METRIX: u32 = DATA + 0x22100;
    const SEQS: u32 = DATA + 0x23000;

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

    /// An answer that is the "no animation" word a third of the time.
    fn maybe_none(c: &mut Cpu) -> u32 {
        let w = scripted(c);
        if w % 3 == 0 { 0x1b6 } else { w }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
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
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated scripted;
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated scripted;
        fake_sync_checksum s00 OVERRIDE_0012B420 f_0012b420__generated scripted;
        fake_all_finished s00 OVERRIDE_0012A250 f_0012a250__generated |c| scripted(c) % 2;
        fake_on_finish s00 OVERRIDE_00125108 f_00125108__generated scripted;
        fake_replay_stop s07 OVERRIDE_0026FA50 f_0026fa50__generated scripted;
        fake_send_sync s06 OVERRIDE_00258F20 f_00258f20__generated scripted;
        fake_skill s00 OVERRIDE_00120038 f_00120038__generated |c| {
            let w = scripted(c);
            c.f[0] = normal(w);
            w
        };
        fake_layer_seq s10 OVERRIDE_00311B20 f_00311b20__generated |c| {
            SEQS + 0x200 * (c.g[A1][0] as u32 & 3)
        };
        fake_layer_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let w = scripted(c);
            [0x12, 0x13, 0x14, 2, 0x11, 5, 0x15, 0xffff_ffff][(w >> 3) as usize % 8]
        };
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated scripted;
        fake_fade_out s10 OVERRIDE_00311E88 f_00311e88__generated scripted;
        fake_flags_test s01 OVERRIDE_001446A0 f_001446a0__generated |c| {
            (scripted(c) % 3 != 0) as u32
        };
        fake_field0 s01 OVERRIDE_001500D8 f_001500d8__generated scripted;
        fake_field2 s01 OVERRIDE_001500F8 f_001500f8__generated maybe_none;
        fake_field4 s01 OVERRIDE_00150118 f_00150118__generated scripted;
        fake_field6 s01 OVERRIDE_00150138 f_00150138__generated scripted;
        fake_field8 s01 OVERRIDE_00150158 f_00150158__generated maybe_none;
        fake_field_a s01 OVERRIDE_00150178 f_00150178__generated scripted;
        fake_trick_anim s01 OVERRIDE_00150198 f_00150198__generated maybe_none;
        fake_trick_anim2 s01 OVERRIDE_001502C8 f_001502c8__generated maybe_none;
        fake_trick_value s01 OVERRIDE_001503F8 f_001503f8__generated scripted;
        fake_add_trick s00 OVERRIDE_00119708 f_00119708__generated |c| {
            let w = scripted(c);
            c.f[0] = normal(w.rotate_left(7));
            w
        };
        fake_complete_trick s00 OVERRIDE_001197D8 f_001197d8__generated |c| {
            let w = scripted(c);
            c.f[0] = normal(w.rotate_left(11));
            w
        };
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated scripted;
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated scripted;
        fake_grab_sound s08 OVERRIDE_0029A530 f_0029a530__generated scripted;
    }

    /// A scrambled machine at `entry`, the fakes armed with a script of random words, the stack
    /// window zeroed (the old body reads stack words it never wrote), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_unwinding(typed, entry, seeds, 0, fix)
    }

    /// `run`, with every fixture run `calls` more times, unwinding at each of its first `calls`
    /// calls in turn.
    fn run_unwinding(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        calls: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds * (calls + 1),
            &|c, n| {
                let (seed, unwind_at) = (n / (calls + 1), n % (calls + 1));
                let mut r = fakes::machine(c, seed, 0x5e07_0022 ^ entry as u64, 0);
                if unwind_at > 0 {
                    put32(c, fakes::LOG_UNWIND_AT, unwind_at - 1);
                }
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

    /// Half the seeds: the `_vb$6cRider` words at `words` are live typed words with wrong bytes
    /// behind them (after every raw write), so a raw read of one fails the test.
    fn stale_vbases(c: &mut Cpu, r: &mut Rng, words: &[u32]) {
        if r.next_u32() % 2 == 1 {
            for &w in words {
                adopt_stale::<VbPtr>(c, w);
            }
        }
    }

    fn arg_regs(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    // --- AI_UpdateRaceTimeLimit. ---------------------------------------------------------------

    fn limit_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, MANAGER, 0x24);
        let state = pick(r, &[5, 5, 5, 3, 3, 0, 7]);
        put32(c, MANAGER + AI_STATE, state);
        // Multiples of 60 and not, both sides of 0xd32b and the hard limit 0xd3a4 (54180, a
        // multiple of 60), and negative ticks.
        let timer = pick(
            r,
            &[
                0,
                59,
                60,
                120,
                61,
                54059,
                54060,
                54179,
                54180,
                54181,
                54240,
                7200,
                0xffff_ffc4,
                0xffff_ffff,
            ],
        );
        put32(c, MANAGER + AI_TIMER, timer);
        let countdown = pick(r, &[u32::MAX, u32::MAX, u32::MAX, 0, 1, 2, 5, 100]);
        put32(c, MANAGER + AI_COUNTDOWN, countdown);
        // The game has at most two players (`players` is two words).
        let count = pick(r, &[0, 1, 2, 2, 1]);
        put32(c, MANAGER + AI_RIDER_COUNT, count);
        for k in 0..2u32 {
            let actor = ACTORS + 0x40 * k;
            let rider = RIDERS + 0x1000 * k;
            put32(c, MANAGER + AI_RIDERS + 4 * k, actor);
            put32(c, actor + ACTOR_RIDER, rider);
            fill(c, r, rider, 0x122);
            let time = fpick(r, &[-1.0, 0.0, -0.0, 12.5, 1.0e6, -1.0e-3]);
            put32(c, rider + RIDER_FINISH_TIME, time);
        }
        // The world chain, the session state the waiting state compares with, the replay state
        // (idle, recording 1..9, other), the game comm flags and the race flags.
        put32(c, GAME_GP.wrapping_sub(GP_WORLD), WORLD);
        fill(c, r, WORLD, 0x40);
        put32(c, WORLD + WORLD_SESSION, SESSION);
        fill(c, r, SESSION, 0x90);
        put32(c, SESSION + SESSION_STATE, pick(r, &[3, 3, 3, 4, 5]));
        put32(c, SESSION + SESSION_REPLAY, REPLAY);
        put32(c, REPLAY, pick(r, &[0, 0, 0, 1, 5, 9, 10, 11]));
        put32(c, GAME_GP.wrapping_sub(GP_GAME_COMM), COMM);
        fill(c, r, COMM, 0x40);
        put32(c, COMM + 0x8c, pick(r, &[0, 0, 0, 1]));
        put32(c, COMM + 0x48, pick(r, &[0, 0, 0, 1]));
        put32(c, RACE_ACTIVE, pick(r, &[0, 1, 1, 1, 1]));
        let mode = pick(r, &[0, 4, 0, 4, 1, 2]);
        c.bus.write8(RACE_MODE, mode as u8);
        if seed % 2 == 1 {
            adopt_replay(c, REPLAY);
        }
        stale_vbases(c, r, &[ACTORS + ACTOR_RIDER, ACTORS + 0x40 + ACTOR_RIDER]);
        arg_regs(c, &[MANAGER]);
    }

    // Branches: the race flag off; the sync checksum (tick a multiple of 60 or not, negative);
    // state 5, state 3 with the session in state 3 or not, other states; the race modes 0/4 or
    // not; the running countdown (0, 1, 2.., ticking to zero: riders forced to finish, replay
    // stopped, countdown -1); no countdown (-1): the first-finisher countdown (before 0xd32b,
    // with finished and unfinished riders, comm flags set or clear, left time under and over 2
    // minutes), the hard limit with everyone finished or not (forced finish, stop); no riders;
    // the replay busy (1..9) or idle (0, 10+) for the sync check, tick a multiple of 60 or not.
    #[test]
    fn ai_update_race_time_limit_boundary() {
        run(
            a_ai_update_race_time_limit,
            0x0012_bb20,
            SEEDS_LIMIT,
            &|c, r, seed| limit_fixture(c, r, seed),
        );
    }

    // --- RiderSpinSub_UpdateTrick. -------------------------------------------------------------

    fn trick_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SELF, 0x30);
        fill(c, r, RIDER, 0x2d2);
        let state = pick(r, &[0, 0, 1, 2, 2, 3, 3, 4, 4, 5, 5, 5, 6]);
        put32(c, SELF + SPIN_STATE, state);
        let cur = pick(r, &[u32::MAX, u32::MAX, 0, 1, 5]);
        put32(c, SELF + SPIN_TRICK, cur);
        put32(c, SELF + SPIN_RIDER, RIDER);
        let level = pick(r, &[0, 3, 4, 5, 6, u32::MAX]);
        put32(c, RIDER + RIDER_UBER_LEVEL, level);
        let scale = fpick(r, &[0.0, -0.0, 0.5, 2.0]);
        put32(c, RIDER + RIDER_HOLD_SCALE, scale);
        put32(c, RIDER + RIDER_HOLD_FLAGS, r.next_u32());
        put32(c, RIDER + RIDER_ANIM, CTRL);
        put32(c, RIDER + RIDER_METRIX, METRIX);
        // The sequences the layers' stores land in.
        fill(c, r, SEQS, 0x200);
        // The `.lit4` fade times.
        for off in [
            LIT_FADE_DONE,
            LIT_FADE_HELD,
            LIT_FADE_RELEASED,
            LIT_FADE_CHAIN,
        ] {
            let w = fpick(r, &[0.1, 0.25, 0.5, 1.0, 2.0]);
            put32(c, GAME_GP.wrapping_sub(off), w);
        }
        let trick = pick(r, &[u32::MAX, 0, 1, 5, 7]);
        let held = pick(r, &[0, 1, 1, 2]);
        stale_vbases(c, r, &[SELF + SPIN_RIDER]);
        arg_regs(c, &[SELF, trick, held]);
    }

    // Branches (random scripted answers over 1200 seeds): states 0..6; state 0 with a new
    // trick (other trick playing: kind 0x12 or not), the same trick (flag 0 set or not) and no
    // trick (stopping the layer or already stopped); state 1 at the hold point or not (the
    // held animation or the "none" answer); state 2 with another trick, the same trick held
    // (zero scale, uber flag clear or set, uber animation or "none") and not held; state 3 at
    // the hold point (kind 0x13 or not, with the hold animation or "none"), or released with
    // flag 1, 3 or 2 (kind 0x13 or not) or none; state 4 released (kind 0x13 or not) or still
    // held; state 5 with layer 2 ending (entry 2, or flag 3), kind 0x14 chaining (trick -1,
    // not held, "none" answer: reset); the result for entries 0x11..0x15. Every fixture also
    // unwinds at each of its calls in turn (a path makes at most 14).
    #[test]
    fn rider_spin_sub_update_trick_boundary() {
        run_unwinding(
            a_rider_spin_sub_update_trick,
            0x0013_52a8,
            SEEDS_TRICK,
            14,
            &|c, r, _| trick_fixture(c, r),
        );
    }
}
