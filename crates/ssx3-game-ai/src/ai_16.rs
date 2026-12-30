//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-16`): the AI manager's reset, render-slot checks and replay load, the wipeout
//! end animation, the handplant sub-state's per-frame update, the spin sub-state's flip HUD blend
//! and the wipeout state's destructor.
//!
//! The riders are typed objects (`read_rider`/`with_rider`); the rider's vtable and destructor words
//! (`+0x6c0..`) stay raw. Every `_vb$6cRider` word (a list entry's `+0x18`, the parts' own) is read
//! with `vbase` (typed once the handler adopts its 31 words), once per call: no callee moves one.
//! The AI manager and the wipeout sub-states stay in guest RAM where the
//! register-level code still reads them, through the named offsets below; the handplant and
//! spin sub-states are the typed `HandplantControl` and `SpinControl`. Calls into code that is still
//! register-level (the rider methods, the animation controller, the metrics, the load-state
//! vtable slots, the destructors) are `gcall`/`gvcall`s by address, so the call logs match the
//! old bodies'.
//!
//! Floats: every value that reaches RAM or a branch goes through `FpuF32` (compares, add, sub,
//! mul, div, `abs`, `min`, `max`, `cvt.s.w`, `cvt.w.s`), in the old operation order. The float
//! arguments of the register-level callees (`f12`) are written where the old bodies write them
//! and nowhere else, because the callees read them and the boundary oracle compares them at every
//! call; the float results of the metrics calls are read from `f0` after the call.
//!
//! Tick rate: the handplant's per-frame step is `time scale * lit(gp - 0x7560)`, a `.lit4` entry
//! that follows the rate through `tick.rs` (`docs/plans/tick/t1-b.tsv`); it is loaded as it is.
//!
//! The wipeout state destructor builds two vtable copies on its own stack frame and points the
//! rider's `+0x6e8` / `+0x6c0` at them (when `flags == 0`); the typed body lends the copies as
//! guest memory (`scratch::lend`, the old layout), as the pointers are visible in RAM, and runs
//! its callees while they are lent.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers (apart from the destructor's table copies), the stale argument registers the
//! old bodies leave behind for callees that do not read them, `v0` leftovers of void functions,
//! the FPU condition bit and the scratch FPU registers the old bodies leave behind.

use crate::abi::{ret, set_fret};
use crate::ai::{RiderList, list_count, list_get};
use crate::call::{Unwound, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{read_sequence, with_sequence};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::Ai;
use ssx3_game_base::race::rider_handler::{
    read_handplant_control, read_spin_control, with_handplant_control,
};
use ssx3_game_base::race::{read_air_predictor, read_rider, with_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Guest data. ---------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `.lit4` constants (offsets from `gp`) the handplant update loads: the step, the stick scale,
/// the lean limit, the lean scale and the left-lean exit threshold.
const LIT_HP_STEP: i32 = -0x7560;
const LIT_HP_STICK_SCALE: i32 = -0x755c;
const LIT_HP_LEAN_LIMIT: i32 = -0x7558;
const LIT_HP_LEAN_SCALE: i32 = -0x7554;
const LIT_HP_EXIT_LEFT: i32 = -0x7550;
/// `.lit4` constants the spin HUD blend loads: the wrap scale, the distance scale, the mirror
/// scale and the output scale.
const LIT_SPIN_WRAP: i32 = -0x72f8;
const LIT_SPIN_DISTANCE: i32 = -0x72f4;
const LIT_SPIN_MIRROR: i32 = -0x72f0;
const LIT_SPIN_OUT: i32 = -0x72ec;

/// The data page the state destructors build their table addresses from (`lui 0x460000`), the
/// table (`- 0x6850`) the rider's `+0x6e8` points at, the link (`- 0x6470`) for its `+0x6d0` and
/// the vtable (`- 0x6808`) for its `+0x6c0`.
const DATA_PAGE: u32 = 0x0046_0000;
const WIPEOUT_TABLE: u32 = DATA_PAGE - 0x6850;
const WIPEOUT_LINK: u32 = DATA_PAGE - 0x6470;
const WIPEOUT_VTABLE: u32 = DATA_PAGE - 0x6808;
/// The table copies of the destructor (the table, 0x48 bytes, at 0, the vtable, 0xb0 bytes, at
/// `+0x50`), lent as large as the old frame (0x130): the rider keeps their addresses, so they sit
/// where the old frame put them.
const DTOR_COPIES: u32 = 0x130;
/// The jump table of the end animation (`0x460000 - 0x7f20`): ten cases, entry k at
/// `0x12ded0 + 8k`; each case loads the anim id `399 + k` for the id `373 + k`.
const END_ANIM_FIRST: u32 = 0x175;
const END_ANIM_COUNT: u32 = 10;
const END_ANIM_DELTA: u32 = 0x18f - 0x175;

/// The AI manager (`cAI`) is a typed object (`ssx3_game_base::race::Ai`); the offsets below only
/// place the fixtures' words.
#[cfg(test)]
const AI_PLAYERS: u32 = 0x40;
#[cfg(test)]
const AI_PLAYER_COUNT: u32 = 0x7c;
#[cfg(test)]
const AI_COMPUTER_COUNT: u32 = 0x80;
#[cfg(test)]
const AI_ACTOR_COUNT: u32 = 0x84;
#[cfg(test)]
const AI_MISSION_COUNT: u32 = 0x88;
/// A list entry (a rider object, the rider handler): its ground motion's `_vb$6cRider`
/// (`+0x18`), the virtual base `cRider`.
const ENTRY_RIDER: u32 = 0x18;

/// The rider is a typed object (`ssx3_game_base::race::Rider`); the offsets here are the position
/// (`+0x110`, handed to a callee) and the object whose vtable sits at `+0x6c0` (the AI index
/// source; the destructor words `+0x6d0` and `+0x6e8` sit beside it), all raw by design.
const RIDER_POSITION: u32 = 0x110;
const RIDER_AI_INDEX_OBJECT: u32 = 0x6c0;
const RIDER_DTOR_LINK: u32 = 0x6d0;
const RIDER_DTOR_TABLE: u32 = 0x6e8;
/// The load-state interface's vtable (`+0xde8`).
const INTERFACE_VTABLE: u32 = 0xde8;
/// The air predictor: the two heights (`+0x98`, `+0xa0`) and the kind (`+0xac`).
/// An animation sequence: its two times (`+8`, `+0x10`), the rate written back (`+0x90`) and the
/// flag word (`+0xb0`).
const SEQ_FLAGS: u32 = 0xb0;

/// The handplant sub-state's `_vb$6cRider` (`+0x14`, handler `+0x384`: no field of the part).
const HP_RIDER: u32 = 0x14;
/// The handplant modes the update moves between: 1 landing, 2 boosted, 3 plain, 4..6 exit poses.
const MODE_LANDING: u32 = 1;
const MODE_BOOSTED: u32 = 2;
const MODE_PLAIN: u32 = 3;
/// The input flags: bit 13 (the handplant button).
const INPUT_HANDPLANT_BUTTON: u32 = 0x2000;
/// The main state the rider is grounded in, and the animations the handplant ends with.
const MAIN_STATE_GROUND: u32 = 5;
const ANIM_LANDING: u32 = 0x3d;
const ANIM_SPIN_OUT: u32 = 0x11f;
/// The wipeout sub-state (`cWipeoutControl`): its `_vb$6cRider` (`+0x80`, handler `+0x340`).
const WIPEOUT_SUB_RIDER: u32 = 0x80;
/// The wipeout state (`cWipeoutMotion`): its `_vb$6cRider` (`+0x40`, handler `+0x70`) and the
/// sphere tree (`+0x44`).
const STATE_RIDER: u32 = 0x40;
const STATE_SPHERE: u32 = 0x44;

const MINUS_ONE_BITS: u32 = 0xbf80_0000;

// --- Helpers. ------------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The handplant sub-state's type.
fn hp_type(c: &mut Cpu, this: u32) -> u32 {
    read_handplant_control(c, this, |h| h.handplant_type) as u32
}

/// The handplant sub-state's seconds spent.
fn hp_seconds(c: &mut Cpu, this: u32) -> FpuF32 {
    FpuF32::from_f32(read_handplant_control(c, this, |h| h.enter_sec))
}

fn set_hp_seconds(c: &mut Cpu, this: u32, v: FpuF32) {
    with_handplant_control(c, this, |h| h.enter_sec = v.to_f32());
}

/// A `.lit4` constant at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(rd32(c, GP_BASE.wrapping_add(off as u32)))
}

/// A float constant (`lui` + `mtc1` in the old bodies).
fn konst(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

// --- The AI manager. -----------------------------------------------------------------------------

/// The rider's lean (`mSlewed[8].cur`).
fn rider_lean(c: &mut Cpu, rider: u32) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[8].cur))
}

