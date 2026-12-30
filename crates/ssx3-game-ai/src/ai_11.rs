//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-11`): the rider sub-states' replay writers (`Rider*Sub_SaveState`: the finish
//! line, wipeout, reset, natural air, board press, railslide, handplant, spin and uber grind
//! sub-states), the spin sub-state's `Enter`, `Exit` and `SetSpinDirection`, the cruise and
//! natural-air `Exit` (fade out layer 0 when layer 1 plays a cruise animation), the natural-air
//! `Enter` (the heading of the horizontal velocity), `RiderPrewindSub_Enter` and the wipeout
//! sub-state's `Enter` and `Exit`.
//!
//! The sub-states are the rider handler's typed parts (`SpinControl`, `NaturalAirControl`,
//! `WipeoutControl`); their `_vb$6cRider` words go through `vbase` (named offsets below), read
//! once per call. The
//! animation controller and the pose arrays stay in guest RAM where the register-level code still
//! reads them; the rider's own fields go through the typed `Rider` (`read_rider` / `with_rider`). Everything
//! the old bodies call (the animation controller, the audio system, the replay objects, the
//! rider helpers, the BE library, the stream objects) is still register-level: `gcall`/`gvcall`
//! by address, so the call logs match the old bodies'. The one exception is the wipeout `Enter`'s
//! root pose override, which calls the typed value core directly.
//!
//! The FPU parts go through `FpuF32` in the old operation order (compares by the PS2 total
//! order, `max.s`, `abs.s` and `neg.s` as bit operations); the one VU0 macro (the wipeout
//! `Enter` adds the rider's offset to both recorded poses) is a lane-wise `VuF32` add.
//!
//! The float arguments the old bodies leave in `f12`/`f13` for their callees are set where the
//! old bodies set them and are left alone otherwise (the spin `Enter` leaves the two spin axes
//! in `f12`/`f13` for every call after `SetSpinDirection`).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (all restored by
//! the old bodies), the stale argument registers the old bodies leave behind for callees that do
//! not read them, the scratch copies and the FPU leftovers (`f0`..`f5`, `f20`..`f22`) and the
//! FPU condition bit.
//!
//! Uncertain: whether `RiderSpinSub_ApplyPoseRotation`, `Rider_BuildWorldMatrix`,
//! `BECharInt_GetAttrib4Factor` and `Replay_OnRiderWipeout` read an argument register past the
//! ones passed here (the old bodies leave stale values there); `a3` of the replay call is
//! passed (the rider), as the old body leaves it.

use crate::abi::{arg, farg};
use crate::call::{Unwound, VSlot, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use crate::wipeoutmotion::{enable_root_pose_override_value, rdq};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::skel_bone;
use ssx3_game_base::anim::with_sequence;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{
    WIPEOUT_MOTION, read_spin_control, read_wipeout_control, with_natural_air_control,
    with_spin_control, with_wipeout_control,
};
use ssx3_game_base::race::{GameModule, read_rider, with_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `AnimController_GetLayerAnimEntry(ctrl, layer)` (a 64-bit answer),
/// `GetLayerSequence(ctrl, layer)` and `FadeOutLayer(ctrl, layer)` (blend in `f12`).
const ANIM_LAYER_ENTRY: u32 = 0x0031_1ae8;
/// `SSXAudioSystem_GetInstance()`, `SpeechWipeoutRecover(audio, rider)` and
/// `ResetWipeoutSfx(audio, rider)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_SPEECH_WIPEOUT_RECOVER: u32 = 0x002a_02d8;
const AUDIO_RESET_WIPEOUT_SFX: u32 = 0x0029_e578;
/// `RiderWipeoutState_EnableRootPoseOverride(state, vel, angvel, pose)`: the wipeout enter calls
/// its value core (`wipeoutmotion::enable_root_pose_override_value`); the test drops the old
/// body's call.
#[cfg(test)]
const WIPEOUT_STATE_ROOT_OVERRIDE: u32 = 0x0013_6d40;
const POST_WIPEOUT_EVENT: u32 = 0x0030_9990;
/// `BELibrary_GetInstance()`, `BELibrary_GetInterface(lib, 3)` and
/// `BECharInt_GetAttrib4Factor(iface, a, b)` (answers `f0`).
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
/// `Math_Atan(x)` (argument in `f12`, answers `f0`).
const MATH_ATAN: u32 = 0x0031_c228;

// --- Guest data. -------------------------------------------------------------------------------

/// The rider's own fields go through `read_rider` / `with_rider`. Left raw: the vtable
/// (`+0x6c0`, the `cBeing` base, read through `VSlot`).
const RIDER_VTABLE: u32 = 0x6c0;
/// The rider's vtable slot 0x40 (called with `this = rider + 0x6c0 + delta`) and the angular
/// velocity constant quad the root pose override gets.
const RIDER_SLOT_WIPEOUT_EXIT: u32 = 0x40;
const ANGVEL_CONST: u32 = 0x004f_f120;
/// The model's pose array pointer; a pose is 0x20 bytes: the position quad, the rotation quad.
#[cfg(test)]
const MODEL_POSES: u32 = ssx3_game_animation::animmodel::MODEL_BONES;
/// The animation layer the cruise and natural-air exits ask about, the layer the wipeout asks
/// about and the animation entries they compare with.
const LAYER_CRUISE: u32 = 1;
const LAYER_WIPEOUT: u32 = 2;
const ENTRY_CRUISE: [u64; 2] = [3, 0xd];
const ENTRY_ROOT_OVERRIDE: u64 = 0x16;
/// The sub-states' `_vb$6cRider` words (the virtual base `cRider`, read with `vbase`: typed once
/// the handler adopts them), relative to each part: the cruise sub-state's (`+0`) and the
/// natural-air sub-state's (`+0x14`).
const CRUISE_RIDER: u32 = 0x0;
const NAIR_RIDER: u32 = 0x14;
/// The wipeout part's `_vb$6cRider` word (`+0x80`).
const WIPEOUT_RIDER: u32 = 0x80;
/// The spin sub-state: the rider (`+0x58`).
const SPIN_RIDER: u32 = 0x58;
/// The prewind sub-state's rider (`+0`) and the animation argument the directional animation
/// gets.
const PREWIND_RIDER: u32 = 0x0;
const PREWIND_ANIM_ARG: u32 = 0x0043_d788;
/// The globals: the app at `gp - 0x848` (its `+0x84` holds the game module, whose `replay` is the
/// replay call's first argument) and the word at `gp + 0xce8` (the event).
const GP_REPLAY_GLOBAL: u32 = 0x848;
const GP_WIPEOUT_EVENT: u32 = 0xce8;
const GLOBAL_REPLAY_BLOCK: u32 = 0x84;
/// `.lit4` constants (`gp - off`).
const LIT_PREWIND_RATE: u32 = 0x7794;
const LIT_CRUISE_FADE: u32 = 0x75b0;
const LIT_NAIR_FADE: u32 = 0x76e0;
const LIT_NAIR_NEG_HALF_PI: u32 = 0x7718;
const LIT_NAIR_HALF_PI: u32 = 0x7714;
const LIT_NAIR_PI_ADD: u32 = 0x7710;
const LIT_NAIR_PI_SUB: u32 = 0x770c;
const LIT_NAIR_TILT: u32 = 0x7708;
const LIT_SPIN_MIN: u32 = 0x7544;
const LIT_SPIN_INIT: u32 = 0x7540;
const LIT_SPIN_K1: u32 = 0x753c;
const LIT_SPIN_K2: u32 = 0x7538;
const LIT_SPIN_K3: u32 = 0x7534;
const LIT_SPIN_K4: u32 = 0x7530;
const LIT_SPIN_K5: u32 = 0x752c;
const LIT_DIR_B_POS: u32 = 0x734c;
const LIT_DIR_B_NEG: u32 = 0x7348;
const LIT_DIR_A_POS: u32 = 0x7344;
const LIT_DIR_A_NEG: u32 = 0x7340;
const LIT_EXIT_FADE: u32 = 0x73a0;
const LIT_EXIT_INIT: u32 = 0x739c;
const LIT_EXIT_DECAY: u32 = 0x7398;
const LIT_EXIT_HI: u32 = 0x7394;
const LIT_EXIT_HI_VALUE: u32 = 0x7390;
const LIT_EXIT_MID: u32 = 0x738c;
const LIT_EXIT_MID_VALUE: u32 = 0x7388;

const NO_ARGS: [u32; 0] = [];

/// Slot 1 of a stream's vtable is `Write(stream, src, size)`.
const STREAM_WRITE_SLOT: u32 = 1;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd(c: &mut Cpu, base: u32, off: u32) -> u32 {
    c.lw(base.wrapping_add(off)) as u32
}

fn fl(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// The rider's animation controller.
fn rider_anim(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.rider_anim)
}

fn rdf(c: &mut Cpu, base: u32, off: u32) -> FpuF32 {
    FpuF32(rd(c, base, off))
}

/// A sequence's `TimeScale`.
fn set_seq_scale(c: &mut Cpu, seq: u32, v: FpuF32) {
    with_sequence(c, seq, |s| s.time_scale = v.to_f32());
}

/// A `.lit4` constant or global float at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off), 0)
}

/// A call that answers the full `v0` (the old bodies compare some answers as 64-bit values).
fn gcall64(c: &mut Cpu, f: u32, a: &[u32]) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

/// `a + b`, lane by lane (`vadd`).
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

// --- The SaveState writers. --------------------------------------------------------------------

/// `void Rider*Sub_SaveState(Sub* self, StateStream* s)`: `s->Write(self, size)`, the slot-1 call
/// with the stream also riding in `a3`. Answers the callee's `v0`.
fn sub_save_state(c: &mut Cpu, this: u32, stream: u32, size: u32) -> R<u32> {
    c.peek_span(this, size, |c| {
        gvcall(c, stream, 0, STREAM_WRITE_SLOT, &[this, size, stream])
    })
}

/// `RiderFinishLineSub_SaveState` (0x12c9c0): 4 bytes.
pub fn rider_finish_line_sub_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    sub_save_state(c, this, stream, 0x4)
}

