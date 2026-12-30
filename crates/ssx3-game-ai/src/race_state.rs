//! Native versions of the callees the n8 dropped-argument audit of the AI crate read in the
//! interval below 0x0011c000 (`docs/porting/ai-dropped-args.tsv`) that were still register-level:
//! `RiderBase_SetSubState`, `AI_SetRaceState`, `AI_UpdateRaceState`, `Rider_TryEnterFinishLine`,
//! `Rider_CheckResetPath`, `RiderMetrix_RemoveHUDMessage`, `ComputerActorRider_SetCruiseCrouch` and
//! `ComputerActorRider_ThinkPrewind`. (`Rider_HandleImpact`, 0x105d98, is left register-level:
//! see `target/gate/native/n8/audit-early.tsv`.)
//!
//! All state stays in guest RAM where the register-level code reads it, through named offsets
//! (the owner's sub-state word, the AI manager's race-state words and state objects, the HUD
//! message array; the rider's fields go through the typed `Rider`). Calls into code that is still register-level (the
//! `RiderBase_*` and `Rider_Set*State` bodies, the race-state virtuals, the audio and replay
//! reset calls, the path's event query, `Path_GetPointAtDistance`, `ComputerActorRider_ComputeSteer`)
//! stay `gcall` / `gvcall`, with exactly the arguments the callee reads: the audit found no read of
//! the `a2` / `a3` the old bodies leave stale, so those are not passed.
//!
//! Not reproduced on purpose: cycle charges, stack frames and the saved registers, the `LO` / `HI`
//! the old `RemoveHUDMessage` leaves, the FPU condition bit and `f0..f2`, `f20` and the VU0
//! scratch registers the old bodies leave behind (no caller takes them), and the stale `a2` /
//! `a3`.
//!
//! `ThinkPrewind` contract with the path's event query: the query is asked for at most 12 events
//! and reports how many it wrote. A count of 0 or less means no events, 1..=12 are scanned as the
//! old body does. A count above 12 means the query overran the 12-event buffer (guest stack) the
//! old body would then read past; that is not a state to continue from, so the function halts with
//! a message (`hooks.fatal`) right after the query instead of discarding events.
//!
//! Interoperability limit: the path's event query (a virtual) fills an array of 12 events and
//! `Path_GetPointAtDistance` / `ComputerActorRider_ComputeSteer` read and write vec4s through
//! pointers, and all three are still register-level, so the typed body lends one 0x100-byte
//! buffer of guest memory for them (`scratch::lend`). The buffers become Rust values when those
//! callees are native.

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use crate::ridermetrix::{GP_BASE, V4, lit, rd32, rdq, vlength, wr32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::path_vcall;
use ssx3_game_base::race::rider_handler::{
    RESET_CONTROL, RIDER_HANDLER_STATE, read_rider_handler_state, with_reset_control,
    with_rider_handler_state,
};
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields};
use ssx3_game_base::race::{
    Ai, GameModule, HudFx, read_hud_fx, read_metrix, read_rider, with_hud_fx, with_rider,
};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// Callees that are still register-level (or typed elsewhere and reached through the table).
/// `SSXAudioSystem_GetInstance()` and `SSXAudioSystem_OnRiderReset(audio, rider)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_ON_RIDER_RESET: u32 = 0x0029_a220;
/// `Replay_OnRiderReset(replay, rider index)`.
const REPLAY_ON_RIDER_RESET: u32 = 0x0027_0970;

/// The rider states `Rider_TryEnterFinishLine` and `Rider_CheckResetPath` enter.
const SUB_STATE_FINISH: u32 = 0xa;
const SUB_STATE_RESET: u32 = 9;
const MAIN_STATE_RESET: u32 = 3;

// The owner (`RiderBase`).
#[cfg(test)]
const OWNER_SUB_STATE: u32 = 0xde4;
/// The reset kind `Rider_CheckResetPath` records (0: the player pressed reset).
#[cfg(test)]
const OWNER_AUTO_RESET: u32 = 0x350;

// The AI manager (`AI`): the race state and its object, the previous ones.
#[cfg(test)]
const AI_STATE: u32 = 0;
#[cfg(test)]
const AI_PREV_STATE: u32 = 4;
#[cfg(test)]
const AI_STATE_OBJ: u32 = 0x98;
#[cfg(test)]
const AI_PREV_STATE_OBJ: u32 = 0x9c;
/// Race-state object virtuals (`{ delta, fn }` slots at `+8 * slot` of the vtable at `+0`):
/// `(ai, object)` each.
const STATE_VTABLE: u32 = 0;
const STATE_SLOT_ENTER: u32 = 1;
const STATE_SLOT_EXIT: u32 = 2;
const STATE_SLOT_UPDATE: u32 = 3;

/// `gp - 0x848`: the game object whose `+0x84` object holds the replay at `+0x28`.
const GP_GAME: u32 = 0x848;
const GAME_REPLAY_HOLDER: u32 = 0x84;
#[cfg(test)]
const HOLDER_REPLAY: u32 = 0x28;

// The HUD messages (`RiderMetrix::hu_dfx`, `HudFx`): ids below `HUD_FIRST_SCANNED` are their own
// index.
const HUD_FIRST_SCANNED: i32 = 35;