/// `void AI_ResetRidersDefault(cAI *ai)` (0x1289f0): `AI_ResetRiders(ai, 0)`.
pub fn ai_reset_riders_default(c: &mut Cpu, ai: u32) -> R<()> {
    crate::ai::call_ai_reset_riders(c, ai, 0)?;
    Ok(())
}

/// `int AI_ListedRidersHaveRenderSlots(cAI *ai)` (0x12aa78): 1 unless a listed rider (the
/// computers list, `+0x48`, count `+0x80`) is not safe to delete and its AI index (slot 7 of the
/// vtable at `rider + 0x6c0`) is in the special list. The count is read again after every entry.
pub fn ai_listed_riders_have_render_slots(c: &mut Cpu, ai: u32) -> R<u32> {
    let mut ok = 1;
    if list_count(c, ai, RiderList::Computers) > 0 {
        let mut i = 0u32;
        loop {
            let entry = list_get(c, ai, RiderList::Computers, i);
            let rider = vbase(c, entry + ENTRY_RIDER);
            let safe = crate::rider_5::call_rider_has_render_slot(c, rider)?;
            if safe == 0 {
                let entry = list_get(c, ai, RiderList::Computers, i);
                let rider = vbase(c, entry + ENTRY_RIDER);
                let index = gvcall(c, rider + RIDER_AI_INDEX_OBJECT, 0, 7, &[])?;
                let listed = crate::ai_17::call_ai_is_rider_in_special_list(c, index)?;
                if listed != 0 {
                    ok = 0;
                }
            }
            i += 1;
            if (i as i32) >= list_count(c, ai, RiderList::Computers) {
                break;
            }
        }
    }
    Ok(ok)
}

/// `int AI_MissionRidersHaveRenderSlots(cAI *ai)` (0x12adc0): 1 unless a mission rider (the list
/// at `+0x70`, count `+0x88`) is not safe to delete.
pub fn ai_mission_riders_have_render_slots(c: &mut Cpu, ai: u32) -> R<u32> {
    let mut ok = 1;
    if list_count(c, ai, RiderList::Missions) > 0 {
        let mut i = 0u32;
        loop {
            let entry = list_get(c, ai, RiderList::Missions, i);
            let rider = vbase(c, entry + ENTRY_RIDER);
            let safe = crate::rider_5::call_rider_has_render_slot(c, rider)?;
            if safe == 0 {
                ok = 0;
            }
            i += 1;
            if (i as i32) >= list_count(c, ai, RiderList::Missions) {
                break;
            }
        }
    }
    Ok(ok)
}

/// One list of `AI_LoadState`: every entry's rider reads its state back from the replay frame,
/// through slot 3 of the vtable of the object at `rider + 0x77c` (itself at `+0xde8`).
fn load_list(c: &mut Cpu, ai: u32, list: RiderList, frame: u32) -> R<()> {
    if list_count(c, ai, list) <= 0 {
        return Ok(());
    }
    let mut i = 0u32;
    loop {
        let entry = list_get(c, ai, list, i);
        let rider = vbase(c, entry + ENTRY_RIDER);
        let iface = read_rider(c, rider, |x| x.rider_handler);
        gvcall(c, iface, INTERFACE_VTABLE, 3, &[frame])?;
        i += 1;
        if (i as i32) >= list_count(c, ai, list) {
            return Ok(());
        }
    }
}

/// `void AI_LoadState(cAI *ai, ReplayFrame *frame)` (0x12b948): the frame's vtable slot 2 reads
/// the header (size 0x28), the race state is selected again (with the next state, then the
/// current one, after copying the state handler to the previous-handler word), the players,
/// computers and actors read their state from the frame, and the world painter loads its view
/// state.
pub fn ai_load_state(c: &mut Cpu, ai: u32, frame: u32) -> R<()> {
    // The frame's slot 2 streams the header (bytes 0..0x28) into the block: the view goes back.
    c.release_object(ai);
    gvcall(c, frame, 0, 2, &[ai, 0x28])?;
    let (next, state) = c.read_object::<Ai, _>(ai, |a| (a.previous_state as u32, a.state as u32));
    crate::ai::call_ai_select_race_state(c, ai, next)?;
    let handler = c.read_object::<Ai, _>(ai, |a| a.handler);
    c.object::<Ai>(ai).previous_handler = handler;
    crate::ai::call_ai_select_race_state(c, ai, state)?;
    load_list(c, ai, RiderList::Players, frame)?;
    load_list(c, ai, RiderList::Computers, frame)?;
    load_list(c, ai, RiderList::Actors, frame)?;
    ssx3_game_visualfx::angerfx_2::call_load_view_state(c, frame)?;
    Ok(())
}

// --- The wipeout. ----------------------------------------------------------------------------------

/// `void RiderWipeoutSub_PlayEndAnimB(RiderWipeoutSub *self)` (0x12de80): the current anim id of
/// the rider's animation controller (layer 2) is mapped to its end variant (373..=382 become
/// 399..=408; the jump table of the old body is the identity of that shift); when that changes
/// the id, the controller plays it with blend -1.0 (`f12`) and flag 0.
pub fn rider_wipeout_sub_play_end_anim_b(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + WIPEOUT_SUB_RIDER);
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let id = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, anim, 2)?;
    let case = id.wrapping_sub(END_ANIM_FIRST);
    if case < END_ANIM_COUNT {
        c.f[12] = MINUS_ONE_BITS;
        let anim = read_rider(c, rider, |x| x.rider_anim);
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(
            c,
            anim,
            id.wrapping_add(END_ANIM_DELTA),
            0,
            c.f[12],
        )?;
    }
    Ok(())
}

