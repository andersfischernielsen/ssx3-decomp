//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-17`): the AI manager's `AI_Init`, `AI_SetupMissionRider`,
//! `AI_IsRiderInSpecialList`, `AI_PathDataUpdate_Wrapper`, `AI_InitAllTrackPaths` and
//! `AI_ResetListedRiderRenderSlots`, and the board press sub-state's `RiderBoardPressSub_UpdateEnd`,
//! `_CheckSwitch` and `_CheckJump`.
//!
//! The riders are typed objects (`read_rider`/`with_rider`); the rider's vtable stays raw. The AI
//! manager and its rider records stay in guest RAM where the register-level code still reads
//! them, through the named offsets below; the board press sub-state is the typed
//! `BoardPressControl`. Everything the
//! bodies call (the focus and danger managers, the rider helpers, the animation controller, the
//! metrix and the audio system, the rider's vtable slots) is still register-level:
//! `gcall`/`gvcall` by address, so the call logs match the old bodies'.
//!
//! Floats go through `FpuF32` in the old operation order. `f12` is set where the old bodies set it
//! (`-1.0` for `AnimController_PlayAnim`, `1.0` for `Rider_LaunchIntoAir`, the metrix's press-end
//! score, which the callee leaves in `f0`, for `Rider_AddBoost`) and is left alone otherwise.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the store and pass loops, stack
//! frames and saved registers, the stale argument registers the old bodies leave behind for
//! callees that do not read them (`a1`/`a2` of `RiderBoardPressSub_FinishPress`, `a1` of the hook
//! of `AI_Init`), the FPU condition bit and the FPU leftovers (`f0`..`f2`, `f20`).