// The computer's actor (`ComputerActorRider`): the ground motion's `_vb$6cRider` word
// (`handler + 0x18`, `OBJ_VBASE`) names the rider.
const CAR_RIDER: u32 = 0x18;
/// The control block: the desired speed, then the spin and flip analog values at `+0x48` /
/// `+0x4c`.
#[cfg(test)]
const CAR_DESIRED_SPEED: u32 = 0xdf0;
#[cfg(test)]
const CAR_SPIN: u32 = 0xdf0 + 0x48;
#[cfg(test)]
const CAR_FLIP: u32 = 0xdf0 + 0x4c;
#[cfg(test)]
const CAR_SPEED: u32 = 0xdf8;
/// The scripted pipe jump: the flag, its start and end points.
#[cfg(test)]
const CAR_TO_PIPE: u32 = 0xe1c;
#[cfg(test)]
const CAR_JUMP_START: u32 = 0xe50;
#[cfg(test)]
const CAR_JUMP_END: u32 = 0xe60;

/// `.lit4` constants (`gp - off`): the fast speed and the crouch while cruising; the margin
/// under the desired speed.
const LIT_FAST_SPEED: u32 = 0x7de4;
const LIT_CRUISE_CROUCH: u32 = 0x7de0;
const LIT_SPEED_MARGIN: u32 = 0x7e30;

// The path's (`AIPath`) events-in-range query (slot 1: `(this, buf, max)`, with the range in
// `f12` / `f13`; the number of events).
const PATH_SLOT_EVENTS: u32 = 1;
const MAX_EVENTS: u32 = 12;
/// Where `ThinkPrewind` resumes after the query call: the `pc` of its halt message.
const PREWIND_QUERY_RETURN: u32 = 0x0010_aacc;
const EVENT_SIZE: u32 = 0x10;
const EVENT_TYPE: u32 = 0;
/// The event's end parameter on the path.
const EVENT_PARAM_END: u32 = 0xc;
const EVENT_JUMP: u32 = 0x10;

// The pad words (`tPrewindCmd`).
const PAD_BUTTONS: u32 = 0;
const PAD_TURN: u32 = 4;
const BUTTON_BOOST: u32 = 0x4000;
const BUTTON_JUMP: u32 = 0x2000;
/// The 6-bit analog fields: the turn in word 1, spin and flip in word 0.
const FIELD_MASK: u32 = 0x3f;
const SPIN_SHIFT: u32 = 15;
const FLIP_SHIFT: u32 = 21;

// The crouch command (`tCruiseCmd`): a 6-bit field at the top of word 0.
const CROUCH_SHIFT: u32 = 26;
const CROUCH_KEEP: u32 = 0x03ff_ffff;

/// The guest memory `ThinkPrewind` lends its callees: 12 events (the path's query fills them),
/// then the point vec4 (`Path_GetPoint` fills it) and the steer target (`ComputeSteer` reads it);
/// 0x100 bytes, what the old frame gave them below its register saves.
const PREWIND_LEND: u32 = 0x100;
const PREWIND_VEC_OUT: u32 = 0xd0;
const PREWIND_VEC_TARGET: u32 = 0xe0;

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let lane = |i: usize| (v[i].0 as u128) << (32 * i);
    c.bus.write128(a, lane(0) | lane(1) | lane(2) | lane(3));
}

/// The size of the computer's own fields, lent to register-level callees.
const COMPUTER_FIELDS_LEN: u32 = 0x160;