/// `RiderWipeoutState_dtor(this, flags)` (0x136ad0): point the rider's table words at the data
/// page (`+0x6e8` the table, `+0x6d0` the link, `+0x6c0` the vtable); with `flags == 0` the
/// destructor works on copies of those tables in lent guest memory (the table, 0x48 bytes, at
/// its base and the vtable, 0xb0 bytes, at `+0x50`, each with its halfword at `+8` shifted by
/// the distance between the state and the rider) and the rider points at the copies while the
/// callees run. Then the sphere tree is destroyed (flags 3) if there is one, the rider's
/// destructor runs for bit 1 of `flags` and the state itself is deleted for bit 0.
pub fn rider_wipeout_state_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let rider = vbase(c, this + STATE_RIDER);
    wr32(c, rider + RIDER_DTOR_TABLE, WIPEOUT_TABLE);
    wr32(c, rider + RIDER_DTOR_LINK, WIPEOUT_LINK);
    wr32(c, rider + RIDER_AI_INDEX_OBJECT, WIPEOUT_VTABLE);
    if flags != 0 {
        return wipeout_state_destroy(c, this, rider, flags);
    }
    ssx3_game_base::scratch::lend(c, DTOR_COPIES, |c, frame| {
        for k in 0..9u32 {
            let word = c.ld(WIPEOUT_TABLE + 8 * k);
            c.sd(frame + 8 * k, word);
        }
        wr32(c, rider + RIDER_DTOR_TABLE, frame);
        let shift = this.wrapping_sub(rider.wrapping_sub(0x70));
        let word8 = (c.lhu(WIPEOUT_TABLE + 8) as u32).wrapping_add(shift);
        c.sh(frame + 8, word8 as u64);
        let copy = frame + 0x50;
        for k in 0..22u32 {
            let word = c.ld(WIPEOUT_VTABLE + 8 * k);
            c.sd(copy + 8 * k, word);
        }
        wr32(c, rider + RIDER_AI_INDEX_OBJECT, copy);
        let word8 = (c.lhu(WIPEOUT_VTABLE + 8) as u32).wrapping_add(shift);
        c.sh(copy + 8, word8 as u64);
        wipeout_state_destroy(c, this, rider, flags)
    })
}

