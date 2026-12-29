//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-12`): `AI_Update`, the AI manager's per-frame update, and
//! `RiderWipeoutSub_UpdatePhase2`, the second phase of the wipeout sub-state.
//!
//! The AI manager and the rider records stay in guest RAM where the register-level code still
//! reads them, through the named offsets below; the records' and the wipeout sub-state's
//! `_vb$6cRider` words go through `vbase` (read once per call), the view manager's cameras
//! through `view_camera`; the wipeout sub-state is the typed
//! `WipeoutControl` (its animation set the handler's `WipeoutMotion`); the riders' named fields
//! go through the typed `Rider` (`read_rider`). Everything
//! the two bodies call (the stage functions of every rider, the model sub-systems, the focus
//! and danger managers, the camera, the animation controller, the audio system, the wipeout
//! sub-state's helpers, the rider's vtable slots) is still register-level: `gcall`/`gvcall` by
//! address, so the call logs match the old bodies'.
//!
//! `AI_Update` collects the riders to update into a Rust array (the old body used the first
//! 0x20 bytes of its frame) and the rider models into a second one, then runs every stage over
//! them in the old order; the stages that take a model get `model + field`.
//!
//! The speed of the wipeout is the VU0 length (`vsqrt`) in lane arithmetic on `VuF32`; the rest
//! of the float code goes through `FpuF32` in the old operation order. The float arguments the
//! old body leaves in `f12`/`f13` for its callees are set where it set them (the camera shake
//! amount in `f12` and 0.0 in `f13`, half the animation speed for the rider's vtable slot 0x90,
//! the length of the bounce velocity for slot 0x88) and are left alone otherwise.
//! `RiderWipeoutSub_UpdateAnimSpeed` answers its rate in `f0`, which is read after the call.
//!
//! Layer queries (`IsLayerAnimFinished`, `GetLayerAnimEntry`) are compared as the 64-bit `v0`
//! the old body tests.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the collect and pass loops,
//! stack frames and saved registers (the 0x90- and 0x40-byte frames, the `f20`/`f21` saves), the
//! stale argument registers the old bodies leave behind for callees that do not read them
//! (`a1`..`a3` of the stage functions, `a2`/`a3` of the camera shake), the FPU condition bit and
//! leftovers (`f0`..`f5`), and `v0`.
//!
//! Uncertain: the collect buffer holds at most 16 riders (the old frame's 8); a manager with
//! more than 8 would have overrun the old body's own frame.

use crate::abi::arg;
use crate::ai::{RiderList, list_count, list_get};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{
    WIPEOUT_MOTION, read_wipeout_control, read_wipeout_motion, with_wipeout_control,
};
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::view_man::view_camera;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. --------------------------------------------------

/// `AI_UpdateRaceTimeLimit(ai)`, `AI_UpdateRaceState(ai)`, `AI_UpdateRiderRelations(ai)`.
const AI_UPDATE_RACE_TIME_LIMIT: u32 = 0x0012_bb20;
const AI_UPDATE_RACE_STATE: u32 = 0x0011_3c20;
const AI_UPDATE_RIDER_RELATIONS: u32 = 0x0010_f560;
/// `Rider_UpdateFocusBox(rider)`, `Rider_RefreshPose(rider)`.
const RIDER_UPDATE_FOCUS_BOX: u32 = 0x0012_0e30;
const RIDER_REFRESH_POSE: u32 = 0x0012_0ed8;
/// The stages every rider goes through, in order: `Rider_BeginFrame`, `_ProcessControlInput`,
/// `_UpdateImpacts`, `_UpdateSlewedParams`, `_UpdateMainState`, `_UpdateAnimation`,
/// `_UpdatePose`, `_PostUpdateMainState`, `_UpdateModel`, `_UpdateProgress`, `_UpdateSurfaceFX`,
/// `_UpdateHeadingAndAudio`.
const RIDER_STAGES: [u32; 12] = [
    0x0012_0f20,
    0x0012_1068,
    0x0012_10b0,
    0x0012_11f8,
    0x0012_16e0,
    0x0012_1700,
    0x0012_1728,
    0x0012_1750,
    0x0012_17f8,
    0x0012_1818,
    0x0012_18d0,
    0x0012_1950,
];
/// The model sub-systems, in order: (field of the model, update function of the sub-system).
const MODEL_STAGES: [(u32, u32); 11] = [
    (0x3b0, 0x002d_d0b8),
    (0x470, 0x002d_abc8),
    (0x520, 0x002e_8938),
    (0x610, 0x002e_66b8),
    (0x9c0, 0x002e_add0),
    (0xad0, 0x002e_f6d0),
    (0xaf0, 0x002d_4c08),
    (0xb00, 0x002e_39d8),
    (0xb40, 0x002d_f920),
    (0xc70, 0x002f_1150),
    (0xd20, 0x002f_6518),
];
/// `Rider_UpdateAttachedFX(rider)`, the last pass.
const RIDER_UPDATE_ATTACHED_FX: u32 = 0x0012_0e88;
/// `FocusMan_Update(focusman)`, `DangerMan_Update(dangerman)`.
const FOCUS_MAN_UPDATE: u32 = 0x0010_1b60;
const DANGER_MAN_UPDATE: u32 = 0x0010_13a8;

