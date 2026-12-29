//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-10`): the wipeout sub-state's tumble start, recovery and animation speed
//! (`RiderWipeoutSub_UpdatePhase0`, `_UpdateRecover`, `_UpdateAnimSpeed`), the bump sub-state's
//! input (`RiderBumpSub_HandleInput`), the spin sub-state's reverse (`RiderSpinSub_TryReverse`)
//! and the replay-frame writers `AI_SaveState` and `RiderGateSub_SaveState`.
//!
//! The wipeout and spin sub-states and the owner's wipeout motion are the typed handler parts
//! (`WipeoutControl`, `SpinControl`, `WipeoutMotion`: `read_*`/`with_*`); the parts handed to
//! register-level callees are lent or peeked (`lend_whole`, `peek_at`). The animation controller and
//! the pose arrays stay in guest RAM where the register-level code still reads them, through the
//! named offsets below; the rider's own fields go through the typed `Rider`
//! (`read_rider`/`with_rider`). Everything
//! the old bodies call (the animation controller, the rider helpers, the audio system, the
//! wipeout state, the replay stream and its objects) is still register-level: `gcall`/`gvcall`
//! by address, so the call logs match the old bodies'.
//!
//! The VU0 macro code (the length of a vector, the dot product of two, the pose differences,
//! scales and the quaternion product of the tumble start) is plain lane arithmetic on `VuF32`
//! in the old operation order (`vdot`, `vcross`, `vqmul` as in the other typed units); the FPU
//! parts go through `FpuF32`. The tumble start lends its angular velocity as guest memory
//! (`scratch::lend`, one quadword) because `RiderWipeoutState_SetVelocity` reads it through a
//! pointer; the root override is `_EnableRootPoseOverride`'s value core (the
//! velocities and the second node's pose by value). The sub-states' rider words are their
//! virtual-base pointers (`vbase`), read once per call.
//!
//! The float arguments the old bodies leave in `f12`/`f13` for their callees are set where the
//! old bodies set them and are left alone otherwise (`UpdateRecover` leaves the length of the
//! impact vector in `f12` for the audio instance call, then 0.0, then `1 - progress` doubled);
//! `UpdateAnimSpeed` answers its clamped rate in `f0`.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (all restored by
//! the old bodies), the stale argument registers the old bodies leave behind for callees that
//! do not read them (the callee address in `a2` and the object in `a3` of the replay objects'
//! `Save`, `a1`..`a3` of the animation queries, `a1` of the rider vtable slot 0x90), the
//! scratch copies of the VU0 results the old bodies bounce through their stack, the FPU
//! condition bit and the FPU leftovers (`f0`..`f5`, `f20`, `f21`).
//!
//! Uncertain: whether the rider vtable slot 0x88 (called with `f12` = impact length) reads its
//! `a1` (the old body leaves the rider there; it is passed on).

use crate::abi::{arg, set_ret};
use crate::ai::{RiderList, list_count, list_get};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use crate::wipeoutmotion::enable_root_pose_override_value;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{BoneRecord, skel_bone};
use ssx3_game_base::anim::{read_anim, read_sequence, with_sequence};
use ssx3_game_base::race::rider_handler::{
    GROUND_MOTION, RAILSLIDE_CONTROL, RIDER_HANDLER_STATE, WIPEOUT_MOTION, read_spin_control,
    read_wipeout_control, read_wipeout_motion, with_spin_control, with_wipeout_control,
};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `AnimController_PlayAnim(ctrl, anim, flags)` (blend in `f12`), `GetLayerProgress(ctrl, layer)`
/// (answers `f0`), `IsLayerAnimFinished(ctrl, layer)`, `GetLayerSequence(ctrl, layer)` and
/// `GetLayerAnimEntry(ctrl, layer)` (a 64-bit answer).
const ANIM_PLAY_ANIM: u32 = 0x0031_28e8;
const ANIM_LAYER_FINISHED: u32 = 0x0031_2ae8;
const ANIM_LAYER_ENTRY: u32 = 0x0031_1ae8;
/// `Rider_SetSubState(rider, state)`, `Rider_SetMainState(rider, state)`,
/// `Rider_GetMainState(rider)`.
const RIDER_SET_SUB_STATE: u32 = 0x0011_fec8;
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
/// `SSXAudioSystem_GetInstance()`, `PlayLandingSound(audio, rider)` (`f12` = 0.0),
/// `StartWipeoutLoop(audio, sub)`, `StartWipeoutLoop2(audio, sub)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_PLAY_LANDING_SOUND: u32 = 0x0029_48d0;
const AUDIO_START_WIPEOUT_LOOP: u32 = 0x0029_6868;
const AUDIO_START_WIPEOUT_LOOP2: u32 = 0x0029_6e80;
const WIPEOUT_STATE_SET_VELOCITY: u32 = 0x0013_6de0;
#[cfg(test)]
const WIPEOUT_STATE_ROOT_OVERRIDE: u32 = 0x0013_6d40;
/// The bump sub-state's callees: `Rider_TryEnterFinishLine(rider)`,
/// `Rider_CheckResetPath(rider, pressed, 0)`, `Rider_TryStartRailslide(rider)`,
/// `Rider_HandleBoostInput(rider, a, b)`, the slew targets (`f12`, and `f13` for slews 3 and 4)
/// and `Rider_ResetGrindOrientation(rider)`.
const RIDER_TRY_ENTER_FINISH_LINE: u32 = 0x0011_6378;
const RIDER_CHECK_RESET_PATH: u32 = 0x0011_6120;
const RIDER_TRY_START_RAILSLIDE: u32 = 0x0010_6848;
const RIDER_SET_SLEW0_TARGET: u32 = 0x0011_3e80;
const RIDER_SET_SLEW5_TARGET: u32 = 0x0011_3f38;
const RIDER_SET_SLEW3_AND4_TARGETS: u32 = 0x0011_3f88;
const RIDER_RESET_GRIND_ORIENTATION: u32 = 0x0011_5640;
/// `Rider_TryAirReverse(rider)`.
const RIDER_CAN_REVERSE_SPIN: u32 = 0x0011_4db8;

// --- Guest data. -------------------------------------------------------------------------------