use crate::abi::{ret, set_ret};
use crate::ai::{RiderList, list_count, list_get};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{read_board_press_control, with_board_press_control};
use ssx3_game_base::race::{Ai, read_rider, with_rider};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const RIDER_RESET_GRIND_ORIENTATION: u32 = 0x0011_5640;
const RIDER_TURN_AROUND_IF_BACKWARD: u32 = 0x0011_4cc0;
const RIDER_LAUNCH_INTO_AIR: u32 = 0x0011_4298;
const AUDIO_PLAY_TAKEOFF_SOUND: u32 = 0x0029_4170;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x848`: the application; `gp + 0x410`: the audio system.
const G_APPLICATION: i32 = -0x848;
const G_AUDIO: i32 = 0x410;
/// The application's game-mode manager.
const APP_MODE_MAN: u32 = 0xc0;
/// The float constants the board press bodies load from the `.lit4` pool, as offsets from `gp`:
/// the scale of the press axis (a signed six-bit field to a float) and the 1/60 of the slew rate.
const LIT_PRESS_SCALE: i32 = -0x76a4;
const LIT_RATE_SCALE: i32 = -0x76a0;
/// `gPaths` (0x4d33a0), the path data the wrapper hands on.
const G_PATHS: u32 = 0x004d_33a0;
/// The ranking of the six special characters (`cGameModeMan_iCharRank`): six words.
const CHAR_RANK: u32 = 0x0053_6708;
const CHAR_RANK_COUNT: u32 = 6;

/// The AI manager is a typed object (`ssx3_game_base::race::Ai`); the offsets below are the block
/// of the init hook (`+0xcc`: `+0x30` the offset into the AI, `+0x34` the hook), which stays a
/// guest word, and the fixtures' places.
const AI_HOOK_BLOCK: u32 = 0xcc;
const HOOK_ARG_OFFSET: u32 = 0x30;
const HOOK_FN: u32 = 0x34;
#[cfg(test)]
const AI_COMPUTERS: u32 = 0x48;
#[cfg(test)]
const AI_NUM_RIDERS: u32 = 0x78;
#[cfg(test)]
const AI_NUM_COMPUTERS: u32 = 0x80;

/// A computer record's rider (`+0x18`).
const REC_RIDER: u32 = 0x18;
/// The rider's vtable (`+0x6c0`, slot 7 at `+0x38` answers the character index); the rest of the
/// rider is the typed `Rider`.
const R_VTABLE: u32 = 0x6c0;
const SLOT_CHARACTER: u32 = 0x38 / 8;
/// The object at `gp - 0x854` whose vtable (`+0x10d8`) slot `0x390` answers the frame count.
const G_FRAME_OWNER: i32 = -0x854;
const OWNER_VTABLE: u32 = 0x10d8;
const SLOT_FRAME_COUNT: u32 = 0x390 / 8;

/// The board press sub-state's rider (`+0x14`, the virtual-base pointer: no named field).
const BP_RIDER: u32 = 0x14;
const BP_STATE_INTO: i32 = 0;
/// The board press command word (the ollie button, bit 17) and the press axis (`+4`, a signed
/// six-bit field in bits 0..5).
const CMD_BUTTONS: u32 = 0x0;
const CMD_BOARD_PRESS: u32 = 0x4;
const BUTTON_OLLIE: u32 = 0x20000;
/// The rider handler's rail-slide sub-state (`+0x2b0`).
const HANDLER_RAILSLIDE_SUB: u32 = 0x2b0;
/// The layer queried for the playing animation, and the animations: the release clips, the press
/// clips, the reverse clips, the pivot clips (which stop a reverse) and the ollie clips.
const LAYER: u32 = 2;
const AID_TAIL_OUTOF: u32 = 0x21;
const AID_NOSE_OUTOF: u32 = 0x19;
const AID_TAIL_INTO: u32 = 0x20;
const AID_NOSE_INTO: u32 = 0x18;
const AID_NOSE_CHANGE_FAKIE: u32 = 0x17;
const AID_TAIL_CHANGE_FAKIE: u32 = 0x1f;
const AID_TAIL_PIVOT_L: u32 = 0x1d;
const AID_TAIL_PIVOT_R: u32 = 0x1e;
const AID_NOSE_PIVOT_L: u32 = 0x25;
const AID_NOSE_PIVOT_R: u32 = 0x26;
const AID_TAIL_OLLIE: u32 = 0x23;
const AID_NOSE_OLLIE: u32 = 0x1b;
/// The press modes, the motion states and the control states the bodies switch to.
const PM_NOSE: u32 = 1;
const PM_TAIL: u32 = 2;
const MS_GROUND: u32 = 0;
const MS_AIR: u32 = 1;
const MS_RAILSLIDE: u32 = 4;
const CS_CRUISE: u32 = 0;
const CS_SPIN: u32 = 5;
const CS_RAILSLIDE: u32 = 7;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const NEG_HALF: FpuF32 = FpuF32(0xbf00_0000);
const MINUS_ONE: u32 = 0xbf80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// A word at `gp + off`.
fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

/// A float of the `.lit4` pool at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(gp_word(c, off))
}

/// `AnimController_PlayAnim(ctrl, anim, 0)` with the blend `-1.0` in `f12`.
fn play_anim(c: &mut Cpu, ctrl: u32, anim: u32) -> R<()> {
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, ctrl, anim, 0, MINUS_ONE)?;
    Ok(())
}

// --- The AI manager. ---------------------------------------------------------------------------

/// `void AI_Init(cAI* self)` (0x128818): reset the focus and danger managers, clear the counters
/// and flags, set the race state to 1, clear the rider and record tables, load the animation data
/// sources, call the hook of the block at `self + 0xcc` (its argument `self + offset`), reset the
/// riders and clear the two words at `+0x20`.
pub fn ai_init(c: &mut Cpu, this: u32) -> R<()> {
    let (focus, danger) = c.read_object::<Ai, _>(this, |a| (a.focus_man, a.danger_man));
    ssx3_game_ui::focusman::call_focus_man_reset(c, focus)?;
    crate::dangerman::call_danger_man_reset(c, danger)?;
    {
        let a = c.object::<Ai>(this);
        a.ready_to_race = 0;
        a.computers_active = 0;
        a.mission_riders_active = 0;
        a.riders_allocated = 0;
        a.players_allocated = 0;
        a.computers_allocated = 0;
        a.actors_allocated = 0;
        a.mission_riders_loaded = 0;
        a.countdown_ticks_left = 0;
        a.handler = 0;
        a.state = 0;
    }
    // `AI_SetRaceState` and the init hook are register-level and read the block.
    c.release_object(this);
    crate::race_state::call_ai_set_race_state(c, this, 1)?;
    {
        let a = c.object::<Ai>(this);
        a.riders = [0; 6];
        a.mission_rider = 0;
        a.computers = [0; 5];
    }
    crate::ai_15::call_ai_load_anim_data_sources(c)?;
    let block = rd32(c, this + AI_HOOK_BLOCK);
    let offset = c.lh(block.wrapping_add(HOOK_ARG_OFFSET)) as u32;
    let hook = rd32(c, block.wrapping_add(HOOK_FN));
    c.release_object(this);
    gcall(c, hook, [this.wrapping_add(offset)])?;
    crate::ai::call_ai_reset_riders(c, this, 1)?;
    c.object::<Ai>(this).podium_actors = [0; 2];
    Ok(())
}

/// `void AI_SetupMissionRider(cAI* self)` (0x128ac0): create the mission riders (a no-op once
/// they are loaded), then reset the riders with mode 0.
pub fn ai_setup_mission_rider(c: &mut Cpu, this: u32) -> R<()> {
    crate::ai_19::call_ai_create_mission_rider(c, this)?;
    crate::ai::call_ai_reset_riders(c, this, 0)?;
    Ok(())
}

/// `int AI_IsRiderInSpecialList(cAI* ai, int idx)` (0x12a1f0): whether the character of rider
/// `idx` in the game-mode manager is one of the six ranked characters. 1 or 0.
pub fn ai_is_rider_in_special_list(c: &mut Cpu, idx: u32) -> u32 {
    let app = gp_word(c, G_APPLICATION);
    let manager = rd32(c, app.wrapping_add(APP_MODE_MAN));
    // Past the ten riders, which the game never indexes: the word there, which may be another of
    // the manager's.
    let character =
        match read_game_mode_man(c, manager, |m| m.characters.get(idx as usize).copied()) {
            Some(character) => character as u32,
            None => {
                let at = manager.wrapping_add(idx << 2).wrapping_add(0x18);
                c.peek_span(at, 4, |c| rd32(c, at))
            }
        };
    let mut found = 0;
    for i in 0..CHAR_RANK_COUNT {
        if rd32(c, CHAR_RANK + 4 * i) == character {
            found = 1;
        }
    }
    found
}

/// `void AI_PathDataUpdate_Wrapper(void)` (0x12a4d0): the path-file loaded check on `gPaths`.
pub fn ai_path_data_update_wrapper(c: &mut Cpu) -> R<()> {
    ssx3_game_bx::bxstringctor_3::call_path_data_get_field_4c(c, G_PATHS)?;
    Ok(())
}

/// `void AI_InitAllTrackPaths(cAI* self)` (0x12a4f0): `Rider_InitTrackPaths(rider, 0)` for every
/// allocated rider (`self->Riders[0..count]`, the count read again after each call).
pub fn ai_init_all_track_paths(c: &mut Cpu, this: u32) -> R<()> {
    if list_count(c, this, RiderList::Roster) > 0 {
        let mut i = 0u32;
        loop {
            let rider = list_get(c, this, RiderList::Roster, i);
            i += 1;
            crate::computer_13::call_rider_init_track_paths(c, rider, 0)?;
            if (i as i32) >= list_count(c, this, RiderList::Roster) {
                break;
            }
        }
    }
    Ok(())
}

/// `void AI_ResetListedRiderRenderSlots(cAI* self)` (0x12a998): for each listed computer
/// (`count` records at `self + 0x48`, count at `+0x80` read again after each record), a rider
/// that is safe to render and whose character is in the special list gets the render flag cleared
/// and its tick set to the frame count plus 4 (the tick is -1 in between, for the callee).
pub fn ai_reset_listed_rider_render_slots(c: &mut Cpu, this: u32) -> R<()> {
    let mut count = list_count(c, this, RiderList::Computers);
    let mut i = 0u32;
    while (i as i32) < count {
        let rec = list_get(c, this, RiderList::Computers, i);
        let rider = rd32(c, rec + REC_RIDER);
        if read_rider(c, rider, |x| x.render_flag) != 0 {
            let character = gvcall(c, rider + R_VTABLE, 0, SLOT_CHARACTER, &[])?;
            let special = call_ai_is_rider_in_special_list(c, character)?;
            let owner = gp_word(c, G_FRAME_OWNER);
            if special != 0 {
                let rec = list_get(c, this, RiderList::Computers, i);
                let rider = rd32(c, rec + REC_RIDER);
                with_rider(c, rider, |x| x.safe_render_tick = -1);
                with_rider(c, rider, |x| x.render_flag = 0);
                let rec = list_get(c, this, RiderList::Computers, i);
                let frames = gvcall(c, owner, OWNER_VTABLE, SLOT_FRAME_COUNT, &[])?;
                let rider = rd32(c, rec + REC_RIDER);
                with_rider(c, rider, |x| {
                    x.safe_render_tick = frames.wrapping_add(4) as i32;
                });
            }
        }
        count = list_count(c, this, RiderList::Computers);
        i += 1;
    }
    Ok(())
}

// --- The board press sub-state. ----------------------------------------------------------------

/// `void RiderBoardPressSub_UpdateEnd(sub, in)` (0x1304e0, `cBoardPressControl_handleExitState`):
/// the exit step. While a release clip plays and the press depth is above zero, a press of the
/// other way (beyond half) starts the press clip again, sets the press mode and the depth target
/// 1, and goes back to the into state; otherwise it scores the end of a nose or tail press, then
/// leaves for the railslide (in the rail motion) or the cruise.
pub fn rider_board_press_sub_update_end(c: &mut Cpu, this: u32, input: u32) -> R<()> {
    let rider = rd32(c, this + BP_RIDER);
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let id = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, anim, LAYER)?;
    if id == AID_TAIL_OUTOF || id == AID_NOSE_OUTOF {
        let rider = rd32(c, this + BP_RIDER);
        if FpuF32::ZERO.lt(FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[10].cur))) {
            let raw = rd32(c, input + CMD_BOARD_PRESS);
            let field = ((raw << 26) as i32) >> 26;
            let scale = lit(c, LIT_PRESS_SCALE);
            let press = FpuF32::from_i32(field) * scale;
            let again = (press.lt(NEG_HALF) && id == AID_TAIL_OUTOF)
                || (HALF.lt(press) && id == AID_NOSE_OUTOF);
            if again {
                let tail = press.lt(FpuF32::ZERO);
                let rider = rd32(c, this + BP_RIDER);
                let anim = read_rider(c, rider, |x| x.rider_anim);
                let (clip, mode) = if tail {
                    (AID_TAIL_INTO, PM_TAIL)
                } else {
                    (AID_NOSE_INTO, PM_NOSE)
                };
                play_anim(c, anim, clip)?;
                let rider = rd32(c, this + BP_RIDER);
                with_rider(c, rider, |x| x.press_mode = mode as i32);
                let rider = rd32(c, this + BP_RIDER);
                let time_scale = FpuF32::from_f32(read_rider(c, rider, |x| x.time_scale));
                let rate_scale = lit(c, LIT_RATE_SCALE);
                with_rider(c, rider, |x| x.slewed[10].target = FpuF32::ONE.to_f32());
                let rate = (time_scale + time_scale) * rate_scale;
                with_rider(c, rider, |x| x.slewed[10].rate = rate.to_f32());
                with_board_press_control(c, this, |b| b.state = BP_STATE_INTO);
            }
            return Ok(());
        }
    }
    let rider = rd32(c, this + BP_RIDER);
    let mode = read_rider(c, rider, |x| x.press_mode) as u32;
    if mode.wrapping_sub(1) < 2 {
        let metrix = read_rider(c, rider, |x| x.metrix);
        crate::ridermetrix_3::call_finish_board_press(c, metrix)?;
        // The score is the callee's answer in `f0`, handed on in `f12`.
        c.f[12] = c.f[0];
        let rider = rd32(c, this + BP_RIDER);
        crate::computer_3::call_rider_add_boost(c, rider, 1, c.f[12])?;
    }
    let rider = rd32(c, this + BP_RIDER);
    if crate::rider_accessors::call_get_main_state(c, rider)? == MS_RAILSLIDE {
        let rider = rd32(c, this + BP_RIDER);
        let handler = read_rider(c, rider, |x| x.rider_handler);
        crate::ai_14::call_rider_railslide_sub_play_enter_anim(
            c,
            handler.wrapping_add(HANDLER_RAILSLIDE_SUB),
            0,
        )?;
        let rider = rd32(c, this + BP_RIDER);
        crate::rider_main_state::call_rider_set_sub_state(c, rider, CS_RAILSLIDE)?;
    } else {
        let rider = rd32(c, this + BP_RIDER);
        gcall(c, RIDER_RESET_GRIND_ORIENTATION, [rider])?;
        let rider = rd32(c, this + BP_RIDER);
        crate::rider_main_state::call_rider_set_sub_state(c, rider, CS_CRUISE)?;
    }
    Ok(())
}

/// `int RiderBoardPressSub_CheckSwitch(sub)` (0x1306b0, `cBoardPressControl_checkForFakie`): 1
/// while a reverse plays or when one was started (on the ground, not spinning, turned around),
/// else 0.
pub fn rider_board_press_sub_check_switch(c: &mut Cpu, this: u32) -> R<u32> {
    let rider = rd32(c, this + BP_RIDER);
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let id = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, anim, LAYER)?;
    if id == AID_NOSE_CHANGE_FAKIE || id == AID_TAIL_CHANGE_FAKIE {
        return Ok(1);
    }
    if id == AID_NOSE_PIVOT_L
        || id == AID_NOSE_PIVOT_R
        || id == AID_TAIL_PIVOT_L
        || id == AID_TAIL_PIVOT_R
    {
        return Ok(0);
    }
    let rider = rd32(c, this + BP_RIDER);
    if crate::rider_accessors::call_get_main_state(c, rider)? != MS_GROUND {
        return Ok(0);
    }
    let rider = rd32(c, this + BP_RIDER);
    if !FpuF32::from_f32(read_rider(c, rider, |x| x.spin_rate)).eq_s(FpuF32::ZERO) {
        return Ok(0);
    }
    if gcall(c, RIDER_TURN_AROUND_IF_BACKWARD, [rider])? == 0 {
        return Ok(0);
    }
    let rider = rd32(c, this + BP_RIDER);
    let mode = read_rider(c, rider, |x| x.press_mode) as u32;
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let (clip, next) = if mode != PM_NOSE {
        (AID_TAIL_CHANGE_FAKIE, PM_NOSE)
    } else {
        (AID_NOSE_CHANGE_FAKIE, PM_TAIL)
    };
    play_anim(c, anim, clip)?;
    let rider = rd32(c, this + BP_RIDER);
    with_rider(c, rider, |x| x.press_mode = next as i32);
    Ok(1)
}

/// `int RiderBoardPressSub_CheckJump(sub, cmd)` (0x1307b8, `cBoardPressControl_checkForOllie`):
/// latch the ollie button and, when it is let go while latched, finish the pivot, play the ollie
/// clip (tail for a pivot beyond half), clear a rail style and launch the rider into the air.
/// 1 when the ollie started, else 0.
pub fn rider_board_press_sub_check_jump(c: &mut Cpu, this: u32, cmd: u32) -> R<u32> {
    if rd32(c, cmd + CMD_BUTTONS) & BUTTON_OLLIE != 0 {
        with_board_press_control(c, this, |b| b.is_ollie_held = 1);
    }
    let mut let_go = false;
    if read_board_press_control(c, this, |b| b.is_ollie_held) != 0 {
        let_go = rd32(c, cmd + CMD_BUTTONS) & BUTTON_OLLIE == 0;
    }
    let rider = rd32(c, this + BP_RIDER);
    let speed = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[12].cur)).abs();
    if !let_go {
        return Ok(0);
    }
    crate::ai_18::call_rider_board_press_sub_finish_press(c, this)?;
    let clip = if HALF.lt(speed) {
        AID_TAIL_OLLIE
    } else {
        AID_NOSE_OLLIE
    };
    let rider = rd32(c, this + BP_RIDER);
    let anim = read_rider(c, rider, |x| x.rider_anim);
    play_anim(c, anim, clip)?;
    let rider = rd32(c, this + BP_RIDER);
    if read_rider(c, rider, |x| x.railslide_mode) != 0 {
        with_rider(c, rider, |x| x.railslide_mode = 0);
        let rider = rd32(c, this + BP_RIDER);
        crate::rider_5::call_rider_empty_stance_hook(c, rider)?;
    }
    c.f[12] = FpuF32::ONE.0;
    let rider = rd32(c, this + BP_RIDER);
    gcall(c, RIDER_LAUNCH_INTO_AIR, [rider])?;
    let rider = rd32(c, this + BP_RIDER);
    crate::rider_main_state::call_rider_set_main_state(c, rider, MS_AIR)?;
    let rider = rd32(c, this + BP_RIDER);
    crate::rider_main_state::call_rider_set_sub_state(c, rider, CS_SPIN)?;
    let rider = rd32(c, this + BP_RIDER);
    let audio = gp_word(c, G_AUDIO);
    gcall(c, AUDIO_PLAY_TAKEOFF_SOUND, [audio, rider])?;
    Ok(1)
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

fn a_ai_init(c: &mut Cpu) {
    adapt(c, e_ai_init)
}

fn e_ai_init(c: &mut Cpu, a: &Args) -> Done {
    ai_init(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_setup_mission_rider(c: &mut Cpu) {
    adapt(c, e_ai_setup_mission_rider)
}

fn e_ai_setup_mission_rider(c: &mut Cpu, a: &Args) -> Done {
    ai_setup_mission_rider(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_path_data_update_wrapper(c: &mut Cpu) {
    adapt(c, e_ai_path_data_update_wrapper)
}

fn e_ai_path_data_update_wrapper(c: &mut Cpu, _: &Args) -> Done {
    ai_path_data_update_wrapper(c)?;
    Ok(Out::VOID)
}

fn a_ai_init_all_track_paths(c: &mut Cpu) {
    adapt(c, e_ai_init_all_track_paths)
}

fn e_ai_init_all_track_paths(c: &mut Cpu, a: &Args) -> Done {
    ai_init_all_track_paths(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_reset_listed_rider_render_slots(c: &mut Cpu) {
    adapt(c, e_ai_reset_listed_rider_render_slots)
}

fn e_ai_reset_listed_rider_render_slots(c: &mut Cpu, a: &Args) -> Done {
    ai_reset_listed_rider_render_slots(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_board_press_sub_update_end(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_update_end)
}

fn e_rider_board_press_sub_update_end(c: &mut Cpu, a: &Args) -> Done {
    rider_board_press_sub_update_end(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_board_press_sub_check_switch(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_check_switch)
}

fn e_rider_board_press_sub_check_switch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_board_press_sub_check_switch(c, a.w(0))?))
}

fn a_rider_board_press_sub_check_jump(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_check_jump)
}

fn e_rider_board_press_sub_check_jump(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_board_press_sub_check_jump(
        c,
        a.w(0),
        a.w(1),
    )?))
}

/// A leaf with a result: `v0`, then back to the caller.
fn a_ai_is_rider_in_special_list(c: &mut Cpu) {
    adapt(c, e_ai_is_rider_in_special_list)
}

fn e_ai_is_rider_in_special_list(c: &mut Cpu, a: &Args) -> Done {
    let idx = a.w(1);
    Ok(Out::word(ai_is_rider_in_special_list(c, idx)))
}

/// The replacements of this unit: (address, adapter, name).
/// RiderBoardPressSub_UpdateEnd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_board_press_sub_update_end(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001304e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_board_press_sub_update_end)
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
        let r = rider_board_press_sub_update_end(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_IsRiderInSpecialList called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_is_rider_in_special_list(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012a1f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_is_rider_in_special_list)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let idx = x1;
        let v = ai_is_rider_in_special_list(c, idx);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0012_8818, a_ai_init, "AI_Init"),
    (
        0x0012_8ac0,
        a_ai_setup_mission_rider,
        "AI_SetupMissionRider",
    ),
    (
        0x0012_a1f0,
        a_ai_is_rider_in_special_list,
        "AI_IsRiderInSpecialList",
    ),
    (
        0x0012_a4d0,
        a_ai_path_data_update_wrapper,
        "AI_PathDataUpdate_Wrapper",
    ),
    (
        0x0012_a4f0,
        a_ai_init_all_track_paths,
        "AI_InitAllTrackPaths",
    ),
    (
        0x0012_a998,
        a_ai_reset_listed_rider_render_slots,
        "AI_ResetListedRiderRenderSlots",
    ),
    (
        0x0013_04e0,
        a_rider_board_press_sub_update_end,
        "RiderBoardPressSub_UpdateEnd",
    ),
    (
        0x0013_06b0,
        a_rider_board_press_sub_check_switch,
        "RiderBoardPressSub_CheckSwitch",
    ),
    (
        0x0013_07b8,
        a_rider_board_press_sub_check_jump,
        "RiderBoardPressSub_CheckJump",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    /// The board press sub-state's ollie latch.
    const BP_OLLIE_HELD: u32 = 0x10;
    /// The rider offsets the fixtures place their words at.
    const R_RENDER_SAFE: u32 = 0x884;
    const R_RENDER_TICK: u32 = 0x888;
    const R_PIVOT: u32 = 0x280;
    const R_DEPTH_CUR: u32 = 0x268;
    const R_SPIN_RATE: u32 = 0x2dc;
    const R_TIME_SCALE: u32 = 0x300;
    const R_RAILSLIDE_MODE: u32 = 0x328;
    const R_PRESS_MODE: u32 = 0x330;
    const R_HANDLER: u32 = 0x77c;
    const R_ANIM: u32 = 0x784;
    const R_METRIX: u32 = 0x790;
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6170;
    const MAGIC: u32 = 0x5e07_0017;
    /// The call counter, the scripts of random words (integer and float) the scripted callees
    /// answer from, the table of animation ids the id query answers from, and the word the
    /// result of a function is stored in (so the oracle compares it).
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    const FSCRIPT: u32 = DATA + 0x10fa0;
    const ID_TABLE: u32 = DATA + 0x11000;
    const RES: u32 = DATA + 0x11040;
    /// Fixture data: the AI manager, its hook block, the records and riders, the world, the
    /// press sub-state, its rider, controller, handler and command.
    const AI: u32 = DATA + 0x12000;
    const BLOCK: u32 = DATA + 0x12800;
    const RECS: u32 = DATA + 0x13000;
    const RIDERS: u32 = DATA + 0x14000;
    const VTS: u32 = DATA + 0x18000;
    const WORLD: u32 = DATA + 0x19000;
    const TABLE: u32 = DATA + 0x19100;
    const OWNER: u32 = DATA + 0x19800;
    const OWNER_VT: u32 = DATA + 0x19900;
    const SELF: u32 = DATA + 0x20000;
    const CMD: u32 = DATA + 0x20400;
    const RIDER: u32 = DATA + 0x21000;
    const ANIM: u32 = DATA + 0x22000;
    const METRIX: u32 = DATA + 0x22100;
    const HANDLER: u32 = DATA + 0x22200;
    /// A guest function with an override slot, used as the vtable method.
    const VMETH: u32 = 0x0011_d660;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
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

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_focus_reset s00 OVERRIDE_00103358 f_00103358__generated scripted;
        fake_danger_reset s00 OVERRIDE_00101688 f_00101688__generated scripted;
        fake_race_state s00 OVERRIDE_00113B10 f_00113b10__generated scripted;
        fake_load_sources s00 OVERRIDE_0012B280 f_0012b280__generated scripted;
        fake_reset_riders s00 OVERRIDE_001297C8 f_001297c8__generated scripted;
        fake_create_mission s00 OVERRIDE_00129C00 f_00129c00__generated scripted;
        fake_path_check s07 OVERRIDE_0026ADE8 f_0026ade8__generated scripted;
        fake_init_track_paths s00 OVERRIDE_00112180 f_00112180__generated scripted;
        fake_special s00 OVERRIDE_0012A1F0 f_0012a1f0__generated |c| scripted(c) % 2;
        fake_vmeth s00 OVERRIDE_0011D660 f_0011d660__generated scripted;
        fake_layer_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| {
            let w = scripted(c);
            c.bus.read32(ID_TABLE + 4 * ((w >> 4) % 8))
        };
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated scripted;
        fake_finish_press s00 OVERRIDE_00119A38 f_00119a38__generated |c| {
            let w = scripted(c);
            c.f[0] = fscripted(c);
            w
        };
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated scripted;
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            [0, 4, 4, 1, 0, 4, 2, 4][(scripted(c) >> 3) as usize % 8]
        };
        fake_grind_orientation s00 OVERRIDE_00115640 f_00115640__generated scripted;
        fake_set_sub_state s00 OVERRIDE_0011FEC8 f_0011fec8__generated scripted;
        fake_set_main_state s00 OVERRIDE_0011FE78 f_0011fe78__generated scripted;
        fake_turn_around s00 OVERRIDE_00114CC0 f_00114cc0__generated |c| scripted(c) % 2;
        fake_verify_railslide s00 OVERRIDE_00116930 f_00116930__generated scripted;
        fake_launch s00 OVERRIDE_00114298 f_00114298__generated scripted;
        fake_enter_anim s01 OVERRIDE_001326C8 f_001326c8__generated scripted;
        fake_blend_out s00 OVERRIDE_00131428 f_00131428__generated scripted;
        fake_takeoff_sound s07 OVERRIDE_00294170 f_00294170__generated scripted;
    }

    /// A scrambled machine at `entry` (the dispatcher-shaped twins need `pc`), the fakes armed
    /// with scripts of random words, the stack window zeroed (the old body reads stack words it
    /// never wrote), the constants the bodies load through `gp`, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0017 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                put32(c, RES, 0xdead_beef);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, SCRIPT + 4 * i, w);
                    let f = fpick(
                        &mut r,
                        &[0.0, -0.0, 0.25, 0.5, 0.9, 1.0, -0.5, 2.0, 0.7, -1.2, 3.0],
                    );
                    put32(c, FSCRIPT + 4 * i, f);
                }
                put32(c, GAME_GP.wrapping_sub(0x76a4), 0x3d04_2108);
                put32(c, GAME_GP.wrapping_sub(0x76a0), 0x3c88_8889);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Store the result of a function in `RES`, after the old body and after the typed one.
    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RES, v);
    }

    /// The press fixture: the sub-state at `SELF` (random words, then the rider), the rider's
    /// fields the three bodies read (random, then set from the seed), the controller, the
    /// metrix, the handler, the id table and the command word.
    fn press_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, ids: &[u32]) {
        fill(c, r, SELF, 0x40);
        put32(c, SELF + BP_RIDER, RIDER);
        fill(c, r, RIDER, 0x400);
        put32(c, RIDER + R_ANIM, ANIM);
        put32(c, RIDER + R_METRIX, METRIX);
        put32(c, RIDER + R_HANDLER, HANDLER);
        let depth = fpick(r, &[-1.0, 0.0, 0.5, 1.0, 2.0]);
        put32(c, RIDER + R_DEPTH_CUR, depth);
        let pivot = fpick(r, &[-1.0, -0.3, 0.0, 0.4, 0.5, 0.51, 1.0]);
        put32(c, RIDER + R_PIVOT, pivot);
        let spin = fpick(r, &[0.0, 0.0, -0.0, 1.0]);
        put32(c, RIDER + R_SPIN_RATE, spin);
        let scale = fpick(r, &[1.0, 0.5, 2.0, 0.0]);
        put32(c, RIDER + R_TIME_SCALE, scale);
        let rail = pick(r, &[0, 0, 1, 3]);
        put32(c, RIDER + R_RAILSLIDE_MODE, rail);
        put32(c, RIDER + R_PRESS_MODE, seed % 4);
        for i in 0..8 {
            let id = pick(r, ids);
            put32(c, ID_TABLE + 4 * i, id);
        }
        // The command: the ollie bit now and then, the press axis as a signed six-bit field.
        let ollie = if r.next_u32() % 2 == 0 {
            BUTTON_OLLIE
        } else {
            0
        };
        let buttons = (r.next_u32() & !BUTTON_OLLIE) | ollie;
        put32(c, CMD + CMD_BUTTONS, buttons);
        let axis = r.next_u32();
        put32(c, CMD + CMD_BOARD_PRESS, axis);
        let audio = r.next_u32();
        put32(c, GAME_GP.wrapping_add(G_AUDIO as u32), audio);
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = sx(CMD);
    }

    // Branches: all calls are the gated fakes; the single-word stores, the runs, the hook block's
    // offset negative or positive, the hook at `FAKE` (the miss hook).
    #[test]
    fn ai_init_boundary() {
        run(a_ai_init, 0x0012_8818, &|c, r, seed| {
            fill(c, r, AI, 0x40);
            put32(c, AI + AI_HOOK_BLOCK, BLOCK);
            let delta = (r.next_u32() as i16 as i32 & !3) as u16;
            c.bus.write16(BLOCK + HOOK_ARG_OFFSET, delta);
            put32(c, BLOCK + HOOK_FN, FAKE + 0x10 * (seed % 3));
            c.g[A0][0] = sx(AI);
        });
    }

    // Branches: none; the two calls.
    #[test]
    fn ai_setup_mission_rider_boundary() {
        run(a_ai_setup_mission_rider, 0x0012_8ac0, &|c, r, _| {
            fill(c, r, AI, 0x40);
            c.g[A0][0] = sx(AI);
        });
    }

    fn typed_special(c: &mut Cpu) {
        a_ai_is_rider_in_special_list(c);
        store_v0(c);
    }

    // Branches: the character is in the rank table (any of the six slots) or not.
    #[test]
    fn ai_is_rider_in_special_list_boundary() {
        run(typed_special, 0x0012_a1f0, &|c, r, seed| {
            put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
            put32(c, WORLD + APP_MODE_MAN, TABLE);
            for i in 0..CHAR_RANK_COUNT {
                let rank = 2 + i;
                put32(c, CHAR_RANK + 4 * i, rank);
            }
            // The last one is past the riders: the first cheat character.
            let idx = [0, 1, 2, 3, 4, 5, 6, 7, 10][(seed % 9) as usize];
            for i in 0..11 {
                let character = match r.next_u32() % 3 {
                    0 => 2 + r.next_u32() % 6,
                    _ => r.next_u32() % 12,
                };
                put32(c, TABLE + 0x18 + 4 * i, character);
            }
            crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, TABLE);
            c.g[A0][0] = sx(AI);
            c.g[A1][0] = sx(idx);
        });
    }

    // Branches: none; the one call with `gPaths`.
    #[test]
    fn ai_path_data_update_wrapper_boundary() {
        run(a_ai_path_data_update_wrapper, 0x0012_a4d0, &|_, _, _| {});
    }

    // Branches: the count zero, negative, one, two, three and four (the loop runs once or more).
    #[test]
    fn ai_init_all_track_paths_boundary() {
        run(a_ai_init_all_track_paths, 0x0012_a4f0, &|c, r, seed| {
            fill(c, r, AI, 0x40);
            let count = [0u32, 1, 3, 2, (-2i32) as u32, 4][(seed % 6) as usize];
            put32(c, AI + AI_NUM_RIDERS, count);
            c.g[A0][0] = sx(AI);
        });
    }

    // Branches: the count zero, negative or up to four; a rider safe to render or not; the
    // character in the special list or not (the script's parity).
    #[test]
    fn ai_reset_listed_rider_render_slots_boundary() {
        run(
            a_ai_reset_listed_rider_render_slots,
            0x0012_a998,
            &|c, r, seed| {
                fill(c, r, AI, 0x40);
                let count = match seed % 6 {
                    0 => 0,
                    1 => (-1i32) as u32,
                    n => n - 1,
                };
                put32(c, AI + AI_NUM_COMPUTERS, count);
                for i in 0..4 {
                    let rec = RECS + 0x40 * i;
                    let rider = RIDERS + 0x1000 * i;
                    let vt = VTS + 0x100 * i;
                    put32(c, AI + AI_COMPUTERS + 4 * i, rec);
                    put32(c, rec + REC_RIDER, rider);
                    let safe = r.next_u32() % 2;
                    put32(c, rider + R_RENDER_SAFE, safe);
                    put32(c, rider + R_RENDER_TICK, 0x1234_5678);
                    put32(c, rider + R_VTABLE, vt);
                    let delta = (r.next_u32() as i16 as i32 & !3) as u16;
                    c.bus.write16(vt + 0x38, delta);
                    put32(c, vt + 0x3c, VMETH);
                }
                put32(c, GAME_GP.wrapping_sub(0x854), OWNER);
                put32(c, OWNER + OWNER_VTABLE, OWNER_VT);
                let delta = (r.next_u32() as i16 as i32 & !3) as u16;
                c.bus.write16(OWNER_VT + 0x390, delta);
                put32(c, OWNER_VT + 0x394, VMETH);
                c.g[A0][0] = sx(AI);
            },
        );
    }

    // Branches: the animation is a release clip (0x21 or 0x19) or not; the depth above zero or
    // not; the press beyond -0.5 or +0.5 the right way or not; negative or not (tail or nose
    // clip); the press mode in 1..2 or not (the end scored, `f12` from the callee's `f0`); the
    // motion state the rail one or not.
    #[test]
    fn rider_board_press_sub_update_end_boundary() {
        run(
            a_rider_board_press_sub_update_end,
            0x0013_04e0,
            &|c, r, seed| {
                press_fixture(c, r, seed, &[0x21, 0x19, 0x21, 0x19, 0x20, 9]);
            },
        );
    }

    fn typed_switch(c: &mut Cpu) {
        a_rider_board_press_sub_check_switch(c);
        store_v0(c);
    }

    // Branches: the reverse clips (1), the pivot clips (0), another clip; the motion state the
    // ground or not; the spin rate zero or not; turned around or not; the press mode nose or
    // not (the clip and the new mode).
    #[test]
    fn rider_board_press_sub_check_switch_boundary() {
        run(typed_switch, 0x0013_06b0, &|c, r, seed| {
            press_fixture(
                c,
                r,
                seed,
                &[0x17, 0x1f, 0x25, 0x26, 0x1d, 0x1e, 9, 9, 9, 5],
            );
        });
    }

    fn typed_jump(c: &mut Cpu) {
        a_rider_board_press_sub_check_jump(c);
        store_v0(c);
    }

    // Branches: the ollie bit set or not (the latch set); latched or not; let go or not; the
    // pivot beyond half or not (tail or nose clip); the rail-slide mode set or not.
    #[test]
    fn rider_board_press_sub_check_jump_boundary() {
        run(typed_jump, 0x0013_07b8, &|c, r, seed| {
            press_fixture(c, r, seed, &[9]);
            let latched = r.next_u32() % 2;
            put32(c, SELF + BP_OLLIE_HELD, latched);
        });
    }
}