/// `RiderWipeoutSub_SaveState` (0x12e708): 0x80 bytes.
pub fn rider_wipeout_sub_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    sub_save_state(c, this, stream, 0x80)
}

/// `RiderResetSub_SaveState` (0x12f5b0): 8 bytes.
pub fn rider_reset_sub_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    sub_save_state(c, this, stream, 0x8)
}

/// `RiderNaturalAirSub_SaveState` (0x12fbf0): 0x14 bytes.
pub fn rider_natural_air_sub_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    sub_save_state(c, this, stream, 0x14)
}

/// `RiderBoardPressSub_SaveState` (0x131598): 0x14 bytes.
pub fn rider_board_press_sub_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    sub_save_state(c, this, stream, 0x14)
}

/// `RiderRailslideSub_SaveState` (0x132840): 8 bytes.
pub fn rider_railslide_sub_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    sub_save_state(c, this, stream, 0x8)
}

/// `RiderHandplantSub_SaveState` (0x1330b8): 0x14 bytes.
pub fn rider_handplant_sub_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    sub_save_state(c, this, stream, 0x14)
}

/// `RiderSpinSub_SaveState` (0x1361f8): 0x58 bytes.
pub fn rider_spin_sub_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    sub_save_state(c, this, stream, 0x58)
}

/// `RiderUberGrindSub_SaveState` (0x1368e8): 8 bytes.
pub fn rider_uber_grind_sub_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    sub_save_state(c, this, stream, 0x8)
}

// --- RiderCruiseSub_Exit and RiderNaturalAirSub_Exit. ------------------------------------------

/// The shared tail of both exits: when layer 1 of the rider's animation controller plays a
/// cruise animation (entry 3 or 0xd; the second is asked only when the first differs), fade layer
/// 0 out (blend from `blend` in `f12`) and set layer 1's sequence scale to 1.0. The rider is
/// the sub-state's `_vb$6cRider` word at `this + rider_at` (read once).
fn exit_fade(c: &mut Cpu, this: u32, rider_at: u32, blend: u32) -> R<()> {
    let rider = vbase(c, this + rider_at);
    let mut hit = false;
    for want in ENTRY_CRUISE {
        let anim = rider_anim(c, rider);
        if gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER_CRUISE])? == want {
            hit = true;
            break;
        }
    }
    if !hit {
        return Ok(());
    }
    let blend = lit(c, blend);
    c.f[12] = blend.0;
    let anim = rider_anim(c, rider);
    ssx3_game_animation::anim_layers::call_anim_fade_out_layer(c, anim, 0, c.f[12])?;
    let anim = rider_anim(c, rider);
    let seq =
        ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, LAYER_CRUISE)?;
    set_seq_scale(c, seq, FpuF32::ONE);
    Ok(())
}

/// `void RiderCruiseSub_Exit(RiderSubState* self, int next)` (0x131c30): unless the next
/// sub-state is 4, fade layer 0 out when layer 1 plays a cruise animation.
pub fn rider_cruise_sub_exit(c: &mut Cpu, this: u32, next: u32) -> R<()> {
    if next == 4 {
        return Ok(());
    }
    exit_fade(c, this, CRUISE_RIDER, LIT_CRUISE_FADE)
}

/// `void RiderNaturalAirSub_Exit(RiderNaturalAirSub* self, int next)` (0x12fb68): the same when
/// the next sub-state is not 0 (the rider is at `+0x14`).
pub fn rider_natural_air_sub_exit(c: &mut Cpu, this: u32, next: u32) -> R<()> {
    if next == 0 {
        return Ok(());
    }
    exit_fade(c, this, NAIR_RIDER, LIT_NAIR_FADE)
}

// --- RiderNaturalAirSub_Enter. -----------------------------------------------------------------