/// The destructor's calls: the sphere tree, the rider (bit 1 of `flags`), the state (bit 0).
fn wipeout_state_destroy(c: &mut Cpu, this: u32, rider: u32, flags: u32) -> R<()> {
    let sphere = rd32(c, this + STATE_SPHERE);
    if sphere != 0 {
        ssx3_game_intersect::riderspheretree::call_rider_sphere_tree_dtor(c, sphere, 3, 0, 0)?;
    }
    if flags & 2 != 0 {
        crate::rider_25::call_rider_dtor(c, rider, 0)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

// --- The spin sub-state. ----------------------------------------------------------------------------

/// `float RiderSpinSub_GetFlipHUDBlend(RiderSpinSub *self)` (0x136168): the HUD blend of the flip
/// indicator, from the spin value (`+0x1c`). The spin is wrapped to a fraction (`x * wrap + 0.5`,
/// truncated, minus one when that rounded down), its distance from the wrapped value (scaled by
/// the second constant) is taken in absolute value and scaled by the third, mirrored past 1.0
/// (`2 - x`), offset by 0.25, clamped at 0 and scaled by the fourth.
pub fn rider_spin_sub_get_flip_hud_blend(c: &mut Cpu, this: u32) -> FpuF32 {
    let spin = FpuF32::from_f32(read_spin_control(c, this, |s| s.cur_spin));
    let wrap = lit(c, LIT_SPIN_WRAP);
    let shifted = spin * wrap + konst(0.5);
    let truncated = FpuF32::from_i32(shifted.to_i32());
    let mut whole = truncated;
    if shifted.lt(truncated) {
        whole = truncated - FpuF32::ONE;
    }
    let distance = lit(c, LIT_SPIN_DISTANCE);
    let mirror = lit(c, LIT_SPIN_MIRROR);
    let mut x = (spin - whole * distance).abs() * mirror;
    if FpuF32::ONE.lt(x) {
        x = konst(2.0) - x;
    }
    x = x - konst(0.25);
    let out = lit(c, LIT_SPIN_OUT);
    x.max(FpuF32::ZERO) * out
}

// --- The handplant sub-state. -------------------------------------------------------------------------

/// `void RiderHandplantSub_HandleInput(RiderHandplantSub *self, const Input *in)` (0x132a30): the
/// per-frame update of the handplant sub-state. A reset in progress ends it. Landing mode (1)
/// waits for the landing animation, then starts the boosted (2) or the plain (3) handplant.
/// Boosted mode (2) steers the balance toward the stick and the lean toward the balance's sign
/// and then picks an exit pose (4, 5 or 6). In the other modes the handplant ends when the rider
/// is back on the ground or the animation has finished.
pub fn rider_handplant_sub_handle_input(c: &mut Cpu, this: u32, input: u32) -> R<()> {
    let flags = rd32(c, input);
    let rider = vbase(c, this + HP_RIDER);
    let reset_bit = ((flags as i32) >> 12) as u32 & 1;
    if crate::race_state::call_rider_check_reset_path(c, rider, reset_bit, 0)? != 0 {
        return Ok(());
    }
    match read_rider(c, rider, |x| x.handplant_mode) as u32 {
        MODE_LANDING => handplant_landing(c, this, input, rider),
        MODE_BOOSTED => handplant_boosted(c, this, input, rider),
        _ => handplant_other(c, rider),
    }
}

/// Landing mode: when the landing animation (layer 2) has finished, the boosted handplant starts
/// (mode 2, metrics kind 1) if the button is held and the handplant was not missed, else the
/// plain one (mode 3, kind 2); the metrics' boost amount is added to the rider and the
/// sub-state's animation is played; the seconds spent restart at zero.
fn handplant_landing(c: &mut Cpu, this: u32, input: u32, rider: u32) -> R<()> {
    let anim = read_rider(c, rider, |x| x.rider_anim);
    if ssx3_game_animation::anim_pose::call_anim_controller_is_layer_anim_finished(c, anim, 2)? == 0
    {
        return Ok(());
    }
    let flags = rd32(c, input);
    let boosted = flags & INPUT_HANDPLANT_BUTTON != 0
        && read_handplant_control(c, this, |h| h.is_missed_handplant) == 0;
    let (mode, kind) = if boosted {
        (MODE_BOOSTED, 1)
    } else {
        (MODE_PLAIN, 2)
    };
    with_rider(c, rider, |x| x.handplant_mode = mode as i32);
    let metrix = read_rider(c, rider, |x| x.metrix);
    crate::ridermetrix_3::call_start_handplant(c, metrix, kind)?;
    let amount = c.f[0];
    crate::computer_3::call_rider_add_boost(c, rider, 1, amount)?;
    let ty = hp_type(c, this);
    let mode = read_rider(c, rider, |x| x.handplant_mode) as u32;
    crate::ai_18::call_rider_handplant_sub_play_anim(c, this, mode, ty)?;
    with_handplant_control(c, this, |h| h.enter_sec = 0.0);
    Ok(())
}

/// Boosted mode: add the step to the seconds spent; with the button held and the lean inside
/// (-1, 1) the stick steers the balance and the lean, else the exit pose is chosen.
fn handplant_boosted(c: &mut Cpu, this: u32, input: u32, rider: u32) -> R<()> {
    let time_scale = FpuF32(read_rider(c, rider, |x| x.time_scale.to_bits()));
    let step_lit = lit(c, LIT_HP_STEP);
    let step = time_scale * step_lit;
    let seconds = hp_seconds(c, this);
    set_hp_seconds(c, this, seconds + step);
    let flags = rd32(c, input);
    if flags & INPUT_HANDPLANT_BUTTON != 0 {
        let lean = rider_lean(c, rider).abs();
        if lean.lt(FpuF32::ONE) {
            handplant_steer(c, this, rider, flags, step);
            return Ok(());
        }
    }
    handplant_exit_pose(c, this, rider)
}

/// The steering of the boosted handplant: the stick (flags bits 14..19, signed) scaled, mirrored
/// for fakie and for type 1, is the balance target (rate 5 steps; target and rate are stored on
/// the rider); the balance moves toward it by 3 steps; the lean target is the sign of the new
/// balance (the lean's own sign when the balance is zero), the lean rate blends two curves by the
/// lean's magnitude.
fn handplant_steer(c: &mut Cpu, this: u32, rider: u32, flags: u32, step: FpuF32) {
    let stick_scale = lit(c, LIT_HP_STICK_SCALE);
    let stick = ((flags << 12) as i32) >> 26;
    let fakie = read_rider(c, rider, |x| x.is_riding_fakie);
    let mut target = FpuF32::from_i32(stick) * stick_scale;
    if fakie != 0 {
        target = -target;
    }
    if hp_type(c, this) == 1 {
        target = -target;
    }
    let rate = step * konst(5.0);
    with_rider(c, rider, |x| x.slewed[7].target = target.to_f32());
    let reach = step * konst(3.0);
    with_rider(c, rider, |x| x.slewed[7].rate = rate.to_f32());
    let ahead = target + reach;
    let balance = FpuF32::from_f32(read_handplant_control(c, this, |h| h.cur_balance));
    let next = if ahead.lt(balance) {
        balance - reach
    } else {
        let behind = target - reach;
        if balance.lt(behind) {
            balance + reach
        } else {
            target
        }
    };
    with_handplant_control(c, this, |h| h.cur_balance = next.to_f32());
    let mut sign = next;
    if next.lt(FpuF32::ZERO) {
        sign = konst(-1.0);
    } else if FpuF32::ZERO.lt(next) {
        sign = konst(1.0);
    } else {
        let limit = lit(c, LIT_HP_LEAN_LIMIT);
        let seconds = hp_seconds(c, this);
        let lean = rider_lean(c, rider);
        if limit.lt(seconds) || !lean.eq_s(FpuF32::ZERO) {
            sign = if lean.lt(FpuF32::ZERO) {
                konst(-1.0)
            } else {
                konst(1.0)
            };
        }
    }
    let seconds = hp_seconds(c, this);
    let lean_scale = lit(c, LIT_HP_LEAN_SCALE);
    let one = FpuF32::ONE;
    let blend = (seconds * lean_scale).min(one);
    let lean = rider_lean(c, rider);
    let rest = one - blend;
    let magnitude = lean.abs();
    let high = blend * konst(5.5);
    with_rider(c, rider, |x| x.slewed[8].target = sign.to_f32());
    let low = blend * konst(4.0);
    let weighted = rest * konst(1.5);
    let inverse = one - magnitude;
    let low = low + rest;
    let high = high + weighted;
    let low = low * inverse;
    let high = high * magnitude;
    let lean_rate = (high + low) * step;
    with_rider(c, rider, |x| x.slewed[8].rate = lean_rate.to_f32());
}

/// The exit pose of the boosted handplant: 6 on a rail spline with the lean inside (-0.25,
/// 0.25), 4 when the lean is below the left threshold, else 5; the board lean and the world
/// matrix are refreshed, the slewed values 0, 2 and 8 of the rider are zeroed and the
/// sub-state's animation is played for the new mode.
fn handplant_exit_pose(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    let rail = read_handplant_control(c, this, |h| h.is_rail_spline);
    let mut mode = 0;
    if rail != 0 {
        let lean = rider_lean(c, rider).abs();
        if lean.lt(konst(0.25)) {
            mode = 6;
        }
    }
    if mode == 0 {
        let left = lit(c, LIT_HP_EXIT_LEFT);
        let lean = rider_lean(c, rider);
        mode = if lean.lt(left) { 4 } else { 5 };
    }
    with_rider(c, rider, |x| x.handplant_mode = mode);
    crate::rider_8::call_rider_update_board_lean(c, rider, rider + RIDER_POSITION)?;
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;
    with_rider(c, rider, |x| {
        for k in [0, 2, 8] {
            let ch = &mut x.slewed[k];
            ch.cur = 0.0;
            ch.rate = 0.0;
            ch.target = 0.0;
        }
    });
    let ty = hp_type(c, this);
    let mode = read_rider(c, rider, |x| x.handplant_mode) as u32;
    crate::ai_18::call_rider_handplant_sub_play_anim(c, this, mode, ty)?;
    Ok(())
}

/// The plain handplant (and every mode but 1 and 2): when the rider is in the ground state (5)
/// the metrics finish the handplant, the boost is added and the main state is set to 1; then, if
/// the layer-2 sequence's flag test passes, a rail slide may start (and ends the update), or the
/// handplant ends (animation 0x3d, sub-state 0) when the rider is in main state 0; if the test
/// fails and the rider is in main state 1 the air predictor's landing rate is set; the update
/// ends with the animation check.
fn handplant_other(c: &mut Cpu, rider: u32) -> R<()> {
    let state = crate::rider_accessors::call_get_main_state(c, rider)?;
    if state == MAIN_STATE_GROUND {
        let metrix = read_rider(c, rider, |x| x.metrix);
        crate::ridermetrix_7::call_finish_handplant(c, metrix)?;
        let amount = c.f[0];
        crate::computer_3::call_rider_add_boost(c, rider, 1, amount)?;
        crate::rider_main_state::call_rider_set_main_state(c, rider, 1)?;
    }
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let sequence = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, 2)?;
    let flags = sequence.wrapping_add(SEQ_FLAGS);
    let flag = c.peek_at(&[flags], |c| {
        crate::handplantcontrol_6::call_flags64_test(c, flags, 1)
    })?;
    if flag != 0 {
        if crate::rider_2::call_rider_try_start_railslide(c, rider)? != 0 {
            return Ok(());
        }
        let state = crate::rider_accessors::call_get_main_state(c, rider)?;
        if state == 0 {
            return handplant_end(c, rider, ANIM_LANDING, 0);
        }
    } else {
        let state = crate::rider_accessors::call_get_main_state(c, rider)?;
        if state == 1 {
            handplant_set_landing_rate(c, rider)?;
        }
    }
    handplant_finish(c, rider)
}

/// The air predictor's landing rate: for the predictor kinds 1 and 3, when the descent
/// (`+0x98 - +0xa0`) is positive, the layer-2 sequence's rate (`+0x90`) becomes
/// `(end - start) / descent`, at least 0.5 and at most 2.0.
fn handplant_set_landing_rate(c: &mut Cpu, rider: u32) -> R<()> {
    let air = read_rider(c, rider, |x| x.air_predictor);
    let kind = read_air_predictor(c, air, |x| x.sim_state as u32);
    if kind != 1 && kind != 3 {
        return Ok(());
    }
    let air = read_rider(c, rider, |x| x.air_predictor);
    let (bottom, top) = read_air_predictor(c, air, |x| {
        (
            FpuF32::from_f32(x.cur_air_time),
            FpuF32::from_f32(x.total_air_time),
        )
    });
    let descent = top - bottom;
    if !FpuF32::ZERO.lt(descent) {
        return Ok(());
    }
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let sequence = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, 2)?;
    let (start, end) = read_sequence(c, sequence, |s| {
        (
            FpuF32::from_f32(s.sub_anims[0].time),
            FpuF32::from_f32(s.sub_anims[0].total_time),
        )
    });
    let rate = (end - start).div(descent);
    let half = konst(0.5);
    let clamped = if half.le(rate) {
        rate.min(konst(2.0))
    } else {
        half
    };
    with_sequence(c, sequence, |s| s.time_scale = clamped.to_f32());
    Ok(())
}