/// The rider's typed fields go through `read_rider`/`with_rider`; the vtable (`+0x6c0`, called
/// through `gvcall`) and the velocity's address (`+0x1e0`, handed to a callee) stay raw offsets.
/// The owner (`rider_handler`) is not a rider: its words stay raw below.
const RIDER_VTABLE: u32 = 0x6c0;
const RIDER_VELOCITY: u32 = 0x1e0;
/// The owner's wipeout motion part (`owner + WIPEOUT_MOTION`, typed `WipeoutMotion`): its state
/// word is the computer flag the recovery tests (zero: a human rider) and the mode the tumble
/// start tests for 1; the part is also the state passed to the state callees. Its angular
/// velocity (`+0x30`) is what the animation speed reads as the owner's velocity.
/// The model's pose array pointer; a pose is 0x20 bytes: the position quad, the rotation quad.
#[cfg(test)]
const MODEL_POSES: u32 = ssx3_game_animation::animmodel::MODEL_BONES;
/// The wipeout sub-state is the typed `WipeoutControl` part (mode `rider_state`, the recorded poses
/// `rider_prev_pose`/`board_prev_pose`, `prev_frame_percent`, `is_new_impact`, `latest_impact`,
/// `recover_percent`); the rider (`+0x80`) is its virtual-base pointer (`vbase`).
const WIPEOUT_RIDER: u32 = 0x80;
/// The animation layer the wipeout plays on and its special animation entries.
const LAYER: u32 = 2;
const ENTRY_ROOT_OVERRIDE: u64 = 0x17;
const ENTRY_LOOP_A: u64 = 0x1d;
const ENTRY_LOOP_B: u64 = 0x19;
/// The bump sub-state: the rider (`+0`, its virtual-base pointer); the pad: the buttons (`+0`).
const BUMP_RIDER: u32 = 0x0;
const PAD_BUTTONS: u32 = 0x0;
/// The spin sub-state is the typed `SpinControl` part; its rider (`+0x58`) is its virtual-base
/// pointer (`vbase`).
const SPIN_RIDER: u32 = 0x58;
/// The reverse-spin animation.
const SPIN_REVERSE_ANIM: u32 = 0x120;
/// The AI manager is the typed `Ai`: the player list (`players`), the list at `+0x48`
/// (`computers`, the old "mission" list) and the actor list (`actors`). An actor holds its rider
/// (`+0x18`, the ground motion's virtual-base pointer), the rider the replay object (`+0x77c`), whose vtable is at `+0xde8` (slot 2 is
/// `Save`).
#[cfg(test)]
const AI_PLAYERS: u32 = 0x40;
#[cfg(test)]
const AI_MISSION: u32 = 0x48;
#[cfg(test)]
const AI_ACTORS: u32 = 0x5c;
#[cfg(test)]
const AI_NUM_PLAYERS: u32 = 0x7c;
#[cfg(test)]
const AI_NUM_MISSION: u32 = 0x80;
#[cfg(test)]
const AI_NUM_ACTORS: u32 = 0x84;
const ACTOR_RIDER: u32 = 0x18;
const REPLAY_VTABLE: u32 = 0xde8;
/// Slot 1 of the stream's vtable is `Write(stream, src, size)`, slot 2 of a replay object's
/// `Save(frame)`.
const STREAM_WRITE_SLOT: u32 = 1;
const REPLAY_SAVE_SLOT: u32 = 2;
/// The rider vtable slots (`+0x88`, `+0x90`) of the wipeout recovery.
const RIDER_SLOT_IMPACT: u32 = 0x88 / 8;
const RIDER_SLOT_PROGRESS: u32 = 0x90 / 8;
/// The `.lit4` constants (`gp - off`).
const LIT_PI: u32 = 0x733c;
const LIT_INV_TWO_PI: u32 = 0x7338;
const LIT_TWO_PI: u32 = 0x7334;
const LIT_ANIM_INV_TWO_PI: u32 = 0x77a4;
const LIT_RECORD_LIMIT: u32 = 0x77c4;
const LIT_BUMP_AXIS5: u32 = 0x77a0;
const LIT_BUMP_AXIS0: u32 = 0x779c;
const LIT_BUMP_SLEW1_RATE: u32 = 0x7798;

const MINUS_ONE: u32 = 0xbf80_0000;
const NO_ARGS: [u32; 0] = [];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant or global float at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A call that answers the full `v0` (the old bodies compare some answers as 64-bit values).
fn gcall64(c: &mut Cpu, f: u32, a: &[u32]) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

/// A quadword store (`sq` / `sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// `a - b`, lane by lane (`vsub`).
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `a * s`, every lane times the scalar (`vmulx` with `vf3.x = s`).
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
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

/// The conjugate `(-x, -y, -z, w)` as the old body builds it (`neg.s` flips the sign bit).
fn conjugate(q: V4) -> V4 {
    let neg = |v: VuF32| VuF32(v.0 ^ 0x8000_0000);
    [neg(q[0]), neg(q[1]), neg(q[2]), q[3]]
}

/// Bone `bone` of the model's skeleton; a pointer in no live block or a bone past the block
/// halts.
fn pose_of(c: &mut Cpu, model: u32, bone: u32) -> BoneRecord {
    match skel_bone(c, model, bone) {
        Some(r) => r,
        None => {
            (c.hooks.fatal)(
                c,
                0x0012_cd20,
                "RiderWipeoutSub_UpdatePhase0: skeleton array missing or bone past its block",
            );
            [0; 8]
        }
    }
}

fn quad_of(w: &[u32]) -> V4 {
    [VuF32(w[0]), VuF32(w[1]), VuF32(w[2]), VuF32(w[3])]
}

/// The owner's wipeout motion state word (`owner + 0x30`).
fn wipeout_motion_state(c: &mut Cpu, owner: u32) -> u32 {
    read_wipeout_motion(c, owner + WIPEOUT_MOTION, |m| m.wipeout_motion_state) as u32
}

// --- RiderWipeoutSub_UpdatePhase0. -------------------------------------------------------------

/// The linear and angular velocity of a tracked node since the recorded pose: the position
/// change scaled by the animation's scale and `inv_dt`, and the rotation change (the quaternion
/// difference times the conjugate of the current rotation, xyz only) scaled by `two_inv`.
fn pose_velocity(
    pose: &BoneRecord,
    rec_pos: V4,
    rec_rot: V4,
    k: FpuF32,
    inv_dt: FpuF32,
    two_inv: FpuF32,
) -> (V4, V4) {
    let cur_pos = quad_of(&pose[0..4]);
    let dpos = vsub(cur_pos, rec_pos);
    let vel = vscale(vscale(dpos, VuF32(k.0)), VuF32(inv_dt.0));
    let cur_rot = quad_of(&pose[4..8]);
    let dq = vsub(cur_rot, rec_rot);
    let q = vqmul(dq, conjugate(cur_rot));
    let ang = vscale([q[0], q[1], q[2], VuF32::ZERO], VuF32(two_inv.0));
    (vel, ang)
}