/// `void RiderNaturalAirSub_Enter(RiderNaturalAirSub* self)` (0x12f620): record the horizontal
/// speed (`max(|vx|, vz)` by the compare) at `+4` and the heading `atan2(vz, vx)` at `+0` (an
/// `atan(vz / vx)` corrected by a half turn for a negative `vx`; `vx == 0` gives 0, +pi/2 or
/// -pi/2 by the sign of `vz`), set the flags `+8`, `+0xc` to 1 and `+0x10` to -1, and write the
/// tilt constant into the rider's `+0x2a8` / `+0x2b4` with `+0x2ac` / `+0x2b8` cleared.
pub fn rider_natural_air_sub_enter(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + NAIR_RIDER);
    let (z, x) = read_rider(c, rider, |r| (fl(r.slewed[4].cur), fl(r.slewed[0].cur)));
    let ax = x.abs();
    let speed = if ax.lt(z) { z } else { ax };
    with_natural_air_control(c, this, |n| n.limit_mag = speed.to_f32());
    let zero = FpuF32::ZERO;
    let heading = if !x.eq_s(zero) {
        let ratio = z.div(x);
        c.f[12] = ratio.0;
        gcall(c, MATH_ATAN, [this])?;
        let atan = FpuF32(c.f[0]);
        if !x.lt(zero) {
            atan
        } else if zero.lt(z) {
            let pi = lit(c, LIT_NAIR_PI_ADD);
            atan + pi
        } else {
            let pi = lit(c, LIT_NAIR_PI_SUB);
            atan - pi
        }
    } else if z.eq_s(zero) {
        z
    } else if zero.le(z) {
        lit(c, LIT_NAIR_HALF_PI)
    } else {
        lit(c, LIT_NAIR_NEG_HALF_PI)
    };
    let tilt = lit(c, LIT_NAIR_TILT);
    with_natural_air_control(c, this, |n| {
        n.init_grab_held = -1;
        n.limit_ang = heading.to_f32();
        n.is_grab_held = 1;
        n.is_punch_held = 1;
    });
    with_rider(c, rider, |r| {
        r.slewed[15].rate = tilt.to_f32();
        r.slewed[15].target = 0.0;
        r.slewed[16].rate = tilt.to_f32();
        r.slewed[16].target = 0.0;
    });
    Ok(())
}

// --- RiderPrewindSub_Enter. --------------------------------------------------------------------

/// `void RiderPrewindSub_Enter(RiderPrewindSub* self)` (0x12e980): set the rider's slew-1 rate
/// from the constant and its target to 0, then play the directional animation.
pub fn rider_prewind_sub_enter(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + PREWIND_RIDER);
    let rate = lit(c, LIT_PREWIND_RATE);
    with_rider(c, rider, |r| {
        r.slewed[1].rate = rate.to_f32();
        r.slewed[1].target = 0.0;
    });
    crate::ai_9::call_rider_prewind_sub_play_directional_anim(c, this, PREWIND_ANIM_ARG)?;
    Ok(())
}

// --- RiderSpinSub_SetSpinDirection. ------------------------------------------------------------

/// The sign of a spin axis as the old body picks it: `pos` for a positive axis, `neg` for a
/// negative one, 0.0 otherwise (also for a NaN).
fn axis_sign(v: FpuF32, pos: FpuF32, neg: FpuF32) -> FpuF32 {
    if FpuF32::ZERO.lt(v) {
        pos
    } else if v.lt(FpuF32::ZERO) {
        neg
    } else {
        FpuF32::ZERO
    }
}

/// `void RiderSpinSub_SetSpinDirection(RiderSpinSub* self, float a, float b)` (0x135b30): the
/// spin directions `+0x10` (from `a`, in `f12`) and `+0x14` (from `b`, in `f13`) become the sign
/// constants; the two pairs of accumulators (`+0x18`/`+0x1c`, `+0x20`/`+0x24`) take the pending
/// amounts `+0x28`/`+0x2c` (which are cleared).
pub fn rider_spin_sub_set_spin_direction(c: &mut Cpu, this: u32, a: FpuF32, b: FpuF32) {
    let (pos, neg) = (lit(c, LIT_DIR_B_POS), lit(c, LIT_DIR_B_NEG));
    let des_spin = axis_sign(b, pos, neg);
    let (pos, neg) = (lit(c, LIT_DIR_A_POS), lit(c, LIT_DIR_A_NEG));
    let des_flip = axis_sign(a, pos, neg);
    with_spin_control(c, this, |s| {
        s.des_spin = des_spin.to_f32();
        s.des_flip = des_flip.to_f32();
        let pend_a = fl(s.air_adj_spin);
        let pend_b = fl(s.air_adj_flip);
        let f1 = fl(s.cur_spin);
        let f2 = fl(s.cur_flip);
        let f3 = fl(s.trick_spin);
        let f0 = fl(s.trick_flip);
        s.air_adj_flip = 0.0;
        s.cur_spin = (f1 + pend_a).to_f32();
        s.cur_flip = (f2 + pend_b).to_f32();
        s.trick_spin = (f3 + pend_a).to_f32();
        s.trick_flip = (f0 + pend_b).to_f32();
        s.air_adj_spin = 0.0;
    });
}

// --- RiderSpinSub_Enter. -----------------------------------------------------------------------

/// `void RiderSpinSub_Enter(RiderSpinSub* self)` (0x133128): clear the sub-state and the rider's
/// spin scales (`+0x2dc`, `+0x2e0`). With both spin axes of the rider (`+0x2a4`, `+0x2b0`) zero
/// the state ends as mode 0 with `+0xc` = 3. Otherwise the scales become
/// `max(k * max(|a|, |b|), min)` per axis (axis `b`'s with its own constants), the spin factor
/// and the direction are computed, and layer 2's sequence scale becomes
/// `(attrib * k4 + 1) * max(scales) * k5`; the state goes to mode 1.
pub fn rider_spin_sub_enter(c: &mut Cpu, this: u32) -> R<()> {
    let min = lit(c, LIT_SPIN_MIN);
    let rider = vbase(c, this + SPIN_RIDER);
    with_spin_control(c, this, |s| {
        s.current_grab = -1;
        s.grab_state = 0;
        s.cur_flip = 0.0;
        s.cur_spin = 0.0;
        s.des_flip = 0.0;
        s.des_spin = 0.0;
        s.trick_spin = 0.0;
        s.trick_flip = 0.0;
        s.air_adj_spin = 0.0;
        s.air_adj_flip = 0.0;
        s.total_spin_ang = 0.0;
        s.total_flip_ang = 0.0;
        s.max_spin_ang_vel = min.to_f32();
        s.max_flip_ang_vel = min.to_f32();
        s.flip_axis_weight = 0.0;
        s.is_partial_late_spin = 0;
    });
    with_rider(c, rider, |r| r.spin_rate = 0.0);
    let init = lit(c, LIT_SPIN_INIT);
    with_rider(c, rider, |r| r.flip_rate = 0.0);
    with_spin_control(c, this, |s| {
        s.des_spin_input_sec = 0.0;
        s.flip_spin_input_ang = init.to_f32();
    });
    with_spin_control(c, this, |s| {
        s.des_flip_input_sec = 0.0;
        s.null_flip_spin_input_sec = 0.0;
    });
    let zero = fl(read_spin_control(c, this, |s| s.des_spin_input_sec));
    let a = fl(read_rider(c, rider, |r| r.slewed[15].cur));
    if a.eq_s(zero) {
        let b = fl(read_rider(c, rider, |r| r.slewed[16].cur));
        if b.eq_s(zero) {
            with_spin_control(c, this, |s| {
                s.air_adj_state = 0;
                s.spin_state = 3;
            });
            return Ok(());
        }
    }
    with_spin_control(c, this, |s| s.spin_state = 0);
    // The larger of the two axes' magnitudes (by the compare).
    let b = fl(read_rider(c, rider, |r| r.slewed[16].cur));
    let (aa, ab) = (a.abs(), b.abs());
    let big = if ab.lt(aa) { aa } else { ab };
    if !a.eq_s(zero) {
        let k = lit(c, LIT_SPIN_K1);
        let v = (big * k).max(min);
        with_spin_control(c, this, |s| s.max_spin_ang_vel = v.to_f32());
        with_rider(c, rider, |r| r.spin_rate = v.to_f32());
    }
    let b = fl(read_rider(c, rider, |r| r.slewed[16].cur));
    if !b.eq_s(zero) {
        let k2 = lit(c, LIT_SPIN_K2);
        let k3 = lit(c, LIT_SPIN_K3);
        let v = (big * k2).max(min) * k3;
        with_spin_control(c, this, |s| s.max_flip_ang_vel = v.to_f32());
        with_rider(c, rider, |r| r.flip_rate = v.to_f32());
    }
    crate::ai_9::call_rider_spin_sub_get_spin_factor(c, this)?;
    let factor = c.f[0];
    with_spin_control(c, this, |s| s.flip_axis_weight = f32::from_bits(factor));
    let (axis_a, axis_b) = read_rider(c, rider, |r| (fl(r.slewed[15].cur), fl(r.slewed[16].cur)));
    call_rider_spin_sub_set_spin_direction(c, this, axis_b.0, axis_a.0)?;
    let _lib = gcall(c, BELIBRARY_GET_INSTANCE, NO_ARGS)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 3)?;
    let (p1, p2) = read_rider(c, rider, |r| (r.ai_index as u32, r.stats_index as u32));
    ssx3_game_be::rider_attributes::call_attrib4_factor(c, p1, p2)?;
    let attrib = FpuF32(c.f[0]);
    let k4 = lit(c, LIT_SPIN_K4);
    let (scale_b, scale_a) = read_rider(c, rider, |r| (fl(r.flip_rate), fl(r.spin_rate)));
    let k5 = lit(c, LIT_SPIN_K5);
    let s = (attrib * k4 + FpuF32::ONE) * scale_b.max(scale_a) * k5;
    let anim = rider_anim(c, rider);
    let seq =
        ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, LAYER_WIPEOUT)?;
    set_seq_scale(c, seq, s);
    with_spin_control(c, this, |s| s.air_adj_state = 1);
    Ok(())
}

