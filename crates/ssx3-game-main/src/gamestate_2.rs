//! `gamestate_2` (main): the game-state helpers, input-sync helpers, game RNG
//! wrappers and save/load wrappers from `src/main/gamestate.cpp`.
//!
//! The game-state objects, input-sync samples and GP globals stay in guest RAM
//! at their original layouts, reached through the named offsets below. Calls
//! into code that is still register-level go through [`call_full`] / [`gvcall`]
//! by address, forwarding whole 64-bit lanes where the old bodies forward them
//! (the `GameState_SaveState`/`_LoadState` base calls and the incoming state and
//! stream pointers). The virtual stream writes and the `AI_Restart` slot use
//! the gcc 2.9x `{ i16 delta; i16; u32 fn }` layout.
//!
//! Floats: [`input_sync_pack_sample`] scales source samples by `255.0f` through
//! [`FpuF32`] (`mul.s` then `cvt.w.s`); [`input_sync_unpack_sample`] converts
//! the packed bytes with `cvt.s.w` and multiplies by the scale at
//! `gp - 0x5160` through [`FpuF32`]. Both keep the PS2 operation order and bit
//! patterns; no other function here uses floating point.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, and the stale argument registers the old bodies leave behind
//! for callees that do not read them. The loop event checks remain at the old
//! back edges (`event_due` / `deliver_event_here`). Kernel services: none.