/// `void RiderWipeoutSub_UpdatePhase0(RiderWipeoutSub* self)` (0x12cd20): the tumble start.
/// While the layer-2 animation plays, record its phase and the two tracked root-node poses
/// (until phase 0.95). When it is done, turn the pose change since the record into a linear
/// and angular velocity for the wipeout state (and, for animation entry 0x17, a root-pose
/// override from the second node), then select the tumble animation: mode 1 if the state is in
/// mode 1, else mode 2 and start the wipeout audio loop (entry 0x1d/0x19 or the other one).
pub fn rider_wipeout_sub_update_phase0(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + WIPEOUT_RIDER);
    let (model, node1, node2, anim) = read_rider(c, rider, |x| {
        (
            x.anim_model,
            x.bone_hips as u32,
            x.bone_board_child as u32,
            x.rider_anim,
        )
    });
    ssx3_game_animation::rideranimbase::call_anim_controller_get_layer_progress(c, anim, LAYER)?;
    let phase = FpuF32(c.f[0]);
    let anim = read_rider(c, rider, |x| x.rider_anim);
    if gcall64(c, ANIM_LAYER_FINISHED, &[anim, LAYER])? == 0 {
        // Still playing: record the phase and the poses until the record limit.
        let limit = lit(c, LIT_RECORD_LIMIT);
        if phase.lt(limit) {
            with_wipeout_control(c, this, |w| w.prev_frame_percent = phase.to_f32());
            let pose1 = pose_of(c, model, node1);
            let pose2 = pose_of(c, model, node2);
            let quad = |p: &[u32]| floats(quad_of(p));
            with_wipeout_control(c, this, |w| {
                w.rider_prev_pose = [quad(&pose1[0..4]), quad(&pose1[4..8])];
                w.board_prev_pose = [quad(&pose2[0..4]), quad(&pose2[4..8])];
            });
        }
        return Ok(());
    }
    // Done: the velocities since the record.
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let seq = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, LAYER)?;
    let (seq_speed, seq_scale) = read_sequence(c, seq, |s| {
        (
            FpuF32::from_f32(s.sub_anims[0].total_time),
            FpuF32::from_f32(s.time_scale),
        )
    });
    let rec_phase = FpuF32::from_f32(read_wipeout_control(c, this, |w| w.prev_frame_percent));
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let k = FpuF32::from_f32(read_anim(c, anim, |a| a.frame_rate_factor));
    let inv_dt = seq_scale.div((phase - rec_phase) * seq_speed);
    let two_inv = inv_dt + inv_dt;
    let pose1 = pose_of(c, model, node1);
    let [rec_pos, rec_rot] = read_wipeout_control(c, this, |w| w.rider_prev_pose.map(lanes));
    // The first node's linear velocity is not used (the state takes the rider's velocity); its
    // angular velocity goes to the state by address (lent guest memory).
    let (_, ang) = pose_velocity(&pose1, rec_pos, rec_rot, k, inv_dt, two_inv);
    let owner = read_rider(c, rider, |x| x.rider_handler);
    let state = owner.wrapping_add(WIPEOUT_MOTION);
    ssx3_game_base::scratch::lend(c, 0x10, |c, at| {
        wrq(c, at, ang);
        c.lend_whole(&[state], |c| {
            gcall(
                c,
                WIPEOUT_STATE_SET_VELOCITY,
                [state, rider.wrapping_add(RIDER_VELOCITY), at],
            )
        })
    })?;
    let anim = read_rider(c, rider, |x| x.rider_anim);
    if gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER])? == ENTRY_ROOT_OVERRIDE {
        // The second node drives the root pose.
        let anim = read_rider(c, rider, |x| x.rider_anim);
        let k = FpuF32::from_f32(read_anim(c, anim, |a| a.frame_rate_factor));
        let pose2 = pose_of(c, model, node2);
        let [rec_pos, rec_rot] = read_wipeout_control(c, this, |w| w.board_prev_pose.map(lanes));
        let (vel, ang) = pose_velocity(&pose2, rec_pos, rec_rot, k, inv_dt, two_inv);
        let owner = read_rider(c, rider, |x| x.rider_handler);
        // The wipeout state's root override, from the second node's pose by value.
        let state = owner.wrapping_add(WIPEOUT_MOTION);
        let (pos, rot) = (quad_of(&pose2[0..4]), quad_of(&pose2[4..8]));
        enable_root_pose_override_value(c, state, vel, ang, pos, rot);
    }
    // Select the tumble animation: mode 1 when the state is in mode 1, else mode 2 and the audio
    // loop for the entry.
    let owner = read_rider(c, rider, |x| x.rider_handler);
    if wipeout_motion_state(c, owner) == 1 {
        with_wipeout_control(c, this, |w| w.rider_state = 1);
        c.lend_whole(&[this], |c| {
            crate::ai_3::call_rider_wipeout_sub_select_tumble_anim(c, this)
        })?;
        return Ok(());
    }
    with_wipeout_control(c, this, |w| w.rider_state = 2);
    c.lend_whole(&[this], |c| {
        crate::ai_3::call_rider_wipeout_sub_select_tumble_anim(c, this)
    })?;
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let entry = gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER])?;
    if entry != ENTRY_LOOP_A {
        let anim = read_rider(c, rider, |x| x.rider_anim);
        let entry = gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER])?;
        if entry != ENTRY_LOOP_B {
            let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
            c.lend_whole(&[this], |c| {
                gcall(c, AUDIO_START_WIPEOUT_LOOP2, [audio, this])
            })?;
            return Ok(());
        }
    }
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    c.lend_whole(&[this], |c| {
        gcall(c, AUDIO_START_WIPEOUT_LOOP, [audio, this])
    })?;
    Ok(())
}

// --- RiderWipeoutSub_UpdateRecover. ------------------------------------------------------------

/// `void RiderWipeoutSub_UpdateRecover(RiderWipeoutSub* self)` (0x12d848): the recovery phase.
/// On the first update (`+0x54` set) clear the flag, pass the length of the impact vector to the
/// rider's vtable slot 0x88 (in `f12`), then play the landing sound (`f12` = 0.0). A human rider
/// feeds `2 * (1 - progress of layer 2)` to vtable slot 0x90. When layer 2 has finished: a
/// human rider plays animation 5 and goes to sub-state 0 / main state 0; otherwise the trick is
/// interrupted (`+0x320 != +0x324`), animation 0x11f plays and the rider goes to sub-state 5 /
/// main state 1.
pub fn rider_wipeout_sub_update_recover(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + WIPEOUT_RIDER);
    if read_wipeout_control(c, this, |w| w.is_new_impact) != 0 {
        with_wipeout_control(c, this, |w| w.is_new_impact = 0);
        let impact = lanes(read_wipeout_control(c, this, |w| w.latest_impact));
        c.f[12] = vlength(impact).0;
        gvcall(c, rider, RIDER_VTABLE, RIDER_SLOT_IMPACT, &[rider])?;
        let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
        c.f[12] = 0;
        gcall(c, AUDIO_PLAY_LANDING_SOUND, [audio, rider])?;
    }
    // A human rider: feed the recovery progress to slot 0x90.
    let owner = read_rider(c, rider, |x| x.rider_handler);
    if wipeout_motion_state(c, owner) == 0 {
        let anim = read_rider(c, rider, |x| x.rider_anim);
        ssx3_game_animation::rideranimbase::call_anim_controller_get_layer_progress(
            c, anim, LAYER,
        )?;
        let left = FpuF32::ONE - FpuF32(c.f[0]);
        c.f[12] = (left + left).0;
        gvcall(c, rider, RIDER_VTABLE, RIDER_SLOT_PROGRESS, &[])?;
    }
    // Layer 2 finished: leave the wipeout.
    let anim = read_rider(c, rider, |x| x.rider_anim);
    if gcall64(c, ANIM_LAYER_FINISHED, &[anim, LAYER])? == 0 {
        return Ok(());
    }
    let owner = read_rider(c, rider, |x| x.rider_handler);
    if wipeout_motion_state(c, owner) == 0 {
        let anim = read_rider(c, rider, |x| x.rider_anim);
        c.f[12] = MINUS_ONE;
        gcall(c, ANIM_PLAY_ANIM, [anim, 5, 0])?;
        crate::rider_main_state::call_rider_set_sub_state(c, rider, 0)?;
        crate::rider_main_state::call_rider_set_main_state(c, rider, 0)?;
    } else {
        let (trick_b, trick_a, metrix) = read_rider(c, rider, |x| {
            (x.is_goofy_stance as u32, x.is_riding_fakie as u32, x.metrix)
        });
        let changed = (trick_a ^ trick_b != 0) as u32;
        crate::ridermetrix_4::call_interrupt_trick(c, metrix, changed, 0)?;
        let anim = read_rider(c, rider, |x| x.rider_anim);
        c.f[12] = MINUS_ONE;
        gcall(c, ANIM_PLAY_ANIM, [anim, 0x11f, 0])?;
        crate::rider_main_state::call_rider_set_sub_state(c, rider, 5)?;
        crate::rider_main_state::call_rider_set_main_state(c, rider, 1)?;
    }
    Ok(())
}

// --- RiderWipeoutSub_UpdateAnimSpeed. ----------------------------------------------------------