// --- RiderSpinSub_Exit. ------------------------------------------------------------------------

/// `void RiderSpinSub_Exit(RiderSpinSub* self)` (0x134cb0): fade layer 1 out, clear the rider's
/// spin state (`+0x2a4`..`+0x2b8`, set `+0x290`/`+0x29c` to the initial constant), apply the pose
/// rotation, rebuild the world matrix, then turn the spin scale (`+0x2dc`) into a stepped value
/// (decayed, then 5 steps: above the high threshold, above the middle one, positive or not),
/// clear `+0x2e0` and negate the scale when `+0x14 < +0x1c`.
pub fn rider_spin_sub_exit(c: &mut Cpu, this: u32) -> R<()> {
    let fade = lit(c, LIT_EXIT_FADE);
    c.f[12] = fade.0;
    let rider = vbase(c, this + SPIN_RIDER);
    let anim = rider_anim(c, rider);
    ssx3_game_animation::anim_layers::call_anim_fade_out_layer(c, anim, 1, c.f[12])?;
    let init = lit(c, LIT_EXIT_INIT).to_f32();
    with_rider(c, rider, |r| {
        for i in [15, 16] {
            r.slewed[i].cur = 0.0;
            r.slewed[i].rate = 0.0;
            r.slewed[i].target = 0.0;
        }
        r.slewed[13].rate = init;
        r.slewed[13].target = 0.0;
        r.slewed[14].rate = init;
        r.slewed[14].target = 0.0;
    });
    // The pose rotation takes the rider's pose (`+0x110`) by pointer; its typed port reads the
    // rider's position and rotation and the spin control through the helpers.
    crate::ai_6::call_rider_spin_sub_apply_pose_rotation(c, this, rider.wrapping_add(0x110))?;
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;
    let decay = lit(c, LIT_EXIT_DECAY);
    let hi = lit(c, LIT_EXIT_HI);
    let x = fl(read_rider(c, rider, |r| r.spin_rate)) * decay;
    let stepped = if hi.lt(x) {
        lit(c, LIT_EXIT_HI_VALUE)
    } else if lit(c, LIT_EXIT_MID).lt(x) {
        hi
    } else if FpuF32::ZERO.lt(x) {
        lit(c, LIT_EXIT_MID_VALUE)
    } else {
        FpuF32::ZERO
    };
    let (limit, value) = read_spin_control(c, this, |s| (fl(s.cur_spin), fl(s.des_spin)));
    let scale = if value.lt(limit) { -stepped } else { stepped };
    with_rider(c, rider, |r| {
        r.spin_rate = scale.to_f32();
        r.flip_rate = 0.0;
    });
    Ok(())
}

// --- RiderWipeoutSub_Enter and RiderWipeoutSub_Exit. -------------------------------------------

/// `void RiderWipeoutSub_Enter(RiderWipeoutSub* self)` (0x12ca30): clear the rider's wipeout
/// words (`+0x2e8`, `+0x2ec`) and the sub-state's flag and timer, reset the wipeout sound, record
/// the two tracked nodes' poses (each plus the rider's offset vector `+0x9d0` for the
/// positions), mode 0; when layer 2 plays entry 0x16 hand the rider's velocity to the root pose
/// override and clear `+0x318`. Then tell the replay (`Replay_OnRiderWipeout`) and post the
/// wipeout event.
pub fn rider_wipeout_sub_enter(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + WIPEOUT_RIDER);
    with_rider(c, rider, |r| {
        r.power_up_trick_timer = 0.0;
        r.power_up_boost_timer = 0.0;
    });
    with_wipeout_control(c, this, |w| {
        w.is_new_impact = 0;
        w.recover_percent = 0.0;
    });
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, AUDIO_RESET_WIPEOUT_SFX, [audio, rider])?;
    let (model, node1, node2) = read_rider(c, rider, |r| {
        (r.anim_model, r.bone_hips as u32, r.bone_board_child as u32)
    });
    for (n, index) in [(0, node1), (1, node2)] {
        let Some(pose) = skel_bone(c, model, index) else {
            (c.hooks.fatal)(
                c,
                0x0012_ca30,
                "RiderWipeoutSub_Enter: skeleton array missing or bone past its block",
            );
            return Ok(());
        };
        let words = |w: &[u32]| [w[0], w[1], w[2], w[3]].map(f32::from_bits);
        with_wipeout_control(c, this, |w| {
            let poses = if n == 0 {
                &mut w.rider_prev_pose
            } else {
                &mut w.board_prev_pose
            };
            poses[0] = words(&pose[0..4]);
            poses[1] = words(&pose[4..8]);
        });
    }
    // The offset vector moves both recorded positions (VU0 `vadd`).
    for n in 0..2 {
        let off = lanes(read_rider(c, rider, |r| r.model_offset));
        with_wipeout_control(c, this, |w| {
            let poses = if n == 0 {
                &mut w.rider_prev_pose
            } else {
                &mut w.board_prev_pose
            };
            poses[0] = floats(vadd(lanes(poses[0]), off));
        });
    }
    with_wipeout_control(c, this, |w| w.rider_state = 0);
    let anim = rider_anim(c, rider);
    let entry = gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER_WIPEOUT])?;
    if entry == ENTRY_ROOT_OVERRIDE {
        // `EnableRootPoseOverride(motion, &rider->velocity, &angvel, &board_prev_pose)`: its
        // value core with the rider's velocity, the constant quad and the recorded board pose
        // read typed.
        let replay = read_rider(c, rider, |r| r.rider_handler);
        let motion = replay.wrapping_add(WIPEOUT_MOTION);
        let [root_pos, root_rot] = read_wipeout_control(c, this, |w| w.board_prev_pose.map(lanes));
        let ang = rdq(c, ANGVEL_CONST);
        let vel = lanes(read_rider(c, rider, |r| r.velocity));
        enable_root_pose_override_value(c, motion, vel, ang, root_pos, root_rot);
        with_rider(c, rider, |r| r.leg_ik = 0.0);
    }
    let gp = c.g[GP][0] as u32;
    let global = rd(c, gp.wrapping_sub(GP_REPLAY_GLOBAL), 0);
    let block = rd(c, global, GLOBAL_REPLAY_BLOCK);
    let (metrix, replay_arg) = read_rider(c, rider, |r| (r.metrix, r.ai_index as u32));
    let metrix = metrix.wrapping_add(0xfc);
    let replay = c.read_object::<GameModule, _>(block, |g| g.replay);
    ssx3_game_replay::replaycache::call_a5_on_rider_wipeout(c, replay, replay_arg, metrix)?;
    let event = rd(c, gp.wrapping_add(GP_WIPEOUT_EVENT), 0);
    gcall(c, POST_WIPEOUT_EVENT, [event])?;
    Ok(())
}