/// The end of a handplant: play `anim_id` (blend -1.0 in `f12`, flag 0) on the rider's
/// animation controller and set the rider's sub-state.
fn handplant_end(c: &mut Cpu, rider: u32, anim_id: u32, sub_state: u32) -> R<()> {
    c.f[12] = MINUS_ONE_BITS;
    let anim = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim, anim_id, 0, c.f[12])?;
    crate::rider_main_state::call_rider_set_sub_state(c, rider, sub_state)?;
    Ok(())
}

/// The animation check that ends the plain handplant: once layer 2's animation has finished, the
/// rider in main state 1 plays animation 0x11f and goes to sub-state 4, any other rider plays
/// 0x3d and goes to sub-state 0.
fn handplant_finish(c: &mut Cpu, rider: u32) -> R<()> {
    let anim = read_rider(c, rider, |x| x.rider_anim);
    if ssx3_game_animation::anim_pose::call_anim_controller_is_layer_anim_finished(c, anim, 2)? == 0
    {
        return Ok(());
    }
    let state = crate::rider_accessors::call_get_main_state(c, rider)?;
    if state == 1 {
        handplant_end(c, rider, ANIM_SPIN_OUT, 4)
    } else {
        handplant_end(c, rider, ANIM_LANDING, 0)
    }
}

// --- Adapters. ---------------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ai_reset_riders_default(c: &mut Cpu) {
    adapt(c, e_ai_reset_riders_default)
}

fn e_ai_reset_riders_default(c: &mut Cpu, a: &Args) -> Done {
    ai_reset_riders_default(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_listed_riders_have_render_slots(c: &mut Cpu) {
    adapt(c, e_ai_listed_riders_have_render_slots)
}

fn e_ai_listed_riders_have_render_slots(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ai_listed_riders_have_render_slots(c, a.w(0))?))
}

fn a_ai_mission_riders_have_render_slots(c: &mut Cpu) {
    adapt(c, e_ai_mission_riders_have_render_slots)
}

fn e_ai_mission_riders_have_render_slots(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ai_mission_riders_have_render_slots(c, a.w(0))?))
}

fn a_ai_load_state(c: &mut Cpu) {
    adapt(c, e_ai_load_state)
}

fn e_ai_load_state(c: &mut Cpu, a: &Args) -> Done {
    ai_load_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_wipeout_sub_play_end_anim_b(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_play_end_anim_b)
}

fn e_rider_wipeout_sub_play_end_anim_b(c: &mut Cpu, a: &Args) -> Done {
    rider_wipeout_sub_play_end_anim_b(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_handplant_sub_handle_input(c: &mut Cpu) {
    adapt(c, e_rider_handplant_sub_handle_input)
}

fn e_rider_handplant_sub_handle_input(c: &mut Cpu, a: &Args) -> Done {
    rider_handplant_sub_handle_input(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_wipeout_state_dtor(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_state_dtor)
}

fn e_rider_wipeout_state_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_wipeout_state_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_spin_sub_get_flip_hud_blend(c: &mut Cpu) {
    adapt(c, e_rider_spin_sub_get_flip_hud_blend)
}

fn e_rider_spin_sub_get_flip_hud_blend(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::fpu(rider_spin_sub_get_flip_hud_blend(c, this)))
}

/// The replacements of this unit: (address, adapter, name).
/// RiderSpinSub_GetFlipHUDBlend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_spin_sub_get_flip_hud_blend(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00136168;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_spin_sub_get_flip_hud_blend)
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
        let blend = rider_spin_sub_get_flip_hud_blend(c, this);
        set_fret(c, blend);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderWipeoutState_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_wipeout_state_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00136ad0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_wipeout_state_dtor)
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
        let r = rider_wipeout_state_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_89f0,
        a_ai_reset_riders_default,
        "AI_ResetRidersDefault",
    ),
    (
        0x0012_aa78,
        a_ai_listed_riders_have_render_slots,
        "AI_ListedRidersHaveRenderSlots",
    ),
    (
        0x0012_adc0,
        a_ai_mission_riders_have_render_slots,
        "AI_MissionRidersHaveRenderSlots",
    ),
    (0x0012_b948, a_ai_load_state, "AI_LoadState"),
    (
        0x0012_de80,
        a_rider_wipeout_sub_play_end_anim_b,
        "RiderWipeoutSub_PlayEndAnimB",
    ),
    (
        0x0013_2a30,
        a_rider_handplant_sub_handle_input,
        "RiderHandplantSub_HandleInput",
    ),
    (
        0x0013_6168,
        a_rider_spin_sub_get_flip_hud_blend,
        "RiderSpinSub_GetFlipHUDBlend",
    ),
    (
        0x0013_6ad0,
        a_rider_wipeout_state_dtor,
        "RiderWipeoutState_dtor",
    ),
];

#[cfg(test)]
mod tests {
    /// Sequence offsets the fixtures write raw.
    const SEQ_START: u32 = 0x08;
    const SEQ_END: u32 = 0x10;
    /// The air predictor's word at this offset (the fixtures write it raw).
    const AIR_HEIGHT_TOP: u32 = 0x98;
    /// The air predictor's word at this offset (the fixtures write it raw).
    const AIR_HEIGHT_BOTTOM: u32 = 0xa0;
    /// The air predictor's word at this offset (the fixtures write it raw).
    const AIR_KIND: u32 = 0xac;
    /// The handplant sub-state: the seconds spent (`+0`), the balance (`+4`), the missed flag
    /// (`+8`), the rail-spline flag (`+0xc`) and the type (`+0x10`); the spin sub-state's spin
    /// value (`+0x1c`).
    const HP_ENTER_SEC: u32 = 0x00;
    const HP_BALANCE: u32 = 0x04;
    const HP_MISSED: u32 = 0x08;
    const HP_RAIL_SPLINE: u32 = 0x0c;
    const HP_TYPE: u32 = 0x10;
    const SPIN_VALUE: u32 = 0x1c;

    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    const SEEDS: u32 = 150;