/// `float RiderWipeoutSub_UpdateAnimSpeed(RiderWipeoutSub* self)` (0x12e528): scale the tumble
/// animation (layer 2) with the rider's speed: `|velocity| * sequence speed / (2 pi)` clamped
/// to [0.5, 2] (a NaN gives 0.5). Animation entries 0x1d and 0x19 play at 1; after the tumble
/// timer reaches 1, or while the rider is not behind the start (progress >= 0), the scale is
/// at least 2; otherwise the clamped value. Answers the clamped value.
pub fn rider_wipeout_sub_update_anim_speed(c: &mut Cpu, this: u32) -> R<FpuF32> {
    let rider = vbase(c, this + WIPEOUT_RIDER);
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let owner = read_rider(c, rider, |x| x.rider_handler);
    let seq = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, LAYER)?;
    let seq_speed = FpuF32::from_f32(read_sequence(c, seq, |s| s.sub_anims[0].total_time));
    let velocity = lanes(read_wipeout_motion(c, owner + WIPEOUT_MOTION, |m| {
        m.rider_ang_velocity
    }));
    let speed = fp(vlength(velocity));
    let inv_two_pi = lit(c, LIT_ANIM_INV_TWO_PI);
    let half = FpuF32::from_f32(0.5);
    let two = FpuF32::from_f32(2.0);
    let rate = speed * seq_speed * inv_two_pi;
    let clamped = if half.le(rate) { rate.min(two) } else { half };

    // The animation playing on the layer decides the scale.
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let mut fixed = gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER])? == ENTRY_LOOP_A;
    if !fixed {
        let anim = read_rider(c, rider, |x| x.rider_anim);
        fixed = gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER])? == ENTRY_LOOP_B;
    }
    if fixed {
        let anim = read_rider(c, rider, |x| x.rider_anim);
        let seq = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, LAYER)?;
        with_sequence(c, seq, |s| s.time_scale = 1.0);
    } else {
        let timer = FpuF32::from_f32(read_wipeout_control(c, this, |w| w.recover_percent));
        let mut at_least_two = FpuF32::ONE.le(timer);
        if !at_least_two {
            let progress = FpuF32::from_f32(read_rider(c, rider, |x| x.finish_time));
            at_least_two = FpuF32::ZERO.le(progress);
        }
        let anim = read_rider(c, rider, |x| x.rider_anim);
        let seq = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, LAYER)?;
        let scale = if at_least_two {
            clamped.max(two)
        } else {
            clamped
        };
        with_sequence(c, seq, |s| s.time_scale = scale.to_f32());
    }
    Ok(clamped)
}

// --- RiderBumpSub_HandleInput. -----------------------------------------------------------------

/// `void RiderBumpSub_HandleInput(RiderBumpSub* this, Pad* pad)` (0x12e778): the input of a
/// rider recovering from a bump, once per tick. Crossing the finish line, a path reset (pad bit
/// 12) or a rail start end the function. Airborne (main state 1): no boost, slew 0 to 0.
/// Otherwise boost input (bits 14/13); in main state 4 slew 5 follows the axis in bits 21..26,
/// else slew 0 follows the axis in bits 15..20, negated when the rider moves backwards
/// (velocity . facing < 0). Slews 3/4 to 0, slew 1 to 0 at its rate. When the layer-2
/// animation has finished: main state 4 plays the land animation and enters sub-state 7;
/// otherwise the grind orientation is reset and sub-state 4 (airborne) or 0 follows.
pub fn rider_bump_sub_handle_input(c: &mut Cpu, this: u32, pad: u32) -> R<()> {
    let rider = vbase(c, this + BUMP_RIDER);
    if gcall64(c, RIDER_TRY_ENTER_FINISH_LINE, &[rider])? != 0 {
        return Ok(());
    }
    let buttons = rd32(c, pad + PAD_BUTTONS);
    let reset = (buttons as i32 >> 12) as u32 & 1;
    if gcall64(c, RIDER_CHECK_RESET_PATH, &[rider, reset, 0])? != 0 {
        return Ok(());
    }
    if gcall64(c, RIDER_TRY_START_RAILSLIDE, &[rider])? != 0 {
        return Ok(());
    }
    let state = gcall64(c, RIDER_GET_MAIN_STATE, &[rider])?;
    if state == 1 {
        // Airborne: no boost, no lean.
        crate::rider_13::call_rider_handle_boost_input(c, rider, 0, 0)?;
        c.f[12] = 0;
        gcall(c, RIDER_SET_SLEW0_TARGET, [rider])?;
    } else {
        let buttons = rd32(c, pad + PAD_BUTTONS);
        let boost_b = (buttons as i32 >> 14) as u32 & 1;
        let boost_a = (buttons as i32 >> 13) as u32 & 1;
        crate::rider_13::call_rider_handle_boost_input(c, rider, boost_b, boost_a)?;
        let state = gcall64(c, RIDER_GET_MAIN_STATE, &[rider])?;
        let buttons = rd32(c, pad + PAD_BUTTONS);
        if state == 4 {
            // Slew 5 follows the axis in bits 21..26.
            let scale = lit(c, LIT_BUMP_AXIS5);
            let axis = ((buttons << 5) as i32) >> 26;
            c.f[12] = (FpuF32::from_i32(axis) * scale).0;
            gcall(c, RIDER_SET_SLEW5_TARGET, [rider])?;
        } else {
            // Slew 0 follows the axis in bits 15..20, signed by the direction of travel.
            let axis = ((buttons << 11) as i32) >> 26;
            let (velocity, facing) =
                read_rider(c, rider, |x| (lanes(x.velocity), lanes(x.ground_forward)));
            let dot = fp(vdot(velocity, facing));
            let scale = lit(c, LIT_BUMP_AXIS0);
            let mut lean = FpuF32::from_i32(axis) * scale;
            if dot.lt(FpuF32::ZERO) {
                lean = -lean;
            }
            c.f[12] = lean.0;
            gcall(c, RIDER_SET_SLEW0_TARGET, [rider])?;
        }
    }
    // Slews 3/4 and 1 to zero.
    c.f[12] = 0;
    c.f[13] = 0;
    gcall(c, RIDER_SET_SLEW3_AND4_TARGETS, [rider])?;
    let rate = lit(c, LIT_BUMP_SLEW1_RATE);
    with_rider(c, rider, |x| {
        x.slewed[1].target = 0.0;
        x.slewed[1].rate = rate.to_f32();
    });
    let anim = read_rider(c, rider, |x| x.rider_anim);
    if gcall64(c, ANIM_LAYER_FINISHED, &[anim, LAYER])? == 0 {
        return Ok(());
    }
    // The bump animation has finished: leave the sub-state.
    if gcall64(c, RIDER_GET_MAIN_STATE, &[rider])? == 4 {
        let owner = read_rider(c, rider, |x| x.rider_handler);
        let ctrl = owner.wrapping_add(RAILSLIDE_CONTROL);
        c.lend_whole(&[ctrl], |c| {
            crate::ai_14::call_rider_railslide_sub_play_enter_anim(c, ctrl, 0)
        })?;
        crate::rider_main_state::call_rider_set_sub_state(c, rider, 7)?;
        return Ok(());
    }
    gcall(c, RIDER_RESET_GRIND_ORIENTATION, [rider])?;
    let airborne = gcall64(c, RIDER_GET_MAIN_STATE, &[rider])? == 1;
    gcall(
        c,
        RIDER_SET_SUB_STATE,
        [rider, if airborne { 4 } else { 0 }],
    )?;
    Ok(())
}

// --- RiderSpinSub_TryReverse. ------------------------------------------------------------------