fn sub4(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `void RiderBase_SetSubState(RiderBase* owner, int state)` (0x111538): leaves the old sub
/// state, stores the new one, enters it (handed the old one).
pub fn rider_base_set_sub_state(c: &mut Cpu, owner: u32, state: u32) -> R<()> {
    let at = owner.wrapping_add(RIDER_HANDLER_STATE);
    c.lend_at(&[at], |c| {
        crate::computer_6::call_rider_base_exit_sub_state(c, owner, state, 0)
    })?;
    let old = read_rider_handler_state(c, at, |x| x.control_state) as u32;
    with_rider_handler_state(c, at, |x| x.control_state = state as i32);
    c.lend_at(&[at], |c| {
        crate::computer_6::call_rider_base_enter_sub_state(c, owner, old, 0)
    })?;
    Ok(())
}

/// `void AI_SetRaceState(AI* ai, int state)` (0x113b10): a change keeps the previous state and
/// its object, then selects the new state (which installs its object).
pub fn ai_set_race_state(c: &mut Cpu, ai: u32, state: u32) -> R<()> {
    let (cur, obj) = c.read_object::<Ai, _>(ai, |a| (a.state as u32, a.handler));
    if state == cur {
        return Ok(());
    }
    {
        let a = c.object::<Ai>(ai);
        a.previous_state = cur as i32;
        a.previous_handler = obj;
    }
    crate::ai::call_ai_select_race_state(c, ai, state)?;
    Ok(())
}

/// `void AI_UpdateRaceState(AI* ai)` (0x113c20): a changed state exits the previous state's
/// object (if there is one) and enters the new one, then the previous state is forgotten; the
/// current state's object is updated every time. Each object is read again after the calls.
pub fn ai_update_race_state(c: &mut Cpu, ai: u32) -> R<()> {
    let (prev_state, state, prev_obj) =
        c.read_object::<Ai, _>(ai, |a| (a.previous_state, a.state, a.previous_handler));
    if prev_state != state {
        if prev_obj != 0 {
            gvcall(c, prev_obj, STATE_VTABLE, STATE_SLOT_EXIT, &[ai, prev_obj])?;
        }
        let obj = c.read_object::<Ai, _>(ai, |a| a.handler);
        gvcall(c, obj, STATE_VTABLE, STATE_SLOT_ENTER, &[ai, obj])?;
        let cur = c.read_object::<Ai, _>(ai, |a| a.state);
        let a = c.object::<Ai>(ai);
        a.previous_handler = 0;
        a.previous_state = cur;
    }
    let obj = c.read_object::<Ai, _>(ai, |a| a.handler);
    gvcall(c, obj, STATE_VTABLE, STATE_SLOT_UPDATE, &[ai, obj])?;
    Ok(())
}

/// `bool Rider_TryEnterFinishLine(cRider* rider)` (0x116378): once the finish time (`+0x470`) is
/// not negative (`c.le.s`: `-0` and denormals count as zero) the rider enters sub state 10.
pub fn rider_try_enter_finish_line(c: &mut Cpu, rider: u32) -> R<u32> {
    let finish = FpuF32::from_f32(read_rider(c, rider, |r| r.finish_time));
    if !FpuF32::ZERO.le(finish) {
        return Ok(0);
    }
    crate::rider_main_state::call_rider_set_sub_state(c, rider, SUB_STATE_FINISH)?;
    Ok(1)
}

/// `bool Rider_CheckResetPath(cRider* rider, int force, int reason)` (0x116120): a reset (the
/// player's, or a forced one with a `reason`) clears the power-up timers, shows the wrong-way
/// message for reasons 1 and 4, records whether the reset was automatic (the owner is read after
/// the message call), puts the rider into the reset states and tells the audio and the replay.
pub fn rider_check_reset_path(c: &mut Cpu, rider: u32, force: u32, reason: u32) -> R<u32> {
    if force == 0 && reason == 0 {
        return Ok(0);
    }
    with_rider(c, rider, |r| {
        r.power_up_boost_timer = 0.0;
        r.power_up_trick_timer = 0.0;
    });
    if reason == 1 || reason == 4 {
        let metrix = read_rider(c, rider, |r| r.metrix);
        crate::ridermetrix_7::call_show_wrong_way(c, metrix)?;
    }
    let owner = read_rider(c, rider, |r| r.rider_handler);
    with_reset_control(c, owner.wrapping_add(RESET_CONTROL), |x| {
        x.is_auto_reset = (reason != 0) as i32;
    });
    crate::rider_main_state::call_rider_set_sub_state(c, rider, SUB_STATE_RESET)?;
    crate::rider_main_state::call_rider_set_main_state(c, rider, MAIN_STATE_RESET)?;
    let audio = gcall(c, AUDIO_GET_INSTANCE, [])?;
    gcall(c, AUDIO_ON_RIDER_RESET, [audio, rider])?;
    let app = rd32(c, GP_BASE.wrapping_sub(GP_GAME));
    let module = rd32(c, app.wrapping_add(GAME_REPLAY_HOLDER));
    let replay = c.read_object::<GameModule, _>(module, |g| g.replay);
    let index = read_rider(c, rider, |r| r.ai_index) as u32;
    gcall(c, REPLAY_ON_RIDER_RESET, [replay, index])?;
    Ok(1)
}

/// `void RiderMetrix_RemoveHUDMessage(RiderMetrix* m, int id)` (0x1179e0): with an array of
/// messages: an id below 34 marks the entry at that index removed (`0x34` in its first word); a
/// larger id marks every entry from index 35 on that carries it (the array and the count are read
/// again every round).
pub fn rider_metrix_remove_hud_message(c: &mut Cpu, m: u32, id: u32) {
    let array = |c: &mut Cpu| read_metrix(c, m, |x| x.hu_dfx);
    let entry = |c: &mut Cpu, i: u32| array(c).wrapping_add(i.wrapping_mul(HudFx::STRIDE));
    if array(c) == 0 {
        return;
    }
    if (id as i32) < 34 {
        let at = entry(c, id);
        with_hud_fx(c, at, |x| x.id = HudFx::NULL);
        return;
    }
    let count = |c: &mut Cpu| read_metrix(c, m, |x| x.num_hu_dfx);
    if HUD_FIRST_SCANNED >= count(c) {
        return;
    }
    let mut i = HUD_FIRST_SCANNED;
    loop {
        let at = entry(c, i as u32);
        if read_hud_fx(c, at, |x| x.id) as u32 == id {
            with_hud_fx(c, at, |x| x.id = HudFx::NULL);
        }
        i = i.wrapping_add(1);
        if i >= count(c) {
            break;
        }
    }
}

/// `void ComputerActorRider_SetCruiseCrouch(ComputerActor* this, tCruiseCmd* cmd)` (0x10c0a8):
/// the crouch (0..31) as the top 6 bits of the command's first word: full below the fast speed
/// (the rider's velocity length, the VU0 `vsqrt`), the cruise crouch above it, none below
/// speed 20.
pub fn computer_actor_rider_set_cruise_crouch(c: &mut Cpu, this: u32, cmd: u32) {
    let fast = lit(c, LIT_FAST_SPEED);
    let rider = vbase(c, this.wrapping_add(CAR_RIDER));
    let speed = vlength(lanes(read_rider(c, rider, |r| r.velocity)));
    let mut crouch = lit(c, LIT_CRUISE_CROUCH);
    // `+0xdf8`: the computer's `mRiderDifficulty` word, which the old body named its speed.
    let own_speed = FpuF32::from_f32(read_computer_fields(
        c,
        this.wrapping_add(OWN_FIELDS),
        |x| x.rider_difficulty,
    ));
    if speed.lt(fast) {
        crouch = FpuF32::ONE;
    }
    if own_speed.lt(FpuF32::from_f32(20.0)) {
        crouch = FpuF32::ZERO;
    }
    let level = (crouch * FpuF32::from_f32(31.0)).to_i32() as u32;
    let word = rd32(c, cmd);
    wr32(c, cmd, (word & CROUCH_KEEP) | (level << CROUCH_SHIFT));
}

/// A 6-bit analog field of the prewind command: `value * 31` truncated.
fn analog(value: FpuF32) -> u32 {
    ((value * FpuF32::from_f32(31.0)).to_i32() as u32) & FIELD_MASK
}

/// `void ComputerActorRider_ThinkPrewind(ComputerActor* this, tPrewindCmd* pad)` (0x10aa70): the
/// computer's prewind command. The button word gets the boost bit when the velocity length is
/// under the desired speed less a margin. For a scripted pipe jump it gets the jump bit until the
/// rider is within 50 of the jump's length from its start, and that is all. Otherwise the first
/// jump event the path reports ahead of the rider (the path's query, `f12` / `f13` the range)
/// sets the jump bit, and the turn field of word 1 steers at the path point at the event's end
/// less half the vector from the rider to its look-ahead point; the spin and flip fields get the
/// control block's analog values. The query reports 0..=12 events (0 or less: none); more than
/// the 12 it was asked for halts.
pub fn computer_actor_rider_think_prewind(c: &mut Cpu, this: u32, pad: u32) -> R<()> {
    ssx3_game_base::scratch::lend(c, PREWIND_LEND, |c, buf| think_prewind(c, this, pad, buf))
}

fn think_prewind(c: &mut Cpu, this: u32, pad: u32, buf: u32) -> R<()> {
    // The rider's vbase word is set once by the constructors: read once (the old body read it
    // again after each call).
    let rider = vbase(c, this.wrapping_add(CAR_RIDER));
    let (path, dist, side) = read_rider(c, rider, |r| (r.ai_path, r.prev_path_param, r.path_param));
    c.f[12] = FpuF32::from_f32(dist).0;
    c.f[13] = (FpuF32::from_f32(side) + FpuF32::from_f32(50.0)).0;
    let n = path_vcall(c, path, PATH_SLOT_EVENTS, &[buf, MAX_EVENTS])? as i32;
    if n > MAX_EVENTS as i32 {
        (c.hooks.fatal)(
            c,
            PREWIND_QUERY_RETURN,
            "ComputerActorRider_ThinkPrewind: the path reports more events than the 12 asked for",
        );
        return Err(Unwound);
    }
    let buttons = pad.wrapping_add(PAD_BUTTONS);
    let own = this.wrapping_add(OWN_FIELDS);
    let desired = read_computer_fields(c, own, |x| x.desired_speed);
    let limit = FpuF32::from_f32(desired) - lit(c, LIT_SPEED_MARGIN);
    if vlength(lanes(read_rider(c, rider, |r| r.velocity))).lt(limit) {
        let w = rd32(c, buttons);
        wr32(c, buttons, w | BUTTON_BOOST);
    }

    let (to_pipe, start, end) = read_computer_fields(c, own, |x| {
        (x.to_pipe, lanes(x.start_jump_pos), lanes(x.end_jump_pos))
    });
    if to_pipe != 0 {
        let span = sub4(end, start);
        let from = sub4(lanes(read_rider(c, rider, |r| r.position)), start);
        if vlength(from).lt(vlength(span) - FpuF32::from_f32(50.0)) {
            let w = rd32(c, buttons);
            wr32(c, buttons, w | BUTTON_JUMP);
        }
        return Ok(());
    }

    let events = n.max(0) as u32;
    let jump =
        (0..events).find(|&i| rd32(c, buf.wrapping_add(i * EVENT_SIZE + EVENT_TYPE)) == EVENT_JUMP);
    if let Some(i) = jump {
        let w = rd32(c, buttons);
        wr32(c, buttons, w | BUTTON_JUMP);
        let (ahead, position) = read_rider(c, rider, |r| (r.path_pos, r.position));
        let diff = sub4(lanes(ahead), lanes(position));
        let half = diff.map(|lane| lane * VuF32::from_f32(0.5));
        let out = buf.wrapping_add(PREWIND_VEC_OUT);
        let target = buf.wrapping_add(PREWIND_VEC_TARGET);
        wrq(c, out, half);
        c.f[12] = rd32(c, buf.wrapping_add(i * EVENT_SIZE + EVENT_PARAM_END));
        c.peek_at(&[path], |c| {
            ssx3_game_bx::bxstringctor_3::call_path_get_point_at_distance(c, out, path, 0, c.f[12])
        })?;
        let point = rdq(c, out);
        wrq(c, target, sub4(point, half));
        c.lend_span(own, COMPUTER_FIELDS_LEN, |c| {
            crate::computer::call_computer_actor_rider_compute_steer(c, this, target)
        })?;
        let turn = analog(FpuF32(c.f[0]));
        let w = rd32(c, pad.wrapping_add(PAD_TURN));
        wr32(c, pad.wrapping_add(PAD_TURN), (w & !FIELD_MASK) | turn);
    }

    let (spin_axis, flip_axis) = read_computer_fields(c, own, |x| (x.spin_axis, x.flip_axis));
    let spin = analog(FpuF32::from_f32(spin_axis));
    let w = (rd32(c, buttons) & !(FIELD_MASK << SPIN_SHIFT)) | (spin << SPIN_SHIFT);
    wr32(c, buttons, w);
    let flip = analog(FpuF32::from_f32(flip_axis));
    let w = (w & !(FIELD_MASK << FLIP_SHIFT)) | (flip << FLIP_SHIFT);
    wr32(c, buttons, w);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back and return to it
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The same for a function with a word result.
fn done_word(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_rider_base_set_sub_state(c: &mut Cpu) {
    adapt(c, e_rider_base_set_sub_state)
}

fn e_rider_base_set_sub_state(c: &mut Cpu, a: &Args) -> Done {
    rider_base_set_sub_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ai_set_race_state(c: &mut Cpu) {
    adapt(c, e_ai_set_race_state)
}

fn e_ai_set_race_state(c: &mut Cpu, a: &Args) -> Done {
    ai_set_race_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ai_update_race_state(c: &mut Cpu) {
    adapt(c, e_ai_update_race_state)
}

fn e_ai_update_race_state(c: &mut Cpu, a: &Args) -> Done {
    ai_update_race_state(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_try_enter_finish_line(c: &mut Cpu) {
    adapt(c, e_rider_try_enter_finish_line)
}

fn e_rider_try_enter_finish_line(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_try_enter_finish_line(c, a.w(0))?))
}

fn a_rider_check_reset_path(c: &mut Cpu) {
    adapt(c, e_rider_check_reset_path)
}

fn e_rider_check_reset_path(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_check_reset_path(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_rider_metrix_remove_hud_message(c: &mut Cpu) {
    adapt(c, e_rider_metrix_remove_hud_message)
}

fn e_rider_metrix_remove_hud_message(c: &mut Cpu, a: &Args) -> Done {
    rider_metrix_remove_hud_message(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_computer_actor_rider_set_cruise_crouch(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_set_cruise_crouch)
}

fn e_computer_actor_rider_set_cruise_crouch(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_set_cruise_crouch(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_computer_actor_rider_think_prewind(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_think_prewind)
}

fn e_computer_actor_rider_think_prewind(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_think_prewind(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// RiderBase_SetSubState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_set_sub_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111538;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_set_sub_state)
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
        let r = rider_base_set_sub_state(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_SetCruiseCrouch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_set_cruise_crouch(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010c0a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_set_cruise_crouch)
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
        computer_actor_rider_set_cruise_crouch(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_SetRaceState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_set_race_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113b10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_set_race_state)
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
        let r = ai_set_race_state(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_UpdateRaceState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_update_race_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113c20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_update_race_state)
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
        let r = ai_update_race_state(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_CheckResetPath called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_check_reset_path(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00116120;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_check_reset_path)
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
        let r = rider_check_reset_path(c, x0, x1, x2);
        done_word(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_TryEnterFinishLine called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_try_enter_finish_line(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00116378;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_try_enter_finish_line)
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
        let r = rider_try_enter_finish_line(c, x0);
        done_word(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_RemoveHUDMessage called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_metrix_remove_hud_message(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001179e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_metrix_remove_hud_message)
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
        rider_metrix_remove_hud_message(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_aa70,
        a_computer_actor_rider_think_prewind,
        "ComputerActorRider_ThinkPrewind",
    ),
    (
        0x0010_c0a8,
        a_computer_actor_rider_set_cruise_crouch,
        "ComputerActorRider_SetCruiseCrouch",
    ),
    (
        0x0011_1538,
        a_rider_base_set_sub_state,
        "RiderBase_SetSubState",
    ),
    (0x0011_3b10, a_ai_set_race_state, "AI_SetRaceState"),
    (0x0011_3c20, a_ai_update_race_state, "AI_UpdateRaceState"),
    (
        0x0011_6120,
        a_rider_check_reset_path,
        "Rider_CheckResetPath",
    ),
    (
        0x0011_6378,
        a_rider_try_enter_finish_line,
        "Rider_TryEnterFinishLine",
    ),
    (
        0x0011_79e0,
        a_rider_metrix_remove_hud_message,
        "RiderMetrix_RemoveHUDMessage",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::cpu::sx;

    /// The path's vtable word (`PathCore::vtable`).
    const PATH_VTABLE: u32 = 0x34;

    const HUD_ARRAY: u32 = 0x1b0;
    const HUD_COUNT: u32 = 0x1b4;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, fill, put_vec};
    use ssx3_game_base::vbase::adopt_vbase;

    const SEEDS: u32 = 300;
    // The rider's fields the fixtures write raw.
    const RIDER_POS: u32 = 0x110;
    const RIDER_VELOCITY: u32 = 0x1e0;
    const RIDER_FINISH_TIME: u32 = 0x470;
    const RIDER_AHEAD: u32 = 0x490;
    const RIDER_PATH_DIST: u32 = 0x4c0;
    const RIDER_PATH_SIDE: u32 = 0x4c4;
    const RIDER_OWNER: u32 = 0x77c;
    const RIDER_PATH: u32 = 0xab8;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x7e8;
    const MAGIC: u32 = 0x4e38_a431;
    /// Where the wrappers store `v0`, and what the fakes answer and record.
    const RES: u32 = DATA + 0x6_8000;
    const AUDIO_ANS: u32 = RES + 4;
    const QUERY_N: u32 = RES + 8;
    const STEER_ANS: u32 = RES + 0xc;
    const REC_VEC: u32 = RES + 0x10;
    const QUERY_EVENTS: u32 = RES + 0x40;
    const POINT: u32 = RES + 0x100;
    /// The computer's actor, its rider, the path with its vtable, the pad words, the rider's owner.
    const THIS: u32 = DATA + 0x6_8400;
    const RIDER: u32 = DATA + 0x6_9400;
    const PATH: u32 = DATA + 0x6_a400;
    const VT: u32 = DATA + 0x6_a500;
    const PAD: u32 = DATA + 0x6_a600;
    const OWNER: u32 = DATA + 0x6_a700;
    /// The AI manager and two race-state objects.
    const AI: u32 = DATA + 0x6_ab00;
    const OBJ_A: u32 = DATA + 0x6_ac00;
    const OBJ_B: u32 = DATA + 0x6_ac40;
    /// The metrix, its message array, the game object chain of the replay.
    const METRIX: u32 = DATA + 0x6_ad00;
    const ARRAY: u32 = DATA + 0x6_b000;
    const GAME: u32 = DATA + 0x6_d400;
    const HOLDER: u32 = DATA + 0x6_d500;
    const CMD: u32 = DATA + 0x6_d600;
    /// A guest function with an override slot, used as the path's query method.
    const VMETH: u32 = 0x0011_d660;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    fn zero_stack(c: &mut Cpu) {
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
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

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_exit_sub s00 OVERRIDE_00111578 f_00111578__generated |_| 0;
        fake_enter_sub s00 OVERRIDE_00111630 f_00111630__generated |_| 0;
        fake_select_race s00 OVERRIDE_00113B48 f_00113b48__generated |_| 0;
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated |_| 0;
        fake_set_main s00 OVERRIDE_0011FE78 f_0011fe78__generated |_| 0;
        fake_wrong_way s00 OVERRIDE_0011A088 f_0011a088__generated |_| 0;
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated |c| c.bus.read32(AUDIO_ANS);
        fake_audio_reset s08 OVERRIDE_0029A220 f_0029a220__generated |_| 0;
        fake_replay_reset s07 OVERRIDE_00270970 f_00270970__generated |_| 0;
        fake_query s00 OVERRIDE_0011D660 f_0011d660__generated |c| {
            let buf = c.g[A1][0] as u32;
            for i in 0..48 {
                let w = c.bus.read32(QUERY_EVENTS + 4 * i);
                c.bus.write32(buf + 4 * i, w);
            }
            c.bus.read32(QUERY_N)
        };
        fake_point s07 OVERRIDE_0026AB20 f_0026ab20__generated |c| {
            let out = c.g[A0][0] as u32;
            for i in 0..4 {
                let w = c.bus.read32(POINT + 4 * i);
                c.bus.write32(out + 4 * i, w);
            }
            0
        };
        fake_steer s00 OVERRIDE_00100348 f_00100348__generated |c| {
            let vec = c.g[A1][0] as u32;
            for i in 0..4 {
                let w = c.bus.read32(vec + 4 * i);
                c.bus.write32(REC_VEC + 4 * i, w);
            }
            c.f[0] = c.bus.read32(STEER_ANS);
            0
        };
    }

    /// Wrap a body so its `v0` lands in RAM, where the oracle compares it.
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// A scrambled machine with the fakes armed and the stack window zeroed (the old bodies
    /// read stack words they never wrote), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                c.pc = entry;
                let salt = u64::from(entry & 0xffff);
                let mut r = fakes::machine(c, seed, 0x4e38_a431 ^ salt, 0);
                arm(c);
                zero_stack(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: the owner's sub state 0, 5 and anything (the old state reaches the enter call),
    // the new state 0, 5 and anything.
    #[test]
    fn rider_base_set_sub_state_boundary() {
        run(a_rider_base_set_sub_state, 0x0011_1538, &|c, r, _| {
            let rnd = r.next_u32();
            let old = pick(r, &[0, 5, rnd]);
            put32(c, OWNER + OWNER_SUB_STATE, old);
            let rnd = r.next_u32();
            let new = pick(r, &[0, 5, 9, rnd]);
            args(c, &[OWNER, new]);
        });
    }

    // Branches: the same state (nothing happens, the previous words stay), another one (the
    // previous state and object are kept, the selection runs with the old state in `a2`).
    #[test]
    fn ai_set_race_state_boundary() {
        run(a_ai_set_race_state, 0x0011_3b10, &|c, r, seed| {
            fill(c, r, AI, 0x28);
            let rnd = r.next_u32();
            let cur = pick(r, &[0, 1, 4, rnd]);
            put32(c, AI + AI_STATE, cur);
            let obj = r.next_u32();
            put32(c, AI + AI_STATE_OBJ, obj);
            let rnd = r.next_u32();
            let new = if seed % 3 == 0 {
                cur
            } else {
                pick(r, &[0, 2, 7, rnd])
            };
            args(c, &[AI, new]);
        });
    }

    // Branches: the previous state equal to the current (only the update virtual) or not, with a
    // previous object (the exit virtual first) or none; the objects' vtable slots (enter, exit,
    // update: three different targets) answer through the unregistered fake targets.
    #[test]
    fn ai_update_race_state_boundary() {
        fakes::boundary_mapped(
            a_ai_update_race_state,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0011_3c20;
                let mut r = fakes::machine(c, seed, 0x4e38_a431 ^ 0x3c20, 0);
                zero_stack(c);
                let vt = fakes::vtable(c, &mut r, &[8, 0x10, 0x18]);
                put32(c, OBJ_A, vt);
                put32(c, OBJ_B, vt);
                let cur = r.next_u32() % 6;
                put32(c, AI + AI_STATE, cur);
                let prev = if seed % 2 == 0 {
                    cur
                } else {
                    cur ^ (1 + r.next_u32() % 3)
                };
                put32(c, AI + AI_PREV_STATE, prev);
                put32(c, AI + AI_STATE_OBJ, OBJ_A);
                put32(
                    c,
                    AI + AI_PREV_STATE_OBJ,
                    if seed % 3 == 0 { 0 } else { OBJ_B },
                );
                args(c, &[AI]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: the finish time at the edges of `c.le.s` against zero (+0, -0, denormals of
    // both signs, +-1, the largest magnitudes) and random bits; the result is compared too.
    #[test]
    fn rider_try_enter_finish_line_boundary() {
        store_v0!(t, a_rider_try_enter_finish_line);
        run(t, 0x0011_6378, &|c, r, seed| {
            let time = match seed % 10 {
                0 => 0,
                1 => 0x8000_0000,
                2 => 1e-40f32.to_bits(),
                3 => (-1e-40f32).to_bits(),
                4 => 1.0f32.to_bits(),
                5 => (-1.0f32).to_bits(),
                6 => 0x7fff_ffff,
                7 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, RIDER + RIDER_FINISH_TIME, time);
            args(c, &[RIDER]);
        });
    }

    // Branches: neither forced nor a reason (0 and nothing written); a reason of 1 or 4 (the
    // wrong-way message first), other reasons (positive, negative: the 64-bit `sltu` makes any
    // nonzero reason count), the forced flag alone (reason 0: the automatic-reset word is 0);
    // the owner is read after the message call.
    #[test]
    fn rider_check_reset_path_boundary() {
        store_v0!(t, a_rider_check_reset_path);
        run(t, 0x0011_6120, &|c, r, _| {
            fill(c, r, RIDER, 0x230);
            put32(c, RIDER + RIDER_OWNER, OWNER);
            put32(c, OWNER + OWNER_AUTO_RESET, r.next_u32());
            put32(c, AUDIO_ANS, r.next_u32() | 1);
            put32(c, GAME_GP - GP_GAME, GAME);
            put32(c, GAME + GAME_REPLAY_HOLDER, HOLDER);
            put32(c, HOLDER + HOLDER_REPLAY, r.next_u32());
            let rnd = r.next_u32();
            let force = pick(r, &[0, 1, rnd]);
            let rnd = r.next_u32();
            let reason = pick(r, &[0, 1, 2, 4, 5, rnd, (-3i32) as u32]);
            args(c, &[RIDER, force, reason]);
        });
    }

    // Branches: no array; an id below 34 (including negative ones: the entry before the array);
    // larger ids with counts at, below and above 35 (the scan starts at index 35 and runs while
    // below the count), ids found in some of the entries and in none.
    #[test]
    fn rider_metrix_remove_hud_message_boundary() {
        fakes::boundary_mapped(
            a_rider_metrix_remove_hud_message,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0011_79e0;
                let mut r = fakes::machine(c, seed, 0x4e38_a431 ^ 0x79e0, 0);
                fill(c, &mut r, ARRAY - 0x400, 0x900);
                let id = pick(
                    &mut r,
                    &[
                        0,
                        1,
                        5,
                        33,
                        (-1i32) as u32,
                        (-3i32) as u32,
                        34,
                        35,
                        36,
                        100,
                        0x7fff_ffff,
                    ],
                );
                for i in 0..40 {
                    if r.next_u32() % 3 == 0 {
                        put32(c, ARRAY + i * HudFx::STRIDE, id);
                    }
                }
                put32(c, METRIX + HUD_ARRAY, if seed % 8 == 0 { 0 } else { ARRAY });
                let count = pick(&mut r, &[0, 1, 34, 35, 36, 37, 40, (-2i32) as u32]);
                put32(c, METRIX + HUD_COUNT, count);
                args(c, &[METRIX, id]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The `.lit4` constants the crouch reads (the test machine's RAM starts empty).
    fn crouch_constants(c: &mut Cpu) {
        put32(c, GAME_GP - LIT_FAST_SPEED, 833.3333f32.to_bits());
        put32(c, GAME_GP - LIT_CRUISE_CROUCH, 0.97f32.to_bits());
    }

    // Branches: the velocity length under, at and over the fast speed (full crouch below it, the
    // cruise crouch above), the actor's own speed under 20 (none), at 20 and above, edge
    // speeds (zero, denormal, negative); the command word's other bits are kept.
    #[test]
    fn computer_actor_rider_set_cruise_crouch_boundary() {
        fakes::boundary_mapped(
            a_computer_actor_rider_set_cruise_crouch,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0010_c0a8;
                let mut r = fakes::machine(c, seed, 0x4e38_a431 ^ 0xc0a8, 0);
                crouch_constants(c);
                put32(c, THIS + CAR_RIDER, RIDER);
                let speed = fpick(
                    &mut r,
                    &[0.0, 19.99, 20.0, 20.01, 100.0, -5.0, 1e-40, 500.0],
                );
                put32(c, THIS + CAR_SPEED, speed);
                let range = [0.0f32, 100.0, 600.0, 900.0, 2000.0][seed as usize % 5];
                let vel = if seed % 7 == 0 {
                    [833.3333f32.to_bits(), 0, 0, 0]
                } else {
                    [
                        r.f32(range),
                        r.f32(range),
                        r.f32(range),
                        if seed % 2 == 0 { 0 } else { r.f32(range) },
                    ]
                };
                put_vec(c, RIDER + RIDER_VELOCITY, vel);
                put32(c, CMD, r.next_u32());
                args(c, &[THIS, CMD]);
                // About half the seeds: the rider's vbase word is a typed `VbPtr`.
                if seed & 2 == 0 {
                    adopt_vbase(c, THIS + CAR_RIDER);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: the boost bit under and over the margin below the desired speed; the scripted
    // pipe jump (jump bit when near the start, none when far; the event query still runs and
    // nothing else is written); otherwise 0, 1, 2, 3, 6, 12 or fewer than none events with and
    // without a jump event (first or later; the steering call chain: path point, steer, the turn
    // field of word 1 from the answer's edges), the spin and flip analog values at their edges.
    // The reported counts stay within the 12 the query is asked for (more halts, see the next
    // test); the old body reads stack words past its buffer for more.
    #[test]
    fn computer_actor_rider_think_prewind_boundary() {
        fakes::boundary_mapped(
            a_computer_actor_rider_think_prewind,
            SEEDS,
            &prewind_machine,
            fakes::kernel_map,
            &[],
        );
    }

    // A query that reports more events than the 12 it was asked for halts at the query's return
    // address, before the command is touched, and leaves `sp` as it was.
    #[test]
    fn computer_actor_rider_think_prewind_halts_on_too_many_events() {
        let mut machine = crate::difftest::fresh();
        let c = &mut *machine;
        for n in [13u32, 100, 0x7fff_ffff] {
            prewind_machine(c, 3);
            put32(c, QUERY_N, n);
            c.cop0[0] = 0;
            c.hooks.fatal = |c, pc, _| {
                c.cop0[0] = 0xdead;
                c.cop0[1] = pc;
            };
            let pad = [rd32(c, PAD), rd32(c, PAD + 4)];
            let sp = c.g[SP][0];
            assert!(computer_actor_rider_think_prewind(c, THIS, PAD).is_err());
            assert_eq!(c.cop0[0], 0xdead);
            assert_eq!(c.cop0[1], PREWIND_QUERY_RETURN);
            assert_eq!([rd32(c, PAD), rd32(c, PAD + 4)], pad);
            assert_eq!(c.g[SP][0], sp);
        }
    }

    // The fixture of `ThinkPrewind`: a rider on a path whose query method is the fake at 0x11d660
    // (it answers `QUERY_N`, at most 12, and copies `QUERY_EVENTS`).
    fn prewind_machine(c: &mut Cpu, seed: u32) {
        c.pc = 0x0010_aa70;
        let mut r = fakes::machine(c, seed, 0x4e38_a431 ^ 0xaa70, 0);
        arm(c);
        zero_stack(c);
        fill(c, &mut r, THIS, 0x3a0);
        fill(c, &mut r, RIDER, 0x2b0);
        put32(c, GAME_GP - LIT_SPEED_MARGIN, 138.889f32.to_bits());
        put32(c, THIS + CAR_RIDER, RIDER);
        put32(c, RIDER + RIDER_PATH, PATH);
        put32(c, PATH + PATH_VTABLE, VT);
        c.bus.write16(VT + 8, (r.next_u32() % 16 * 4) as u16);
        put32(c, VT + 0xc, VMETH);
        let dist = r.edge_f32();
        put32(c, RIDER + RIDER_PATH_DIST, dist);
        let side = r.f32(100.0);
        put32(c, RIDER + RIDER_PATH_SIDE, side);
        let range = [0.0f32, 100.0, 600.0, 900.0, 2000.0][seed as usize % 5];
        let vel = [r.f32(range), r.f32(range), r.f32(range), 0];
        put_vec(c, RIDER + RIDER_VELOCITY, vel);
        let desired = fpick(&mut r, &[1000.0, 300.0, 0.0, -5.0, 150.0, 900.0]);
        put32(c, THIS + CAR_DESIRED_SPEED, desired);
        let pipe = if seed % 4 == 0 { r.next_u32() | 1 } else { 0 };
        put32(c, THIS + CAR_TO_PIPE, pipe);
        for at in [
            THIS + CAR_JUMP_START,
            THIS + CAR_JUMP_END,
            RIDER + RIDER_POS,
            RIDER + RIDER_AHEAD,
        ] {
            let v = [r.f32(200.0), r.f32(200.0), r.f32(200.0), 0];
            put_vec(c, at, v);
        }
        let spin = r.edge_f32();
        let flip = r.edge_f32();
        put32(c, THIS + CAR_SPIN, spin);
        put32(c, THIS + CAR_FLIP, flip);
        let n = pick(&mut r, &[(-2i32) as u32, 0, 1, 2, 3, 6, 12]);
        put32(c, QUERY_N, n);
        for i in 0..12 {
            let ty = pick(&mut r, &[0, 1, 5, 0x10, 0x10, 0x11, 0x0f]);
            put32(c, QUERY_EVENTS + 16 * i, ty);
            for w in 1..3 {
                let v = r.next_u32();
                put32(c, QUERY_EVENTS + 16 * i + 4 * w, v);
            }
            let param = r.f32(500.0);
            put32(c, QUERY_EVENTS + 16 * i + EVENT_PARAM_END, param);
        }
        for i in 0..4 {
            let v = r.f32(200.0);
            put32(c, POINT + 4 * i, v);
        }
        let steer = fpick(
            &mut r,
            &[
                0.0, 0.5, -0.5, 1.0, -1.0, 2.1, -3.7, 1.0e9, -1.0e9, 1e-40, 0.016,
            ],
        );
        put32(c, STEER_ANS, steer);
        put32(c, PAD, r.next_u32());
        put32(c, PAD + 4, r.next_u32());
        args(c, &[THIS, PAD]);
        // About half the seeds (not the halt test's 3): the rider's vbase word is a typed
        // `VbPtr`.
        if seed & 2 == 0 {
            adopt_vbase(c, THIS + CAR_RIDER);
        }
    }
}