/// `void RiderWipeoutSub_Exit(RiderWipeoutSub* self)` (0x12e690): on an even frame
/// counter call the rider's sub-state vtable slot 0x40 (`this = rider + 0x6c0 + delta`, the delta
/// also in `a1`); when it answers nonzero start timed event 4 (time 0), then tell the audio
/// system the rider recovers.
pub fn rider_wipeout_sub_exit(c: &mut Cpu, this: u32) -> R<()> {
    let frame = crate::rider_roster::call_frame_counter(c)?;
    if frame & 1 != 0 {
        return Ok(());
    }
    let rider = vbase(c, this + WIPEOUT_RIDER);
    let sub = rider.wrapping_add(RIDER_VTABLE);
    let vt = rd(c, sub, 0);
    let slot = VSlot::read(c, vt as u64, RIDER_SLOT_WIPEOUT_EXIT);
    let target = slot.func as u32;
    let adjusted = slot.this(sub as u64) as u32;
    let answer = gcall64(c, target, &[adjusted, slot.delta as u32])?;
    if answer != 0 {
        crate::computer_2::call_rider_set_timed_event(c, rider, 4, 0)?;
    }
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, AUDIO_SPEECH_WIPEOUT_RECOVER, [audio, rider])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_rider_finish_line_sub_save_state(c: &mut Cpu) {
    adapt(c, e_rider_finish_line_sub_save_state)
}

fn e_rider_finish_line_sub_save_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_finish_line_sub_save_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_wipeout_sub_save_state(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_save_state)
}

fn e_rider_wipeout_sub_save_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_wipeout_sub_save_state(c, a.w(0), a.w(1))?))
}

fn a_rider_reset_sub_save_state(c: &mut Cpu) {
    adapt(c, e_rider_reset_sub_save_state)
}

fn e_rider_reset_sub_save_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_reset_sub_save_state(c, a.w(0), a.w(1))?))
}

fn a_rider_natural_air_sub_save_state(c: &mut Cpu) {
    adapt(c, e_rider_natural_air_sub_save_state)
}

fn e_rider_natural_air_sub_save_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_natural_air_sub_save_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_board_press_sub_save_state(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_save_state)
}

fn e_rider_board_press_sub_save_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_board_press_sub_save_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_railslide_sub_save_state(c: &mut Cpu) {
    adapt(c, e_rider_railslide_sub_save_state)
}

fn e_rider_railslide_sub_save_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_railslide_sub_save_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_handplant_sub_save_state(c: &mut Cpu) {
    adapt(c, e_rider_handplant_sub_save_state)
}

fn e_rider_handplant_sub_save_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_handplant_sub_save_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_spin_sub_save_state(c: &mut Cpu) {
    adapt(c, e_rider_spin_sub_save_state)
}

fn e_rider_spin_sub_save_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_spin_sub_save_state(c, a.w(0), a.w(1))?))
}

fn a_rider_uber_grind_sub_save_state(c: &mut Cpu) {
    adapt(c, e_rider_uber_grind_sub_save_state)
}

fn e_rider_uber_grind_sub_save_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_uber_grind_sub_save_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_cruise_sub_exit(c: &mut Cpu) {
    adapt(c, e_rider_cruise_sub_exit)
}