/// `bool RiderSpinSub_TryReverse(RiderSpinSub *self)` (0x135be0): if the rider may reverse
/// (`Rider_TryAirReverse`), turn the spin around: the angle plus pi wrapped back into one turn
/// (`a - 2pi * floor(a / 2pi + 0.5)`), the rate and the three other signed fields negated, and
/// the reverse animation (0x120) played with blend -1. Answers whether it reversed.
pub fn rider_spin_sub_try_reverse(c: &mut Cpu, this: u32) -> R<u32> {
    let rider = vbase(c, this + SPIN_RIDER);
    if gcall64(c, RIDER_CAN_REVERSE_SPIN, &[rider])? == 0 {
        return Ok(0);
    }
    let pi = lit(c, LIT_PI);
    let angle = FpuF32::from_f32(read_spin_control(c, this, |s| s.trick_spin));
    let inv_two_pi = lit(c, LIT_INV_TWO_PI);
    let half = FpuF32::from_f32(0.5);
    let turned = angle + pi;
    let turns = turned * inv_two_pi + half;
    let mut whole = FpuF32::from_i32(turns.to_i32());
    if turns.lt(whole) {
        whole = whole - FpuF32::ONE;
    }
    let two_pi = lit(c, LIT_TWO_PI);
    let (rate, f2c, f18, f10) = read_spin_control(c, this, |s| {
        (
            -FpuF32::from_f32(s.trick_flip),
            -FpuF32::from_f32(s.air_adj_flip),
            -FpuF32::from_f32(s.cur_flip),
            -FpuF32::from_f32(s.des_flip),
        )
    });
    let wrapped = turned - whole * two_pi;
    with_spin_control(c, this, |s| {
        s.trick_flip = rate.to_f32();
        s.air_adj_flip = f2c.to_f32();
        s.trick_spin = wrapped.to_f32();
        s.cur_flip = f18.to_f32();
        s.des_flip = f10.to_f32();
    });
    c.f[12] = MINUS_ONE;
    let anim = read_rider(c, rider, |x| x.rider_anim);
    gcall(c, ANIM_PLAY_ANIM, [anim, SPIN_REVERSE_ANIM, 0])?;
    Ok(1)
}

// --- AI_SaveState and RiderGateSub_SaveState. --------------------------------------------------

/// Let every object of one of the AI's lists save its replay state into the frame: for each
/// actor, `actor->rider->replay->Save(frame)` (vtable slot 2). Entered with a positive count; the
/// count is read again after every call.
fn save_list(c: &mut Cpu, this: u32, frame: u32, list: RiderList) -> R<()> {
    let mut i = 0i32;
    loop {
        let actor = list_get(c, this, list, i as u32);
        let rider = vbase(c, actor + ACTOR_RIDER);
        let replay = read_rider(c, rider, |x| x.rider_handler);
        // The replay object is the rider handler: `Save` reads its ground motion and handler
        // state parts.
        let parts = [
            replay.wrapping_add(GROUND_MOTION),
            replay.wrapping_add(RIDER_HANDLER_STATE),
        ];
        c.peek_at(&parts, |c| {
            gvcall(c, replay, REPLAY_VTABLE, REPLAY_SAVE_SLOT, &[frame])
        })?;
        i = i.wrapping_add(1);
        if i >= list_count(c, this, list) {
            return Ok(());
        }
    }
}

/// `void AI_SaveState(AI* self, cReplayFrame* frame)` (0x12b7f0): write the AI block's first
/// 0x28 bytes into the replay frame (its virtual `Write`, which reads the guest block: the typed
/// view is written back first), let every player, mission rider and actor save its replay state,
/// then save the world painter's view state.
pub fn ai_save_state(c: &mut Cpu, this: u32, frame: u32) -> R<()> {
    c.release_object(this);
    gvcall(c, frame, 0, STREAM_WRITE_SLOT, &[this, 0x28])?;
    for list in [RiderList::Players, RiderList::Computers, RiderList::Actors] {
        if list_count(c, this, list) > 0 {
            save_list(c, this, frame, list)?;
        }
    }
    ssx3_game_visualfx::angerfx_2::call_save_view_state(c, frame)?;
    Ok(())
}

/// `void RiderGateSub_SaveState(RiderGateSub* self, StateStream* s)` (0x12c558):
/// `s->Write(self, 0x14)`, the slot-1 call with the stream also riding in `a3`. Answers the
/// callee's `v0`.
pub fn rider_gate_sub_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    // `this` is the gate control part: `Write` reads its 0x14 bytes.
    c.peek_span(this, 0x14, |c| {
        gvcall(c, stream, 0, STREAM_WRITE_SLOT, &[this, 0x14, stream])
    })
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

/// The same with a result in `v0`.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

macro_rules! void_adapter {
    ($name:ident, $f:ident, $($i:expr),*) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, $(arg(c, $i)),*);
            done_void(c, ra, r);
        }
    };
}

macro_rules! value_adapter {
    ($name:ident, $f:ident, $($i:expr),*) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, $(arg(c, $i)),*);
            done(c, ra, r);
        }
    };
}

void_adapter!(
    a_rider_wipeout_sub_update_phase0,
    rider_wipeout_sub_update_phase0,
    0
);
void_adapter!(
    a_rider_wipeout_sub_update_recover,
    rider_wipeout_sub_update_recover,
    0
);
void_adapter!(
    a_rider_bump_sub_handle_input,
    rider_bump_sub_handle_input,
    0,
    1
);
value_adapter!(a_rider_spin_sub_try_reverse, rider_spin_sub_try_reverse, 0);
void_adapter!(a_ai_save_state, ai_save_state, 0, 1);
value_adapter!(a_rider_gate_sub_save_state, rider_gate_sub_save_state, 0, 1);