use crate::abi::{self, set_ret};
use crate::call::{Unwound, gvcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::script_engine::read_script_engine;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GAME_STATE_SAVE_STATE: u32 = 0x0023_3af0;
const GAME_STATE_LOAD_STATE: u32 = 0x0023_3b28;
const GAME_STATE_GOTO_NEXT: u32 = 0x0023_3aa0;
const GAME_STATE_PRERACE_MENU_RESUME: u32 = 0x0023_6cd8;
const GAME_MODULE_REQUEST_STATE: u32 = 0x0023_1250;
const INPUT_SYNC_IS_READY: u32 = 0x0023_7950;
const INPUT_PAD_UPDATE: u32 = 0x0032_1298;
const OVERLAY_RESET: u32 = 0x002e_a820;
const BE_SET_PHASE: u32 = 0x0014_de68;
const GAME_MODULE_SET_STATE: u32 = 0x0020_a8f8;
const GAME_UI_OPEN_SCREEN: u32 = 0x0020_ab50;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const UI_STATE_MGR_CLOSE_ALL: u32 = 0x0039_f840;
const SCRIPT_ENGINE_LIST_STOP: u32 = 0x0027_90a0;
const SCRIPT_ENGINE_CHANNEL_STATUS: u32 = 0x0027_9220;
const SCRIPT_LIST_PREPARE: u32 = 0x0027_6270;
const SSX_AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const SSX_AUDIO_PLAY_CHARACTER_TUNE: u32 = 0x0028_cdf8;
const SSX_AUDIO_RESET_RACE_SOUNDS: u32 = 0x0028_71b0;
const SCRIPT_MAN_LOAD: u32 = 0x0030_9030;
const SCRIPT_MAN_UNLOAD: u32 = 0x0030_9f18;
const WORLD_VIEW_SET: u32 = 0x001f_36d8;
const WSCRIPT_MAN_DELETE_ALL_PROCESSES: u32 = 0x0030_8f38;
const WSCRIPT_MAN_SPAWN_MISSIONS: u32 = 0x0030_8c60;
const EA_MEM_SET: u32 = 0x003e_6448;
const BX_PSEUDO_RNG_SEED: u32 = 0x0031_7958;
const BX_PSEUDO_RNG_NEXT_INT: u32 = 0x0031_7a08;
const GAME_RAND_STATE: u32 = 0x004c_9548;

// --- GP globals, live tables and object offsets. ----------------------------------------------

/// GP-relative globals (`gp` = `GAME_GP` in the tests).
const GP_STATE_MANAGER: i32 = -0x488; // D_004A2C68
const GP_SCRIPT_ENGINE: i32 = -0x84c; // D_004A28A4
const GP_WORLD: i32 = -0x848; // D_004A28A8
const GP_GAME_COMM: i32 = -0x204; // D_004A2EEC
const GP_WSCRIPT: i32 = 0xce8; // D_004A3DD8
const GP_PAUSE_DEPTH: i32 = -0x69c; // D_004A2A54
const GP_PAUSE_TOP: i32 = -0x6a0; // D_004A2A50
const GP_INPUT_SCALE: i32 = -0x5160;

/// The pause stack and state flag tables, and the world-type byte (`0x535c10`).
const STATE_STACK: u32 = 0x0053_66e8;
const STATE_FLAGS_TABLE: u32 = 0x0044_28f0;
const PAUSE_FLAGS_WORD: u32 = 0x0044_28f4;
const WORLD_TYPE_BYTE: u32 = 0x0053_5c10;

/// `GameState` layout: next state/arg, done flag, vtable at `+0xc`, state words.
const GS_NEXT_STATE: u32 = 0x00;
const GS_NEXT_ARG: u32 = 0x04;
const GS_DONE: u32 = 0x08;
const GS_VTABLE: u32 = 0x0c;
const GS_WORD_10: u32 = 0x10;
const GS_WORD_14: u32 = 0x14;
const GS_WORD_18: u32 = 0x18;

/// State vtables stored by the two constructors (`D_0047D6E8` and the state table).
const GS_BASE_VTABLE: u32 = 0x0047_d6e8;
const GS_EVENT_SELECT_VTABLE: u32 = 0x0047_d320;
const GS_EVENT_SWITCH_LOAD_VTABLE: u32 = 0x0047_d2c8;

/// The world/game links (`world + 0x84` is the `GameModule`).
const WORLD_GAME: u32 = 0x84;

// `D_004A2C68` (state manager): `+0x0c` is the AI manager, `+0x48` the UI manager.

/// AI manager fields and its vtable slot 5 (`AI_Restart`).
const AI_VTABLE_CC: u32 = 0xcc;
const AI_RESTART_SLOT: u32 = 5;

/// Game-comm fields (`D_004A2EEC`).
const COMM_MODE_70: u32 = 0x70;
const COMM_ACTIVE_4: u32 = 0x4;
const COMM_LOADING_3F8: u32 = 0x3f8;
const COMM_IDLE_3FC: u32 = 0x3fc;

/// The lockstep input state (`InputSync_ApplyInput`'s tracks and frames).
const INPUT_DIVISOR_04: u32 = 0x04;
const INPUT_COUNT_10: u32 = 0x10;
const INPUT_TRACKS_14: u32 = 0x14;
const INPUT_SYNC_TRACK_STRIDE: u32 = 0x18;
const INPUT_TRACK_FRAMES_00: u32 = 0x00;
const INPUT_TRACK_CUR_04: u32 = 0x04;
const INPUT_TRACK_TARGET_10: u32 = 0x10;
const INPUT_FRAME_STRIDE: u32 = 0x64;
const INPUT_TRACK_MAX_08: u32 = 0x08;

// --- Helpers. ----------------------------------------------------------------------------------

/// `gp + off` (the low address; GP is a 32-bit pointer in the lane).
#[inline]
fn gp_off(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The base `GameState_SaveState(self, stream)` call (whole 64-bit lanes).
fn save_state_base(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    call_full(c, GAME_STATE_SAVE_STATE, [this, stream, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// The base `GameState_LoadState(self, data)` call (whole 64-bit lanes).
fn load_state_base(c: &mut Cpu, this: u64, data: u64) -> R<()> {
    call_full(c, GAME_STATE_LOAD_STATE, [this, data, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// The stream writes of the save states: slot 1 of the stream's vtable (at `stream+0`),
/// `write(this + off, 4)` for each state word.
fn save_state_fields(c: &mut Cpu, this: u64, stream: u64, fields: &[u32]) -> R<()> {
    let this_lo = this as u32;
    let stream_lo = stream as u32;
    for &off in fields {
        gvcall(c, stream_lo, 0, 1, &[this_lo.wrapping_add(off), 4])?;
    }
    Ok(())
}

/// The stream copies of the load states: slot 2 of the stream's vtable (at `data+0`),
/// `read(this + off, 4)` for each state word.
fn load_state_fields(c: &mut Cpu, this: u64, data: u64, fields: &[u32]) -> R<()> {
    let this_lo = this as u32;
    let data_lo = data as u32;
    for &off in fields {
        gvcall(c, data_lo, 0, 2, &[this_lo.wrapping_add(off), 4])?;
    }
    Ok(())
}

// --- GameStateRestartRace_LoadState (0x235fd0). -----------------------------------------------

/// `void GameStateRestartRace_LoadState(self, data)` (0x235fd0): load the base game state,
/// then copy the three transform vectors at `+0x10`, `+0x14`, `+0x18` from the data object's
/// vtable slot 2 (`read(this, 4)`).
pub fn gamestaterestartrace_load_state(c: &mut Cpu, this: u64, data: u64) -> R<()> {
    load_state_base(c, this, data)?;
    load_state_fields(c, this, data, &[GS_WORD_10, GS_WORD_14, GS_WORD_18])
}

// --- GameStateWarpToEvent_Update (0x236198). --------------------------------------------------

/// `void GameStateWarpToEvent_Update(void)` (0x236198): request the game module's race state
/// (`world -> game`, state 1, 0, 0).
pub fn game_state_warp_to_event_update(c: &mut Cpu) -> R<()> {
    let world = c.lw(gp_off(c, GP_WORLD)) as u32;
    let game = c.lw(world.wrapping_add(WORLD_GAME));
    call_full(c, GAME_MODULE_REQUEST_STATE, [game, 1, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameStateEventSelect_ctor (0x236208). ----------------------------------------------------

/// `GameStateEventSelect* GameStateEventSelect_ctor(self)` (0x236208): clear the base state
/// manager pointer, write the base vtable then the event-select vtable, and set the next
/// state/arg and the state words (`+0=4`, `+0x18=0x17`, `+4=+8=+0x14=0`). Returns `self` whole.
pub fn game_state_event_select_ctor(c: &mut Cpu, this: u64) -> u64 {
    let this_lo = this as u32;
    c.sw(this_lo, 0);
    c.sw(this_lo.wrapping_add(GS_VTABLE), GS_BASE_VTABLE as u64);
    c.sw(gp_off(c, GP_STATE_MANAGER), 0);
    c.sw(
        this_lo.wrapping_add(GS_VTABLE),
        GS_EVENT_SELECT_VTABLE as u64,
    );
    c.sw(this_lo.wrapping_add(GS_NEXT_STATE), 4);
    c.sw(this_lo.wrapping_add(GS_WORD_18), 0x17);
    c.sw(this_lo.wrapping_add(GS_NEXT_ARG), 0);
    c.sw(this_lo.wrapping_add(GS_DONE), 0);
    c.sw(this_lo.wrapping_add(GS_WORD_14), 0);
    this
}

// --- GameStateEventSelect_LoadState (0x2367c8). -----------------------------------------------

/// `void GameStateEventSelect_LoadState(self, data)` (0x2367c8): load the base state, then
/// copy the four selection words at `+0x10`, `+0x14`, `+0x8`, `+0x18` from vtable slot 2.
pub fn game_state_event_select_load_state(c: &mut Cpu, this: u64, data: u64) -> R<()> {
    load_state_base(c, this, data)?;
    load_state_fields(
        c,
        this,
        data,
        &[GS_WORD_10, GS_WORD_14, GS_DONE, GS_WORD_18],
    )
}

// --- GameStateEventSwitchLoad_ctor (0x236868). ------------------------------------------------

/// `GameStateEventSwitchLoad* GameStateEventSwitchLoad_ctor(self)` (0x236868): clear the base
/// state manager pointer, write the base vtable then the event-switch vtable, and set
/// `+0=0xa`, `+4=0`. Returns `self` whole.
pub fn game_state_event_switch_load_ctor(c: &mut Cpu, this: u64) -> u64 {
    let this_lo = this as u32;
    c.sw(this_lo, 0);
    c.sw(this_lo.wrapping_add(GS_VTABLE), GS_BASE_VTABLE as u64);
    c.sw(gp_off(c, GP_STATE_MANAGER), 0);
    c.sw(this_lo.wrapping_add(GS_NEXT_STATE), 0xa);
    c.sw(
        this_lo.wrapping_add(GS_VTABLE),
        GS_EVENT_SWITCH_LOAD_VTABLE as u64,
    );
    c.sw(this_lo.wrapping_add(GS_NEXT_ARG), 0);
    this
}

// --- GameStateResetAI_Exit (0x236b38). --------------------------------------------------------

/// `void GameStateResetAI_Exit(void)` (0x236b38): call `AI_Restart(ai, 3)` through the AI
/// manager's vtable slot 5 (`state manager -> +0x0c -> +0xcc`).
pub fn game_state_reset_ai_exit(c: &mut Cpu) -> R<()> {
    let manager = c.lw(gp_off(c, GP_STATE_MANAGER)) as u32;
    let ai = c.read_object::<GameModule, _>(manager, |g| g.ai);
    c.release_object(ai);
    gvcall(c, ai, AI_VTABLE_CC, AI_RESTART_SLOT, &[3])?;
    Ok(())
}

// --- GameStatePreRaceMenu_Enter (0x236bb0). ---------------------------------------------------

/// `void GameStatePreRaceMenu_Enter(self)` (0x236bb0): clear `done` (+0x8); if the game comm
/// exists and its `+4` is set, reset the overlay/phase and return. Otherwise open the pre-race
/// menu screen (state 2), push the pause mask 1 on the pause stack, publish the top mask and
/// depth, then reset the overlay/phase for the world's game.
pub fn game_state_prerace_menu_enter(c: &mut Cpu, this: u64) -> R<()> {
    let this_lo = this as u32;
    let comm = c.lw(gp_off(c, GP_GAME_COMM));
    c.sw(this_lo.wrapping_add(GS_DONE), 0);
    if comm != 0 {
        let active = c.lw((comm as u32).wrapping_add(COMM_ACTIVE_4));
        if active != 0 {
            let world = c.lw(gp_off(c, GP_WORLD)) as u32;
            let game = c.lw(world.wrapping_add(WORLD_GAME)) as u32;
            let a0 = sx(c.read_object::<GameModule, _>(game, |g| g.cut_scene_transition_man));
            call_full(c, OVERLAY_RESET, [a0, 0, 0, 0, 0, 0, 0, 0])?;
            call_full(c, BE_SET_PHASE, [0; 8])?;
            return Ok(());
        }
    }
    call_full(c, GAME_MODULE_SET_STATE, [2, 0, 0, 0, 0, 0, 0, 0])?;
    let old_depth = c.lw(gp_off(c, GP_PAUSE_DEPTH));
    let flags = c.lw(PAUSE_FLAGS_WORD);
    let world = c.lw(gp_off(c, GP_WORLD));
    let new_depth = sx((old_depth as u32).wrapping_add(1));
    let stack_addr = STATE_STACK.wrapping_add((new_depth as u32).wrapping_shl(2));
    c.sw(stack_addr, 1);
    c.sw(gp_off(c, GP_PAUSE_TOP), flags);
    let game = c.lw((world as u32).wrapping_add(WORLD_GAME));
    c.sw(gp_off(c, GP_PAUSE_DEPTH), new_depth);
    let a0 = sx(c.read_object::<GameModule, _>(game as u32, |g| g.cut_scene_transition_man));
    call_full(c, OVERLAY_RESET, [a0, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, BE_SET_PHASE, [0; 8])?;
    Ok(())
}

// --- GameStatePreRaceMenu_Update (0x236c48). --------------------------------------------------

/// `void GameStatePreRaceMenu_Update(self)` (0x236c48): when the game comm is absent or its
/// `+4` clear, and the state's done flag (+8) is 1, advance via `GameState_GotoNext(self)`.
pub fn game_state_pre_race_menu_update(c: &mut Cpu, this: u64) -> R<u64> {
    let comm = c.lw(gp_off(c, GP_GAME_COMM));
    if comm != 0 {
        let active = c.lw((comm as u32).wrapping_add(COMM_ACTIVE_4));
        if active != 0 {
            return Ok(active);
        }
    }
    let done = c.lw((this as u32).wrapping_add(GS_DONE));
    if done == 1 {
        return call_full(c, GAME_STATE_GOTO_NEXT, [this, 0, 0, 0, 0, 0, 0, 0]);
    }
    Ok(1)
}

// --- GameStatePreRaceMenu_Exit (0x236c88). ----------------------------------------------------

/// `void GameStatePreRaceMenu_Exit(self)` (0x236c88): pop the pause stack (`--depth`,
/// top = flags[stack[depth]]), then resume the race.
pub fn game_state_pre_race_menu_exit(c: &mut Cpu) -> R<()> {
    let old_depth = c.lw(gp_off(c, GP_PAUSE_DEPTH));
    let new_depth = sx((old_depth as u32).wrapping_sub(1));
    c.sw(gp_off(c, GP_PAUSE_DEPTH), new_depth);
    let index = c.lw(STATE_STACK.wrapping_add((new_depth as u32).wrapping_shl(2))) as u32;
    let flags = c.lw(STATE_FLAGS_TABLE.wrapping_add(index.wrapping_shl(2)));
    c.sw(gp_off(c, GP_PAUSE_TOP), flags);
    call_full(c, GAME_STATE_PRERACE_MENU_RESUME, [0; 8])?;
    Ok(())
}

// --- GameStatePreRaceMenu_ResumeRace (0x236cd8). ---------------------------------------------

/// `void GameStatePreRaceMenu_ResumeRace(void)` (0x236cd8): stop the script lists, get the BE
/// library/interface, restart the AI (unless the world type is 4), then reset the race sounds.
pub fn gamestatepreracemenu_resume_race(c: &mut Cpu) -> R<()> {
    let engine = c.lw(gp_off(c, GP_SCRIPT_ENGINE));
    call_full(c, SCRIPT_ENGINE_LIST_STOP, [engine, 0, 0, 0, 0, 0, 0, 0])?;
    let be = call_full(c, BE_LIBRARY_GET_INSTANCE, [0; 8])?;
    call_full(c, BE_LIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let type_byte = c.lb(WORLD_TYPE_BYTE) as u32;
    if type_byte ^ 4 != 0 {
        let manager = c.lw(gp_off(c, GP_STATE_MANAGER));
        let ai = c.read_object::<GameModule, _>(manager as u32, |g| g.ai);
        c.release_object(ai);
        gvcall(c, ai, AI_VTABLE_CC, AI_RESTART_SLOT, &[3])?;
        let manager = c.lw(gp_off(c, GP_STATE_MANAGER));
        let ai = c.read_object::<GameModule, _>(manager as u32, |g| g.ai);
        c.object::<Ai>(ai).computers_active = 1;
    }
    let instance = call_full(c, SSX_AUDIO_GET_INSTANCE, [0; 8])?;
    call_full(
        c,
        SSX_AUDIO_RESET_RACE_SOUNDS,
        [instance, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- GameStateResults_Update (0x236e60). ------------------------------------------------------

/// `void GameStateResults_Update(self)` (0x236e60): when the done flag (+8) is 1, request
/// game state 0xe with args (2, 0).
pub fn game_state_results_update(c: &mut Cpu, this: u32) -> R<u64> {
    if c.lw(this.wrapping_add(GS_DONE)) == 1 {
        let world = c.lw(gp_off(c, GP_WORLD)) as u32;
        let game = c.lw(world.wrapping_add(WORLD_GAME));
        return call_full(c, GAME_MODULE_REQUEST_STATE, [game, 0xe, 2, 0, 0, 0, 0, 0]);
    }
    Ok(1)
}

// --- GameStateResults_Exit (0x236ea0). --------------------------------------------------------

/// `void GameStateResults_Exit(void)` (0x236ea0): close every UI state below the results
/// state manager (`state manager -> +0x48`, `+0x18`).
pub fn game_state_results_exit(c: &mut Cpu) -> R<()> {
    let manager = c.lw(gp_off(c, GP_STATE_MANAGER)) as u32;
    let ui = c.read_object::<GameModule, _>(manager, |g| g.ui_engine);
    let a0 = sx(ui.wrapping_add(0x18));
    call_full(c, UI_STATE_MGR_CLOSE_ALL, [a0, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameStateFinishCinematic_Enter (0x236f08). -----------------------------------------------

/// `void GameStateFinishCinematic_Enter(void)` (0x236f08): hand the audio system to the
/// character-tune player, set the race manager's cinematic flag (`race+0x8c = 1`), and leave
/// the game pointer in `v0`.
pub fn game_state_finish_cinematic_enter(c: &mut Cpu) -> R<u64> {
    let instance = call_full(c, SSX_AUDIO_GET_INSTANCE, [0; 8])?;
    call_full(
        c,
        SSX_AUDIO_PLAY_CHARACTER_TUNE,
        [instance, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let world = c.lw(gp_off(c, GP_WORLD));
    let game = c.lw((world as u32).wrapping_add(WORLD_GAME));
    let race = c.read_object::<GameModule, _>(game as u32, |g| g.ai);
    c.object::<Ai>(race).computer_actors_active = 1;
    Ok(game)
}

// --- GameStateFinishCinematic_Update (0x236f40). ----------------------------------------------

/// `void GameStateFinishCinematic_Update(self)` (0x236f40): ask the script engine's channel 0
/// status; when it is 0 or 5, advance via `GameState_GotoNext(self)`. Answers the status (or
/// the `GotoNext` result) as the old body leaves `v0`.
pub fn game_state_finish_cinematic_update(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = c.lw(gp_off(c, GP_SCRIPT_ENGINE));
    let status = call_full(
        c,
        SCRIPT_ENGINE_CHANNEL_STATUS,
        [engine, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let mut v0 = status;
    let busy = if status == 0 {
        false
    } else {
        v0 = status ^ 5;
        0u64 < v0
    };
    if !busy {
        v0 = call_full(c, GAME_STATE_GOTO_NEXT, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(v0)
}

// --- GameStateFinishCinematic_Exit (0x236f90). ------------------------------------------------

/// `void GameStateFinishCinematic_Exit(void)` (0x236f90): clear the race manager's cinematic
/// flag (`race+0x8c = 0`); leaves the world pointer in `v0`.
pub fn game_state_finish_cinematic_exit(c: &mut Cpu) -> u64 {
    let world = c.lw(gp_off(c, GP_WORLD));
    let game = c.lw((world as u32).wrapping_add(WORLD_GAME));
    let race = c.read_object::<GameModule, _>(game as u32, |g| g.ai);
    c.object::<Ai>(race).computer_actors_active = 0;
    world
}

// --- GameStateReplayPlayback_Enter (0x236fe8). ------------------------------------------------

/// `void GameStateReplayPlayback_Enter(void)` (0x236fe8): load and unload the script manager,
/// clear the view bit on the game's load indicator, and open UI screen 0x11.
pub fn game_state_replay_playback_enter(c: &mut Cpu) -> R<()> {
    let wscript = c.lw(gp_off(c, GP_WSCRIPT));
    call_full(c, SCRIPT_MAN_LOAD, [wscript, 0, 0, 0, 0, 0, 0, 0])?;
    let wscript = c.lw(gp_off(c, GP_WSCRIPT));
    call_full(c, SCRIPT_MAN_UNLOAD, [wscript, 0, 0, 0, 0, 0, 0, 0])?;
    let world = c.lw(gp_off(c, GP_WORLD));
    let game = c.lw((world as u32).wrapping_add(WORLD_GAME));
    let indicator = sx(c.read_object::<GameModule, _>(game as u32, |g| g.load_indicator));
    call_full(c, WORLD_VIEW_SET, [indicator, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, GAME_UI_OPEN_SCREEN, [0x11, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameStateReplayPlayback_Exit (0x237038). ------------------------------------------------

/// `void GameStateReplayPlayback_Exit(void)` (0x237038): delete all world-script processes
/// and respawn the missions on the script manager (`gp + 0xce8`).
pub fn game_state_replay_playback_exit(c: &mut Cpu) -> R<()> {
    let wscript = c.lw(gp_off(c, GP_WSCRIPT));
    call_full(
        c,
        WSCRIPT_MAN_DELETE_ALL_PROCESSES,
        [wscript, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let wscript = c.lw(gp_off(c, GP_WSCRIPT));
    call_full(
        c,
        WSCRIPT_MAN_SPAWN_MISSIONS,
        [wscript, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- InputSync_ctor (0x237060). ---------------------------------------------------------------

/// `InputSync* InputSync_ctor(self, a1, step, a3)` (0x237060): set the delay/step words, zero
/// the counter/sample count, and store `a1 * step` at `+0` and `(60 / step) * step` at `+4`.
/// Both products are signed 32-bit low words; the `div`/`mult` LO/HI side effects are kept.
/// Returns `self` whole.
pub fn input_sync_ctor(c: &mut Cpu, this: u64, a1: u32, step: u32) -> u64 {
    let this_lo = this as u32;
    c.sw(this_lo.wrapping_add(0x04), a1 as u64);
    let (q, _) = abi::div(c, 60, step);
    c.sw(this_lo.wrapping_add(0x08), step as u64);
    c.sw(this_lo.wrapping_add(0x0c), 0);
    c.sw(this_lo.wrapping_add(0x10), 0);
    let prod1 = abi::mult(c, a1, step);
    let prod2 = abi::mult(c, q, step);
    c.sw(this_lo, prod1 as u64);
    c.sw(this_lo.wrapping_add(0x04), prod2 as u64);
    this
}

// --- InputSync_IsReady (0x237950). ------------------------------------------------------------

/// `int InputSync_IsReady(self)` (0x237950): false while the game comm is not at mode >= 14 or
/// busy/loading, or while any track's read index equals its write index; true otherwise.
pub fn input_sync_is_ready(c: &mut Cpu, this: u32) -> u32 {
    let comm = c.lw(gp_off(c, GP_GAME_COMM));
    let mode = c.lw((comm as u32).wrapping_add(COMM_MODE_70));
    if (mode as i64) < 14 {
        return 0;
    }
    let loading = c.lw((comm as u32).wrapping_add(COMM_LOADING_3F8)) != 0;
    let mut busy = loading;
    if !loading {
        let idle = c.lw((comm as u32).wrapping_add(COMM_IDLE_3FC));
        if (idle as i64) > 0 {
            busy = true;
        }
    }
    if busy {
        return 0;
    }
    let count = c.lw(this.wrapping_add(INPUT_COUNT_10));
    if (count as i64) <= 0 {
        return 1;
    }
    let count_i = count as i64;
    let mut i: u32 = 0;
    let mut track = this.wrapping_add(INPUT_TRACKS_14);
    loop {
        let cur = c.lw(track.wrapping_add(INPUT_TRACK_CUR_04));
        let max = c.lw(track.wrapping_add(INPUT_TRACK_MAX_08));
        i = i.wrapping_add(1);
        if cur == max {
            return 0;
        }
        let more = ((i as i32) as i64) < count_i;
        track = track.wrapping_add(INPUT_SYNC_TRACK_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0023_79a0);
        }
    }
    1
}

// --- InputSync_ApplyInput (0x2379c8). --------------------------------------------------------

/// `int InputSync_ApplyInput(self)` (0x2379c8): once the comm mode is >= 14 and IsReady accepts
/// the sync, update each track's current frame (`target`, frame type, frame data), advance its
/// read index, and return 1; otherwise 0.
pub fn inputsync_apply_input(c: &mut Cpu, this: u64) -> R<u32> {
    let comm = c.lw(gp_off(c, GP_GAME_COMM));
    let mode = c.lw((comm as u32).wrapping_add(COMM_MODE_70));
    if (mode as i64) < 14 {
        return Ok(0);
    }
    let ready = call_full(c, INPUT_SYNC_IS_READY, [this, 0, 0, 0, 0, 0, 0, 0])?;
    if ready == 0 {
        return Ok(0);
    }
    let count = c.lw((this as u32).wrapping_add(INPUT_COUNT_10));
    if (count as i64) <= 0 {
        return Ok(1);
    }
    let mut i: u32 = 0;
    let mut track = (this as u32).wrapping_add(INPUT_TRACKS_14);
    loop {
        let cur = c.lw(track.wrapping_add(INPUT_TRACK_CUR_04)) as u32;
        i = i.wrapping_add(1);
        let divisor = c.lw((this as u32).wrapping_add(INPUT_DIVISOR_04)) as u32;
        let (_, rem) = abi::div(c, cur, divisor);
        let frames = c.lw(track.wrapping_add(INPUT_TRACK_FRAMES_00));
        let target = c.lw(track.wrapping_add(INPUT_TRACK_TARGET_10));
        let offset = abi::mult(c, rem, INPUT_FRAME_STRIDE);
        let frame = (frames as u32).wrapping_add(offset);
        let frame_type = c.lw(frame);
        let frame_data = sx(frame.wrapping_add(4));
        call_full(
            c,
            INPUT_PAD_UPDATE,
            [target, frame_type, frame_data, 0, 0, 0, 0, 0],
        )?;
        let next_cur = c.lw(track.wrapping_add(INPUT_TRACK_CUR_04));
        c.sw(
            track.wrapping_add(INPUT_TRACK_CUR_04),
            sx((next_cur as u32).wrapping_add(1)),
        );
        let count_now = c.lw((this as u32).wrapping_add(INPUT_COUNT_10));
        let more = ((i as i32) as i64) < (count_now as i64);
        track = track.wrapping_add(INPUT_SYNC_TRACK_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0023_7a20);
        }
    }
    Ok(1)
}

// --- InputSync_PackSample (0x237b28). --------------------------------------------------------

/// `int InputSync_PackSample(self, src, dst)` (0x237b28): copy the source count byte, clear the
/// three mask bytes, then convert each of the `src->count` floats to `v = (int)(f * 255.0f)` and
/// store nonzero low bytes into the mask/values stream. Returns `n + 4`.
pub fn input_sync_pack_sample(c: &mut Cpu, src: u32, dst: u32) -> u32 {
    let count_byte = c.lbu(src) as u32;
    c.sb(dst, count_byte as u64);
    let mut mask_ptr = dst.wrapping_add(3);
    let mut j: i32 = 2;
    loop {
        c.sb(mask_ptr, 0);
        j = j.wrapping_sub(1);
        let more = j >= 0;
        mask_ptr = mask_ptr.wrapping_sub(1);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0023_7b40);
        }
    }
    let count = c.lw(src);
    let mut i: u32 = 0;
    let mut n: u32 = 0;
    if (count as i64) > 0 {
        let mask_base = dst.wrapping_add(1);
        let vals_base = dst.wrapping_add(4);
        let mut src_vals = src.wrapping_add(4);
        let scale = FpuF32(0x437f_0000);
        loop {
            let raw = c.bus.read32(src_vals);
            let converted = (FpuF32(raw) * scale).to_i32();
            let v = (converted as u32) & 0xff;
            let i_shift = ((i as i32) >> 3) as u32;
            if v != 0 {
                let bit = 1u32 << (i & 7);
                let mask_addr = mask_base.wrapping_add(i_shift);
                let old_mask = c.lbu(mask_addr) as u32;
                let vals_addr = vals_base.wrapping_add(n);
                n = n.wrapping_add(1);
                c.sb(mask_addr, (old_mask | bit) as u64);
                c.sb(vals_addr, v as u64);
            }
            let count_now = c.lw(src);
            i = i.wrapping_add(1);
            let more = ((i as i32) as i64) < (count_now as i64);
            src_vals = src_vals.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_7b88);
            }
        }
    }
    n.wrapping_add(4)
}

// --- InputSync_UnpackSample (0x237be8). ------------------------------------------------------

/// `void InputSync_UnpackSample(self, sample, packed)` (0x237be8): store the packed count byte
/// in `sample->count`, clear the 24 sample floats, then expand each mask bit into
/// `vals[i] = bit ? packed_value * scale : 0.0f`. Leaves the last comparison/word in `v0`.
pub fn input_sync_unpack_sample(c: &mut Cpu, sample: u32, packed: u32) -> R<u64> {
    let count_byte = c.lbu(packed);
    c.sw(sample, count_byte);
    let vals_base = sample.wrapping_add(4);
    call_full(c, EA_MEM_SET, [sx(vals_base), 0, 0x60, 0, 0, 0, 0, 0])?;
    let count = c.lw(sample);
    let mut last_v0 = count;
    if (count as i64) > 0 {
        let scale = FpuF32(c.bus.read32(gp_off(c, GP_INPUT_SCALE)));
        let packed_vals = packed.wrapping_add(4);
        let mask_base = packed.wrapping_add(1);
        let mut dst = vals_base;
        let mut i: u32 = 0;
        let mut k: u32 = 0;
        loop {
            let mask_index = ((i as i32) >> 3) as u32;
            let mask_byte = c.lbu(mask_base.wrapping_add(mask_index)) as u32;
            let bit = (mask_byte >> (i & 7)) & 1;
            let src_addr = packed_vals.wrapping_add(k);
            if bit == 0 {
                c.sw(dst, 0);
            } else {
                let byte = c.lbu(src_addr) as u32;
                k = k.wrapping_add(1);
                let value = FpuF32::from_i32(byte as i32) * scale;
                c.bus.write32(dst, value.0);
            }
            let count_now = c.lw(sample);
            i = i.wrapping_add(1);
            let more = ((i as i32) as i64) < (count_now as i64);
            last_v0 = more as u64;
            dst = dst.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_7c40);
            }
        }
    }
    Ok(last_v0)
}

// --- GameRand_Seed (0x237cb0). ----------------------------------------------------------------

/// `void GameRand_Seed(unsigned seed)` (0x237cb0): seed the game RNG at `0x004c9548` with the
/// whole incoming seed lane.
pub fn game_rand_seed(c: &mut Cpu, seed: u64) -> R<()> {
    call_full(
        c,
        BX_PSEUDO_RNG_SEED,
        [GAME_RAND_STATE as u64, seed, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- GameRand_Next (0x237cd8). ----------------------------------------------------------------

/// `unsigned GameRand_Next(void)` (0x237cd8): next value from the game RNG at `0x004c9548`.
pub fn game_rand_next(c: &mut Cpu) -> R<u64> {
    call_full(
        c,
        BX_PSEUDO_RNG_NEXT_INT,
        [GAME_RAND_STATE as u64, 0, 0, 0, 0, 0, 0, 0],
    )
}

// --- ScriptEngine_ListPrepare (0x278f38). -----------------------------------------------------

/// `void ScriptEngine_ListPrepare(engine, i)` (0x278f38): prepare rider script list `i`
/// (`engine->mpNISLists + i * 0xcc` via the `mult` low word). Answers the callee's `v0`.
pub fn script_engine_list_prepare(c: &mut Cpu, engine: u32, index: u32) -> R<u64> {
    let stride = abi::mult(c, index, 0xcc);
    let base = read_script_engine(c, engine, |e| e.nis_lists);
    let a0 = sx(base.wrapping_add(stride));
    call_full(c, SCRIPT_LIST_PREPARE, [a0, 0, 0, 0, 0, 0, 0, 0])
}

// --- Save states. -----------------------------------------------------------------------------

/// `void GameStateReset_SaveState(self, stream)` (0x235990): save the base state, then the
/// three words at `+0x10`, `+0x14`, `+0x18` through the stream's slot 1.
pub fn game_state_reset_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    save_state_base(c, this, stream)?;
    save_state_fields(c, this, stream, &[GS_WORD_10, GS_WORD_14, GS_WORD_18])
}

/// `void GameStateRestartRace_SaveState(self, stream)` (0x235f48): save the base state and the
/// same three restart words at `+0x10`, `+0x14`, `+0x18`.
pub fn game_state_restart_race_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    save_state_base(c, this, stream)?;
    save_state_fields(c, this, stream, &[GS_WORD_10, GS_WORD_14, GS_WORD_18])
}

/// `void GameStateEventSelect_SaveState(self, stream)` (0x236728): save the base state, then
/// the four selection words at `+0x10`, `+0x14`, `+0x8`, `+0x18`.
pub fn game_state_event_select_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    save_state_base(c, this, stream)?;
    save_state_fields(
        c,
        this,
        stream,
        &[GS_WORD_10, GS_WORD_14, GS_DONE, GS_WORD_18],
    )
}

/// `void GameStateCountdown_SaveState(self, stream)` (0x234de0): base save only.
pub fn game_state_countdown_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    save_state_base(c, this, stream)
}

/// `void GameStateRace_SaveState(self, stream)` (0x234eb8): base save only.
pub fn game_state_race_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    save_state_base(c, this, stream)
}

/// `void GameStateWarpToEvent_SaveState(self, stream)` (0x2361c8): base save only.
pub fn game_state_warp_to_event_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    save_state_base(c, this, stream)
}

/// `void GameStateEventSwitchLoad_SaveState(self, stream)` (0x236af8): base save only.
pub fn game_state_event_switch_load_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    save_state_base(c, this, stream)
}

/// `void GameStateResetAI_SaveState(self, stream)` (0x236b70): base save only.
pub fn game_state_reset_ai_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    save_state_base(c, this, stream)
}

/// `void GameStatePreRaceMenu_SaveState(self, stream)` (0x236d60): base save only.
pub fn game_state_pre_race_menu_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    save_state_base(c, this, stream)
}

/// `void GameStateResults_SaveState(self, stream)` (0x236ec8): base save only.
pub fn game_state_results_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    save_state_base(c, this, stream)
}

/// `void GameStateFinishCinematic_SaveState(self, stream)` (0x236fa8): base save only.
pub fn game_state_finish_cinematic_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    save_state_base(c, this, stream)
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_gamestaterestartrace_load_state(c: &mut Cpu) {
    adapt(c, e_gamestaterestartrace_load_state)
}

fn e_gamestaterestartrace_load_state(c: &mut Cpu, a: &Args) -> Done {
    gamestaterestartrace_load_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_warp_to_event_update(c: &mut Cpu) {
    adapt(c, e_game_state_warp_to_event_update)
}

fn e_game_state_warp_to_event_update(c: &mut Cpu, _: &Args) -> Done {
    game_state_warp_to_event_update(c)?;
    Ok(Out::VOID)
}

fn a_game_state_event_select_ctor(c: &mut Cpu) {
    adapt(c, e_game_state_event_select_ctor)
}

fn e_game_state_event_select_ctor(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(game_state_event_select_ctor(c, this)))
}

fn a_game_state_event_select_load_state(c: &mut Cpu) {
    adapt(c, e_game_state_event_select_load_state)
}

fn e_game_state_event_select_load_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_event_select_load_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_event_switch_load_ctor(c: &mut Cpu) {
    adapt(c, e_game_state_event_switch_load_ctor)
}

fn e_game_state_event_switch_load_ctor(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(game_state_event_switch_load_ctor(c, this)))
}

fn a_game_state_reset_ai_exit(c: &mut Cpu) {
    adapt(c, e_game_state_reset_ai_exit)
}

fn e_game_state_reset_ai_exit(c: &mut Cpu, _: &Args) -> Done {
    game_state_reset_ai_exit(c)?;
    Ok(Out::VOID)
}

fn a_game_state_prerace_menu_enter(c: &mut Cpu) {
    adapt(c, e_game_state_prerace_menu_enter)
}

fn e_game_state_prerace_menu_enter(c: &mut Cpu, a: &Args) -> Done {
    game_state_prerace_menu_enter(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_game_state_pre_race_menu_update(c: &mut Cpu) {
    adapt(c, e_game_state_pre_race_menu_update)
}

fn e_game_state_pre_race_menu_update(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_pre_race_menu_update(c, a.d(0))?))
}

fn a_game_state_pre_race_menu_exit(c: &mut Cpu) {
    adapt(c, e_game_state_pre_race_menu_exit)
}

fn e_game_state_pre_race_menu_exit(c: &mut Cpu, _: &Args) -> Done {
    game_state_pre_race_menu_exit(c)?;
    Ok(Out::VOID)
}

fn a_gamestatepreracemenu_resume_race(c: &mut Cpu) {
    adapt(c, e_gamestatepreracemenu_resume_race)
}

fn e_gamestatepreracemenu_resume_race(c: &mut Cpu, _: &Args) -> Done {
    gamestatepreracemenu_resume_race(c)?;
    Ok(Out::VOID)
}

fn a_game_state_results_update(c: &mut Cpu) {
    adapt(c, e_game_state_results_update)
}

fn e_game_state_results_update(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_results_update(c, a.w(0))?))
}

fn a_game_state_results_exit(c: &mut Cpu) {
    adapt(c, e_game_state_results_exit)
}

fn e_game_state_results_exit(c: &mut Cpu, _: &Args) -> Done {
    game_state_results_exit(c)?;
    Ok(Out::VOID)
}

fn a_game_state_finish_cinematic_enter(c: &mut Cpu) {
    adapt(c, e_game_state_finish_cinematic_enter)
}

fn e_game_state_finish_cinematic_enter(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(game_state_finish_cinematic_enter(c)?))
}

fn a_game_state_finish_cinematic_update(c: &mut Cpu) {
    adapt(c, e_game_state_finish_cinematic_update)
}

fn e_game_state_finish_cinematic_update(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_finish_cinematic_update(c, a.d(0))?))
}

fn a_game_state_finish_cinematic_exit(c: &mut Cpu) {
    adapt(c, e_game_state_finish_cinematic_exit)
}

fn e_game_state_finish_cinematic_exit(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(game_state_finish_cinematic_exit(c)))
}

fn a_game_state_replay_playback_enter(c: &mut Cpu) {
    adapt(c, e_game_state_replay_playback_enter)
}

fn e_game_state_replay_playback_enter(c: &mut Cpu, _: &Args) -> Done {
    game_state_replay_playback_enter(c)?;
    Ok(Out::VOID)
}

fn a_game_state_replay_playback_exit(c: &mut Cpu) {
    adapt(c, e_game_state_replay_playback_exit)
}

fn e_game_state_replay_playback_exit(c: &mut Cpu, _: &Args) -> Done {
    game_state_replay_playback_exit(c)?;
    Ok(Out::VOID)
}

fn a_input_sync_ctor(c: &mut Cpu) {
    adapt(c, e_input_sync_ctor)
}

fn e_input_sync_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(input_sync_ctor(c, a.d(0), a.w(1), a.w(2))))
}

fn a_input_sync_is_ready(c: &mut Cpu) {
    adapt(c, e_input_sync_is_ready)
}

fn e_input_sync_is_ready(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_sync_is_ready(c, a.w(0))))
}

fn a_inputsync_apply_input(c: &mut Cpu) {
    adapt(c, e_inputsync_apply_input)
}

fn e_inputsync_apply_input(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(inputsync_apply_input(c, a.d(0))?))
}

fn a_input_sync_pack_sample(c: &mut Cpu) {
    adapt(c, e_input_sync_pack_sample)
}

fn e_input_sync_pack_sample(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(input_sync_pack_sample(c, a.w(1), a.w(2))))
}

fn a_input_sync_unpack_sample(c: &mut Cpu) {
    adapt(c, e_input_sync_unpack_sample)
}

fn e_input_sync_unpack_sample(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(input_sync_unpack_sample(c, a.w(1), a.w(2))?))
}

fn a_game_rand_seed(c: &mut Cpu) {
    adapt(c, e_game_rand_seed)
}

fn e_game_rand_seed(c: &mut Cpu, a: &Args) -> Done {
    game_rand_seed(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_game_rand_next(c: &mut Cpu) {
    adapt(c, e_game_rand_next)
}

fn e_game_rand_next(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(game_rand_next(c)?))
}

fn a_script_engine_list_prepare(c: &mut Cpu) {
    adapt(c, e_script_engine_list_prepare)
}

fn e_script_engine_list_prepare(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(script_engine_list_prepare(c, a.w(0), a.w(1))?))
}

fn a_game_state_reset_save_state(c: &mut Cpu) {
    adapt(c, e_game_state_reset_save_state)
}

fn e_game_state_reset_save_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_reset_save_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_restart_race_save_state(c: &mut Cpu) {
    adapt(c, e_game_state_restart_race_save_state)
}

fn e_game_state_restart_race_save_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_restart_race_save_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_event_select_save_state(c: &mut Cpu) {
    adapt(c, e_game_state_event_select_save_state)
}

fn e_game_state_event_select_save_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_event_select_save_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_countdown_save_state(c: &mut Cpu) {
    adapt(c, e_game_state_countdown_save_state)
}

fn e_game_state_countdown_save_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_countdown_save_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_race_save_state(c: &mut Cpu) {
    adapt(c, e_game_state_race_save_state)
}

fn e_game_state_race_save_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_race_save_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_warp_to_event_save_state(c: &mut Cpu) {
    adapt(c, e_game_state_warp_to_event_save_state)
}

fn e_game_state_warp_to_event_save_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_warp_to_event_save_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_event_switch_load_save_state(c: &mut Cpu) {
    adapt(c, e_game_state_event_switch_load_save_state)
}

fn e_game_state_event_switch_load_save_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_event_switch_load_save_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_reset_ai_save_state(c: &mut Cpu) {
    adapt(c, e_game_state_reset_ai_save_state)
}

fn e_game_state_reset_ai_save_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_reset_ai_save_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_pre_race_menu_save_state(c: &mut Cpu) {
    adapt(c, e_game_state_pre_race_menu_save_state)
}

fn e_game_state_pre_race_menu_save_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_pre_race_menu_save_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_results_save_state(c: &mut Cpu) {
    adapt(c, e_game_state_results_save_state)
}

fn e_game_state_results_save_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_results_save_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_finish_cinematic_save_state(c: &mut Cpu) {
    adapt(c, e_game_state_finish_cinematic_save_state)
}

fn e_game_state_finish_cinematic_save_state(c: &mut Cpu, a: &Args) -> Done {
    game_state_finish_cinematic_save_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// InputSync_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_input_sync_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00237060;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_input_sync_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = input_sync_ctor(c, ssx3_ee_rt::cpu::sx(x0), x1, x2);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputSync_IsReady called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_input_sync_is_ready(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00237950;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_input_sync_is_ready)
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
        let v = input_sync_is_ready(c, x0);
        set_ret(c, v);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InputSync_ApplyInput called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_inputsync_apply_input(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002379c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_inputsync_apply_input)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = inputsync_apply_input(c, ssx3_ee_rt::cpu::sx(x0));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameRand_Seed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_rand_seed(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00237cb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_game_rand_seed)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = game_rand_seed(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ListPrepare called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_engine_list_prepare(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00278f38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_engine_list_prepare)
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
        let r = script_engine_list_prepare(c, x0, x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_5fd0,
        a_gamestaterestartrace_load_state,
        "GameStateRestartRace_LoadState",
    ),
    (
        0x0023_6198,
        a_game_state_warp_to_event_update,
        "GameStateWarpToEvent_Update",
    ),
    (
        0x0023_6208,
        a_game_state_event_select_ctor,
        "GameStateEventSelect_ctor",
    ),
    (
        0x0023_67c8,
        a_game_state_event_select_load_state,
        "GameStateEventSelect_LoadState",
    ),
    (
        0x0023_6868,
        a_game_state_event_switch_load_ctor,
        "GameStateEventSwitchLoad_ctor",
    ),
    (
        0x0023_6b38,
        a_game_state_reset_ai_exit,
        "GameStateResetAI_Exit",
    ),
    (
        0x0023_6bb0,
        a_game_state_prerace_menu_enter,
        "GameStatePreRaceMenu_Enter",
    ),
    (
        0x0023_6c48,
        a_game_state_pre_race_menu_update,
        "GameStatePreRaceMenu_Update",
    ),
    (
        0x0023_6c88,
        a_game_state_pre_race_menu_exit,
        "GameStatePreRaceMenu_Exit",
    ),
    (
        0x0023_6cd8,
        a_gamestatepreracemenu_resume_race,
        "GameStatePreRaceMenu_ResumeRace",
    ),
    (
        0x0023_6e60,
        a_game_state_results_update,
        "GameStateResults_Update",
    ),
    (
        0x0023_6ea0,
        a_game_state_results_exit,
        "GameStateResults_Exit",
    ),
    (
        0x0023_6f08,
        a_game_state_finish_cinematic_enter,
        "GameStateFinishCinematic_Enter",
    ),
    (
        0x0023_6f40,
        a_game_state_finish_cinematic_update,
        "GameStateFinishCinematic_Update",
    ),
    (
        0x0023_6f90,
        a_game_state_finish_cinematic_exit,
        "GameStateFinishCinematic_Exit",
    ),
    (
        0x0023_6fe8,
        a_game_state_replay_playback_enter,
        "GameStateReplayPlayback_Enter",
    ),
    (
        0x0023_7038,
        a_game_state_replay_playback_exit,
        "GameStateReplayPlayback_Exit",
    ),
    (0x0023_7060, a_input_sync_ctor, "InputSync_ctor"),
    (0x0023_7950, a_input_sync_is_ready, "InputSync_IsReady"),
    (0x0023_79c8, a_inputsync_apply_input, "InputSync_ApplyInput"),
    (
        0x0023_7b28,
        a_input_sync_pack_sample,
        "InputSync_PackSample",
    ),
    (
        0x0023_7be8,
        a_input_sync_unpack_sample,
        "InputSync_UnpackSample",
    ),
    (0x0023_7cb0, a_game_rand_seed, "GameRand_Seed"),
    (0x0023_7cd8, a_game_rand_next, "GameRand_Next"),
    (
        0x0027_8f38,
        a_script_engine_list_prepare,
        "ScriptEngine_ListPrepare",
    ),
    (
        0x0023_5990,
        a_game_state_reset_save_state,
        "GameStateReset_SaveState",
    ),
    (
        0x0023_5f48,
        a_game_state_restart_race_save_state,
        "GameStateRestartRace_SaveState",
    ),
    (
        0x0023_6728,
        a_game_state_event_select_save_state,
        "GameStateEventSelect_SaveState",
    ),
    (
        0x0023_4de0,
        a_game_state_countdown_save_state,
        "GameStateCountdown_SaveState",
    ),
    (
        0x0023_4eb8,
        a_game_state_race_save_state,
        "GameStateRace_SaveState",
    ),
    (
        0x0023_61c8,
        a_game_state_warp_to_event_save_state,
        "GameStateWarpToEvent_SaveState",
    ),
    (
        0x0023_6af8,
        a_game_state_event_switch_load_save_state,
        "GameStateEventSwitchLoad_SaveState",
    ),
    (
        0x0023_6b70,
        a_game_state_reset_ai_save_state,
        "GameStateResetAI_SaveState",
    ),
    (
        0x0023_6d60,
        a_game_state_pre_race_menu_save_state,
        "GameStatePreRaceMenu_SaveState",
    ),
    (
        0x0023_6ec8,
        a_game_state_results_save_state,
        "GameStateResults_SaveState",
    ),
    (
        0x0023_6fa8,
        a_game_state_finish_cinematic_save_state,
        "GameStateFinishCinematic_SaveState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const STATE_MANAGER_UI_48: u32 = 0x48;
    const STATE_MANAGER_AI_0C: u32 = 0x0c;
    const GAME_RACE_FLAG_8C: u32 = 0x8c;
    const GAME_LOAD_INDICATOR_94: u32 = 0x94;
    const GAME_RACE_0C: u32 = 0x0c;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::script_engine::ScriptEngine;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `gamestate_2`).
    const GATE: u32 = DATA + 0x3520;
    const MAGIC: u32 = 0x5e24_0023;

    /// The private fixture range: `DATA + 0xf8_0000 .. DATA + 0xfc_0000`.
    const F: u32 = DATA + 0xf8_0000;
    const CFG: u32 = F;
    const CFG_UNWIND: u32 = CFG;
    const CFG_CALLS: u32 = CFG + 0x04;
    const CFG_READY: u32 = CFG + 0x08;
    const CFG_STATUS: u32 = CFG + 0x0c;
    const CFG_RAND: u32 = CFG + 0x10;
    const CFG_SCRIPT_V0: u32 = CFG + 0x14;

    const SELF: u32 = F + 0x100;
    const STREAM: u32 = F + 0x300;
    const STREAM_VT: u32 = F + 0x400;
    const WORLD: u32 = F + 0x500;
    const GAME: u32 = F + 0x600;
    const STATE_MGR: u32 = F + 0x700;
    const AI_OBJ: u32 = F + 0x800;
    const AI_VT: u32 = F + 0x900;
    const COMM: u32 = F + 0xa00;
    const BE_OBJ: u32 = F + 0xb00;
    const IFACE: u32 = F + 0xc00;
    const AUDIO: u32 = F + 0xd00;
    const ENGINE: u32 = F + 0xe00;
    const WSCRIPT: u32 = F + 0xf00;
    const SRC: u32 = F + 0x1200;
    const DST: u32 = F + 0x1300;
    const PACKED: u32 = F + 0x1400;
    const SAMPLE: u32 = F + 0x1500;
    const FRAMES: u32 = F + 0x1600;
    const TARGET: u32 = F + 0x2000;
    const MISC: u32 = F + 0x2100;
    const RACE: u32 = F + 0x2200;

    const STREAM_WRITE_TARGET: u32 = 0x0023_3af0;
    const AI_RESTART_TARGET: u32 = 0x0012_9768;

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: u16, func: u32) {
        c.bus.write16(vt.wrapping_add(off), delta);
        c.bus.write32(vt.wrapping_add(off).wrapping_add(4), func);
    }

    fn pick_delta(r: &mut Rng, seed: u32, salt: u32) -> u16 {
        match seed.wrapping_add(salt) % 8 {
            0 => 0,
            1 => 4,
            2 => (-4i16) as u16,
            3 => 0x7ffc,
            4 => i16::MIN as u16,
            5 => 8,
            6 => (-8i16) as u16,
            _ => r.next_u32() as u16,
        }
    }

    fn begin_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n + 1);
        n
    }

    fn unwind_now(c: &mut Cpu, n: u32) -> bool {
        if c.bus.read32(CFG_UNWIND) == n {
            c.pc = 0xdead_0000;
            true
        } else {
            false
        }
    }

    fn fake_return(c: &mut Cpu, n: u32, v: u64) {
        c.g[V0][0] = v;
        if !unwind_now(c, n) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    gated_fake!(
        fake_request_state,
        s06,
        OVERRIDE_00231250,
        f_00231250__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_goto_next,
        s06,
        OVERRIDE_00233AA0,
        f_00233aa0__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_save_state,
        s06,
        OVERRIDE_00233AF0,
        f_00233af0__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_load_state,
        s06,
        OVERRIDE_00233B28,
        f_00233b28__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_resume_race,
        s06,
        OVERRIDE_00236CD8,
        f_00236cd8__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_is_ready,
        s06,
        OVERRIDE_00237950,
        f_00237950__generated,
        |c| {
            let n = begin_call(c);
            let v = c.bus.read32(CFG_READY);
            fake_return(c, n, sx(v));
        }
    );
    gated_fake!(
        fake_overlay_reset,
        s09,
        OVERRIDE_002EA820,
        f_002ea820__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_be_set_phase,
        s01,
        OVERRIDE_0014DE68,
        f_0014de68__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_open_screen_for_state,
        s05,
        OVERRIDE_0020A8F8,
        f_0020a8f8__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_be_instance,
        s01,
        OVERRIDE_0014DC80,
        f_0014dc80__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, sx(BE_OBJ));
        }
    );
    gated_fake!(
        fake_be_interface,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, sx(IFACE));
        }
    );
    gated_fake!(
        fake_close_all,
        s13,
        OVERRIDE_0039F840,
        f_0039f840__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_audio_instance,
        s07,
        OVERRIDE_0028B180,
        f_0028b180__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, sx(AUDIO));
        }
    );
    gated_fake!(
        fake_play_tune,
        s07,
        OVERRIDE_0028CDF8,
        f_0028cdf8__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_list_stop,
        s07,
        OVERRIDE_002790A0,
        f_002790a0__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_channel_status,
        s07,
        OVERRIDE_00279220,
        f_00279220__generated,
        |c| {
            let n = begin_call(c);
            let v = c.bus.read32(CFG_STATUS);
            fake_return(c, n, sx(v));
        }
    );
    gated_fake!(
        fake_audio_reset,
        s07,
        OVERRIDE_002871B0,
        f_002871b0__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_script_man_load,
        s10,
        OVERRIDE_00309030,
        f_00309030__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_script_man_unload,
        s10,
        OVERRIDE_00309F18,
        f_00309f18__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_world_view_set,
        s04,
        OVERRIDE_001F36D8,
        f_001f36d8__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_open_screen,
        s05,
        OVERRIDE_0020AB50,
        f_0020ab50__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_script_proc_delete,
        s10,
        OVERRIDE_00308F38,
        f_00308f38__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_script_proc_spawn,
        s10,
        OVERRIDE_00308C60,
        f_00308c60__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_input_pad_update,
        s10,
        OVERRIDE_00321298,
        f_00321298__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_mem_set,
        s14,
        OVERRIDE_003E6448,
        f_003e6448__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_rng_seed,
        s10,
        OVERRIDE_00317958,
        f_00317958__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );
    gated_fake!(
        fake_rng_next,
        s10,
        OVERRIDE_00317A08,
        f_00317a08__generated,
        |c| {
            let n = begin_call(c);
            let v = c.bus.read32(CFG_RAND);
            fake_return(c, n, sx(v));
        }
    );
    gated_fake!(
        fake_script_list_prepare,
        s07,
        OVERRIDE_00276270,
        f_00276270__generated,
        |c| {
            let n = begin_call(c);
            let v = c.bus.read32(CFG_SCRIPT_V0);
            fake_return(c, n, sx(v));
        }
    );
    gated_fake!(
        fake_ai_restart,
        s00,
        OVERRIDE_00129768,
        f_00129768__generated,
        |c| {
            let n = begin_call(c);
            fake_return(c, n, 0);
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0023_1250, fake_request_state);
            hook(0x0023_3aa0, fake_goto_next);
            hook(0x0023_3af0, fake_save_state);
            hook(0x0023_3b28, fake_load_state);
            hook(0x0023_6cd8, fake_resume_race);
            hook(0x0023_7950, fake_is_ready);
            hook(0x002e_a820, fake_overlay_reset);
            hook(0x0014_de68, fake_be_set_phase);
            hook(0x0020_a8f8, fake_open_screen_for_state);
            hook(0x0014_dc80, fake_be_instance);
            hook(0x0014_dd58, fake_be_interface);
            hook(0x0039_f840, fake_close_all);
            hook(0x0028_b180, fake_audio_instance);
            hook(0x0028_cdf8, fake_play_tune);
            hook(0x0027_90a0, fake_list_stop);
            hook(0x0027_9220, fake_channel_status);
            hook(0x0028_71b0, fake_audio_reset);
            hook(0x0030_9030, fake_script_man_load);
            hook(0x0030_9f18, fake_script_man_unload);
            hook(0x001f_36d8, fake_world_view_set);
            hook(0x0020_ab50, fake_open_screen);
            hook(0x0030_8f38, fake_script_proc_delete);
            hook(0x0030_8c60, fake_script_proc_spawn);
            hook(0x0032_1298, fake_input_pad_update);
            hook(0x003e_6448, fake_mem_set);
            hook(0x0031_7958, fake_rng_seed);
            hook(0x0031_7a08, fake_rng_next);
            hook(0x0027_6270, fake_script_list_prepare);
            hook(0x0012_9768, fake_ai_restart);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        for i in 0..16u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        c.bus.write32(CFG_UNWIND, u32::MAX);
        r
    }

    /// A state, a stream at `STREAM` with its vtable at `STREAM_VT`, and a random delta in the
    /// stream's write slot. The base save/load calls and the stream calls both go through the
    /// gated fakes (the stream target is the real base-save address so it can unwind too).
    fn save_state_setup(c: &mut Cpu, seed: u32, entry: u32, load: bool, calls: u32) {
        let mut r = start(c, seed, entry);
        fill(c, &mut r, SELF, 0x30 / 4);
        fill(c, &mut r, STREAM, 0x20 / 4);
        c.bus.write32(STREAM, STREAM_VT);
        let delta = pick_delta(&mut r, seed, entry);
        let slot = if load { 0x10 } else { 0x08 };
        set_slot(c, STREAM_VT, slot, delta, STREAM_WRITE_TARGET);
        let hi_this = if seed % 3 == 0 {
            0xdead_beef_0000_0000u64
        } else {
            0
        };
        let hi_stream = if seed % 3 == 1 {
            0x5555_0000_0000_0000u64
        } else {
            0
        };
        c.g[A0][0] = hi_this | SELF as u64;
        c.g[A1][0] = hi_stream | STREAM as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
        let unwind = match (seed / 8) % calls {
            0 => 0,
            k if k + 1 < calls => k,
            _ => u32::MAX,
        };
        c.bus.write32(CFG_UNWIND, unwind);
    }

    fn save_wrapper_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = start(c, seed, entry);
        fill(c, &mut r, SELF, 0x30 / 4);
        let hi_this = if seed % 3 == 0 {
            0xdead_beef_0000_0000u64
        } else {
            0
        };
        let hi_stream = if seed % 3 == 1 {
            0x5555_0000_0000_0000u64
        } else {
            0
        };
        c.g[A0][0] = hi_this | SELF as u64;
        c.g[A1][0] = hi_stream | STREAM as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
        c.bus
            .write32(CFG_UNWIND, if seed % 4 == 0 { 0 } else { u32::MAX });
    }

    fn save_wrapper_boundary(typed: fn(&mut Cpu), entry: u32) {
        fakes::boundary_mapped(
            typed,
            48,
            &|c, seed| save_wrapper_setup(c, seed, entry),
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateRestartRace_LoadState (0x235fd0). ---------------------------------------------
    // Branches: base load with whole 64-bit self/data, three stream vtable slot-2 calls
    // (offsets +0x10/+0x14/+0x18) with random signed deltas, and an unwind at each of the four
    // calls ((seed / 8) % 5 = 0..3; 4 = no unwind).
    #[test]
    fn gamestaterestartrace_load_state_boundary() {
        fakes::boundary_mapped(
            a_gamestaterestartrace_load_state,
            96,
            &|c, seed| save_state_setup(c, seed, 0x0023_5fd0, true, 5),
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateWarpToEvent_Update (0x236198). -----------------------------------------------
    // Branches: the single RequestState call with (world->game, 1, 0, 0), and an unwind on the
    // call (seed % 3 == 0).
    #[test]
    fn game_state_warp_to_event_update_boundary() {
        fakes::boundary_mapped(
            a_game_state_warp_to_event_update,
            32,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6198);
                fill(c, &mut r, WORLD, 0x20 / 4);
                fill(c, &mut r, GAME, 0x10 / 4);
                c.bus.write32(gp_off(c, GP_WORLD), WORLD);
                c.bus.write32(WORLD + WORLD_GAME, GAME);
                c.bus
                    .write32(CFG_UNWIND, if seed % 3 == 0 { 0 } else { u32::MAX });
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateEventSelect_ctor (0x236208). ------------------------------------------------
    // Branches: straight-line ctor (no calls); self and the GP-relative state-manager slot are
    // seeded with random words and the returned whole self is exercised with high garbage.
    #[test]
    fn game_state_event_select_ctor_boundary() {
        fakes::boundary_mapped(
            a_game_state_event_select_ctor,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6208);
                fill(c, &mut r, SELF, 0x40 / 4);
                c.bus.write32(gp_off(c, GP_STATE_MANAGER), r.next_u32());
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateEventSelect_LoadState (0x2367c8). -------------------------------------------
    // Branches: base load with whole 64-bit self/data, four stream vtable slot-2 calls
    // (offsets +0x10/+0x14/+0x8/+0x18), random signed deltas, and an unwind at each of the five
    // calls ((seed / 8) % 6 = 0..4; 5 = no unwind).
    #[test]
    fn game_state_event_select_load_state_boundary() {
        fakes::boundary_mapped(
            a_game_state_event_select_load_state,
            96,
            &|c, seed| save_state_setup(c, seed, 0x0023_67c8, true, 6),
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateEventSwitchLoad_ctor (0x236868). --------------------------------------------
    // Branches: straight-line ctor (no calls), random seeded self/GP slot, high garbage in the
    // returned self.
    #[test]
    fn game_state_event_switch_load_ctor_boundary() {
        fakes::boundary_mapped(
            a_game_state_event_switch_load_ctor,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6868);
                fill(c, &mut r, SELF, 0x40 / 4);
                c.bus.write32(gp_off(c, GP_STATE_MANAGER), r.next_u32());
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateResetAI_Exit (0x236b38). ----------------------------------------------------
    // Branches: the virtual AI_Restart call at the AI manager's slot 5 (+0x28) with argument 3,
    // random signed deltas, and an unwind at the call (seed % 4 == 0).
    #[test]
    fn game_state_reset_ai_exit_boundary() {
        fakes::boundary_mapped(
            a_game_state_reset_ai_exit,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6b38);
                fill(c, &mut r, STATE_MGR, 0x20 / 4);
                fill(c, &mut r, AI_OBJ, 0x40 / 4);
                c.bus.write32(gp_off(c, GP_STATE_MANAGER), STATE_MGR);
                c.bus.write32(STATE_MGR + STATE_MANAGER_AI_0C, AI_OBJ);
                c.bus.write32(AI_OBJ + AI_VTABLE_CC, AI_VT);
                let delta = pick_delta(&mut r, seed, 1);
                set_slot(c, AI_VT, 0x28, delta, AI_RESTART_TARGET);
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.bus
                    .write32(CFG_UNWIND, if seed % 4 == 0 { 0 } else { u32::MAX });
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStatePreRaceMenu_Enter (0x236bb0). -----------------------------------------------
    // Branches: done clear; comm null -> main path; comm present with +4 clear -> main path;
    // comm present with +4 set -> early path (two calls only); pause stack push/flag/depth
    // updates with wrapping depths; unwinds at each call position ((seed / 6) % 4 = 0..2,
    // other = no unwind).
    #[test]
    fn game_state_prerace_menu_enter_boundary() {
        fakes::boundary_mapped(
            a_game_state_prerace_menu_enter,
            96,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6bb0);
                fill(c, &mut r, SELF, 0x20 / 4);
                fill(c, &mut r, WORLD, 0x20 / 4);
                fill(c, &mut r, GAME, 0x80 / 4);
                c.bus.write32(GAME + 0x64, TARGET);
                match seed % 6 {
                    0 => c.bus.write32(gp_off(c, GP_GAME_COMM), 0),
                    1 | 2 => {
                        c.bus.write32(gp_off(c, GP_GAME_COMM), COMM);
                        c.bus.write32(COMM + COMM_ACTIVE_4, 0);
                    }
                    _ => {
                        c.bus.write32(gp_off(c, GP_GAME_COMM), COMM);
                        c.bus.write32(COMM + COMM_ACTIVE_4, 1);
                    }
                }
                c.bus.write32(gp_off(c, GP_WORLD), WORLD);
                c.bus.write32(WORLD + WORLD_GAME, GAME);
                let depths = [0u32, 1, 2, 0xffff_ffff, 0x7fff_ffff];
                c.bus.write32(
                    gp_off(c, GP_PAUSE_DEPTH),
                    depths[(seed / 6) as usize % depths.len()],
                );
                c.bus.write32(gp_off(c, GP_PAUSE_TOP), r.next_u32());
                c.bus.write32(PAUSE_FLAGS_WORD, r.next_u32());
                for i in 0..8u32 {
                    c.bus
                        .write32(STATE_STACK.wrapping_add(4 * i), (i * 3 + seed) % 16);
                }
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                let unwind = match (seed / 6) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    _ => u32::MAX,
                };
                c.bus.write32(CFG_UNWIND, unwind);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStatePreRaceMenu_Update (0x236c48). ----------------------------------------------
    // Branches: comm null / comm present with +4 zero (check done) / comm present with +4 set
    // (early return); done flag 1 (GotoNext called with whole self) vs not 1 (no call); unwind at
    // the GotoNext call for some seeds.
    #[test]
    fn game_state_pre_race_menu_update_boundary() {
        fakes::boundary_mapped(
            a_game_state_pre_race_menu_update,
            48,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6c48);
                fill(c, &mut r, SELF, 0x20 / 4);
                match seed % 3 {
                    0 => c.bus.write32(gp_off(c, GP_GAME_COMM), 0),
                    1 => {
                        c.bus.write32(gp_off(c, GP_GAME_COMM), COMM);
                        c.bus.write32(COMM + COMM_ACTIVE_4, 0);
                    }
                    _ => {
                        c.bus.write32(gp_off(c, GP_GAME_COMM), COMM);
                        c.bus.write32(COMM + COMM_ACTIVE_4, 1);
                    }
                }
                let done_vals = [1u32, 0, 2, 0xffff_ffff];
                c.bus
                    .write32(SELF + GS_DONE, done_vals[((seed / 3) % 4) as usize]);
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus
                    .write32(CFG_UNWIND, if seed % 2 == 0 { 0 } else { u32::MAX });
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStatePreRaceMenu_Exit (0x236c88). -------------------------------------------------
    // Branches: depth pop and stack/flags lookup with depths 1, 2, 3, wrapping 0xffffffff and 0,
    // and an unwind on the ResumeRace call (seed % 4 == 0).
    #[test]
    fn game_state_pre_race_menu_exit_boundary() {
        fakes::boundary_mapped(
            a_game_state_pre_race_menu_exit,
            48,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6c88);
                let depths = [1u32, 2, 3, 0xffff_ffff, 0];
                c.bus.write32(
                    gp_off(c, GP_PAUSE_DEPTH),
                    depths[seed as usize % depths.len()],
                );
                for i in 0..10u32 {
                    c.bus.write32(
                        STATE_STACK.wrapping_add(4 * i).wrapping_sub(8),
                        (i + seed) % 16,
                    );
                }
                for i in 0..16u32 {
                    c.bus
                        .write32(STATE_FLAGS_TABLE.wrapping_add(4 * i), r.next_u32());
                }
                c.bus.write32(gp_off(c, GP_PAUSE_TOP), r.next_u32());
                c.g[A0][0] = 0xdead_beef_0000_0000u64 | SELF as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus
                    .write32(CFG_UNWIND, if seed % 4 == 0 { 0 } else { u32::MAX });
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStatePreRaceMenu_ResumeRace (0x236cd8). ------------------------------------------
    // Branches: Stop list / GetBE / GetInterface; world type byte == 4 (skip AI) vs other (AI
    // virtual slot 5 call and manager+0x14 = 1); audio instance + reset sounds; unwinds at each
    // of the six call positions ((seed / 12) % 7 = 0..5; 6 = no unwind) with both world-type
    // paths across seeds.
    #[test]
    fn gamestatepreracemenu_resume_race_boundary() {
        fakes::boundary_mapped(
            a_gamestatepreracemenu_resume_race,
            96,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6cd8);
                fill(c, &mut r, STATE_MGR, 0x20 / 4);
                fill(c, &mut r, AI_OBJ, 0x40 / 4);
                c.bus.write32(gp_off(c, GP_SCRIPT_ENGINE), ENGINE);
                c.bus.write32(gp_off(c, GP_STATE_MANAGER), STATE_MGR);
                c.bus.write32(STATE_MGR + STATE_MANAGER_AI_0C, AI_OBJ);
                c.bus.write32(AI_OBJ + AI_VTABLE_CC, AI_VT);
                let delta = pick_delta(&mut r, seed, 2);
                set_slot(c, AI_VT, 0x28, delta, AI_RESTART_TARGET);
                let non_mode4 = [0u8, 1, 5, 6, 7, 8];
                c.bus.write8(
                    WORLD_TYPE_BYTE,
                    if seed % 2 == 0 {
                        4
                    } else {
                        non_mode4[(seed as usize / 2) % non_mode4.len()]
                    },
                );
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                let unwind = match (seed / 12) % 7 {
                    0..=5 => (seed / 12) as u32 % 6,
                    _ => u32::MAX,
                };
                c.bus.write32(CFG_UNWIND, unwind);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateResults_Update (0x236e60). ---------------------------------------------------
    // Branches: done flag == 1 (RequestState 0xe, 2, 0) vs other values (0, 2, 0xffffffff, no
    // call); whole game pointer loaded from world+0x84; unwind at the call for some seeds.
    #[test]
    fn game_state_results_update_boundary() {
        fakes::boundary_mapped(
            a_game_state_results_update,
            48,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6e60);
                fill(c, &mut r, SELF, 0x20 / 4);
                c.bus.write32(gp_off(c, GP_WORLD), WORLD);
                c.bus.write32(WORLD + WORLD_GAME, GAME);
                fill(c, &mut r, WORLD, 0x20 / 4);
                fill(c, &mut r, GAME, 0x10 / 4);
                c.bus.write32(WORLD + WORLD_GAME, GAME);
                let done = [1u32, 0, 2, 0xffff_ffff];
                c.bus
                    .write32(SELF + GS_DONE, done[((seed / 2) % 4) as usize]);
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus
                    .write32(CFG_UNWIND, if seed % 3 == 0 { 0 } else { u32::MAX });
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateResults_Exit (0x236ea0). -----------------------------------------------------
    // Branches: state manager +0x48 pointer -> +0x18, exercised with normal and wrapping / sign
    // bit pointer values, and an unwind on the CloseAll call (seed % 3 == 0).
    #[test]
    fn game_state_results_exit_boundary() {
        fakes::boundary_mapped(
            a_game_state_results_exit,
            48,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6ea0);
                fill(c, &mut r, STATE_MGR, 0x20 / 4);
                c.bus.write32(gp_off(c, GP_STATE_MANAGER), STATE_MGR);
                let uis = [MISC, 0xffff_fff0u32, 0, 0x8000_0000];
                c.bus.write32(
                    STATE_MGR + STATE_MANAGER_UI_48,
                    uis[seed as usize % uis.len()],
                );
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus
                    .write32(CFG_UNWIND, if seed % 3 == 0 { 0 } else { u32::MAX });
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateFinishCinematic_Enter (0x236f08). --------------------------------------------
    // Branches: GetInstance + PlayCharacterTune calls, then world/game/race load and
    // race+0x8c = 1; unwinds at call 0 (GetInstance) and call 1 (PlayCharacterTune) plus no
    // unwind.
    #[test]
    fn game_state_finish_cinematic_enter_boundary() {
        fakes::boundary_mapped(
            a_game_state_finish_cinematic_enter,
            48,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6f08);
                fill(c, &mut r, WORLD, 0x20 / 4);
                fill(c, &mut r, GAME, 0x20 / 4);
                fill(c, &mut r, RACE, 0x20 / 4);
                c.bus.write32(gp_off(c, GP_WORLD), WORLD);
                c.bus.write32(WORLD + WORLD_GAME, GAME);
                c.bus.write32(GAME + GAME_RACE_0C, RACE);
                c.bus.write32(RACE + GAME_RACE_FLAG_8C, r.next_u32());
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                let unwind = match seed % 3 {
                    0 => 0,
                    1 => 1,
                    _ => u32::MAX,
                };
                c.bus.write32(CFG_UNWIND, unwind);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateFinishCinematic_Update (0x236f40). -------------------------------------------
    // Branches: channel-status values 0, 5 (not busy -> GotoNext with whole self), 1, 6,
    // 0xffffffff (busy -> no call); unwinds on the status call and on the GotoNext call.
    #[test]
    fn game_state_finish_cinematic_update_boundary() {
        fakes::boundary_mapped(
            a_game_state_finish_cinematic_update,
            80,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6f40);
                fill(c, &mut r, SELF, 0x20 / 4);
                c.bus.write32(gp_off(c, GP_SCRIPT_ENGINE), ENGINE);
                let statuses = [0u32, 1, 5, 6, 0xffff_ffff];
                c.bus
                    .write32(CFG_STATUS, statuses[((seed / 10) % 5) as usize]);
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                let unwind = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    _ => u32::MAX,
                };
                c.bus.write32(CFG_UNWIND, unwind);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateFinishCinematic_Exit (0x236f90). ---------------------------------------------
    // Branches: straight-line load of world/game/race and race+0x8c = 0 (no calls).
    #[test]
    fn game_state_finish_cinematic_exit_boundary() {
        fakes::boundary_mapped(
            a_game_state_finish_cinematic_exit,
            32,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6f90);
                fill(c, &mut r, WORLD, 0x20 / 4);
                fill(c, &mut r, GAME, 0x20 / 4);
                fill(c, &mut r, RACE, 0x20 / 4);
                c.bus.write32(gp_off(c, GP_WORLD), WORLD);
                c.bus.write32(WORLD + WORLD_GAME, GAME);
                c.bus.write32(GAME + GAME_RACE_0C, RACE);
                c.bus.write32(RACE + GAME_RACE_FLAG_8C, r.next_u32());
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateReplayPlayback_Enter (0x236fe8). ---------------------------------------------
    // Branches: ScriptMan load/unload, WorldViewSet on game+0x94, UI screen 0x11; unwinds at
    // each of the four call positions ((seed / 8) % 5 = 0..3; 4 = no unwind).
    #[test]
    fn game_state_replay_playback_enter_boundary() {
        fakes::boundary_mapped(
            a_game_state_replay_playback_enter,
            80,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_6fe8);
                fill(c, &mut r, WORLD, 0x20 / 4);
                fill(c, &mut r, GAME, 0xa0 / 4);
                c.bus.write32(gp_off(c, GP_WSCRIPT), WSCRIPT);
                c.bus.write32(gp_off(c, GP_WORLD), WORLD);
                c.bus.write32(WORLD + WORLD_GAME, GAME);
                c.bus.write32(GAME + GAME_LOAD_INDICATOR_94, MISC);
                let unwind = match (seed / 8) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => u32::MAX,
                };
                c.bus.write32(CFG_UNWIND, unwind);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateReplayPlayback_Exit (0x237038). ----------------------------------------------
    // Branches: DeleteAllProcesses + SpawnMissions with whole script-manager pointer, unwinds at
    // call 0 / call 1 / no unwind.
    #[test]
    fn game_state_replay_playback_exit_boundary() {
        fakes::boundary_mapped(
            a_game_state_replay_playback_exit,
            48,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_7038);
                c.bus.write32(gp_off(c, GP_WSCRIPT), WSCRIPT);
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
                let unwind = match seed % 3 {
                    0 => 0,
                    1 => 1,
                    _ => u32::MAX,
                };
                c.bus.write32(CFG_UNWIND, unwind);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- InputSync_ctor (0x237060). ------------------------------------------------------------
    // Branches: step values 0, 1, 2, 3, 7, 60, 0xffffffff, 0x80000000 and random; whole self
    // pointer with high garbage; no calls. Covers both mults/div (including divide by zero) and
    // all store slots.
    #[test]
    fn input_sync_ctor_boundary() {
        fakes::boundary_mapped(
            a_input_sync_ctor,
            128,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_7060);
                fill(c, &mut r, SELF, 0x40 / 4);
                let steps = [0u32, 1, 2, 3, 7, 60, 0xffff_ffff, 0x8000_0000];
                let step = match seed % 9 {
                    0..=7 => steps[seed as usize % steps.len()],
                    _ => r.next_u32(),
                };
                let hi_this = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let hi_a1 = if seed % 3 == 1 {
                    0x5555_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi_this | SELF as u64;
                c.g[A1][0] = hi_a1 | r.next_u32() as u64;
                c.g[A2][0] = step as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- InputSync_IsReady (0x237950). ---------------------------------------------------------
    // Branches: comm mode < 14 (13, negative) -> 0; mode >= 14 with loading word nonzero -> 0;
    // loading 0 with idle word > 0 -> 0; both clear and count <= 0 (0/negative) -> 1; count
    // 1..3 with a full track at each position and all tracks not full -> 0/1. The loop's event
    // back edge is not reached (the test machine's next_event is far in the future).
    #[test]
    fn input_sync_is_ready_boundary() {
        fakes::boundary_mapped(
            a_input_sync_is_ready,
            200,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_7950);
                fill(c, &mut r, SELF, 0x80 / 4);
                let modes = [13u32, 14, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff];
                c.bus.write32(gp_off(c, GP_GAME_COMM), COMM);
                c.bus
                    .write32(COMM + COMM_MODE_70, modes[(seed % 5) as usize]);
                let loading = (seed / 5) % 2 != 0;
                c.bus.write32(COMM + COMM_LOADING_3F8, loading as u32);
                let idles = [0u32, 1, 0xffff_ffff, 0x8000_0000];
                c.bus
                    .write32(COMM + COMM_IDLE_3FC, idles[((seed / 10) % 4) as usize]);
                let counts = [0u32, 0xffff_ffff, 1, 2, 3];
                let count = counts[((seed / 20) % 5) as usize];
                c.bus.write32(SELF + INPUT_COUNT_10, count);
                let full = ((seed / 40) % 4) as usize; // 0 none, 1..3 track index
                for i in 0..3u32 {
                    let t = SELF
                        .wrapping_add(INPUT_TRACKS_14)
                        .wrapping_add(INPUT_SYNC_TRACK_STRIDE * i);
                    let is_full = full == i as usize + 1;
                    c.bus
                        .write32(t + INPUT_TRACK_CUR_04, if is_full { 5u32 } else { 1u32 });
                    c.bus
                        .write32(t + INPUT_TRACK_MAX_08, if is_full { 5u32 } else { 2u32 });
                }
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- InputSync_ApplyInput (0x2379c8). ------------------------------------------------------
    // Branches: comm mode < 14 (early 0); mode >= 14 with IsReady 0 (returns 0); IsReady 1 with
    // count <= 0 (0/negative -> 1); count 1..3 loop updating tracks with divisors 1, 2, 3, 0,
    // 0xffffffff and various current indices, and an unwind at the IsReady call and at each
    // InputPad_Update call. The loop's event back edge is not reached.
    #[test]
    fn inputsync_apply_input_boundary() {
        fakes::boundary_mapped(
            a_inputsync_apply_input,
            200,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_79c8);
                fill(c, &mut r, SELF, 0x200 / 4);
                c.bus.write32(gp_off(c, GP_GAME_COMM), COMM);
                c.bus.write32(
                    COMM + COMM_MODE_70,
                    if (seed / 5) % 2 == 0 { 13 } else { 14 },
                );
                c.bus
                    .write32(CFG_READY, if (seed / 10) % 2 == 0 { 1 } else { 0 });
                let counts = [0u32, 0xffff_ffff, 1, 2, 3];
                c.bus
                    .write32(SELF + INPUT_COUNT_10, counts[((seed / 20) % 5) as usize]);
                let divisors = [1u32, 2, 3, 0, 0xffff_ffff];
                c.bus
                    .write32(SELF + INPUT_DIVISOR_04, divisors[((seed / 4) % 5) as usize]);
                for i in 0..3u32 {
                    let t = SELF
                        .wrapping_add(INPUT_TRACKS_14)
                        .wrapping_add(INPUT_SYNC_TRACK_STRIDE * i);
                    c.bus.write32(t + INPUT_TRACK_FRAMES_00, FRAMES);
                    c.bus.write32(t + INPUT_TRACK_CUR_04, i);
                    c.bus.write32(t + 0x08, r.next_u32());
                    c.bus.write32(t + INPUT_TRACK_TARGET_10, TARGET + 0x10 * i);
                }
                fill(c, &mut r, FRAMES, 0x400 / 4);
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                let unwind = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => u32::MAX,
                };
                c.bus.write32(CFG_UNWIND, unwind);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- InputSync_PackSample (0x237b28). ------------------------------------------------------
    // Branches: src counts -1, 0 (no sample loop) and 1, 7, 8, 9, 16, 23, 24 (all three mask
    // bytes); each sample float either zero, 0.5, 1/255, 256/255 or an edge pattern, covering
    // both the "v == 0" skip and the mask/vals stores; mask clear loop; no calls.
    #[test]
    fn input_sync_pack_sample_boundary() {
        fakes::boundary_mapped(
            a_input_sync_pack_sample,
            128,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_7b28);
                fill(c, &mut r, SRC, 0x70 / 4);
                fill(c, &mut r, DST, 0x40 / 4);
                let counts = [-1i32, 0, 1, 7, 8, 9, 16, 23, 24];
                let count = counts[((seed / 8) % 9) as usize];
                c.bus.write32(SRC, count as u32);
                for i in 0..24u32 {
                    let v = match i % 4 {
                        0 => 0.0f32.to_bits(),
                        1 => 0.5f32.to_bits(),
                        2 => (1.0f32 / 255.0).to_bits(),
                        3 if i >= 16 => (256.0f32 / 255.0).to_bits(),
                        _ => r.edge_f32(),
                    };
                    c.bus.write32(SRC + 4 + 4 * i, v);
                }
                let hi_src = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let hi_dst = if seed % 2 == 1 {
                    0x5555_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = hi_src | SRC as u64;
                c.g[A2][0] = hi_dst | DST as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- InputSync_UnpackSample (0x237be8). ----------------------------------------------------
    // Branches: packed counts 0 (skip), 1, 7, 8, 9, 16, 23, 24 (all mask bytes); each mask bit
    // zero -> store 0.0 vs set -> read packed byte, convert, scale by gp-0x5160; the EA_MemSet
    // call before the loop with an unwind at call 0.
    #[test]
    fn input_sync_unpack_sample_boundary() {
        fakes::boundary_mapped(
            a_input_sync_unpack_sample,
            64,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_7be8);
                fill(c, &mut r, SAMPLE, 0x70 / 4);
                fill(c, &mut r, PACKED, 0x40 / 4);
                c.bus
                    .write32(gp_off(c, GP_INPUT_SCALE), (1.0f32 / 255.0).to_bits());
                let counts = [0u8, 1, 7, 8, 9, 16, 23, 24];
                let count = counts[((seed / 4) % 8) as usize];
                c.bus.write8(PACKED, count);
                for i in 1..28u32 {
                    c.bus.write8(PACKED + i, r.next_u32() as u8);
                }
                let hi_sample = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let hi_packed = if seed % 2 == 1 {
                    0x5555_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = hi_sample | SAMPLE as u64;
                c.g[A2][0] = hi_packed | PACKED as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus
                    .write32(CFG_UNWIND, if seed % 4 == 0 { 0 } else { u32::MAX });
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameRand_Seed (0x237cb0). -------------------------------------------------------------
    // Branches: whole 64-bit seed forwarded to the RNG seed at 0x004c9548, and an unwind on the
    // call (seed % 4 == 0).
    #[test]
    fn game_rand_seed_boundary() {
        fakes::boundary_mapped(
            a_game_rand_seed,
            48,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_7cb0);
                let seed_val = if seed % 3 == 0 {
                    r.next_u32() as u64
                } else {
                    (r.next_u32() as u64) << 32 | r.next_u32() as u64
                };
                c.g[A0][0] = seed_val;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus
                    .write32(CFG_UNWIND, if seed % 4 == 0 { 0 } else { u32::MAX });
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameRand_Next (0x237cd8). -------------------------------------------------------------
    // Branches: RNG state pointer call; fake answers several sign/zero/random values (the typed
    // return preserves the whole callee `v0`); unwind on the call.
    #[test]
    fn game_rand_next_boundary() {
        fakes::boundary_mapped(
            a_game_rand_next,
            48,
            &|c, seed| {
                let mut r = start(c, seed, 0x0023_7cd8);
                let vals = [0u32, 1, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff];
                c.bus.write32(CFG_RAND, vals[seed as usize % vals.len()]);
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.bus
                    .write32(CFG_UNWIND, if seed % 4 == 0 { 0 } else { u32::MAX });
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ScriptEngine_ListPrepare (0x278f38). --------------------------------------------------
    // Branches: engine->lists (+0x54c) pointer plus index*0xcc (indices 0, 1, 2, 3, negative,
    // sign-bit and random; list bases normal and wrapping), callee answer, unwind on the call.
    #[test]
    fn script_engine_list_prepare_boundary() {
        fakes::boundary_mapped(
            a_script_engine_list_prepare,
            48,
            &|c, seed| {
                let mut r = start(c, seed, 0x0027_8f38);
                fill(c, &mut r, ENGINE, 0x600 / 4);
                let bases = [MISC, 0xffff_fff0u32, 0, 0x8000_0000];
                c.bus
                    .write32(ENGINE + 0x54c, bases[seed as usize % bases.len()]);
                c.bus.write32(CFG_SCRIPT_V0, r.next_u32());
                let indices = [0u32, 1, 2, 3, 0xffff_ffff, 0x8000_0000, r.next_u32()];
                let hi_engine = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let hi_index = if seed % 2 == 1 {
                    0x5555_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi_engine | ENGINE as u64;
                c.g[A1][0] = hi_index | indices[seed as usize % indices.len()] as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.bus
                    .write32(CFG_UNWIND, if seed % 4 == 0 { 0 } else { u32::MAX });
                if (seed / 4) % 2 == 1 {
                    adopt_stale::<ScriptEngine>(c, ENGINE);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateReset_SaveState (0x235990). --------------------------------------------------
    // Branches: base save with whole 64-bit self/stream, then three stream slot-1 writes
    // (+0x10/+0x14/+0x18) with signed deltas, unwinds at each of the four call positions.
    #[test]
    fn game_state_reset_save_state_boundary() {
        fakes::boundary_mapped(
            a_game_state_reset_save_state,
            96,
            &|c, seed| save_state_setup(c, seed, 0x0023_5990, false, 5),
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateRestartRace_SaveState (0x235f48). --------------------------------------------
    // Branches: base save + three stream slot-1 writes (+0x10/+0x14/+0x18), unwinds at each call.
    #[test]
    fn game_state_restart_race_save_state_boundary() {
        fakes::boundary_mapped(
            a_game_state_restart_race_save_state,
            96,
            &|c, seed| save_state_setup(c, seed, 0x0023_5f48, false, 5),
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateEventSelect_SaveState (0x236728). --------------------------------------------
    // Branches: base save + four stream slot-1 writes (+0x10/+0x14/+0x8/+0x18), unwinds at each
    // of the five call positions.
    #[test]
    fn game_state_event_select_save_state_boundary() {
        fakes::boundary_mapped(
            a_game_state_event_select_save_state,
            96,
            &|c, seed| save_state_setup(c, seed, 0x0023_6728, false, 6),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Base-save wrappers (0x234de0 .. 0x236fa8). --------------------------------------------
    // Each wrapper forwards the whole 64-bit self and stream lanes to GameState_SaveState and
    // has an unwind on that call for some seeds.
    #[test]
    fn game_state_countdown_save_state_boundary() {
        save_wrapper_boundary(a_game_state_countdown_save_state, 0x0023_4de0);
    }

    #[test]
    fn game_state_race_save_state_boundary() {
        save_wrapper_boundary(a_game_state_race_save_state, 0x0023_4eb8);
    }

    #[test]
    fn game_state_warp_to_event_save_state_boundary() {
        save_wrapper_boundary(a_game_state_warp_to_event_save_state, 0x0023_61c8);
    }

    #[test]
    fn game_state_event_switch_load_save_state_boundary() {
        save_wrapper_boundary(a_game_state_event_switch_load_save_state, 0x0023_6af8);
    }

    #[test]
    fn game_state_reset_ai_save_state_boundary() {
        save_wrapper_boundary(a_game_state_reset_ai_save_state, 0x0023_6b70);
    }

    #[test]
    fn game_state_pre_race_menu_save_state_boundary() {
        save_wrapper_boundary(a_game_state_pre_race_menu_save_state, 0x0023_6d60);
    }

    #[test]
    fn game_state_results_save_state_boundary() {
        save_wrapper_boundary(a_game_state_results_save_state, 0x0023_6ec8);
    }

    #[test]
    fn game_state_finish_cinematic_save_state_boundary() {
        save_wrapper_boundary(a_game_state_finish_cinematic_save_state, 0x0023_6fa8);
    }
}