    /// Half the seeds: the `_vb$6cRider` words at `words` are live typed words with wrong bytes
    /// behind them (after every raw write of the fixture), so a raw read of one fails the test.
    fn stale_vbases(c: &mut Cpu, r: &mut Rng, words: &[u32]) {
        if r.next_u32() % 2 == 1 {
            for &w in words {
                adopt_stale::<VbPtr>(c, w);
            }
        }
    }

    /// The list entries' words.
    fn stale_entries(c: &mut Cpu, r: &mut Rng) {
        let words: Vec<u32> = (0..6).map(|k| entry_of(k) + ENTRY_RIDER).collect();
        stale_vbases(c, r, &words);
    }
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6160;
    const MAGIC: u32 = 0x5e07_0016;
    /// The call counter and the scripts of results the faked callees answer from: integer
    /// results (`v0`) and float results (`f0`); where the wrappers store a result.
    const COUNTER: u32 = DATA + 0x10000;
    const SCRIPT: u32 = DATA + 0x10040;
    const FSCRIPT: u32 = DATA + 0x10080;
    const RESULT: u32 = DATA + 0x100c0;
    /// Fixture data.
    const AI: u32 = DATA + 0x11000;
    const ENTRIES: u32 = DATA + 0x12000;
    const RIDERS: u32 = DATA + 0x14000;
    const RIDER_STRIDE: u32 = 0x1000;
    /// The rider offsets the fixtures place their words at.
    const RIDER_LEAN: u32 = 0x250;
    const RIDER_TIME_SCALE: u32 = 0x300;
    const RIDER_FAKIE: u32 = 0x320;
    const RIDER_MODE: u32 = 0x32c;
    const RIDER_LOAD_INTERFACE: u32 = 0x77c;
    const RIDER_ANIM: u32 = 0x784;
    const RIDER_AIR: u32 = 0x788;
    const RIDER_METRIX: u32 = 0x790;
    const VT_INDEX: u32 = DATA + 0x1b000;
    const IFACE: u32 = DATA + 0x1c000;
    const VT_IFACE: u32 = DATA + 0x1d000;
    const FRAME: u32 = DATA + 0x1e000;
    const VT_FRAME: u32 = DATA + 0x1e100;
    const SEQS: u32 = DATA + 0x1f000;
    const SUB: u32 = DATA + 0x20000;
    const INPUT: u32 = DATA + 0x20400;
    const AIRP: u32 = DATA + 0x21000;
    const METRIX: u32 = DATA + 0x21200;
    const ANIMS: u32 = DATA + 0x22000;
    const SPHERE: u32 = DATA + 0x23000;
    /// A guest function with an override slot, used as the vtable method.
    const VMETH: u32 = 0x0011_d660;
    /// The jump table of the end animation.
    const END_ANIM_TABLE: u32 = DATA_PAGE - 0x7f20;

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

    fn entry_of(k: u32) -> u32 {
        ENTRIES + 0x40 * (k % 6)
    }

    fn rider(k: u32) -> u32 {
        RIDERS + RIDER_STRIDE * (k % 6)
    }