/// `UpdateAnimSpeed` answers a float: `f0`.
fn a_rider_wipeout_sub_update_anim_speed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    if let Ok(v) = rider_wipeout_sub_update_anim_speed(c, this) {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// RiderWipeoutSub_UpdateAnimSpeed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_wipeout_sub_update_anim_speed(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012e528;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_wipeout_sub_update_anim_speed)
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
        if let Ok(v) = rider_wipeout_sub_update_anim_speed(c, this) {
            c.f[0] = v.0;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderSpinSub_TryReverse called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_spin_sub_try_reverse(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00135be0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_spin_sub_try_reverse)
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
        let r = rider_spin_sub_try_reverse(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_cd20,
        a_rider_wipeout_sub_update_phase0,
        "RiderWipeoutSub_UpdatePhase0",
    ),
    (
        0x0012_d848,
        a_rider_wipeout_sub_update_recover,
        "RiderWipeoutSub_UpdateRecover",
    ),
    (
        0x0012_e528,
        a_rider_wipeout_sub_update_anim_speed,
        "RiderWipeoutSub_UpdateAnimSpeed",
    ),
    (
        0x0012_e778,
        a_rider_bump_sub_handle_input,
        "RiderBumpSub_HandleInput",
    ),
    (
        0x0013_5be0,
        a_rider_spin_sub_try_reverse,
        "RiderSpinSub_TryReverse",
    ),
    (0x0012_b7f0, a_ai_save_state, "AI_SaveState"),
    (
        0x0012_c558,
        a_rider_gate_sub_save_state,
        "RiderGateSub_SaveState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    // The raw layouts the fixtures write (the typed parts' own fields).
    const ANIM_SCALE: u32 = 0x1c;
    const SEQ_SPEED: u32 = 0x10;
    const SEQ_SCALE: u32 = 0x90;
    const OWNER_STATE: u32 = 0x30;
    const OWNER_VELOCITY: u32 = 0x60;
    /// The owner's wipeout motion state's `_vb$6cRider` word (`0x30 + 0x40`).
    const OWNER_STATE_RIDER: u32 = 0x70;
    const WIPEOUT_REC_POS1: u32 = 0x10;
    const WIPEOUT_REC_ROT1: u32 = 0x20;
    const WIPEOUT_REC_POS2: u32 = 0x30;
    const WIPEOUT_REC_ROT2: u32 = 0x40;
    const WIPEOUT_REC_PHASE: u32 = 0x50;
    const WIPEOUT_STARTED: u32 = 0x54;
    const WIPEOUT_IMPACT: u32 = 0x60;
    const WIPEOUT_TIMER: u32 = 0x70;
    const SPIN_F10: u32 = 0x10;
    const SPIN_F18: u32 = 0x18;
    const SPIN_ANGLE: u32 = 0x20;
    const SPIN_RATE: u32 = 0x24;
    const SPIN_F2C: u32 = 0x2c;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    // Rider offsets only the fixtures write.
    const RIDER_OWNER: u32 = 0x77c;
    const RIDER_MODEL: u32 = 0x780;
    const RIDER_ANIM: u32 = 0x784;
    const RIDER_METRIX: u32 = 0x790;
    const RIDER_NODE1: u32 = 0x89c;
    const RIDER_NODE2: u32 = 0x8a4;
    const RIDER_PROGRESS: u32 = 0x470;
    const RIDER_FACING: u32 = 0x3a0;
    const RIDER_TRICK_A: u32 = 0x320;
    const RIDER_TRICK_B: u32 = 0x324;
    const RIDER_REPLAY: u32 = 0x77c;

    const SEEDS: u32 = 300;
    const SEEDS_PHASE0: u32 = 900;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6100;
    const MAGIC: u32 = 0x5e07_0010;
    /// The call counter, the scripts of random words the scripted callees answer from (integer
    /// and float), where the wrappers store `v0`/`f0`, and the records of the quadwords the
    /// wipeout state callees read through their pointers.
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    const FSCRIPT: u32 = DATA + 0x10fa0;
    const RESULT: u32 = DATA + 0x10ff0;
    const RECORD: u32 = DATA + 0x11000;
    /// Fixture data.
    const SELF: u32 = DATA + 0x20000;
    const PAD: u32 = DATA + 0x20400;
    const STREAM: u32 = DATA + 0x20800;
    const VT_STREAM: u32 = DATA + 0x20a00;
    const FRAME: u32 = DATA + 0x20c00;
    const VT_FRAME: u32 = DATA + 0x20e00;
    const RIDER: u32 = DATA + 0x21000;
    const OWNER: u32 = DATA + 0x22000;
    const VT_RIDER: u32 = DATA + 0x22400;
    const ANIM: u32 = DATA + 0x22800;
    const METRIX: u32 = DATA + 0x22a00;
    const SEQS: u32 = DATA + 0x22c00;
    const MODEL: u32 = DATA + 0x23000;
    const POSES: u32 = DATA + 0x23100;
    /// The AI manager's actors, riders (0x1000 apart), replay objects and their vtable.
    const ACTORS: u32 = DATA + 0x24000;
    const AI_RIDERS: u32 = DATA + 0x25000;
    const VT_REPLAY: u32 = DATA + 0x2f000;
    const REPLAYS: u32 = DATA + 0x30000;
    /// A guest function with an override slot, used as the vtable method.
    const VMETH: u32 = 0x0011_d660;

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

    /// A vector of four floats, mostly moderate, sometimes edge cases.
    fn vector(c: &mut Cpu, r: &mut Rng, a: u32) {
        for i in 0..4 {
            let v = if r.next_u32() % 5 == 0 {
                r.edge_f32()
            } else {
                r.f32(3.0)
            };
            put32(c, a + 4 * i, v);
        }
    }

    /// A random multiple of 4 that fits an `i16` (a vtable `this` delta).
    fn delta(r: &mut Rng) -> u16 {
        (r.next_u32() as i16 as i32 & !3) as u16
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

    /// The float of the script slot the last `scripted` call used.
    fn fscripted(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER).wrapping_sub(1);
        c.bus.read32(FSCRIPT + 4 * (n % 16))
    }

    /// Record the quadword the wipeout state's `SetVelocity` reads through `a2`: it only reads
    /// what that points to, so the stack buffer's contents show up in RAM.
    fn record_quads(c: &mut Cpu) {
        let n = c.bus.read32(COUNTER);
        let slot = RECORD + 0x20 * (n % 8);
        let a2 = c.g[A2][0] as u32;
        let q = c.bus.read128(a2);
        c.bus.write128(slot, q);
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
        fake_vmeth s00 OVERRIDE_0011D660 f_0011d660__generated scripted;
        fake_view_state s09 OVERRIDE_002EF248 f_002ef248__generated scripted;
        fake_can_reverse s00 OVERRIDE_00114DB8 f_00114db8__generated |c| scripted(c) % 2;
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated scripted;
        fake_progress s10 OVERRIDE_00312AB0 f_00312ab0__generated |c| {
            let w = scripted(c);
            c.f[0] = fscripted(c);
            w
        };
        fake_finished s10 OVERRIDE_00312AE8 f_00312ae8__generated |c| scripted(c) % 3 / 2;
        fake_sequence s10 OVERRIDE_00311B20 f_00311b20__generated |c| {
            let w = scripted(c);
            SEQS + 0x100 * (w & 1)
        };
        fake_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let w = scripted(c);
            [0x17, 0x1d, 0x19, 0x17, 5, 0x11f, 0, 0x17][(w >> 3) as usize % 8]
        };
        fake_set_velocity s01 OVERRIDE_00136DE0 f_00136de0__generated |c| {
            record_quads(c);
            scripted(c)
        };
        fake_select_tumble s00 OVERRIDE_0012DA88 f_0012da88__generated scripted;
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated scripted;
        fake_loop s08 OVERRIDE_00296868 f_00296868__generated scripted;
        fake_loop2 s08 OVERRIDE_00296E80 f_00296e80__generated scripted;
        fake_landing s07 OVERRIDE_002948D0 f_002948d0__generated scripted;
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated scripted;
        fake_set_main s00 OVERRIDE_0011FE78 f_0011fe78__generated scripted;
        fake_get_main s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            [1, 4, 0, 4, 2, 1][scripted(c) as usize % 6]
        };
        fake_interrupt_trick s00 OVERRIDE_00119E38 f_00119e38__generated scripted;
        fake_enter_finish s00 OVERRIDE_00116378 f_00116378__generated |c| {
            (scripted(c) % 5 == 0) as u32
        };
        fake_reset_path s00 OVERRIDE_00116120 f_00116120__generated |c| {
            (scripted(c) % 5 == 0) as u32
        };
        fake_railslide s00 OVERRIDE_00106848 f_00106848__generated |c| {
            (scripted(c) % 5 == 0) as u32
        };
        fake_boost_input s00 OVERRIDE_00114130 f_00114130__generated scripted;
        fake_slew0 s00 OVERRIDE_00113E80 f_00113e80__generated scripted;
        fake_slew5 s00 OVERRIDE_00113F38 f_00113f38__generated scripted;
        fake_slew34 s00 OVERRIDE_00113F88 f_00113f88__generated scripted;
        fake_grind s00 OVERRIDE_00115640 f_00115640__generated scripted;
        fake_land_anim s01 OVERRIDE_001326C8 f_001326c8__generated scripted;
    }

    /// A scrambled machine at `entry`, the fakes armed with scripts of random words, the stack
    /// window zeroed (the old body reads stack words it never wrote), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0010 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, SCRIPT + 4 * i, w);
                    // Phases and timers around the values the bodies compare against.
                    let f = fpick(
                        &mut r,
                        &[0.0, -0.0, 0.25, 0.5, 0.9, 0.95, 0.96, 1.0, 1.5, -0.5, 2.0],
                    );
                    put32(c, FSCRIPT + 4 * i, f);
                }
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// The old tumble start's `EnableRootPoseOverride` runs the real port (what it writes to the
    /// state and the rider is compared); the typed body calls its value core, so the call itself
    /// is not compared.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == WIPEOUT_STATE_ROOT_OVERRIDE {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    /// Odd seeds: the `_vb$6cRider` word at `at` is a live typed word with wrong bytes behind it
    /// (after every raw write).
    fn stale_rider_word(c: &mut Cpu, seed: u32, at: u32) {
        if seed % 2 == 1 {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
        }
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    /// Wrappers that store `v0` / `f0` for the oracle (the old bodies leave the result there).
    macro_rules! wrapped {
        ($name:ident, $f:expr, v0) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
        ($name:ident, $f:expr, f0) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    /// The `.lit4` constants the bodies load through `gp`.
    fn constants(c: &mut Cpu) {
        for (off, v) in [
            (LIT_PI, 0x4049_0fdbu32),
            (LIT_INV_TWO_PI, 0x3e22_f983),
            (LIT_TWO_PI, 0x40c9_0fdb),
            (LIT_ANIM_INV_TWO_PI, 0x3e22_f983),
            (LIT_RECORD_LIMIT, 0x3f73_3333),
            (LIT_BUMP_AXIS5, 0x3d02_0821),
            (LIT_BUMP_AXIS0, 0x3d02_0821),
            (LIT_BUMP_SLEW1_RATE, 0x3d08_8889),
        ] {
            put32(c, GAME_GP.wrapping_sub(off), v);
        }
    }

    /// The rider and the objects around it: the owner (its `+0x30` word and velocity), the
    /// animation controller (scale at `+0x1c`), the sequences, the model with its pose array,
    /// the metrix, the rider vtable (slots 0x88 and 0x90) and the trick words.
    fn rider_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, RIDER, 0x2d2);
        put32(c, RIDER + RIDER_OWNER, OWNER);
        put32(c, RIDER + RIDER_MODEL, MODEL);
        put32(c, RIDER + RIDER_ANIM, ANIM);
        put32(c, RIDER + RIDER_METRIX, METRIX);
        put32(c, RIDER + RIDER_VTABLE, VT_RIDER);
        let node = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7]);
        put32(c, RIDER + RIDER_NODE1, node);
        let node = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7]);
        put32(c, RIDER + RIDER_NODE2, node);
        let v = fpick(r, &[-1.0, -0.0, 0.0, 0.5, 3.0]);
        put32(c, RIDER + RIDER_PROGRESS, v);
        vector(c, r, RIDER + RIDER_VELOCITY);
        vector(c, r, RIDER + RIDER_FACING);
        fill(c, r, OWNER, 0x40);
        let v = pick(r, &[0, 0, 1, 1, 2, 5, 0xffff_ffff]);
        put32(c, OWNER + OWNER_STATE, v);
        vector(c, r, OWNER + OWNER_VELOCITY);
        fill(c, r, ANIM, 0x20);
        let v = fpick(r, &[0.5, 1.0, 2.0, 0.0, -1.0]);
        put32(c, ANIM + ANIM_SCALE, v);
        fill(c, r, METRIX, 0x10);
        for k in 0..2 {
            let seq = SEQS + 0x100 * k;
            fill(c, r, seq, 0x40);
            let v = fpick(r, &[0.5, 1.0, 2.0, 4.0, 0.0]);
            put32(c, seq + SEQ_SPEED, v);
            let v = fpick(r, &[0.5, 1.0, 2.0, 0.0]);
            put32(c, seq + SEQ_SCALE, v);
        }
        // The model's pose array: eight poses, a position and a rotation quad each.
        fill(c, r, MODEL, 0x20);
        put32(c, MODEL + MODEL_POSES, POSES);
        c.note_block(POSES, 0x20 * 8);
        for i in 0..8 {
            vector(c, r, POSES + 0x20 * i);
            vector(c, r, POSES + 0x20 * i + 0x10);
        }
        // The rider vtable: slots 0x88 and 0x90 are `{ delta; fn }`.
        fill(c, r, VT_RIDER, 0x60);
        for slot in [RIDER_SLOT_IMPACT, RIDER_SLOT_PROGRESS] {
            let d = delta(r);
            c.bus.write16(VT_RIDER + 8 * slot, d);
            put32(c, VT_RIDER + 8 * slot + 4, VMETH);
        }
        put32(c, RIDER + RIDER_TRICK_A, pick(r, &[0, 1, 0xffff_ffff]));
        put32(c, RIDER + RIDER_TRICK_B, pick(r, &[0, 1, 0xffff_ffff]));
        constants(c);
    }

    // --- RiderWipeoutSub_UpdatePhase0. ----------------------------------------------------------

    // Branches (random scripted answers over 900 seeds): the layer still playing with the phase
    // below or at/above the record limit 0.95 (poses recorded or not); done: the entry 0x17
    // (the root override from the second node) or not; the owner word 1 (mode 1) or not (mode 2
    // with the loop for entry 0x1d, 0x19 or the other one); phases around the recorded one (a
    // zero or negative divisor included). The angular velocity buffer is compared through the
    // `SetVelocity` fake (it records what its pointers show); the root override runs the real
    // port on the old side (the state's rider word, `owner + 0x70`, is the rider), so the
    // velocities and the pose it writes into the state and the rider are compared.
    #[test]
    fn rider_wipeout_sub_update_phase0_boundary() {
        run(
            a_rider_wipeout_sub_update_phase0,
            0x0012_cd20,
            SEEDS_PHASE0,
            &|c, r, seed| {
                rider_fixture(c, r);
                put32(c, OWNER + OWNER_STATE_RIDER, RIDER);
                fill(c, r, SELF, 0x30);
                put32(c, SELF + WIPEOUT_RIDER, RIDER);
                for off in [
                    WIPEOUT_REC_POS1,
                    WIPEOUT_REC_ROT1,
                    WIPEOUT_REC_POS2,
                    WIPEOUT_REC_ROT2,
                ] {
                    vector(c, r, SELF + off);
                }
                let v = fpick(r, &[0.0, 0.1, 0.5, 0.9, 0.95, 1.0, -0.0]);
                put32(c, SELF + WIPEOUT_REC_PHASE, v);
                args(c, &[SELF]);
                stale_rider_word(c, seed, SELF + WIPEOUT_RIDER);
                stale_rider_word(c, seed, OWNER + OWNER_STATE_RIDER);
            },
        );
    }

    // --- RiderWipeoutSub_UpdateRecover. ---------------------------------------------------------

    // Branches: the first-update flag set or not (impact length into f12, the slot 0x88 call, the
    // audio instance, the landing sound); a human rider (the progress to slot 0x90 as
    // `2 * (1 - p)`) or a computer rider; layer 2 finished or not; finished: human (animation 5,
    // sub-state 0, main state 0) or computer (trick interrupted with the words equal or not,
    // animation 0x11f, sub-state 5, main state 1).
    #[test]
    fn rider_wipeout_sub_update_recover_boundary() {
        run(
            a_rider_wipeout_sub_update_recover,
            0x0012_d848,
            SEEDS,
            &|c, r, seed| {
                rider_fixture(c, r);
                fill(c, r, SELF, 0x30);
                put32(c, SELF + WIPEOUT_RIDER, RIDER);
                put32(c, SELF + WIPEOUT_STARTED, pick(r, &[0, 1, 1, 0xffff_ffff]));
                vector(c, r, SELF + WIPEOUT_IMPACT);
                args(c, &[SELF]);
                stale_rider_word(c, seed, SELF + WIPEOUT_RIDER);
            },
        );
    }

    // --- RiderWipeoutSub_UpdateAnimSpeed. -------------------------------------------------------

    wrapped!(new_anim_speed, a_rider_wipeout_sub_update_anim_speed, f0);

    // Branches: the rate below 0.5 (or a NaN: 0.5), in range, above 2 (2); entry 0x1d or 0x19
    // (scale 1), or other: the timer at or above 1 (scale at least 2), below with the progress
    // not behind the start (at least 2) or behind (the clamped rate); the answer (stored from
    // `f0`) is the clamped rate.
    #[test]
    fn rider_wipeout_sub_update_anim_speed_boundary() {
        run(new_anim_speed, 0x0012_e528, SEEDS, &|c, r, seed| {
            rider_fixture(c, r);
            fill(c, r, SELF, 0x30);
            put32(c, SELF + WIPEOUT_RIDER, RIDER);
            let v = fpick(r, &[0.0, 0.5, 1.0, 1.5, 0.99, -0.0]);
            put32(c, SELF + WIPEOUT_TIMER, v);
            // A velocity that puts the rate on both sides of the clamp.
            let scale = [0.01f32, 0.5, 1.0, 4.0, 40.0][r.next_u32() as usize % 5];
            for i in 0..4 {
                let v = (r.next_u32() as f32 / u32::MAX as f32 * scale).to_bits();
                put32(c, OWNER + OWNER_VELOCITY + 4 * i, v);
            }
            args(c, &[SELF]);
            stale_rider_word(c, seed, SELF + WIPEOUT_RIDER);
        });
    }

    // --- RiderBumpSub_HandleInput. --------------------------------------------------------------

    // Branches: finish line, path reset (bit 12) and rail start ending the function (one in five
    // each); main state 1 (no boost, slew 0 to 0), main state 4 (slew 5 from the axis in bits
    // 21..26) or other (slew 0 from the axis in bits 15..20, negated when velocity . facing is
    // negative); the boost bits 14/13; layer 2 finished or not; finished: main state 4 (land
    // animation, sub-state 7) or not (grind reset, then sub-state 4 when airborne, else 0).
    #[test]
    fn rider_bump_sub_handle_input_boundary() {
        run(
            a_rider_bump_sub_handle_input,
            0x0012_e778,
            SEEDS,
            &|c, r, seed| {
                rider_fixture(c, r);
                fill(c, r, SELF, 0x10);
                put32(c, SELF + BUMP_RIDER, RIDER);
                put32(c, PAD + PAD_BUTTONS, r.next_u32());
                args(c, &[SELF, PAD]);
                stale_rider_word(c, seed, SELF + BUMP_RIDER);
            },
        );
    }

    // --- RiderSpinSub_TryReverse. ---------------------------------------------------------------

    wrapped!(new_try_reverse, a_rider_spin_sub_try_reverse, v0);

    // Branches: the rider cannot reverse (0); reverses (1) with the turns below, at and above
    // their truncation (a negative angle makes the floor step down), the fields negated, the
    // reverse animation played with blend -1.
    #[test]
    fn rider_spin_sub_try_reverse_boundary() {
        run(new_try_reverse, 0x0013_5be0, SEEDS, &|c, r, seed| {
            rider_fixture(c, r);
            fill(c, r, SELF, 0x30);
            put32(c, SELF + SPIN_RIDER, RIDER);
            for off in [SPIN_F10, SPIN_F18, SPIN_RATE, SPIN_F2C] {
                let v = fpick(r, &[0.0, -0.0, 0.5, -1.5, 3.0]);
                put32(c, SELF + off, v);
            }
            let v = fpick(
                r,
                &[
                    0.0, -0.0, 1.0, -1.0, 3.0, -3.0, 6.0, -6.0, 9.4, -9.4, 100.0, -0.1, 3.14, -3.14,
                ],
            );
            put32(c, SELF + SPIN_ANGLE, v);
            args(c, &[SELF]);
            stale_rider_word(c, seed, SELF + SPIN_RIDER);
        });
    }

    // --- AI_SaveState. --------------------------------------------------------------------------

    /// The AI manager with its three lists (at most 2, 5 and 5 entries: the typed arrays), the actors, their riders and replay objects, the frame and the
    /// vtables.
    fn save_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SELF, 0x40);
        let n = pick(r, &[0, 1, 2, 0xffff_ffff, 2]);
        put32(c, SELF + AI_NUM_PLAYERS, n);
        let n = pick(r, &[0, 1, 3, 5, 0xffff_fffe]);
        put32(c, SELF + AI_NUM_MISSION, n);
        let n = pick(r, &[0, 1, 4, 5, 0xffff_ffff]);
        put32(c, SELF + AI_NUM_ACTORS, n);
        for (list, len) in [(AI_PLAYERS, 2), (AI_MISSION, 5), (AI_ACTORS, 5)] {
            for i in 0..len {
                let k = r.next_u32() % 8;
                put32(c, SELF + list + 4 * i, ACTORS + 0x40 * k);
            }
        }
        for k in 0..8u32 {
            let actor = ACTORS + 0x40 * k;
            let rider = AI_RIDERS + 0x1000 * k;
            let replay = REPLAYS + 0x100 * k;
            fill(c, r, actor, 0x10);
            put32(c, actor + ACTOR_RIDER, rider);
            put32(c, rider + RIDER_REPLAY, replay);
            fill(c, r, replay, 0x20);
            put32(c, replay + REPLAY_VTABLE, VT_REPLAY);
        }
        // The replay objects' vtable: slot 2 is `{ delta; fn }`.
        fill(c, r, VT_REPLAY, 0x10);
        let d = delta(r);
        c.bus.write16(VT_REPLAY + 8 * REPLAY_SAVE_SLOT, d);
        put32(c, VT_REPLAY + 8 * REPLAY_SAVE_SLOT + 4, VMETH);
        // The frame (a stream) with its vtable: slot 1 is `Write`.
        put32(c, FRAME, VT_FRAME);
        fill(c, r, VT_FRAME, 0x10);
        let d = delta(r);
        c.bus.write16(VT_FRAME + 8 * STREAM_WRITE_SLOT, d);
        put32(c, VT_FRAME + 8 * STREAM_WRITE_SLOT + 4, VMETH);
    }

    // Branches: the three lists with counts zero, positive and negative (each a do-while over the
    // entries, the count read again after every call), the frame's `Write` slot, the view state.
    #[test]
    fn ai_save_state_boundary() {
        run(a_ai_save_state, 0x0012_b7f0, SEEDS, &|c, r, seed| {
            save_fixture(c, r);
            args(c, &[SELF, FRAME]);
            for k in 0..8u32 {
                stale_rider_word(c, seed, ACTORS + 0x40 * k + ACTOR_RIDER);
            }
        });
    }

    // --- RiderGateSub_SaveState. ----------------------------------------------------------------

    wrapped!(new_gate_save, a_rider_gate_sub_save_state, v0);

    // The slot-1 call with the size 0x14 and the stream in `a3`; the callee's answer in `v0`
    // (stored for the oracle).
    #[test]
    fn rider_gate_sub_save_state_boundary() {
        run(new_gate_save, 0x0012_c558, SEEDS, &|c, r, _| {
            fill(c, r, SELF, 0x10);
            put32(c, STREAM, VT_STREAM);
            fill(c, r, VT_STREAM, 0x10);
            let d = delta(r);
            c.bus.write16(VT_STREAM + 8 * STREAM_WRITE_SLOT, d);
            put32(c, VT_STREAM + 8 * STREAM_WRITE_SLOT + 4, VMETH);
            args(c, &[SELF, STREAM]);
        });
    }
}