/// `Camera_AddShake(camera, 4, amount in f12, 0.0 in f13)`.
const CAMERA_ADD_SHAKE: u32 = 0x0015_e360;
/// `RiderWipeoutSub_UpdateAnimSpeed(self)` (answers `f0`), `_StartGetUp(self)`,
/// `_PlayEndAnimA(self)`, `_SwitchToAnimSetA(self)`, `_SwitchToAnimSetB(self)`.
const WIPEOUT_UPDATE_ANIM_SPEED: u32 = 0x0012_e528;
const WIPEOUT_START_GET_UP: u32 = 0x0012_e010;
const WIPEOUT_PLAY_END_ANIM_A: u32 = 0x0012_df48;
const WIPEOUT_SWITCH_TO_ANIM_SET_A: u32 = 0x0012_dd98;
const WIPEOUT_SWITCH_TO_ANIM_SET_B: u32 = 0x0012_dcb0;
/// `AnimController_IsLayerAnimFinished(model, layer)`, `AnimController_GetLayerAnimEntry(model,
/// layer)`.
const ANIM_LAYER_FINISHED: u32 = 0x0031_2ae8;
const ANIM_LAYER_ENTRY: u32 = 0x0031_1ae8;
/// `Rider_CheckResetPath(rider, 0, 3)`, `Rider_AddWipeoutRecoveryBoost(rider, fast)`.
const RIDER_CHECK_RESET_PATH: u32 = 0x0011_6120;
const RIDER_ADD_WIPEOUT_RECOVERY_BOOST: u32 = 0x0010_f280;
/// `SSXAudioSystem_GetInstance()`, `PlayGrunt(audio, rider, 1, 0)`, `StopWipeoutLoop(audio,
/// rider)`, `StopWipeoutLoop2(audio, rider)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_PLAY_GRUNT: u32 = 0x0029_f660;
const AUDIO_STOP_WIPEOUT_LOOP: u32 = 0x0029_6e20;
const AUDIO_STOP_WIPEOUT_LOOP2: u32 = 0x0029_7438;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x848`: the world (its `+0x84` is the game section: `+0x34` the mission object, `+0x84`
/// the camera array); `gp - 0x6a0`: the debug flags (bit 0: refresh the poses only).
const G_WORLD: i32 = -0x848;
const G_FLAGS: i32 = -0x6a0;
/// The float constants `RiderWipeoutSub_UpdatePhase2` loads from the `.lit4` pool, as offsets
/// from `gp`: the shake scale, the speed under which an AI rider gets up, the two speed limits
/// (the second for the animation 0x1c) and the speed under which a fast AI rider gets up.
const LIT_SHAKE_SCALE: i32 = -0x77c0;
const LIT_AI_GET_UP: i32 = -0x77bc;
const LIT_LIMIT: i32 = -0x77b8;
const LIT_LIMIT_1C: i32 = -0x77b4;
const LIT_FAST_GET_UP: i32 = -0x77b0;

/// The AI manager is the typed `Ai`: the frame counter (`tick`), "has computers"
/// (`computers_active`), the player, computer and other (`actors`) records, the mission record
/// (`mission_rider`), their counts, "has others" (`computer_actors_active`), the focus manager
/// and the danger manager.
#[cfg(test)]
const AI_HAVE_COMPUTERS: u32 = 0x14;
#[cfg(test)]
const AI_PLAYERS: u32 = 0x40;
#[cfg(test)]
const AI_NUM_PLAYERS: u32 = 0x7c;
#[cfg(test)]
const AI_NUM_COMPUTERS: u32 = 0x80;
#[cfg(test)]
const AI_NUM_OTHERS: u32 = 0x84;
#[cfg(test)]
const AI_NUM_MISSIONS: u32 = 0x88;
#[cfg(test)]
const AI_HAVE_OTHERS: u32 = 0x8c;
/// A rider controller record's `_vb$6cRider` word (`+0x18`, read with `vbase`).
const REC_RIDER: u32 = 0x18;
/// The world's (app's) game module (`+0x84`: the typed `GameModule`, whose `playback_man` is the
/// mission object and `view_man` the view manager, `cGameViewMan`).
const WORLD_SECTION: u32 = 0x84;
#[cfg(test)]
const SECTION_MISSION: u32 = 0x34;
#[cfg(test)]
const SECTION_CAMERAS: u32 = 0x84;
const MISSION_BUSY: u32 = 0x70;

/// The wipeout sub-state's `_vb$6cRider` word (`+0x80`, read with `vbase`).
const UP2_RIDER: u32 = 0x80;
/// The rider's vtable (`+0x6c0`: slot 0x88 bounce, slot 0x90 animation speed).
const R_VTABLE: u32 = 0x6c0;
const SLOT_BOUNCE: u32 = 0x88 / 8;
const SLOT_ANIM_SPEED: u32 = 0x90 / 8;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const HUNDRED: FpuF32 = FpuF32(0x42c8_0000);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// A float of the `.lit4` pool at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(gp_word(c, off))
}

/// A word at `gp + off`.
fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

/// A call whose answer the old body tests as the full 64-bit `v0`.
fn gcall64(c: &mut Cpu, f: u32, a: &[u32]) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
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
fn vlength(a: V4) -> FpuF32 {
    FpuF32(VuF32::sqrt(vdot(a, a)).0)
}

/// `rec ? rec->rider : 0` (the controller's `_vb$6cRider` word).
fn rider_of(c: &mut Cpu, rec: u32) -> u32 {
    if rec == 0 {
        0
    } else {
        vbase(c, rec + REC_RIDER)
    }
}

// --- AI_Update. --------------------------------------------------------------------------------

/// `void AI_Update(AI* ai)` (0x128af0): the per-frame AI update. Updates the race time limit,
/// the race state and the rider relations; collects the riders to update (in a mission with a
/// live mission object, the first player and the mission rider, with the focus box updated;
/// otherwise all players, computers and others); then either only refreshes their poses (debug
/// flag bit 0) or runs every rider stage and every model sub-system for all of them, stage by
/// stage; then updates the focus and danger managers and counts the frame.
pub fn ai_update(c: &mut Cpu, ai: u32) -> R<()> {
    gcall(c, AI_UPDATE_RACE_TIME_LIMIT, [ai])?;
    gcall(c, AI_UPDATE_RACE_STATE, [ai])?;
    gcall(c, AI_UPDATE_RIDER_RELATIONS, [ai])?;

    let mut riders = [0u32; 16];
    let mut n = 0usize;
    let num_players = list_count(c, ai, RiderList::Players);
    if list_count(c, ai, RiderList::Missions) > 0 && num_players > 0 {
        // A mission: the first player, and the mission rider unless the mission object is
        // live (then only the player is updated and the mission rider gets the focus box).
        let world = gp_word(c, G_WORLD);
        let section = rd32(c, world + WORLD_SECTION);
        let mission = c.read_object::<GameModule, _>(section, |g| g.playback_man);
        let solo = mission != 0 && rd32(c, mission + MISSION_BUSY) == 0;
        let rec = list_get(c, ai, RiderList::Players, 0);
        let player = rider_of(c, rec);
        let rec = list_get(c, ai, RiderList::Missions, 0);
        let mission_rider = rider_of(c, rec);
        riders[0] = player;
        if solo {
            n = 1;
            gcall(c, RIDER_UPDATE_FOCUS_BOX, [mission_rider])?;
        } else {
            riders[1] = mission_rider;
            n = 2;
            gcall(c, RIDER_UPDATE_FOCUS_BOX, [player])?;
        }
    } else {
        let mut collect = |c: &mut Cpu, list: RiderList, count: i32| {
            for i in 0..count.max(0) as u32 {
                let rec = list_get(c, ai, list, i);
                if n < riders.len() {
                    riders[n] = rider_of(c, rec);
                    n += 1;
                }
            }
        };
        collect(c, RiderList::Players, num_players);
        if c.read_object::<Ai, _>(ai, |a| a.computers_active) != 0 {
            let count = list_count(c, ai, RiderList::Computers);
            collect(c, RiderList::Computers, count);
        }
        if c.read_object::<Ai, _>(ai, |a| a.computer_actors_active) != 0 {
            let count = list_count(c, ai, RiderList::Actors);
            collect(c, RiderList::Actors, count);
        }
    }
    let riders = &riders[..n];

    if gp_word(c, G_FLAGS) & 1 != 0 {
        for &rider in riders {
            gcall(c, RIDER_REFRESH_POSE, [rider])?;
        }
    } else {
        let mut models = [0u32; 16];
        for (i, &rider) in riders.iter().enumerate() {
            models[i] = read_rider(c, rider, |r| r.rider_handler);
        }
        let models = &models[..n];
        for f in RIDER_STAGES {
            for &rider in riders {
                gcall(c, f, [rider])?;
            }
        }
        for (field, f) in MODEL_STAGES {
            for &model in models {
                gcall(c, f, [model.wrapping_add(field)])?;
            }
        }
        for &rider in riders {
            gcall(c, RIDER_UPDATE_ATTACHED_FX, [rider])?;
        }
    }

    let focus = c.read_object::<Ai, _>(ai, |a| a.focus_man);
    gcall(c, FOCUS_MAN_UPDATE, [focus])?;
    let danger = c.read_object::<Ai, _>(ai, |a| a.danger_man);
    gcall(c, DANGER_MAN_UPDATE, [danger])?;
    let a = c.object::<Ai>(ai);
    a.tick = a.tick.wrapping_add(1);
    Ok(())
}

// --- RiderWipeoutSub_UpdatePhase2. -------------------------------------------------------------

/// The wipeout sub-state's state word.
fn set_state(c: &mut Cpu, this: u32, state: u32) {
    with_wipeout_control(c, this, |w| w.rider_state = state as i32);
}

/// The recover paths' tail: stop the two wipeout sound loops.
fn stop_loops(c: &mut Cpu, rider: u32) -> R<()> {
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, AUDIO_STOP_WIPEOUT_LOOP, [audio, rider])?;
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, AUDIO_STOP_WIPEOUT_LOOP2, [audio, rider])?;
    Ok(())
}

/// The layer-2 animation entry of the rider's animation controller (a 64-bit answer).
fn layer_entry(c: &mut Cpu, rider: u32) -> R<u64> {
    let anim = read_rider(c, rider, |r| r.rider_anim);
    gcall64(c, ANIM_LAYER_ENTRY, &[anim, 2])
}

/// Whether layer 2 of the rider's animation controller is finished.
fn layer_finished(c: &mut Cpu, rider: u32) -> R<bool> {
    let anim = read_rider(c, rider, |r| r.rider_anim);
    Ok(gcall64(c, ANIM_LAYER_FINISHED, &[anim, 2])? != 0)
}

/// The decision part of `RiderWipeoutSub_UpdatePhase2`. `Ok(true)`: continue with the sound-loop
/// tail; `Ok(false)`: done.
fn update_phase2_decide(c: &mut Cpu, this: u32, rider: u32, speed: FpuF32) -> R<bool> {
    // An AI rider slower than the limit gets up.
    if read_rider(c, rider, |r| r.use_root_pose_override) == 1 {
        let limit = lit(c, LIT_AI_GET_UP);
        if speed.lt(limit) {
            gcall(c, WIPEOUT_START_GET_UP, [this])?;
            set_state(c, this, 4);
            return Ok(true);
        }
    }

    // Wait for layer 2 (the animations 0x1d and 0x19 go on at once).
    let finished = layer_finished(c, rider)?;
    if !finished && layer_entry(c, rider)? != 0x1d && layer_entry(c, rider)? != 0x19 {
        return Ok(false);
    }

    // The speed limit (the second one for the animation 0x1c).
    let mut limit = lit(c, LIT_LIMIT);
    if layer_entry(c, rider)? == 0x1c {
        limit = lit(c, LIT_LIMIT_1C);
    }
    let progress = read_wipeout_control(c, this, |w| FpuF32::from_f32(w.recover_percent));

    // Fast: the get-up progress is complete, or the ground timer is not negative.
    let (ground, is_ai) = read_rider(c, rider, |r| {
        (FpuF32::from_f32(r.finish_time), r.use_root_pose_override)
    });
    let mut fast = FpuF32::ONE.le(progress);
    if !fast {
        fast = FpuF32::ZERO.le(ground);
    }
    let human = is_ai != 1;

    // Recover: a human slower than the limit, or fast.
    if (human && speed.lt(limit)) || fast {
        let (surface, is_ai) = read_rider(c, rider, |r| (r.surface_type, r.use_root_pose_override));
        if surface == 0x12 || is_ai == 1 {
            // On surface 0x12 or as an AI: reset (fast) or get up (slow).
            if fast {
                gcall(c, RIDER_CHECK_RESET_PATH, [rider, 0, 3])?;
                gcall(c, RIDER_ADD_WIPEOUT_RECOVERY_BOOST, [rider, 1])?;
                return Ok(true);
            }
            let get_up = lit(c, LIT_FAST_GET_UP);
            if speed.lt(get_up) {
                gcall(c, WIPEOUT_START_GET_UP, [this])?;
                set_state(c, this, 4);
            }
            return Ok(true);
        }
        // A human: the boost (a grunt for the animation 0x1c), the end animation, state 3.
        gcall(c, RIDER_ADD_WIPEOUT_RECOVERY_BOOST, [rider, fast as u32])?;
        if layer_entry(c, rider)? == 0x1c {
            let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
            gcall(c, AUDIO_PLAY_GRUNT, [audio, rider, 1, 0])?;
        }
        gcall(c, WIPEOUT_PLAY_END_ANIM_A, [this])?;
        set_state(c, this, 3);
        return Ok(true);
    }

    // Anim set 1 switches to set B (state 1); otherwise a finished layer goes to set A.
    let handler = read_rider(c, rider, |r| r.rider_handler);
    let set = read_wipeout_motion(c, handler + WIPEOUT_MOTION, |m| m.wipeout_motion_state) as u32;
    if set == 1 {
        gcall(c, WIPEOUT_SWITCH_TO_ANIM_SET_B, [this])?;
        set_state(c, this, set);
        return Ok(true);
    }
    if layer_finished(c, rider)? {
        gcall(c, WIPEOUT_SWITCH_TO_ANIM_SET_A, [this])?;
    }
    Ok(false)
}

/// `void RiderWipeoutSub_UpdatePhase2(RiderWipeoutSub* self)` (0x12d160): the second wipeout
/// phase. Shake the rider's camera by his speed (0..1 of 100 km/h), update the animation speed
/// (half of it to the rider), and serve a bounce request. An AI rider slower than the limit gets
/// up (state 4). Once the layer-2 animation is done (or is 0x1d / 0x19): a rider who is fast
/// enough to recover (progress >= 1 or on the ground long enough), or a human slower than the
/// limit, recovers: on surface 0x12 or as an AI, a fast one resets onto the path with a boost
/// and a slow one gets up (state 4); a human otherwise gets a boost (a grunt for the animation
/// 0x1c) and the end animation (state 3). Else anim set 1 switches to set B (state 1), and a
/// finished layer to set A. The recover paths stop the two wipeout sound loops.
pub fn rider_wipeout_sub_update_phase2(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + UP2_RIDER);
    let (velocity, camera) = read_rider(c, rider, |r| (lanes(r.velocity), r.view_index as u32));
    let speed = vlength(velocity);
    if (camera as i32) >= 0 {
        // t = clamp(speed * k / 100, 0, 1)
        let scale = lit(c, LIT_SHAKE_SCALE);
        let v = speed * scale;
        let mut t = FpuF32::ZERO;
        if FpuF32::ZERO.le(v) {
            t = FpuF32::ONE;
            if v.le(HUNDRED) {
                t = v.div(HUNDRED);
            }
        }
        c.f[12] = t.0;
        if read_rider(c, rider, |r| r.is_local) != 0 {
            // world->game->view_man->PlayerCamera[rider->camera]->AddShake(4, t, 0)
            let world = gp_word(c, G_WORLD);
            let section = rd32(c, world + WORLD_SECTION);
            let view_man = c.read_object::<GameModule, _>(section, |g| g.view_man);
            let cam = view_camera(c, view_man, camera);
            c.f[13] = 0;
            gcall(c, CAMERA_ADD_SHAKE, [cam, 4])?;
        }
    }

    // rider->SetAnimSpeed(UpdateAnimSpeed() / 2) (vtable slot 0x90)
    gcall(c, WIPEOUT_UPDATE_ANIM_SPEED, [this])?;
    let rate = FpuF32(c.f[0]);
    c.f[12] = (rate * HALF).0;
    gvcall(c, rider, R_VTABLE, SLOT_ANIM_SPEED, &[rider])?;

    if read_wipeout_control(c, this, |w| w.is_new_impact) != 0 {
        // rider->Bounce(|bounce velocity|) (vtable slot 0x88)
        with_wipeout_control(c, this, |w| w.is_new_impact = 0);
        let length = vlength(lanes(read_wipeout_control(c, this, |w| w.latest_impact)));
        c.f[12] = length.0;
        gvcall(c, rider, R_VTABLE, SLOT_BOUNCE, &[rider])?;
        return Ok(());
    }
    if update_phase2_decide(c, this, rider, speed)? {
        stop_loops(c, rider)?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a
/// callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// A function with calls and no result.
macro_rules! void_adapter {
    ($name:ident, $f:ident, $($i:expr),*) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, $(arg(c, $i)),*);
            done_void(c, ra, r);
        }
    };
}

void_adapter!(a_ai_update, ai_update, 0);
void_adapter!(
    a_rider_wipeout_sub_update_phase2,
    rider_wipeout_sub_update_phase2,
    0
);

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0012_8af0, a_ai_update, "AI_Update"),
    (
        0x0012_d160,
        a_rider_wipeout_sub_update_phase2,
        "RiderWipeoutSub_UpdatePhase2",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// The wipeout sub-state: the state (`+0`), the bounce request (`+0x54`) and its velocity
    /// (`+0x60`), the get-up progress (`+0x70`), the rider (`+0x80`); the handler's animation set.
    const UP2_BOUNCE: u32 = 0x54;
    const UP2_BOUNCE_VEL: u32 = 0x60;
    const UP2_PROGRESS: u32 = 0x70;
    const HANDLER_ANIM_SET: u32 = 0x30;

    const SEEDS: u32 = 300;
    /// The rider's fields the fixtures fill: a model (the handler, `+0x77c`), the "is AI" flag
    /// (`use_root_pose_override`), the velocity, the surface, the ground timer (`finish_time`), the
    /// animation controller, the camera index (`view_index`) and the shake flag (`is_local`).
    const RIDER_MODEL: u32 = 0x77c;
    const R_IS_AI: u32 = 0x150;
    const R_VEL: u32 = 0x1e0;
    const R_SURFACE: u32 = 0x438;
    const R_GROUND_TIME: u32 = 0x470;
    const R_HANDLER: u32 = 0x77c;
    const R_ANIM: u32 = 0x784;
    const R_CAMERA: u32 = 0x870;
    const R_SHAKE: u32 = 0x87c;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6120;
    const MAGIC: u32 = 0x5e07_0012;
    /// The answer scripts of the layer queries and their call counters, and the float
    /// `UpdateAnimSpeed` answers in `f0`.
    const ENT_N: u32 = DATA + 0x10f00;
    const FIN_N: u32 = DATA + 0x10f04;
    const SPEED_K: u32 = DATA + 0x10f08;
    const ENT_SCRIPT: u32 = DATA + 0x10f20;
    const FIN_SCRIPT: u32 = DATA + 0x10f40;
    /// Fixture data: the AI manager, its records and riders, the world, the sub-state, the
    /// rider's vtable, handler and cameras.
    const AI: u32 = DATA + 0x10000;
    const RECS: u32 = DATA + 0x11000;
    const RIDERS: u32 = DATA + 0x14000;
    const WORLD: u32 = DATA + 0x30000;
    const SECTION: u32 = DATA + 0x30100;
    const MISSION: u32 = DATA + 0x30200;
    const SELF: u32 = DATA + 0x31000;
    const RIDER: u32 = DATA + 0x32000;
    const VT: u32 = DATA + 0x33000;
    const HANDLER: u32 = DATA + 0x33100;
    const CAMERAS: u32 = DATA + 0x33200;
    const MODEL: u32 = DATA + 0x33300;
    /// A guest function with an override slot, used as the vtable method.
    const VMETH: u32 = 0x0011_d660;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The next word of the 8-entry script at `script`, counted at `counter`.
    fn nth(c: &mut Cpu, counter: u32, script: u32) -> u32 {
        let n = c.bus.read32(counter);
        c.bus.write32(counter, n + 1);
        c.bus.read32(script + 4 * (n % 8))
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_race_limit s00 OVERRIDE_0012BB20 f_0012bb20__generated |_| 0;
        fake_race_state s00 OVERRIDE_00113C20 f_00113c20__generated |_| 0;
        fake_relations s00 OVERRIDE_0010F560 f_0010f560__generated |_| 0;
        fake_focus_box s00 OVERRIDE_00120E30 f_00120e30__generated |_| 0;
        fake_refresh s00 OVERRIDE_00120ED8 f_00120ed8__generated |_| 0;
        fake_begin_frame s00 OVERRIDE_00120F20 f_00120f20__generated |_| 0;
        fake_control_input s00 OVERRIDE_00121068 f_00121068__generated |_| 0;
        fake_impacts s00 OVERRIDE_001210B0 f_001210b0__generated |_| 0;
        fake_slewed s00 OVERRIDE_001211F8 f_001211f8__generated |_| 0;
        fake_main_state s00 OVERRIDE_001216E0 f_001216e0__generated |_| 0;
        fake_animation s00 OVERRIDE_00121700 f_00121700__generated |_| 0;
        fake_pose s00 OVERRIDE_00121728 f_00121728__generated |_| 0;
        fake_post_main s00 OVERRIDE_00121750 f_00121750__generated |_| 0;
        fake_update_model s00 OVERRIDE_001217F8 f_001217f8__generated |_| 0;
        fake_progress s00 OVERRIDE_00121818 f_00121818__generated |_| 0;
        fake_surface_fx s00 OVERRIDE_001218D0 f_001218d0__generated |_| 0;
        fake_heading_audio s00 OVERRIDE_00121950 f_00121950__generated |_| 0;
        fake_attached_fx s00 OVERRIDE_00120E88 f_00120e88__generated |_| 0;
        fake_focus_man s00 OVERRIDE_00101B60 f_00101b60__generated |_| 0;
        fake_danger_man s00 OVERRIDE_001013A8 f_001013a8__generated |_| 0;
        fake_m_002dd0b8 s09 OVERRIDE_002DD0B8 f_002dd0b8__generated |_| 0;
        fake_m_002dabc8 s09 OVERRIDE_002DABC8 f_002dabc8__generated |_| 0;
        fake_m_002e8938 s09 OVERRIDE_002E8938 f_002e8938__generated |_| 0;
        fake_m_002e66b8 s09 OVERRIDE_002E66B8 f_002e66b8__generated |_| 0;
        fake_m_002eadd0 s09 OVERRIDE_002EADD0 f_002eadd0__generated |_| 0;
        fake_m_002ef6d0 s09 OVERRIDE_002EF6D0 f_002ef6d0__generated |_| 0;
        fake_m_002d4c08 s09 OVERRIDE_002D4C08 f_002d4c08__generated |_| 0;
        fake_m_002e39d8 s09 OVERRIDE_002E39D8 f_002e39d8__generated |_| 0;
        fake_m_002df920 s09 OVERRIDE_002DF920 f_002df920__generated |_| 0;
        fake_m_002f1150 s09 OVERRIDE_002F1150 f_002f1150__generated |_| 0;
        fake_m_002f6518 s09 OVERRIDE_002F6518 f_002f6518__generated |_| 0;
        fake_anim_speed s00 OVERRIDE_0012E528 f_0012e528__generated |c| {
            c.f[0] = c.bus.read32(SPEED_K);
            0
        };
        fake_add_shake s01 OVERRIDE_0015E360 f_0015e360__generated |_| 0;
        fake_get_up s00 OVERRIDE_0012E010 f_0012e010__generated |_| 0;
        fake_finished s10 OVERRIDE_00312AE8 f_00312ae8__generated |c| nth(c, FIN_N, FIN_SCRIPT);
        fake_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| nth(c, ENT_N, ENT_SCRIPT);
        fake_check_reset s00 OVERRIDE_00116120 f_00116120__generated |_| 0;
        fake_boost s00 OVERRIDE_0010F280 f_0010f280__generated |_| 0;
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated |_| 0x0080_1230;
        fake_grunt s08 OVERRIDE_0029F660 f_0029f660__generated |_| 0;
        fake_end_anim_a s00 OVERRIDE_0012DF48 f_0012df48__generated |_| 0;
        fake_anim_set_b s00 OVERRIDE_0012DCB0 f_0012dcb0__generated |_| 0;
        fake_anim_set_a s00 OVERRIDE_0012DD98 f_0012dd98__generated |_| 0;
        fake_stop_loop s08 OVERRIDE_00296E20 f_00296e20__generated |_| 0;
        fake_stop_loop2 s08 OVERRIDE_00297438 f_00297438__generated |_| 0;
        fake_vmeth s00 OVERRIDE_0011D660 f_0011d660__generated |_| 0;
    }

    /// A scrambled machine at `entry` (the dispatcher-shaped twins need `pc`), the fakes armed,
    /// the stack window zeroed (the old body reads stack words it never wrote), the scripts
    /// reset, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0012 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, ENT_N, 0);
                put32(c, FIN_N, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: the mission path (a live mission object: the first player only and the focus
    // box of the mission rider; a busy or missing one: the player and the mission rider, focus
    // box of the player), the mission count or the player count not positive (the general
    // path); null records, records without a rider, riders; computers and others on and off
    // (counts zero, negative, positive); the pose-only debug flag or the full update. A callee
    // that unwinds is not reached (the gated fakes always return).
    #[test]
    fn ai_update_boundary() {
        run(
            ssx3_ee::s00::f_00128af0__generated,
            a_ai_update,
            0x0012_8af0,
            &|c, r, seed| {
                fill(c, r, AI, 0x30);
                let mut recs = Vec::new();
                for i in 0..15u32 {
                    let slot = AI + AI_PLAYERS + 4 * i;
                    let rec = RECS + 0x20 * i;
                    let rider = RIDERS + 0x1000 * i;
                    match r.next_u32() % 6 {
                        0 => put32(c, slot, 0),
                        1 => {
                            put32(c, slot, rec);
                            put32(c, rec + REC_RIDER, 0);
                            recs.push(rec);
                        }
                        _ => {
                            put32(c, slot, rec);
                            put32(c, rec + REC_RIDER, rider);
                            recs.push(rec);
                            let model = r.next_u32();
                            put32(c, rider + RIDER_MODEL, model);
                        }
                    }
                }
                let count = |r: &mut Rng, max: u32| match r.next_u32() % 5 {
                    0 => 0,
                    1 => (-1i32 - (r.next_u32() % 3) as i32) as u32,
                    _ => 1 + r.next_u32() % max,
                };
                let players = count(r, 2);
                let computers = count(r, 3);
                let others = count(r, 3);
                put32(c, AI + AI_NUM_PLAYERS, players);
                put32(c, AI + AI_NUM_COMPUTERS, computers);
                put32(c, AI + AI_NUM_OTHERS, others);
                let flag = |r: &mut Rng| {
                    if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    }
                };
                let have_computers = flag(r);
                let have_others = flag(r);
                put32(c, AI + AI_HAVE_COMPUTERS, have_computers);
                put32(c, AI + AI_HAVE_OTHERS, have_others);
                let missions = match seed % 4 {
                    0 | 1 => 0,
                    2 => 1 + r.next_u32() % 2,
                    _ => (-1i32) as u32,
                };
                put32(c, AI + AI_NUM_MISSIONS, missions);
                put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
                put32(c, WORLD + WORLD_SECTION, SECTION);
                let mission = if r.next_u32() % 4 == 0 { 0 } else { MISSION };
                put32(c, SECTION + SECTION_MISSION, mission);
                let busy = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                };
                put32(c, MISSION + MISSION_BUSY, busy);
                let flags = (r.next_u32() & !1) | (seed / 4 % 3 == 0) as u32;
                put32(c, GAME_GP.wrapping_sub(0x6a0), flags);
                c.g[A0][0] = sx(AI);
                // Half the seeds: the records' `_vb$6cRider` words are live typed words with
                // wrong bytes behind them, so a raw read fails the test.
                if r.next_u32() % 2 == 1 {
                    for rec in recs {
                        adopt_stale::<VbPtr>(c, rec + REC_RIDER);
                    }
                }
            },
        );
    }

    // Branches: the camera index negative or not; the speed under 0 (negative scale), within
    // and over 100 after the scale; the shake flag off or on; the bounce request; an AI rider
    // under the get-up speed; the layer finished, the animation 0x1d, 0x19, 0x1c or other; fast
    // by the progress or by the ground timer, or slow; human or AI; surface 0x12 or not; anim
    // set 1 or not (switch to B, or to A once the layer finished). The recover tails (the two
    // loop stops) follow from those. Not reached: a callee that unwinds.
    #[test]
    fn rider_wipeout_sub_update_phase2_boundary() {
        run(
            ssx3_ee::s00::f_0012d160__generated,
            a_rider_wipeout_sub_update_phase2,
            0x0012_d160,
            &|c, r, seed| {
                fill(c, r, SELF, 0x40);
                fill(c, r, RIDER, 0x400);
                let bounce = (r.next_u32() % 5 == 0) as u32;
                put32(c, SELF + UP2_BOUNCE, bounce);
                let progress = fpick(r, &[0.0, 0.5, 1.0, 2.0, -1.0]);
                put32(c, SELF + UP2_PROGRESS, progress);
                put32(c, SELF + UP2_RIDER, RIDER);
                fill(c, r, SELF + UP2_BOUNCE_VEL, 4);
                // The velocity: a speed along x (zero, slow, around the limits, fast), now and
                // then a random vector.
                let speed = if seed % 11 == 0 {
                    r.f32(3000.0)
                } else {
                    fpick(r, &[0.0, 10.0, 100.0, 500.0, 1000.0, 2000.0, 4000.0])
                };
                put32(c, RIDER + R_VEL, speed);
                for i in 1..4 {
                    put32(c, RIDER + R_VEL + 4 * i, 0);
                }
                let ai = pick(r, &[0, 1, 1, 2]);
                put32(c, RIDER + R_IS_AI, ai);
                let surface = if r.next_u32() % 3 == 0 { 0x12 } else { 3 };
                put32(c, RIDER + R_SURFACE, surface);
                let ground = fpick(r, &[-1.0, 0.0, 1.0]);
                put32(c, RIDER + R_GROUND_TIME, ground);
                put32(c, RIDER + R_VTABLE, VT);
                for slot in [0x88u32, 0x90] {
                    let delta = (r.next_u32() as i16 as i32 & !3) as u16;
                    c.bus.write16(VT + slot, delta);
                    put32(c, VT + slot + 4, VMETH);
                }
                put32(c, RIDER + R_HANDLER, HANDLER);
                let set = r.next_u32() % 2;
                put32(c, HANDLER + HANDLER_ANIM_SET, set);
                put32(c, RIDER + R_ANIM, MODEL);
                let camera = if r.next_u32() % 4 == 0 {
                    u32::MAX
                } else {
                    r.next_u32() % 4
                };
                put32(c, RIDER + R_CAMERA, camera);
                let shake = r.next_u32() % 2;
                put32(c, RIDER + R_SHAKE, shake);
                put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
                put32(c, WORLD + WORLD_SECTION, SECTION);
                put32(c, SECTION + SECTION_CAMERAS, CAMERAS);
                for i in 0..5 {
                    let cam = DATA + 0x34000 + 0x100 * i;
                    put32(c, CAMERAS + 4 * i, cam);
                }
                // The constants: the shake scale (negative now and then), the limits.
                let scale = if seed % 7 == 0 { -0.036f32 } else { 0.036f32 };
                put32(c, GAME_GP.wrapping_sub(0x77c0), scale.to_bits());
                put32(
                    c,
                    GAME_GP.wrapping_sub(0x77bc),
                    27.77777862548828f32.to_bits(),
                );
                put32(
                    c,
                    GAME_GP.wrapping_sub(0x77b8),
                    694.4444580078125f32.to_bits(),
                );
                put32(
                    c,
                    GAME_GP.wrapping_sub(0x77b4),
                    1666.666748046875f32.to_bits(),
                );
                put32(
                    c,
                    GAME_GP.wrapping_sub(0x77b0),
                    277.77777099609375f32.to_bits(),
                );
                // `UpdateAnimSpeed` answers this in `f0`; the layer queries answer from scripts.
                let k = fpick(r, &[0.5, 1.0, 2.0, 0.0, -1.0]);
                put32(c, SPEED_K, k);
                for i in 0..8 {
                    let e = pick(r, &[0x1d, 0x19, 0x1c, 0x1b, 0x7, 0x1c]);
                    put32(c, ENT_SCRIPT + 4 * i, e);
                    let f = pick(r, &[0, 0, 1]);
                    put32(c, FIN_SCRIPT + 4 * i, f);
                }
                c.g[A0][0] = sx(SELF);
                // Half the seeds: the `_vb$6cRider` word is a live typed word with wrong bytes
                // behind it, so a raw read fails the test.
                if r.next_u32() % 2 == 1 {
                    adopt_stale::<VbPtr>(c, SELF + UP2_RIDER);
                }
            },
        );
    }
}