    /// A float from a pool of the values the bodies compare against: zeros of both signs, a
    /// denormal, halves, quarters and their neighbours, ones, twos, threes, the frame step.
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
                0x3e80_0000,
                0xbe80_0000,
                0x3e7f_ffff,
                0x3e80_0001,
                0x3dcc_cccd,
                0x3f7f_ffff,
                0x3f80_0001,
                0x4000_0000,
                0xc000_0000,
                0x4040_0000,
                0x3fc0_0000,
                0x4120_0000,
                0x3c88_8889,
            ],
        )
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ----------------------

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

    /// `AnimController_GetLayerSequence` answers a pointer to one of the fixture sequences.
    fn sequence(c: &mut Cpu) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        answer(c, SEQS + 0x100 * (n % 4))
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

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_reset_riders scripted s00 OVERRIDE_001297C8 f_001297c8__generated;
        fake_has_render_slot scripted s00 OVERRIDE_0011C0E0 f_0011c0e0__generated;
        fake_special_list scripted s00 OVERRIDE_0012A1F0 f_0012a1f0__generated;
        fake_select_race scripted s00 OVERRIDE_00113B48 f_00113b48__generated;
        fake_view_state scripted s09 OVERRIDE_002EF2D8 f_002ef2d8__generated;
        fake_vmeth scripted s00 OVERRIDE_0011D660 f_0011d660__generated;
        fake_layer_anim_id scripted s10 OVERRIDE_00312AA0 f_00312aa0__generated;
        fake_play_anim scripted s10 OVERRIDE_003128E8 f_003128e8__generated;
        fake_layer_finished scripted s10 OVERRIDE_00312AE8 f_00312ae8__generated;
        fake_layer_sequence sequence s10 OVERRIDE_00311B20 f_00311b20__generated;
        fake_sphere_dtor scripted s10 OVERRIDE_00329970 f_00329970__generated;
        fake_rider_dtor scripted s00 OVERRIDE_0011B978 f_0011b978__generated;
        fake_delete scripted s10 OVERRIDE_00317E50 f_00317e50__generated;
        fake_reset_path scripted s00 OVERRIDE_00116120 f_00116120__generated;
        fake_main_state scripted s00 OVERRIDE_0011FE98 f_0011fe98__generated;
        fake_set_main scripted s00 OVERRIDE_0011FE78 f_0011fe78__generated;
        fake_set_sub scripted s00 OVERRIDE_0011FEC8 f_0011fec8__generated;
        fake_start_handplant scripted_f s00 OVERRIDE_00119BF0 f_00119bf0__generated;
        fake_finish_handplant scripted_f s00 OVERRIDE_00119C38 f_00119c38__generated;
        fake_add_boost scripted s00 OVERRIDE_0010E098 f_0010e098__generated;
        fake_play_handplant_anim scripted s01 OVERRIDE_00132FB8 f_00132fb8__generated;
        fake_board_lean scripted s00 OVERRIDE_0011FA10 f_0011fa10__generated;
        fake_world_matrix scripted s00 OVERRIDE_0011E098 f_0011e098__generated;
        fake_flags_test scripted s01 OVERRIDE_001446A0 f_001446a0__generated;
        fake_try_railslide scripted s00 OVERRIDE_00106848 f_00106848__generated;
    }

    /// A scrambled machine at `entry` (the dispatcher-shaped twins need `pc`), the fakes armed
    /// with scripts of results, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0016 ^ entry as u64, 0);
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
    /// compare against (1, 2, 3, 5, -1) and a sign bit; the float results from the pool.
    fn script(c: &mut Cpu, r: &mut Rng) {
        for i in 0..16 {
            let v = if r.next_u32() % 3 == 0 {
                0
            } else {
                pick(r, &[1, 2, 3, 5, 0x15, 0xffff_ffff, 0x8000_0000, 1, 5, 1])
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

    fn setf(c: &mut Cpu, r: &mut Rng, a: u32) {
        let v = fpool(r);
        put32(c, a, v);
    }

    /// The whole world of the fixtures: the AI object with counts that fit its lists (sometimes
    /// -1 or 0), the lists of entries, the riders with the fields the bodies read, the vtables
    /// and interfaces, the air predictor and sequences, the sub-state objects, the input and the
    /// `.lit4` constants.
    fn world(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, AI, 0x28);
        let cnt = |r: &mut Rng, max: u32| {
            if r.next_u32() % 9 == 0 {
                0xffff_ffffu32
            } else {
                r.next_u32() % (max + 1)
            }
        };
        let n = cnt(r, 2);
        put32(c, AI + AI_PLAYER_COUNT, n);
        let n = cnt(r, 5);
        put32(c, AI + AI_COMPUTER_COUNT, n);
        let n = cnt(r, 5);
        put32(c, AI + AI_ACTOR_COUNT, n);
        // The game loads at most one mission rider (`mission_rider` is one word).
        let n = cnt(r, 1);
        put32(c, AI + AI_MISSION_COUNT, n);
        for i in 0..15 {
            let k = i + r.next_u32() % 3;
            put32(c, AI + AI_PLAYERS + 4 * i, entry_of(k));
        }
        for k in 0..6 {
            let e = entry_of(k);
            fill(c, r, e, 0x10);
            put32(c, e + ENTRY_RIDER, rider(k));
            let p = rider(k);
            fill(c, r, p, 0x400);
            put32(c, p + RIDER_AI_INDEX_OBJECT, VT_INDEX);
            put32(c, p + RIDER_LOAD_INTERFACE, IFACE);
            put32(c, p + RIDER_ANIM, ANIMS + 0x100 * k);
            put32(c, p + RIDER_AIR, AIRP);
            put32(c, p + RIDER_METRIX, METRIX);
            let v = pick(r, &[1, 1, 2, 2, 2, 3, 0, 5, 4, 6]);
            put32(c, p + RIDER_MODE, v);
            let v = pick(r, &[0, 0, 1]);
            put32(c, p + RIDER_FAKIE, v);
            setf(c, r, p + RIDER_TIME_SCALE);
            setf(c, r, p + RIDER_LEAN);
            fill(c, r, ANIMS + 0x100 * k, 0x20);
        }
        let d = delta(r);
        fill(c, r, VT_INDEX, 0x20);
        c.bus.write16(VT_INDEX + 0x38, d as u16);
        put32(c, VT_INDEX + 0x3c, VMETH);
        fill(c, r, IFACE, 0x380);
        put32(c, IFACE + INTERFACE_VTABLE, VT_IFACE);
        let d = delta(r);
        fill(c, r, VT_IFACE, 0x20);
        c.bus.write16(VT_IFACE + 0x18, d as u16);
        put32(c, VT_IFACE + 0x1c, VMETH);
        let d = delta(r);
        put32(c, FRAME, VT_FRAME);
        fill(c, r, VT_FRAME, 8);
        c.bus.write16(VT_FRAME + 0x10, d as u16);
        put32(c, VT_FRAME + 0x14, VMETH);
        // The air predictor (kinds 1 and 3 reach the landing rate) and the sequences.
        fill(c, r, AIRP, 0x40);
        let v = pick(r, &[1, 3, 0, 2, 1, 3]);
        put32(c, AIRP + AIR_KIND, v);
        setf(c, r, AIRP + AIR_HEIGHT_TOP);
        setf(c, r, AIRP + AIR_HEIGHT_BOTTOM);
        for k in 0..4 {
            let s = SEQS + 0x100 * k;
            fill(c, r, s, 0x40);
            setf(c, r, s + SEQ_START);
            setf(c, r, s + SEQ_END);
        }
        // The sub-state objects: one serves the handplant (rider `+0x14`), the wipeout sub-state
        // (`+0x80`), the wipeout state (`+0x40`, sphere `+0x44`) and the spin sub-state (`+0x1c`).
        fill(c, r, SUB, 0x40);
        let k = r.next_u32() % 6;
        put32(c, SUB + HP_RIDER, rider(k));
        put32(c, SUB + WIPEOUT_SUB_RIDER, rider(k));
        put32(c, SUB + STATE_RIDER, rider(k));
        let v = pick(r, &[0, SPHERE]);
        put32(c, SUB + STATE_SPHERE, v);
        for off in [HP_ENTER_SEC, HP_BALANCE, SPIN_VALUE] {
            setf(c, r, SUB + off);
        }
        let v = pick(r, &[0, 0, 1]);
        put32(c, SUB + HP_MISSED, v);
        let v = pick(r, &[0, 1]);
        put32(c, SUB + HP_RAIL_SPLINE, v);
        let v = pick(r, &[0, 1, 2]);
        put32(c, SUB + HP_TYPE, v);
        // The input: the handplant button on half the time, the other bits random.
        let mut f = r.next_u32();
        if r.next_u32() % 2 == 0 {
            f |= INPUT_HANDPLANT_BUTTON;
        } else {
            f &= !INPUT_HANDPLANT_BUTTON;
        }
        put32(c, INPUT, f);
        // The `.lit4` constants.
        for off in [
            LIT_HP_STEP,
            LIT_HP_STICK_SCALE,
            LIT_HP_LEAN_LIMIT,
            LIT_HP_LEAN_SCALE,
            LIT_HP_EXIT_LEFT,
            LIT_SPIN_WRAP,
            LIT_SPIN_DISTANCE,
            LIT_SPIN_MIRROR,
            LIT_SPIN_OUT,
        ] {
            setf(c, r, GAME_GP.wrapping_add(off as u32));
        }
        // Realistic constants half the time: the step 1/60, a small stick scale, the lean scale
        // and the exit threshold.
        if r.next_u32() % 2 == 0 {
            put32(c, GAME_GP.wrapping_add(LIT_HP_STEP as u32), 0x3c88_8889);
            put32(
                c,
                GAME_GP.wrapping_add(LIT_HP_STICK_SCALE as u32),
                0x3d4c_cccd,
            );
            put32(
                c,
                GAME_GP.wrapping_add(LIT_HP_LEAN_SCALE as u32),
                0x3f80_0000,
            );
            put32(
                c,
                GAME_GP.wrapping_add(LIT_HP_EXIT_LEFT as u32),
                0xbe4c_cccd,
            );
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
        ($test:ident, $addr:expr, $shard:ident :: $gen:ident, $adapter:ident, |$c:ident, $r:ident| $fix:expr) => {
            #[test]
            fn $test() {
                run($adapter, $addr, SEEDS, &|$c, $r| $fix);
            }
        };
    }

    // --- The AI manager. -------------------------------------------------------------------------

    // The reset call (its scripted answer is ignored).
    boundary_test!(
        ai_reset_riders_default_boundary,
        0x0012_89f0,
        s00::f_001289f0__generated,
        a_ai_reset_riders_default,
        |c, r| {
            world(c, r);
            args(c, &[AI]);
        }
    );

    wrapped_v0!(new_listed, a_ai_listed_riders_have_render_slots);
    wrapped_v0!(new_mission, a_ai_mission_riders_have_render_slots);

    // Branches: no entries or a negative count (1), entries safe to delete (skipped) or not (the
    // vtable call, then the special-list answer zero or not: 1 or 0), several entries.
    #[test]
    fn ai_listed_riders_have_render_slots_boundary() {
        run(new_listed, 0x0012_aa78, SEEDS, &|c, r| {
            world(c, r);
            stale_entries(c, r);
            args(c, &[AI]);
        });
    }

    // Branches: no mission riders or a negative count (1), riders safe (1) or one not (0).
    #[test]
    fn ai_mission_riders_have_render_slots_boundary() {
        run(new_mission, 0x0012_adc0, SEEDS, &|c, r| {
            world(c, r);
            stale_entries(c, r);
            args(c, &[AI]);
        });
    }

    // Branches: each list empty, negative or filled (the header call, the two state selections,
    // the three lists in order, the view state).
    boundary_test!(
        ai_load_state_boundary,
        0x0012_b948,
        s00::f_0012b948__generated,
        a_ai_load_state,
        |c, r| {
            world(c, r);
            stale_entries(c, r);
            args(c, &[AI, FRAME]);
        }
    );

    // --- The wipeout. ----------------------------------------------------------------------------

    // Branches: the anim id inside 373..=382 (each case, and the two ids next to it) or outside
    // (nothing is played).
    boundary_test!(
        rider_wipeout_sub_play_end_anim_b_boundary,
        0x0012_de80,
        s00::f_0012de80__generated,
        a_rider_wipeout_sub_play_end_anim_b,
        |c, r| {
            world(c, r);
            for k in 0..10 {
                put32(c, END_ANIM_TABLE + 4 * k, 0x0012_ded0 + 8 * k);
            }
            let id = pick(
                r,
                &[
                    372,
                    373,
                    374,
                    375,
                    376,
                    377,
                    378,
                    379,
                    380,
                    381,
                    382,
                    383,
                    0,
                    0xffff_ffff,
                    0x18f,
                    378,
                    380,
                ],
            );
            put32(c, SCRIPT, id);
            stale_vbases(c, r, &[SUB + WIPEOUT_SUB_RIDER]);
            args(c, &[SUB]);
        }
    );

    // Branches: flags 0 (the table copies on the frame, then the optional calls that follow),
    // 1, 2, 3 and -1 (the tables are not copied); with and without a sphere tree.
    boundary_test!(
        rider_wipeout_state_dtor_boundary,
        0x0013_6ad0,
        s01::f_00136ad0__generated,
        a_rider_wipeout_state_dtor,
        |c, r| {
            world(c, r);
            fill(c, r, WIPEOUT_TABLE, 0x4a);
            let flags = pick(r, &[0, 0, 1, 2, 3, 0xffff_ffff, 0, 2]);
            stale_vbases(c, r, &[SUB + STATE_RIDER]);
            args(c, &[SUB, flags]);
        }
    );

    // --- The spin sub-state. ---------------------------------------------------------------------

    fn new_flip(c: &mut Cpu) {
        a_rider_spin_sub_get_flip_hud_blend(c);
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    // Branches: the shifted spin below its truncation (negative fractions: one is subtracted) or
    // not, the mirrored distance past 1.0 (`2 - x`) or not, the clamp at zero or not; realistic
    // constants (wrap 1/2pi, distance 2pi, mirror 2/pi, out 4/3) half the time.
    #[test]
    fn rider_spin_sub_get_flip_hud_blend_boundary() {
        run(new_flip, 0x0013_6168, SEEDS, &|c, r| {
            world(c, r);
            if r.next_u32() % 2 == 0 {
                let spin = (r.next_u32() % 4000) as f32 / 500.0 - 4.0;
                put32(c, SUB + SPIN_VALUE, spin.to_bits());
                put32(c, GAME_GP.wrapping_add(LIT_SPIN_WRAP as u32), 0x3e22_f983);
                put32(
                    c,
                    GAME_GP.wrapping_add(LIT_SPIN_DISTANCE as u32),
                    0x40c9_0fdb,
                );
                put32(c, GAME_GP.wrapping_add(LIT_SPIN_MIRROR as u32), 0x3f22_f983);
                put32(c, GAME_GP.wrapping_add(LIT_SPIN_OUT as u32), 0x3faa_aaab);
            }
            args(c, &[SUB]);
        });
    }

    // --- The handplant sub-state. ----------------------------------------------------------------

    // Branches: a reset in progress (returns); landing mode (the animation not finished, or
    // finished with the button held and not missed: boosted, or plain); boosted mode (button
    // held with the lean inside (-1, 1): the steering with the stick sign, fakie, type 1, the
    // balance moving ahead, behind or staying, the lean sign negative, positive or zero with and
    // without the limit passed, the lean zero or not; otherwise the exit pose: rail spline with
    // a small lean (6), left (4), else 5); the other modes (the ground state with the metrics
    // finish; the flag test passing: rail slide started (returns), main state zero (landing
    // end) or not; failing: the air predictor's landing rate for the kinds 1 and 3 with a
    // positive descent, clamped low, high or between; the animation finished or not, in main
    // state 1 (animation 0x11f, sub-state 4) or not (0x3d, 0)). No branch is known to be
    // unreachable; the fixture draws the script answers at random, so the rarest ones (a
    // finished animation after the landing rate) depend on the seeds.
    boundary_test!(
        rider_handplant_sub_handle_input_boundary,
        0x0013_2a30,
        s01::f_00132a30__generated,
        a_rider_handplant_sub_handle_input,
        |c, r| {
            world(c, r);
            // Let the reset check pass most of the time, then bias the next answers toward the
            // values the update compares against (finished animations, the ground state).
            let v = pick(r, &[0, 0, 0, 1]);
            put32(c, SCRIPT, v);
            let v = pick(r, &[1, 1, 0, 5, 1, 0]);
            put32(c, SCRIPT + 4, v);
            let v = pick(r, &[5, 1, 0, 1]);
            put32(c, SCRIPT + 8, v);
            // The lean is inside (-1, 1) most of the time.
            let k = (rd32(c, SUB + HP_RIDER) - RIDERS) / RIDER_STRIDE;
            let lean = pick(
                r,
                &[
                    0,
                    0x8000_0000,
                    0x3f00_0000,
                    0xbf00_0000,
                    0x3e80_0000,
                    0xbe80_0000,
                    0x3dcc_cccd,
                    0xbdcc_cccd,
                    0x3f80_0000,
                    0x4000_0000,
                    0x0000_0001,
                ],
            );
            put32(c, rider(k) + RIDER_LEAN, lean);
            stale_vbases(c, r, &[SUB + HP_RIDER]);
            args(c, &[SUB, INPUT]);
        }
    );
}