fn e_rider_cruise_sub_exit(c: &mut Cpu, a: &Args) -> Done {
    rider_cruise_sub_exit(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_natural_air_sub_exit(c: &mut Cpu) {
    adapt(c, e_rider_natural_air_sub_exit)
}

fn e_rider_natural_air_sub_exit(c: &mut Cpu, a: &Args) -> Done {
    rider_natural_air_sub_exit(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_natural_air_sub_enter(c: &mut Cpu) {
    adapt(c, e_rider_natural_air_sub_enter)
}

fn e_rider_natural_air_sub_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_natural_air_sub_enter(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_prewind_sub_enter(c: &mut Cpu) {
    adapt(c, e_rider_prewind_sub_enter)
}

fn e_rider_prewind_sub_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_prewind_sub_enter(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_spin_sub_enter(c: &mut Cpu) {
    adapt(c, e_rider_spin_sub_enter)
}

fn e_rider_spin_sub_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_spin_sub_enter(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_spin_sub_exit(c: &mut Cpu) {
    adapt(c, e_rider_spin_sub_exit)
}

fn e_rider_spin_sub_exit(c: &mut Cpu, a: &Args) -> Done {
    rider_spin_sub_exit(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_wipeout_sub_enter(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_enter)
}

fn e_rider_wipeout_sub_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_wipeout_sub_enter(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_wipeout_sub_exit(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_exit)
}

fn e_rider_wipeout_sub_exit(c: &mut Cpu, a: &Args) -> Done {
    rider_wipeout_sub_exit(c, a.w(0))?;
    Ok(Out::VOID)
}

/// `SetSpinDirection` calls nothing: the axes come in `f12`/`f13`.
fn a_rider_spin_sub_set_spin_direction(c: &mut Cpu) {
    let this = arg(c, 0);
    let (a, b) = (farg(c, 0), farg(c, 1));
    rider_spin_sub_set_spin_direction(c, this, a, b);
    crate::abi::ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// RiderSpinSub_SetSpinDirection called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_spin_sub_set_spin_direction(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00135b30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_spin_sub_set_spin_direction)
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
        let this = x0;
        let (a, b) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        rider_spin_sub_set_spin_direction(c, this, a, b);
        crate::abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_c9c0,
        a_rider_finish_line_sub_save_state,
        "RiderFinishLineSub_SaveState",
    ),
    (
        0x0012_e708,
        a_rider_wipeout_sub_save_state,
        "RiderWipeoutSub_SaveState",
    ),
    (
        0x0012_f5b0,
        a_rider_reset_sub_save_state,
        "RiderResetSub_SaveState",
    ),
    (
        0x0012_fbf0,
        a_rider_natural_air_sub_save_state,
        "RiderNaturalAirSub_SaveState",
    ),
    (
        0x0013_1598,
        a_rider_board_press_sub_save_state,
        "RiderBoardPressSub_SaveState",
    ),
    (
        0x0013_2840,
        a_rider_railslide_sub_save_state,
        "RiderRailslideSub_SaveState",
    ),
    (
        0x0013_30b8,
        a_rider_handplant_sub_save_state,
        "RiderHandplantSub_SaveState",
    ),
    (0x0013_3128, a_rider_spin_sub_enter, "RiderSpinSub_Enter"),
    (0x0013_4cb0, a_rider_spin_sub_exit, "RiderSpinSub_Exit"),
    (
        0x0013_61f8,
        a_rider_spin_sub_save_state,
        "RiderSpinSub_SaveState",
    ),
    (
        0x0013_68e8,
        a_rider_uber_grind_sub_save_state,
        "RiderUberGrindSub_SaveState",
    ),
    (0x0013_1c30, a_rider_cruise_sub_exit, "RiderCruiseSub_Exit"),
    (
        0x0012_f620,
        a_rider_natural_air_sub_enter,
        "RiderNaturalAirSub_Enter",
    ),
    (
        0x0013_5b30,
        a_rider_spin_sub_set_spin_direction,
        "RiderSpinSub_SetSpinDirection",
    ),
    (
        0x0012_e980,
        a_rider_prewind_sub_enter,
        "RiderPrewindSub_Enter",
    ),
    (
        0x0012_ca30,
        a_rider_wipeout_sub_enter,
        "RiderWipeoutSub_Enter",
    ),
    (
        0x0012_e690,
        a_rider_wipeout_sub_exit,
        "RiderWipeoutSub_Exit",
    ),
    (
        0x0012_fb68,
        a_rider_natural_air_sub_exit,
        "RiderNaturalAirSub_Exit",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// The rider's fields the fixtures write raw.
    const RIDER_VEL_X: u32 = 0x1f0;
    const RIDER_VEL_Z: u32 = 0x220;
    const RIDER_REPLAY: u32 = 0x77c;
    const RIDER_MODEL: u32 = 0x780;
    const RIDER_ANIM: u32 = 0x784;
    const RIDER_METRIX: u32 = 0x790;
    const RIDER_NODE1: u32 = 0x89c;
    const RIDER_NODE2: u32 = 0x8a4;
    const RIDER_POSE_OFFSET: u32 = 0x9d0;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6110;
    const MAGIC: u32 = 0x5e07_0011;
    /// The call counter, the scripts of random words the scripted callees answer from (integer
    /// and float) and where the wrappers store `v0`.
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    const FSCRIPT: u32 = DATA + 0x10fa0;
    const RESULT: u32 = DATA + 0x10ff0;
    /// Fixture data.
    const SELF: u32 = DATA + 0x20000;
    const STREAM: u32 = DATA + 0x20800;
    const VT_STREAM: u32 = DATA + 0x20a00;
    const RIDER: u32 = DATA + 0x21000;
    const VT_RIDER: u32 = DATA + 0x22400;
    const ANIM: u32 = DATA + 0x22800;
    const METRIX: u32 = DATA + 0x22a00;
    const SEQS: u32 = DATA + 0x22c00;
    const MODEL: u32 = DATA + 0x23000;
    const POSES: u32 = DATA + 0x23100;
    const GLOBAL: u32 = DATA + 0x26000;
    const BLOCK: u32 = DATA + 0x26200;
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
        // Answers zero one time in three (the wipeout exit tests the answer), and a word
        // otherwise.
        fake_vmeth s00 OVERRIDE_0011D660 f_0011d660__generated |c| {
            let w = scripted(c);
            if w % 3 == 0 { 0 } else { w }
        };
        fake_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let w = scripted(c);
            [3, 0xd, 0x16, 5, 3, 0x16, 0, 0xd][(w >> 3) as usize % 8]
        };
        fake_sequence s10 OVERRIDE_00311B20 f_00311b20__generated |c| {
            let w = scripted(c);
            SEQS + 0x100 * (w & 1)
        };
        fake_fade s10 OVERRIDE_00311E88 f_00311e88__generated scripted;
        fake_frame_counter s00 OVERRIDE_001298C8 f_001298c8__generated scripted;
        fake_timed_event s00 OVERRIDE_0010E028 f_0010e028__generated scripted;
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated scripted;
        fake_speech s08 OVERRIDE_002A02D8 f_002a02d8__generated scripted;
        fake_reset_sfx s08 OVERRIDE_0029E578 f_0029e578__generated scripted;
        fake_on_wipeout s07 OVERRIDE_002708F0 f_002708f0__generated scripted;
        fake_post_event s10 OVERRIDE_00309990 f_00309990__generated scripted;
        fake_prewind_anim s00 OVERRIDE_0012EE30 f_0012ee30__generated scripted;
        fake_spin_factor s01 OVERRIDE_00135180 f_00135180__generated |c| {
            let w = scripted(c);
            c.f[0] = fscripted(c);
            w
        };
        fake_spin_dir s01 OVERRIDE_00135B30 f_00135b30__generated scripted;
        fake_apply_pose s01 OVERRIDE_00134DD0 f_00134dd0__generated scripted;
        fake_belib_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated scripted;
        fake_belib_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated scripted;
        fake_attrib s01 OVERRIDE_001495A8 f_001495a8__generated |c| {
            let w = scripted(c);
            c.f[0] = fscripted(c);
            w
        };
        fake_build_matrix s00 OVERRIDE_0011E098 f_0011e098__generated scripted;
        // The arc tangent answers a value that depends on its argument (`f12`).
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            c.f[0] = c.f[12].rotate_left(7) ^ 0x1357_9bdf;
            scripted(c)
        };
    }

    /// A scrambled machine at `entry`, the fakes armed with scripts of random words, the stack
    /// window zeroed (the old body reads stack words it never wrote), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_mapped(typed, entry, seeds, fix, fakes::kernel_map);
    }

    /// [`run`] with a call map.
    fn run_mapped(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
        map: fakes::MapFn,
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0011 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, SCRIPT + 4 * i, w);
                    let f = fpick(
                        &mut r,
                        &[0.0, -0.0, 0.25, 0.5, 0.9, 1.0, 1.5, -0.5, 2.0, -2.0],
                    );
                    put32(c, FSCRIPT + 4 * i, f);
                }
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    /// Wrappers that copy the result in `v0` to RAM, where the outcome digest sees it.
    macro_rules! wrapped {
        ($name:ident, $f:expr, v0) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    /// The `.lit4` constants the bodies load through `gp`: all different, so a wrong one shows.
    fn constants(c: &mut Cpu) {
        for (off, v) in [
            (LIT_PREWIND_RATE, 0.8f32),
            (LIT_CRUISE_FADE, 0.1),
            (LIT_NAIR_FADE, 0.2),
            (LIT_NAIR_TILT, 0.25),
            (LIT_SPIN_MIN, 0.1),
            (LIT_SPIN_INIT, 0.7),
            (LIT_SPIN_K1, 2.5),
            (LIT_SPIN_K2, 3.5),
            (LIT_SPIN_K3, 0.3),
            (LIT_SPIN_K4, 1.25),
            (LIT_SPIN_K5, 0.9),
            (LIT_DIR_B_POS, 1.0),
            (LIT_DIR_B_NEG, -1.5),
            (LIT_DIR_A_POS, 2.0),
            (LIT_DIR_A_NEG, -2.5),
            (LIT_EXIT_FADE, 0.15),
            (LIT_EXIT_INIT, 0.6),
            (LIT_EXIT_DECAY, 0.97),
            (LIT_EXIT_HI, 2.0),
            (LIT_EXIT_HI_VALUE, -1.0),
            (LIT_EXIT_MID, 0.5),
            (LIT_EXIT_MID_VALUE, 0.25),
        ] {
            put32(c, GAME_GP.wrapping_sub(off), v.to_bits());
        }
        // Plus and minus a half turn / quarter turn, as bit patterns (all four different).
        for (off, bits) in [
            (LIT_NAIR_NEG_HALF_PI, 0xbfc9_0fdbu32),
            (LIT_NAIR_HALF_PI, 0x3fc9_0fdb),
            (LIT_NAIR_PI_ADD, 0x4049_0fdb),
            (LIT_NAIR_PI_SUB, 0x4049_0fd0),
        ] {
            put32(c, GAME_GP.wrapping_sub(off), bits);
        }
    }

    /// Half the seeds: the sub-state's `_vb$6cRider` word at `at` is a live typed word with wrong
    /// bytes behind it (after every raw write), so a raw read of it fails the test.
    fn stale_vbase(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 1 {
            adopt_stale::<VbPtr>(c, at);
        }
    }

    /// The rider and the objects around it: the animation controller, the sequences, the model
    /// with its pose array, the vtable (slot 0x40), the replay object, the metrix word and the
    /// pose offset vector; the replay globals; the constants.
    fn rider_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, RIDER, 0x2d2);
        put32(c, RIDER + RIDER_REPLAY, REPLAYS);
        put32(c, RIDER + RIDER_MODEL, MODEL);
        put32(c, RIDER + RIDER_ANIM, ANIM);
        put32(c, RIDER + RIDER_METRIX, METRIX);
        put32(c, RIDER + RIDER_VTABLE, VT_RIDER);
        let node = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7]);
        put32(c, RIDER + RIDER_NODE1, node);
        let node = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7]);
        put32(c, RIDER + RIDER_NODE2, node);
        vector(c, r, RIDER + RIDER_POSE_OFFSET);
        fill(c, r, ANIM, 0x20);
        for k in 0..2 {
            fill(c, r, SEQS + 0x100 * k, 0x40);
        }
        fill(c, r, MODEL, 0x20);
        put32(c, MODEL + MODEL_POSES, POSES);
        c.note_block(POSES, 0x20 * 8);
        for i in 0..8 {
            vector(c, r, POSES + 0x20 * i);
            vector(c, r, POSES + 0x20 * i + 0x10);
        }
        // The rider vtable: slot 0x40 is `{ delta; fn }`.
        fill(c, r, VT_RIDER, 0x60);
        let d = delta(r);
        c.bus.write16(VT_RIDER + RIDER_SLOT_WIPEOUT_EXIT, d);
        put32(c, VT_RIDER + RIDER_SLOT_WIPEOUT_EXIT + 4, VMETH);
        // The globals the wipeout `Enter` reads.
        fill(c, r, GLOBAL, 0x40);
        fill(c, r, BLOCK, 0x20);
        put32(c, GAME_GP.wrapping_sub(GP_REPLAY_GLOBAL), GLOBAL);
        put32(c, GLOBAL + GLOBAL_REPLAY_BLOCK, BLOCK);
        let word = r.next_u32();
        put32(c, GAME_GP + GP_WIPEOUT_EVENT, word);
        constants(c);
    }

    // --- The SaveState writers. -----------------------------------------------------------------

    /// A sub-state, a stream with its vtable (slot 1 is `{ delta; fn }`).
    fn stream_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SELF, 0x20);
        put32(c, STREAM, VT_STREAM);
        fill(c, r, VT_STREAM, 0x10);
        let d = delta(r);
        c.bus.write16(VT_STREAM + 8 * STREAM_WRITE_SLOT, d);
        put32(c, VT_STREAM + 8 * STREAM_WRITE_SLOT + 4, VMETH);
    }

    // Each is the slot-1 call with the size of the sub-state and the stream in `a3`; the callee's
    // answer (zero or not) in `v0` is stored for the digest.
    macro_rules! save_state_test {
        ($test:ident, $new:ident, $adapter:ident, $entry:expr) => {
            wrapped!($new, $adapter, v0);

            #[test]
            fn $test() {
                run($new, $entry, SEEDS, &|c, r, _| {
                    stream_fixture(c, r);
                    args(c, &[SELF, STREAM]);
                });
            }
        };
    }

    save_state_test!(
        rider_finish_line_sub_save_state_boundary,
        new_finish_line_save,
        a_rider_finish_line_sub_save_state,
        0x0012_c9c0
    );
    save_state_test!(
        rider_wipeout_sub_save_state_boundary,
        new_wipeout_save,
        a_rider_wipeout_sub_save_state,
        0x0012_e708
    );
    save_state_test!(
        rider_reset_sub_save_state_boundary,
        new_reset_save,
        a_rider_reset_sub_save_state,
        0x0012_f5b0
    );
    save_state_test!(
        rider_natural_air_sub_save_state_boundary,
        new_natural_air_save,
        a_rider_natural_air_sub_save_state,
        0x0012_fbf0
    );
    save_state_test!(
        rider_board_press_sub_save_state_boundary,
        new_board_press_save,
        a_rider_board_press_sub_save_state,
        0x0013_1598
    );
    save_state_test!(
        rider_railslide_sub_save_state_boundary,
        new_railslide_save,
        a_rider_railslide_sub_save_state,
        0x0013_2840
    );
    save_state_test!(
        rider_handplant_sub_save_state_boundary,
        new_handplant_save,
        a_rider_handplant_sub_save_state,
        0x0013_30b8
    );
    save_state_test!(
        rider_spin_sub_save_state_boundary,
        new_spin_save,
        a_rider_spin_sub_save_state,
        0x0013_61f8
    );
    save_state_test!(
        rider_uber_grind_sub_save_state_boundary,
        new_uber_grind_save,
        a_rider_uber_grind_sub_save_state,
        0x0013_68e8
    );

    // --- RiderCruiseSub_Exit and RiderNaturalAirSub_Exit. ---------------------------------------

    // Branches: the next sub-state 4 (cruise) / 0 (natural air) or not (one in three or so);
    // layer 1's entry 3 at once, 0xd after another entry, or neither (nothing else happens); on a
    // hit the fade (blend in `f12`) and the sequence scale set to 1.0 (RAM).
    #[test]
    fn rider_cruise_sub_exit_boundary() {
        run(a_rider_cruise_sub_exit, 0x0013_1c30, SEEDS, &|c, r, _| {
            rider_fixture(c, r);
            fill(c, r, SELF, 0x10);
            put32(c, SELF + CRUISE_RIDER, RIDER);
            let next = pick(r, &[4, 0, 1, 2, 4, 7]);
            args(c, &[SELF, next]);
            stale_vbase(c, r, SELF + CRUISE_RIDER);
        });
    }

    #[test]
    fn rider_natural_air_sub_exit_boundary() {
        run(
            a_rider_natural_air_sub_exit,
            0x0012_fb68,
            SEEDS,
            &|c, r, _| {
                rider_fixture(c, r);
                fill(c, r, SELF, 0x10);
                put32(c, SELF + NAIR_RIDER, RIDER);
                let next = pick(r, &[0, 4, 1, 2, 0, 7]);
                args(c, &[SELF, next]);
                stale_vbase(c, r, SELF + NAIR_RIDER);
            },
        );
    }

    // --- RiderNaturalAirSub_Enter. --------------------------------------------------------------

    // Branches: |vx| below or at/above vz (the speed); vx nonzero (the arc tangent of vz / vx,
    // `f12` checked) positive, or negative with vz positive (plus the half turn) or not (minus
    // it); vx zero with vz zero, positive or negative; the stores into the sub-state and the
    // rider.
    #[test]
    fn rider_natural_air_sub_enter_boundary() {
        run(
            a_rider_natural_air_sub_enter,
            0x0012_f620,
            SEEDS,
            &|c, r, _| {
                rider_fixture(c, r);
                fill(c, r, SELF, 0x10);
                put32(c, SELF + NAIR_RIDER, RIDER);
                let vals = [0.0, -0.0, 0.5, -0.5, 1.0, -2.0, 3.0, 0.25];
                let x = fpick(r, &vals);
                put32(c, RIDER + RIDER_VEL_X, x);
                let z = fpick(r, &vals);
                put32(c, RIDER + RIDER_VEL_Z, z);
                args(c, &[SELF]);
                stale_vbase(c, r, SELF + NAIR_RIDER);
            },
        );
    }

    // --- RiderPrewindSub_Enter. -----------------------------------------------------------------

    // The slew words and the directional animation call with the constant argument.
    #[test]
    fn rider_prewind_sub_enter_boundary() {
        run(a_rider_prewind_sub_enter, 0x0012_e980, SEEDS, &|c, r, _| {
            rider_fixture(c, r);
            fill(c, r, SELF, 0x10);
            put32(c, SELF + PREWIND_RIDER, RIDER);
            args(c, &[SELF]);
            stale_vbase(c, r, SELF + PREWIND_RIDER);
        });
    }

    // --- RiderSpinSub_SetSpinDirection. ---------------------------------------------------------

    // Branches: each axis positive, negative or zero (a -0.0 and edge floats included); the
    // accumulators with random pending amounts. No calls.
    #[test]
    fn rider_spin_sub_set_spin_direction_boundary() {
        run(
            a_rider_spin_sub_set_spin_direction,
            0x0013_5b30,
            SEEDS,
            &|c, r, _| {
                constants(c);
                fill(c, r, SELF, 0x10);
                for off in [0x18, 0x1c, 0x20, 0x24, 0x28, 0x2c] {
                    let v = fpick(r, &[0.0, 0.5, -1.5, 3.0, 0.25]);
                    put32(c, SELF + off, v);
                }
                let vals = [0.0, -0.0, 0.5, -0.5, 2.0, -3.0];
                c.f[12] = fpick(r, &vals);
                c.f[13] = fpick(r, &vals);
                args(c, &[SELF]);
            },
        );
    }

    // --- RiderSpinSub_Enter. --------------------------------------------------------------------

    // Branches: both rider axes zero (mode 0, `+0xc` = 3: about one in six, -0.0 included); axis
    // a zero or not (the `+0x38` scale), axis b zero or not (the `+0x3c` scale); the magnitude
    // compare both ways; the spin factor, the direction call (`f12`/`f13` are the axes and stay
    // set for the later calls), the library calls and the sequence scale with the larger of the
    // two scales.
    #[test]
    fn rider_spin_sub_enter_boundary() {
        run(a_rider_spin_sub_enter, 0x0013_3128, SEEDS, &|c, r, _| {
            rider_fixture(c, r);
            fill(c, r, SELF, 0x20);
            put32(c, SELF + SPIN_RIDER, RIDER);
            let vals = [0.0, -0.0, 0.5, -1.0, 2.0, 0.0];
            let a = fpick(r, &vals);
            put32(c, RIDER + 0x2a4, a);
            let b = fpick(r, &vals);
            put32(c, RIDER + 0x2b0, b);
            let s = fpick(r, &[0.0, 0.5, 1.0, -1.0, 3.0]);
            put32(c, RIDER + 0x2dc, s);
            let s = fpick(r, &[0.0, 0.5, 1.0, -1.0, 3.0]);
            put32(c, RIDER + 0x2e0, s);
            args(c, &[SELF]);
            stale_vbase(c, r, SELF + SPIN_RIDER);
        });
    }

    // --- RiderSpinSub_Exit. ---------------------------------------------------------------------

    // Branches: the decayed scale above the high threshold (2.0), above the middle one (0.5),
    // positive or not; `+0x14 < +0x1c` (negated) or not; the fade (blend in `f12`), the pose
    // rotation and the world matrix calls.
    #[test]
    fn rider_spin_sub_exit_boundary() {
        run(a_rider_spin_sub_exit, 0x0013_4cb0, SEEDS, &|c, r, _| {
            rider_fixture(c, r);
            fill(c, r, SELF, 0x20);
            put32(c, SELF + SPIN_RIDER, RIDER);
            let s = fpick(r, &[-1.0, 0.0, -0.0, 0.3, 0.6, 1.5, 2.5, 3.0, 5.0]);
            put32(c, RIDER + 0x2dc, s);
            let v = fpick(r, &[-1.0, 0.0, 0.5, 1.0]);
            put32(c, SELF + 0x14, v);
            let v = fpick(r, &[-0.5, 0.0, 0.5, 1.0]);
            put32(c, SELF + 0x1c, v);
            args(c, &[SELF]);
            stale_vbase(c, r, SELF + SPIN_RIDER);
        });
    }

    // --- RiderWipeoutSub_Enter. -----------------------------------------------------------------

    // Branches: the entry 0x16 (root override with the velocity address and `0x4ff120`, `+0x318`
    // cleared) or not; the recorded poses of both nodes and the VU0 offset added to the
    // positions (RAM); the replay and event calls with the globals' words.
    #[test]
    fn rider_wipeout_sub_enter_boundary() {
        run_mapped(
            a_rider_wipeout_sub_enter,
            0x0012_ca30,
            SEEDS,
            &|c, r, _| {
                rider_fixture(c, r);
                fill(c, r, SELF, 0x30);
                put32(c, SELF + WIPEOUT_RIDER, RIDER);
                // The replay object's wipeout state (what the root override writes): its rider
                // word, its ground state (0: the velocity loses its part along the normal) and
                // the angular velocity constant.
                let motion = REPLAYS + WIPEOUT_MOTION;
                fill(c, r, motion, 0x1c);
                put32(c, motion, pick(r, &[0, 0, 1, 2]));
                put32(c, motion + crate::wipeoutmotion::WS_RIDER, RIDER);
                vector(c, r, ANGVEL_CONST);
                args(c, &[SELF]);
                stale_vbase(c, r, SELF + WIPEOUT_RIDER);
            },
            root_override_map,
        );
    }

    /// The old wipeout `Enter`'s `EnableRootPoseOverride` runs the real port (what it writes to
    /// the state and the rider is compared); the typed body calls its value core, so the call
    /// itself is not compared.
    fn root_override_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == WIPEOUT_STATE_ROOT_OVERRIDE {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    // --- RiderWipeoutSub_Exit. ------------------------------------------------------------------

    // Branches: the frame counter odd (nothing else) or even; the slot-0x40 call answering zero
    // (no timed event) or not (timed event 4 with `f12` = 0.0); the audio instance and the
    // recovery speech.
    #[test]
    fn rider_wipeout_sub_exit_boundary() {
        run(a_rider_wipeout_sub_exit, 0x0012_e690, SEEDS, &|c, r, _| {
            rider_fixture(c, r);
            fill(c, r, SELF, 0x30);
            put32(c, SELF + WIPEOUT_RIDER, RIDER);
            args(c, &[SELF]);
            stale_vbase(c, r, SELF + WIPEOUT_RIDER);
        });
    }
}
