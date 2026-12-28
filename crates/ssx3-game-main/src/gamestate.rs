//! `gamestate` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-gamestate-1`): the script-event helper, the countdown/update helpers,
//! the race/reset/restart game states' enter/update/exit/ctor/load routines and the overlay
//! and replay-frame helpers.
//!
//! The game-module pointer (`gp-0x488`), the app pointer (`gp-0x848`), the script engine
//! (`gp-0x84c`), the WScript cache (`gp+0xce8`), the world/cache/section objects and the
//! game-state objects stay in guest RAM at their original layouts and are reached through the
//! named offsets below. The view manager (`GameViewMan`) and the game-mode manager
//! (`cGameModeMan`) are read through their address-keyed typed helpers
//! (`ssx3_game_base::view_man`, `ssx3_game_base::gamemode`). Calls into code that is still register-level go
//! through `call_full` by address with whole 64-bit argument lanes (same-unit calls included,
//! so the call logs match the generated bodies').
//!
//! Floats: `GameStateCountdown_Update` keeps the PS2 integer-to-float, compare and
//! float-to-integer sequence through [`FpuF32`]; `GameStateRestartRace_Update` compares the
//! clearance words with [`FpuF32::lt`] and leaves the streamer view-distance float in `f12`
//! where the old body loads it (a guest callee argument lane).
//!
//! Tick rate: `GameStateCountdown_Update` keeps the configured-rate value-change guard of the
//! hand-written wrapper; `GameStateReset_OverlayUpdate`'s 180-frame hold and
//! `GameStateRestartRace_Update`'s 120-frame minimum are converted with
//! `ssx3_game_base::tick::ticks_from_frames60` (at 60 Hz identical to the generated literal).
//!
//! Scratch bridge under Rule 4: `GameStateRestartRace_Update` keeps the old `0x70`-byte frame
//! as the vector/distance scratch buffer (`frame+0`, `frame+0x10`) lent to its streamer
//! calls; the buffer is filled/read by those callees between the same calls.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart
//! from the accepted `0x70`-byte scratch frame above), stale argument registers for callees
//! that ignore them, the old `mult`/`div` LO/HI leftovers, the incidental `v0` of void paths
//! (the adapters leave the last callee result untouched), and the guest FPU scratch registers
//! other than the call-argument `f12` lane. Kernel services: none. No function is held out of
//! `TYPED`.

use crate::abi::{arg64, div, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::{RIDERS, read_game_mode_man};
use ssx3_game_base::race::{Ai, GameCamera, GameModule};
use ssx3_game_base::replay::replay_state;
use ssx3_game_base::section_cache::{set_view_in_use, streamer};
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::view_man::view_camera;
use ssx3_game_base::world::world_cache;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_INSTANCE: u32 = 0x0014_dc80;
const BE_IFACE: u32 = 0x0014_dd58;
const BE_SET_STATE: u32 = 0x0014_de68;
const TRACK_INFO: u32 = 0x0014_4bc0;
const GET_SECTION: u32 = 0x0022_e098;
const TABLE_HAS: u32 = 0x0030_9dd0;
const TABLE_CALL: u32 = 0x0030_9e50;
const REPLAY_PAUSED: u32 = 0x0027_0280;
const STR_HASH: u32 = 0x0031_7670;
const PLAY_SCRIPT_EVENT: u32 = 0x0023_4be8;
const UI_FIND_STATE: u32 = 0x0039_f9d8;
const AUDIO_GET: u32 = 0x0028_b180;
const AUDIO_GATE: u32 = 0x0029_c7b0;
const AUDIO_COUNTDOWN: u32 = 0x0028_c8c0;
const AUDIO_LIGHT: u32 = 0x0029_c420;
const GOTO_NEXT: u32 = 0x0023_3aa0;
const AI_SET_RACE_STATE: u32 = 0x0011_3b10;
const UI_CLOSE_ALL: u32 = 0x0039_f840;
const UNLOAD_WORLD: u32 = 0x0027_8cd8;
const LIST_STOP: u32 = 0x0027_90a0;
const IS_LOAD_DONE: u32 = 0x0027_8d58;
const LIST_PREPARE: u32 = 0x0027_8f38;
const LIST_ADD: u32 = 0x0027_8e20;
const LIST_ADD_CHOICE: u32 = 0x0027_8e50;
const LIST_GET_STATE: u32 = 0x0027_91d8;
const LIST_PLAY_STATUS: u32 = 0x0027_9220;
const PLAY_PEAK: u32 = 0x0028_cd48;
const MUSIC_PAUSE: u32 = 0x002b_3a70;
const AI_COMPUTER_SLOTS: u32 = 0x0012_abd0;
const AI_ACTOR_SLOTS: u32 = 0x0012_acf8;
const GAMEMODE_START_MODE: u32 = 0x0023_8160;
const SET_NUM_AI: u32 = 0x0014_4d98;
const PLAYER_SET_CHAR: u32 = 0x0014_7338;
const PLAYER_SET_ALT: u32 = 0x0014_73d0;
const AI_REMOVE_COMPUTERS: u32 = 0x0012_b030;
const AI_REMOVE_ACTORS: u32 = 0x0012_b000;
const AI_SETUP_COMPUTERS: u32 = 0x0012_8958;
const AI_SETUP_ACTORS: u32 = 0x0012_8998;
const AI_RESET_DEFAULT: u32 = 0x0012_89f0;
const AI_RESET_ORDER: u32 = 0x0012_8a10;
const AI_LOAD_NEXT: u32 = 0x0012_96f8;
const AI_ALL_LOADED: u32 = 0x0012_a180;
const GAME_STATE_LOAD: u32 = 0x0023_3b28;
const STREAMER_SET_VIEW: u32 = 0x003a_9658;
const STREAMER_CLEARANCE: u32 = 0x003a_9770;
const TRANSITION_MAN: u32 = 0x0023_0698;
const ACTIVE_FIELD: u32 = 0x0027_9298;
const SKIP_FINISH: u32 = 0x0027_a9f0;
const FINISH_ACTIVE: u32 = 0x0027_aa80;
const RIDER_START_POS: u32 = 0x0012_2c28;
const LOAD_CLEAR_BUSY: u32 = 0x001f_36d8;

// --- Guest globals, data and field offsets. ----------------------------------------------------

/// `gp - 0x488`: the `GameModule*` singleton (`D_004A2C68`).
const GP_GAME: i32 = -0x488;
/// `gp - 0x848`: the `SSXApp*` (`D_004A28A8`).
const GP_APP: i32 = -0x848;
/// `gp - 0x84c`: the script engine (`D_004A28A4`).
const GP_SCRIPT_ENGINE: i32 = -0x84c;
/// `gp + 0xce8`: the `WScriptMan*`.
const GP_WSCRIPT_MAN: i32 = 0xce8;
/// `gp - 0x5170`: the streamer view-distance float (45000.0f in the game).
const GP_STREAM_VIEW_DISTANCE: i32 = -0x5170;
/// `gp - 0x516c`: the streamer clearance limit float (20000.0f in the game).
const GP_STREAM_CLEARANCE_LIMIT: i32 = -0x516c;

/// `SSXApp` fields.
const APP_GAME: u32 = 0x84;
const APP_MODE_MAN: u32 = 0xc0;

// `GameModule` fields.

/// `GameViewMan::PlayerCamera[0]` (the code reads it through `view_camera`).
#[cfg(test)]
const VIEWS_CAMERA0: u32 = 0x4;

/// `cAI` race-manager fields used by the game states.
const AI_COUNTDOWN_FRAMES: u32 = 0x1c;
/// `sRacePlayer` field: the rider pointer (the ground-motion part's virtual-base pointer, read
/// through `vbase`).
const PLAYER_RIDER: u32 = 0x18;

/// `cGameModeMan` fields (the code reads them through `read_game_mode_man`).
#[cfg(test)]
const GM_NUMBER_AI: u32 = 0x10;
#[cfg(test)]
const GM_SIM_AI: u32 = 0x14;
/// `iCharacters[0]` and `iCheatCharacters[0]`.
const GM_CHARACTERS: u32 = 0x18;
const GM_CHEAT_CHARACTERS: u32 = 0x40;

/// `SectionMan` fields.
const SECTION_LOCATION: u32 = 0x1bc;
const SECTION_WAIT_TRANSPORT: u32 = 0x1c8;
const SECTION_RESET_SIGNAL: u32 = 0x1a4;

/// The game-state object's layout (`GameStateReset`, `GameStateRestartRace`, track start).
const GS_STEP: u32 = 0x10;
const GS_FLAG14: u32 = 0x14;
const GS_COUNT18: u32 = 0x18;
const GS_FLAG1C: u32 = 0x1c;

/// Global mode/sub-type words read by the overlay/restart states.
const D_WORLD_TYPE: u32 = 0x0053_5c10;
const D_WORLD_QUICK: u32 = 0x0053_5c11;
const D_WORLD_EVENT_MODE: u32 = 0x0053_5c12;
const D_AI_RIDER_COUNT: u32 = 0x0053_5c04;

/// The v-table of the ctor's base class (`GameState`) and of the reset state.
const GAME_STATE_VTABLE: u32 = 0x0047_d6e8;
const GAME_STATE_RESET_VTABLE: u32 = 0x0047_d428;
/// The overlay dispatch table (`0x47c060`, six entries).
#[cfg(test)]
const OVERLAY_TABLE: u32 = 0x0047_c060;

/// The transition object's v-table slot `isBusy` (`vt+0x40`/`vt+0x44`).
const TRANSITION_BUSY_SLOT: u32 = 0x40;
/// The replay-frame stream: first word is its v-table, slot 2 at `+0x10`/`+0x14`.
const STREAM_VTABLE: u32 = 0x0;
const STREAM_SLOT2: u32 = 0x10;
/// Interface v-table pointer field `+0xc` and its submit slot at `vt+8`/`vt+0xc`.
const IFACE_VTABLE: u32 = 0x0c;
const IFACE_SUBMIT_SLOT: u32 = 0x08;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_at(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rd8s(c: &mut Cpu, a: u32) -> i64 {
    c.bus.read8(a) as i8 as i64
}

/// Call a register-level `cAI` function: the callee reads and writes the AI block itself, so
/// the typed view is written back and dropped first (`regs[0]` is the AI).
fn call_ai(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    c.release_object(regs[0] as u32);
    call_full(c, target, regs)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp` and put `sp` back; the buffer is
/// lent to register-level callees as the old body's frame was.
fn framed<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// `ScriptEngine_ListAddChoice(engine, 1, choice, 3, 0, -1, -1, -1)`.
fn overlay_add_choice(c: &mut Cpu, engine: u64, choice: u64) -> R<()> {
    call_full(
        c,
        LIST_ADD_CHOICE,
        [engine, 1, choice, 3, 0, u64::MAX, u64::MAX, u64::MAX],
    )?;
    Ok(())
}

/// Call the interface's virtual `submit` slot (`vt = lw(iface+0xc)`, slot at `vt+8`).
fn iface_submit(c: &mut Cpu, iface: u64) -> R<()> {
    let iface_low = iface as u32;
    let vt = c.lw(iface_low.wrapping_add(IFACE_VTABLE));
    let delta = c.lh((vt as u32).wrapping_add(IFACE_SUBMIT_SLOT));
    let func = c.lw((vt as u32).wrapping_add(IFACE_SUBMIT_SLOT + 4)) as u32;
    let this = sx(iface_low.wrapping_add(delta as u32));
    call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `GameState_PlayScriptEvent(GameState* g, UStr* name)` (0x0023_4be8): resolve the current
/// track's world section and call the script table function when it exists.
pub fn game_state_play_script_event(c: &mut Cpu, name_full: u64) -> R<()> {
    let be = call_full(c, BE_INSTANCE, [0; 8])?;
    let iface = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let app = c.lw(gp_at(c, GP_APP));
    let game = c.lw((app as u32).wrapping_add(APP_GAME));
    let section_man = c.read_object::<GameModule, _>(game as u32, |g| sx(g.section_man));
    let track = call_full(c, TRACK_INFO, [iface, 0, 0, 0, 0, 0, 0, 0])?;
    let track_id = c.lw(track as u32);
    let section = call_full(c, GET_SECTION, [section_man, track_id, 0, 0, 0, 0, 0, 0])?;
    let wscript = c.lw(gp_at(c, GP_WSCRIPT_MAN));
    let has = call_full(c, TABLE_HAS, [wscript, section, name_full, 0, 0, 0, 0, 0])?;
    let wscript = c.lw(gp_at(c, GP_WSCRIPT_MAN));
    if has != 0 {
        call_full(c, TABLE_CALL, [wscript, section, name_full, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void GameStateCountdown_Update(GameState* self)` (0x0023_4c68): once the replay is not
/// paused and the world is not in mode 4, fire the countdown start script when the timer is
/// not positive, then update the countdown display on whole-second ticks.
pub fn game_state_countdown_update(c: &mut Cpu, self_full: u64) -> R<()> {
    // The hand-written wrapper's configured-rate guard (always passes at 60 Hz).
    let module = rd32(c, gp_at(c, GP_GAME));
    let race = if module == 0 {
        0
    } else {
        c.read_object::<GameModule, _>(module, |g| g.ai)
    };
    if race != 0 {
        let timer = race.wrapping_add(AI_COUNTDOWN_FRAMES);
        let value = c.read_object::<Ai, _>(race, |a| a.countdown_ticks_left as u32);
        if !ssx3_game_base::tick::value_changed(c, timer, value) && (value as i32) > 0 {
            return Ok(());
        }
    }

    let module = c.lw(gp_at(c, GP_GAME));
    let replay = c.read_object::<GameModule, _>(module as u32, |g| sx(g.replay));
    let paused = call_full(c, REPLAY_PAUSED, [replay, 0, 0, 0, 0, 0, 0, 0])?;
    if paused != 0 {
        return Ok(());
    }
    let be = call_full(c, BE_INSTANCE, [0; 8])?;
    let _iface = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    if rd8s(c, D_WORLD_TYPE) == 4 {
        return Ok(());
    }

    let module = c.lw(gp_at(c, GP_GAME));
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    let frames = c.read_object::<Ai, _>(race as u32, |a| sx(a.countdown_ticks_left as u32));
    if (frames as i64) <= 0 {
        let hash = call_full(c, STR_HASH, [0x0047_c048, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, PLAY_SCRIPT_EVENT, [self_full, hash, 0, 0, 0, 0, 0, 0])?;
        let module = c.lw(gp_at(c, GP_GAME));
        let ui = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ui_engine));
        let ui_plus = sx((ui as u32).wrapping_add(0x18));
        let hash = call_full(c, STR_HASH, [0x004a_2ab0, 0, 0, 0, 0, 0, 0, 0])?;
        let obj = call_full(c, UI_FIND_STATE, [ui_plus, hash, 0, 0, 0, 0, 0, 0])?;
        if obj != 0 {
            let table = c.lw((obj as u32).wrapping_add(0x8));
            let delta = c.lh((table as u32).wrapping_add(0xc0));
            let func = c.lw((table as u32).wrapping_add(0xc4)) as u32;
            let this = sx((obj as u32).wrapping_add(delta as u32));
            call_full(c, func, [this, 6, 0, 0, 0, 0, 0, 0])?;
        }
        let audio = call_full(c, AUDIO_GET, [0; 8])?;
        call_full(c, AUDIO_GATE, [audio, 0, 0, 0, 0, 0, 0, 0])?;
        let audio = call_full(c, AUDIO_GET, [0; 8])?;
        call_full(c, AUDIO_COUNTDOWN, [audio, 0x78, 0, 0, 0, 0, 0, 0])?;
        call_full(c, GOTO_NEXT, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    let module = c.lw(gp_at(c, GP_GAME));
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    let frames = c.read_object::<Ai, _>(race as u32, |a| sx(a.countdown_ticks_left as u32)) as u32;
    let (q, r) = div(c, frames, 60);
    let f20 = FpuF32::from_i32(q as i32);
    if r != 0 {
        return Ok(());
    }
    let audio = call_full(c, AUDIO_GET, [0; 8])?;
    let f1 = FpuF32::from_i32(f20.to_i32());
    let floor = if f20.lt(f1) { f1 - FpuF32::ONE } else { f1 };
    let secs = floor.to_i32();
    call_full(c, AUDIO_LIGHT, [audio, sx(secs as u32), 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void GameStateRace_Enter(GameState* self)` (0x0023_4e20): put the AI into state 5, reset
/// the race manager unless the world was already in mode 4, set the BE state to 1, and open
/// the finish screen if the replay mode is not a valid race mode.
pub fn game_state_race_enter(c: &mut Cpu) -> R<()> {
    let module = c.lw(gp_at(c, GP_GAME));
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    call_ai(c, AI_SET_RACE_STATE, [race, 5, 0, 0, 0, 0, 0, 0])?;
    let be = call_full(c, BE_INSTANCE, [0; 8])?;
    let _iface = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    if rd8s(c, D_WORLD_TYPE) != 4 {
        let module = c.lw(gp_at(c, GP_GAME));
        let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
        c.object::<Ai>(race as u32).computers_active = 1;
        let module = c.lw(gp_at(c, GP_GAME));
        let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
        c.object::<Ai>(race as u32).computer_actors_active = 0;
    }
    call_full(c, BE_SET_STATE, [1, 0, 0, 0, 0, 0, 0, 0])?;
    let module = c.lw(gp_at(c, GP_GAME));
    let replay = c.read_object::<GameModule, _>(module as u32, |g| sx(g.replay));
    let n = replay_state(c, replay as u32) as i32 as i64;
    let ok = n != 0 && n < 10;
    if !ok {
        let ui = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ui_engine));
        call_full(
            c,
            UI_CLOSE_ALL,
            [sx((ui as u32).wrapping_add(0x18)), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `GameStateReset* GameStateReset_ctor(GameStateReset* self)` (0x0023_4ef8): install the
/// reset state's v-table and initial fields, clear the game-module singleton and return the
/// whole incoming `self` register.
pub fn game_state_reset_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this, 0);
    c.sw(this.wrapping_add(0xc), GAME_STATE_VTABLE as u64);
    let game = gp_at(c, GP_GAME);
    c.sw(game, 0);
    c.sw(this.wrapping_add(0xc), GAME_STATE_RESET_VTABLE as u64);
    c.sw(this, 4);
    c.sw(this.wrapping_add(GS_STEP), 5);
    c.sw(this.wrapping_add(0x4), 0);
    c.sw(this.wrapping_add(0x14), 0);
    c.sw(this.wrapping_add(0x18), 0);
    c.sw(this.wrapping_add(0x1c), 0);
    this_full
}

// --- GameStateReset_OverlayUpdate (0x0023_5080). -----------------------------------------------

fn overlay_step0(c: &mut Cpu, this: u32) -> R<()> {
    let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
    let loaded = call_full(c, IS_LOAD_DONE, [engine, 0, 0, 0, 0, 0, 0, 0])?;
    if loaded == 0 {
        return Ok(());
    }
    let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
    call_full(c, LIST_PREPARE, [engine, 0, 0, 0, 0, 0, 0, 0])?;
    let app = c.lw(gp_at(c, GP_APP));
    let flag = c.lw(this.wrapping_add(GS_FLAG14));
    let game = c.lw((app as u32).wrapping_add(APP_GAME));
    let section_man = c.read_object::<GameModule, _>(game as u32, |g| sx(g.section_man));
    let location = c.lw((section_man as u32).wrapping_add(SECTION_LOCATION));
    let in_range = sx((location as u32).wrapping_sub(14)) < 3u64;
    if flag == 0 {
        let wait = c.lw((section_man as u32).wrapping_add(SECTION_WAIT_TRANSPORT));
        if wait != 0 && in_range {
            let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
            overlay_add_choice(c, engine, 0x10)?;
            let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
            overlay_add_choice(c, engine, 0x11)?;
        }
        c.sw(this.wrapping_add(GS_STEP), 1);
        return Ok(());
    }

    if location == 14 {
        let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
        call_full(c, LIST_ADD, [engine, 1, 0x1d, 3, 0, 0, 0, 0])?;
        let audio = call_full(c, AUDIO_GET, [0; 8])?;
        call_full(c, PLAY_PEAK, [audio, 0, 0, 0, 0, 0, 0, 0])?;
        let audio = call_full(c, AUDIO_GET, [0; 8])?;
        call_full(
            c,
            MUSIC_PAUSE,
            [sx((audio as u32).wrapping_add(0x118)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
        overlay_add_choice(c, engine, 0)?;
        let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
        overlay_add_choice(c, engine, 1)?;
    } else {
        let script = if (location ^ 0xf) != 0 { 0x1f } else { 0x1e };
        let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
        call_full(c, LIST_ADD, [engine, 1, script, 3, 0, 0, 0, 0])?;
        let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
        overlay_add_choice(c, engine, 0x10)?;
        let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
        overlay_add_choice(c, engine, 0x11)?;
    }
    let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
    call_full(c, LIST_PREPARE, [engine, 1, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(GS_STEP), 1);
    Ok(())
}

fn overlay_step1(c: &mut Cpu, this: u32) -> R<()> {
    let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
    let state = call_full(c, LIST_GET_STATE, [engine, 0, 0, 0, 0, 0, 0, 0])?;
    let first_busy = (state ^ 1) == 0;
    let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
    let mut done = false;
    if !first_busy {
        let state = call_full(c, LIST_GET_STATE, [engine, 1, 0, 0, 0, 0, 0, 0])?;
        if (state ^ 1) != 0 {
            done = true;
        }
    }
    if done {
        c.sw(this.wrapping_add(GS_STEP), 2);
    }
    Ok(())
}

/// `iCharacters[k]` (`table` = [`GM_CHARACTERS`]) or `iCheatCharacters[k]`
/// ([`GM_CHEAT_CHARACTERS`]) of the game-mode manager at `gm`, as the sign-extended register the
/// old `lw` gave. A rider index past the ten the tables hold (the game never reaches one) reads
/// the guest word at `gm + table + 4 * k`, as the old raw access did.
fn game_mode_character(c: &mut Cpu, gm: u32, table: u32, k: u32) -> u64 {
    if (k as usize) < RIDERS {
        let cheat = table == GM_CHEAT_CHARACTERS;
        let v = read_game_mode_man(c, gm, |m| {
            if cheat {
                m.cheat_characters[k as usize]
            } else {
                m.characters[k as usize]
            }
        });
        sx(v as u32)
    } else {
        c.lw(gm.wrapping_add(table).wrapping_add(k.wrapping_mul(4)))
    }
}

fn overlay_step2(c: &mut Cpu, this: u32) -> R<()> {
    let module = c.lw(gp_at(c, GP_GAME));
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    let r = call_ai(c, AI_COMPUTER_SLOTS, [race, 0, 0, 0, 0, 0, 0, 0])?;
    if r == 0 {
        return Ok(());
    }
    let module = c.lw(gp_at(c, GP_GAME));
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    let r = call_ai(c, AI_ACTOR_SLOTS, [race, 0, 0, 0, 0, 0, 0, 0])?;
    if r == 0 {
        return Ok(());
    }

    let be = call_full(c, BE_INSTANCE, [0; 8])?;
    let new_race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let be = call_full(c, BE_INSTANCE, [0; 8])?;
    let new_player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;

    let mode = rd8s(c, D_WORLD_EVENT_MODE);
    let app = c.lw(gp_at(c, GP_APP));
    let gm = c.lw((app as u32).wrapping_add(APP_MODE_MAN));
    let restart = !(6..=11).contains(&mode);
    if restart {
        call_full(
            c,
            GAMEMODE_START_MODE,
            [gm, sx(mode as i8 as i32 as u32), 0, 0, 0, 0, 0, 0],
        )?;
    }
    let module = c.lw(gp_at(c, GP_GAME));
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    let (num_ai_raw, sim_ai) = read_game_mode_man(c, gm as u32, |m| (m.number_ai, m.sim_ai));
    let num_ai = sx((num_ai_raw as u32).wrapping_sub(sim_ai as u32));
    let base = c.read_object::<Ai, _>(race as u32, |a| a.players_allocated as u32);

    call_full(c, SET_NUM_AI, [new_race, num_ai, 0, 0, 0, 0, 0, 0])?;
    iface_submit(c, new_race)?;

    if (num_ai as i64) > 0 {
        let gm = gm as u32;
        let mut i: u32 = 0;
        loop {
            let k = i.wrapping_add(base);
            let idx = sx(k);
            let ch = game_mode_character(c, gm, GM_CHARACTERS, k);
            call_full(c, PLAYER_SET_CHAR, [new_player, idx, ch, 0, 0, 0, 0, 0])?;
            i = i.wrapping_add(1);
            let alt = game_mode_character(c, gm, GM_CHEAT_CHARACTERS, k);
            call_full(c, PLAYER_SET_ALT, [new_player, idx, alt, 0, 0, 0, 0, 0])?;
            if (i as i64) >= (num_ai as i64) {
                break;
            }
        }
    }

    iface_submit(c, new_player)?;
    let module = c.lw(gp_at(c, GP_GAME));
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    call_ai(c, AI_REMOVE_COMPUTERS, [race, 0, 0, 0, 0, 0, 0, 0])?;
    let module = c.lw(gp_at(c, GP_GAME));
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    call_ai(c, AI_REMOVE_ACTORS, [race, 0, 0, 0, 0, 0, 0, 0])?;

    let world_type = rd8s(c, D_WORLD_TYPE);
    let mut module = c.lw(gp_at(c, GP_GAME));
    let mut quick_flag = 0u64;
    if world_type == 0 {
        let quick = rd8s(c, D_WORLD_QUICK);
        quick_flag = (quick == 0) as u64;
        module = c.lw(gp_at(c, GP_GAME));
    }
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    call_ai(c, AI_SETUP_COMPUTERS, [race, 0, 0, 0, 0, 0, 0, 0])?;

    if num_ai != 0 {
        c.sw(this.wrapping_add(GS_STEP), 3);
        return Ok(());
    }
    if quick_flag == 0 {
        c.sw(this.wrapping_add(GS_STEP), 3);
        return Ok(());
    }
    let world_type2 = rd8s(c, D_WORLD_TYPE);
    let module = c.lw(gp_at(c, GP_GAME));
    let actor_mode = if world_type2 != 0 { 2u64 } else { 0 };
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    call_ai(c, AI_SETUP_ACTORS, [race, actor_mode, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(GS_STEP), 3);
    Ok(())
}

fn overlay_step3(c: &mut Cpu, this: u32) -> R<()> {
    let module = c.lw(gp_at(c, GP_GAME));
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    let ready = call_ai(c, AI_ALL_LOADED, [race, 0, 0, 0, 0, 0, 0, 0])?;
    let module = c.lw(gp_at(c, GP_GAME));
    if ready == 0 {
        let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
        call_ai(c, AI_LOAD_NEXT, [race, 0, 0, 0, 0, 0, 0, 0])?;
        return Ok(());
    }
    let be = call_full(c, BE_INSTANCE, [0; 8])?;
    let _iface = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let world_type = rd8s(c, D_WORLD_TYPE);
    if world_type == 0 {
        let module = c.lw(gp_at(c, GP_GAME));
        let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
        call_ai(c, AI_RESET_DEFAULT, [race, 0, 0, 0, 0, 0, 0, 0])?;
        let module = c.lw(gp_at(c, GP_GAME));
        let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
        let computers =
            c.read_object::<Ai, _>(race as u32, |a| sx(a.computers_allocated as u32)) as i64;
        if computers > 0 {
            c.object::<Ai>(race as u32).computers_active = 1;
        }
        let module = c.lw(gp_at(c, GP_GAME));
        let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
        let actors = c.read_object::<Ai, _>(race as u32, |a| sx(a.actors_allocated as u32)) as i64;
        if actors > 0 {
            c.object::<Ai>(race as u32).computer_actors_active = 1;
        }
    }
    if world_type != 5 {
        c.sw(this.wrapping_add(GS_STEP), 4);
        return Ok(());
    }
    if rd8s(c, D_WORLD_QUICK) != 0 {
        c.sw(this.wrapping_add(GS_STEP), 4);
        return Ok(());
    }
    let module = c.lw(gp_at(c, GP_GAME));
    let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
    call_ai(c, AI_RESET_ORDER, [race, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(GS_STEP), 4);
    Ok(())
}

fn overlay_step4(c: &mut Cpu, this: u32) -> R<()> {
    let flag = c.lw(this.wrapping_add(GS_FLAG14));
    if flag == 0 {
        c.sw(this.wrapping_add(GS_STEP), 5);
        return Ok(());
    }
    let ticks = c.lw(this.wrapping_add(GS_COUNT18)) as i64;
    let hold = ssx3_game_base::tick::ticks_from_frames60(c, 180) as i64;
    if ticks < hold {
        return Ok(());
    }
    c.sw(this.wrapping_add(GS_STEP), 5);
    Ok(())
}

/// `void GameStateReset_OverlayUpdate(GameStateReset* self)` (0x0023_5080): the reset
/// overlay's load sequence: queue the transition/reset scripts, wait for the script lists,
/// rebuild the riders, load them and hold the peak transition.
pub fn game_state_reset_overlay_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let ticks = rd32(c, this.wrapping_add(GS_COUNT18)).wrapping_add(1);
    c.sw(this.wrapping_add(GS_COUNT18), ticks as u64);
    let step = c.lw(this.wrapping_add(GS_STEP));
    match step {
        0 => overlay_step0(c, this)?,
        1 => overlay_step1(c, this)?,
        2 => overlay_step2(c, this)?,
        3 => overlay_step3(c, this)?,
        4 => overlay_step4(c, this)?,
        _ => {}
    }
    Ok(())
}

/// `void GameStateReset_OverlayExit(GameStateReset* self)` (0x0023_5570): unload the world
/// scripts, stop the script list and mark the state done (`+0x10 = 5`).
pub fn game_state_reset_overlay_exit(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
    call_full(c, UNLOAD_WORLD, [engine, 0, 0, 0, 0, 0, 0, 0])?;
    let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
    call_full(c, LIST_STOP, [engine, 1, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(GS_STEP), 5);
    Ok(())
}

/// `bool GameStateReset_v08(GameState* state)` (0x0023_55b0): `state->+0x10 == 5`.
pub fn game_state_reset_v08(c: &mut Cpu, this_full: u64) -> u32 {
    let this = this_full as u32;
    (rd32(c, this.wrapping_add(GS_STEP)) == 5) as u32
}

/// `void GameStateReset_Update(GameStateReset* self)` (0x0023_57f8): once the reset is armed
/// and the finish script is inactive, signal the section manager and let the state machine
/// advance when list 1 is idle.
pub fn game_state_reset_update(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
    let mut play_engine = engine;
    if c.lw(this.wrapping_add(GS_FLAG1C)) != 0 {
        let busy = call_full(c, FINISH_ACTIVE, [engine, 0, 0, 0, 0, 0, 0, 0])?;
        let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
        play_engine = engine;
        if busy == 0 {
            let app = c.lw(gp_at(c, GP_APP));
            let game = c.lw((app as u32).wrapping_add(APP_GAME));
            let section_man = c.read_object::<GameModule, _>(game as u32, |g| sx(g.section_man));
            c.sw((section_man as u32).wrapping_add(SECTION_RESET_SIGNAL), 1);
            c.sw(this.wrapping_add(GS_FLAG1C), 0);
            play_engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
        }
    }
    let playing = call_full(c, LIST_PLAY_STATUS, [play_engine, 1, 0, 0, 0, 0, 0, 0])?;
    if playing == 0 {
        call_full(c, GOTO_NEXT, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void GameStateReset_LoadState(self, data)` (0x0023_5a18): load the base state, then copy
/// the three transform vectors through the data stream's slot 2.
pub fn gamestatereset_load_state(c: &mut Cpu, self_full: u64, data_full: u64) -> R<()> {
    call_full(c, GAME_STATE_LOAD, [self_full, data_full, 0, 0, 0, 0, 0, 0])?;
    let self_low = self_full as u32;
    let data_low = data_full as u32;
    for i in 0..3u32 {
        let vt = c.lw(data_low.wrapping_add(STREAM_VTABLE));
        let dest = sx(self_low.wrapping_add(GS_STEP).wrapping_add(4 * i));
        let delta = c.lh((vt as u32).wrapping_add(STREAM_SLOT2));
        let func = c.lw((vt as u32).wrapping_add(STREAM_SLOT2 + 4)) as u32;
        let this = sx(data_low.wrapping_add(delta as u32));
        call_full(c, func, [this, dest, 4, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- GameStateRestartRace_Update (0x0023_5cc8). ------------------------------------------------

fn restart_race_update_framed(c: &mut Cpu, self_full: u64, frame: u32) -> R<()> {
    let this = self_full as u32;
    let ticks = rd32(c, this.wrapping_add(GS_FLAG14)).wrapping_add(1);
    c.sw(this.wrapping_add(GS_FLAG14), ticks as u64);
    let be = call_full(c, BE_INSTANCE, [0; 8])?;
    let _iface = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;

    let app = c.lw(gp_at(c, GP_APP));
    let game = c.lw((app as u32).wrapping_add(APP_GAME));
    let step = c.lw(this.wrapping_add(GS_STEP));
    let views = c.read_object::<GameModule, _>(game as u32, |g| sx(g.view_man));
    let world = c.read_object::<GameModule, _>(game as u32, |g| sx(g.world));
    let cam0 = view_camera(c, views as u32, 0);
    let view_id = sx(c.read_object::<GameCamera, _>(cam0, |g| g.stream_focus_id) as u32);
    let view_idx = (view_id < 1) as u64;

    if step == 1 {
        let race = c.read_object::<GameModule, _>(game as u32, |g| sx(g.ai));
        let ready = call_ai(c, AI_ALL_LOADED, [race, 0, 0, 0, 0, 0, 0, 0])?;
        let app = c.lw(gp_at(c, GP_APP));
        let game = c.lw((app as u32).wrapping_add(APP_GAME));
        let race = c.read_object::<GameModule, _>(game as u32, |g| sx(g.ai));
        if ready == 0 {
            call_ai(c, AI_LOAD_NEXT, [race, 0, 0, 0, 0, 0, 0, 0])?;
            return Ok(());
        }
        call_ai(c, AI_RESET_DEFAULT, [race, 0, 0, 0, 0, 0, 0, 0])?;
        let module = c.lw(gp_at(c, GP_GAME));
        let app = c.lw(gp_at(c, GP_APP));
        let race = c.read_object::<GameModule, _>(module as u32, |g| sx(g.ai));
        c.object::<Ai>(race as u32).computers_active = 1;
        let cache = world_cache(c, world as u32);
        set_view_in_use(c, cache, view_idx as u32, true);
        let game = c.lw((app as u32).wrapping_add(APP_GAME));
        let race = c.read_object::<GameModule, _>(game as u32, |g| sx(g.ai));
        let player0 = c.read_object::<Ai, _>(race as u32, |a| sx(a.players[0]));
        let rider = sx(vbase(c, (player0 as u32).wrapping_add(PLAYER_RIDER)));
        call_full(c, RIDER_START_POS, [sx(frame), rider, 0, 0, 0, 0, 0, 0])?;
        let cache = world_cache(c, world as u32);
        let view_distance = c.bus.read32(gp_at(c, GP_STREAM_VIEW_DISTANCE));
        c.f[12] = view_distance;
        call_full(
            c,
            STREAMER_SET_VIEW,
            [sx(streamer(cache)), view_idx, sx(frame), 0, 0, 0, 0, 0],
        )?;
        c.sw(this.wrapping_add(GS_STEP), 2);
        return Ok(());
    }

    if (step as i64) < 2 {
        if step != 0 {
            return Ok(());
        }
        let race = c.read_object::<GameModule, _>(game as u32, |g| sx(g.ai));
        let r = call_ai(c, AI_COMPUTER_SLOTS, [race, 0, 0, 0, 0, 0, 0, 0])?;
        let app = c.lw(gp_at(c, GP_APP));
        if r == 0 {
            return Ok(());
        }
        let game = c.lw((app as u32).wrapping_add(APP_GAME));
        let race = c.read_object::<GameModule, _>(game as u32, |g| sx(g.ai));
        call_ai(c, AI_REMOVE_COMPUTERS, [race, 0, 0, 0, 0, 0, 0, 0])?;
        let count = c.lw(D_AI_RIDER_COUNT) as i64;
        let few = count < 2;
        let mut app = c.lw(gp_at(c, GP_APP));
        if !few {
            let game = c.lw((app as u32).wrapping_add(APP_GAME));
            let race = c.read_object::<GameModule, _>(game as u32, |g| sx(g.ai));
            call_ai(c, AI_REMOVE_ACTORS, [race, 0, 0, 0, 0, 0, 0, 0])?;
            app = c.lw(gp_at(c, GP_APP));
        }
        let game = c.lw((app as u32).wrapping_add(APP_GAME));
        let race = c.read_object::<GameModule, _>(game as u32, |g| sx(g.ai));
        call_ai(c, AI_SETUP_COMPUTERS, [race, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(GS_STEP), 1);
        return Ok(());
    }

    if step == 2 {
        let flag = c.lw(this.wrapping_add(GS_COUNT18));
        if flag != 0 {
            let cache = world_cache(c, world as u32);
            call_full(
                c,
                STREAMER_CLEARANCE,
                [
                    sx(streamer(cache)),
                    view_idx,
                    sx(frame),
                    sx(frame.wrapping_add(0x10)),
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let dist = c.bus.read32(frame.wrapping_add(0x10));
            let limit = c.bus.read32(gp_at(c, GP_STREAM_CLEARANCE_LIMIT));
            if FpuF32(dist).lt(FpuF32(limit)) {
                return Ok(());
            }
            let ticks = c.lw(this.wrapping_add(GS_FLAG14)) as i64;
            let min = ssx3_game_base::tick::ticks_from_frames60(c, 120) as i64;
            if ticks < min {
                return Ok(());
            }
            let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
            let state = call_full(c, LIST_GET_STATE, [engine, 0, 0, 0, 0, 0, 0, 0])?;
            let app = c.lw(gp_at(c, GP_APP));
            if state == 1 {
                return Ok(());
            }
            let game = c.lw((app as u32).wrapping_add(APP_GAME));
            let trans = call_full(c, TRANSITION_MAN, [game, 0, 0, 0, 0, 0, 0, 0])?;
            let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
            let active = call_full(c, ACTIVE_FIELD, [engine, 0, 0, 0, 0, 0, 0, 0])?;
            if active != 0 {
                return Ok(());
            }
            let trans_low = trans as u32;
            let vt = c.lw(trans_low.wrapping_add(0x1c));
            let object = sx(trans_low.wrapping_add(0x10));
            let delta = c.lh((vt as u32).wrapping_add(TRANSITION_BUSY_SLOT));
            let func = c.lw((vt as u32).wrapping_add(TRANSITION_BUSY_SLOT + 4)) as u32;
            let this_busy = sx((object as u32).wrapping_add(delta as u32));
            let busy = call_full(c, func, [this_busy, 0, 0, 0, 0, 0, 0, 0])?;
            if busy != 0 {
                return Ok(());
            }
            let playing = c.lw(trans_low.wrapping_add(0x44));
            if playing != 0 {
                return Ok(());
            }
            let engine = c.lw(gp_at(c, GP_SCRIPT_ENGINE));
            call_full(c, SKIP_FINISH, [engine, 0, 0, 0, 0, 0, 0, 0])?;
        }
        c.sw(this.wrapping_add(GS_STEP), 3);
        return Ok(());
    }

    if step == 3 {
        call_full(c, GOTO_NEXT, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void GameStateRestartRace_Update(GameStateRestartRace* self)` (0x0023_5cc8): rebuild
/// the computer riders, load the riders and arm the start, wait for the restart to settle
/// and skip the finish script, then move to the next state.
pub fn game_state_restart_race_update(c: &mut Cpu, self_full: u64) -> R<()> {
    framed(c, 0x70, |c, frame| {
        restart_race_update_framed(c, self_full, frame)
    })
}

/// `void GameStateRestartRace_Exit(GameStateRestartRace* self)` (0x0023_5f20): clear the
/// load indicator's busy state.
pub fn game_state_restart_race_exit(c: &mut Cpu) -> R<()> {
    let app = c.lw(gp_at(c, GP_APP));
    let game = c.lw((app as u32).wrapping_add(APP_GAME));
    let indicator = c.read_object::<GameModule, _>(game as u32, |g| sx(g.load_indicator));
    call_full(c, LOAD_CLEAR_BUSY, [indicator, 3, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_game_state_play_script_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_state_play_script_event(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_game_state_countdown_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_state_countdown_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_game_state_race_enter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_state_race_enter(c);
    done_void(c, ra, r);
}

fn a_game_state_reset_ctor(c: &mut Cpu) {
    let v = game_state_reset_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_game_state_reset_overlay_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_state_reset_overlay_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_game_state_reset_overlay_exit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_state_reset_overlay_exit(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_game_state_reset_v08(c: &mut Cpu) {
    let v = game_state_reset_v08(c, arg64(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_game_state_reset_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_state_reset_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_gamestatereset_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gamestatereset_load_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_game_state_restart_race_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_state_restart_race_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_game_state_restart_race_exit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_state_restart_race_exit(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_4be8,
        a_game_state_play_script_event,
        "GameState_PlayScriptEvent",
    ),
    (
        0x0023_4c68,
        a_game_state_countdown_update,
        "GameStateCountdown_Update",
    ),
    (0x0023_4e20, a_game_state_race_enter, "GameStateRace_Enter"),
    (0x0023_4ef8, a_game_state_reset_ctor, "GameStateReset_ctor"),
    (
        0x0023_5080,
        a_game_state_reset_overlay_update,
        "GameStateReset_OverlayUpdate",
    ),
    (
        0x0023_5570,
        a_game_state_reset_overlay_exit,
        "GameStateReset_OverlayExit",
    ),
    (0x0023_55b0, a_game_state_reset_v08, "GameStateReset_v08"),
    (
        0x0023_57f8,
        a_game_state_reset_update,
        "GameStateReset_Update",
    ),
    (
        0x0023_5a18,
        a_gamestatereset_load_state,
        "GameStateReset_LoadState",
    ),
    (
        0x0023_5cc8,
        a_game_state_restart_race_update,
        "GameStateRestartRace_Update",
    ),
    (
        0x0023_5f20,
        a_game_state_restart_race_exit,
        "GameStateRestartRace_Exit",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    // Guest offsets the fixtures write (the code reads them through the typed structs).
    const CAMERA_VIEW_ID: u32 = 0xb0;
    const MODULE_RACE: u32 = 0x0c;
    const MODULE_WORLD: u32 = 0x10;
    const MODULE_REPLAY: u32 = 0x28;
    const MODULE_UI: u32 = 0x48;
    const MODULE_SECTION_MAN: u32 = 0x78;
    const MODULE_VIEWS: u32 = 0x84;
    const AI_PLAYER_BASE: u32 = 0x7c;
    const AI_COMPUTER_ALLOCATED: u32 = 0x80;
    const AI_ACTORS_ALLOCATED: u32 = 0x84;
    const AI_PLAYERS: u32 = 0x40;
    const AI_COMPUTERS_ACTIVE: u32 = 0x14;
    const AI_ACTORS_ACTIVE: u32 = 0x8c;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use crate::difftest::{hold_live, store32};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::gamemode::GameModeMan;
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::view_man::GameViewMan;
    use ssx3_game_base::world::World;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`).
    const GATE: u32 = DATA + 0x3510;
    const MAGIC: u32 = 0x5e24_0022;

    /// This module's private fixture range: DATA + 0xf4_0000 .. DATA + 0xf8_0000.
    const F: u32 = DATA + 0xf4_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x20;
    const JOURNAL: u32 = F + 0x80;

    // Configuration words read by the fakes.
    const CFG_TABLE_HAS: u32 = 0;
    const CFG_SECTION: u32 = 1;
    const CFG_PAUSED: u32 = 2;
    const CFG_OBJ: u32 = 3;
    const CFG_LOAD_DONE: u32 = 4;
    const CFG_STATE0: u32 = 5;
    const CFG_STATE1: u32 = 6;
    const CFG_COMPUTER_SLOTS: u32 = 7;
    const CFG_ACTOR_SLOTS: u32 = 8;
    const CFG_READY: u32 = 9;
    const CFG_DIST_BITS: u32 = 10;
    const CFG_ACTIVE: u32 = 11;
    const CFG_TRANS_FLAG: u32 = 12;
    const CFG_NEW_WORLD_TYPE: u32 = 13;
    const CFG_MUTATE_WORLD: u32 = 14;
    const CFG_MUTATE_CACHE: u32 = 15;
    const CFG_MUTATE_STREAM: u32 = 16;
    const CFG_SKIP_VT: u32 = 17;
    const CFG_GOTO_VT: u32 = 18;
    const CFG_FINISH_ACTIVE: u32 = 19;
    const CFG_PLAY_STATUS: u32 = 20;
    const CFG_FINISH_NEW_ENGINE: u32 = 21;
    const CFG_NEW_ENGINE: u32 = 22;

    // Fixture objects.
    const OBJ: u32 = F + 0x1000;
    const TABLE: u32 = F + 0x1400;
    const TRACK: u32 = F + 0x1600;
    const STREAM: u32 = F + 0x1800;
    const STREAM_VT: u32 = F + 0x1900;
    const STREAM_VT2: u32 = F + 0x1a00;
    const GAME: u32 = F + 0x2000;
    const APP: u32 = F + 0x2100;
    const WORLD: u32 = F + 0x2200;
    const WORLD2: u32 = F + 0x2300;
    const CACHE: u32 = F + 0x3000;
    const CACHE2: u32 = F + 0x4000;
    const VIEWS: u32 = F + 0x5000;
    const CAM: u32 = F + 0x5100;
    const SELF: u32 = F + 0x6000;
    const GM: u32 = F + 0x6200;
    const RACE: u32 = F + 0x6400;
    const PLAYER0: u32 = F + 0x6500;
    const RIDER: u32 = F + 0x6600;
    const UI: u32 = F + 0x6700;
    const REPLAY: u32 = F + 0xa000;
    const SECTION: u32 = F + 0x8000;
    const ENGINE: u32 = F + 0x6a00;
    const ENGINE2: u32 = F + 0x6b00;
    const AUDIO: u32 = F + 0x6c00;
    const BE: u32 = F + 0x6d00;
    const VISITED_LEAF: u32 = 0x0014_06c0;
    const IFACE_RACE: u32 = F + 0x7000;
    const IFACE_PLAYER: u32 = F + 0x7100;
    const VT_RACE: u32 = F + 0x7200;
    const VT_PLAYER: u32 = F + 0x7300;
    const TRANS: u32 = F + 0x7400;
    const TRANS_VT: u32 = F + 0x7500;
    const WS: u32 = F + 0x7600;
    const NAME: u32 = F + 0x7700;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn cfg(c: &mut Cpu, i: u32, v: u32) {
        put32(c, CFG + 4 * i, v);
    }

    fn cfg_at(c: &mut Cpu, i: u32) -> u32 {
        c.bus.read32(CFG + 4 * i)
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_stub {
        ($name:ident, $target:expr, $shard:ident, $generated:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    macro_rules! gated_const {
        ($name:ident, $target:expr, $shard:ident, $generated:ident, $value:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
                c.g[V0][0] = sx($value as u32);
            }
        };
    }

    gated_const!(
        fake_be_instance,
        BE_INSTANCE,
        s01,
        f_0014dc80__generated,
        BE
    );

    fn fake_be_iface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_be_iface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BE_IFACE, ra);
        let p = if c.g[A1][0] as u32 == 1 {
            IFACE_PLAYER
        } else {
            IFACE_RACE
        };
        c.g[V0][0] = sx(p);
    }

    gated_const!(
        fake_track_info,
        TRACK_INFO,
        s01,
        f_00144bc0__generated,
        TRACK
    );

    fn fake_get_section(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_section),
                ssx3_ee::s05::f_0022e098__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GET_SECTION, ra);
        let v = cfg_at(c, CFG_SECTION);
        c.g[V0][0] = sx(v);
    }

    fn fake_table_has(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_table_has),
                ssx3_ee::s10::f_00309dd0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, TABLE_HAS, ra);
        let v = cfg_at(c, CFG_TABLE_HAS);
        c.g[V0][0] = sx(v);
    }

    gated_stub!(fake_table_call, TABLE_CALL, s10, f_00309e50__generated);

    fn fake_replay_paused(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_replay_paused),
                ssx3_ee::s07::f_00270280__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, REPLAY_PAUSED, ra);
        let v = cfg_at(c, CFG_PAUSED);
        c.g[V0][0] = sx(v);
    }

    fn fake_str_hash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_str_hash),
                ssx3_ee::s10::f_00317670__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, STR_HASH, ra);
        let a0 = c.g[A0][0] as u32;
        let h = a0.wrapping_mul(0x9e37_79b9);
        c.g[V0][0] = ((h as u64) << 32) | h as u64;
    }

    gated_stub!(
        fake_play_script_event,
        PLAY_SCRIPT_EVENT,
        s06,
        f_00234be8__generated
    );

    fn fake_ui_find_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_find_state),
                ssx3_ee::s13::f_0039f9d8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, UI_FIND_STATE, ra);
        let v = cfg_at(c, CFG_OBJ);
        c.g[V0][0] = sx(v);
    }

    gated_const!(fake_audio_get, AUDIO_GET, s07, f_0028b180__generated, AUDIO);
    gated_stub!(fake_audio_gate, AUDIO_GATE, s08, f_0029c7b0__generated);
    gated_stub!(
        fake_audio_countdown,
        AUDIO_COUNTDOWN,
        s07,
        f_0028c8c0__generated
    );
    gated_stub!(fake_audio_light, AUDIO_LIGHT, s08, f_0029c420__generated);
    gated_stub!(
        fake_ai_set_race_state,
        AI_SET_RACE_STATE,
        s00,
        f_00113b10__generated
    );
    gated_stub!(fake_be_set_state, BE_SET_STATE, s01, f_0014de68__generated);
    gated_stub!(fake_ui_close_all, UI_CLOSE_ALL, s13, f_0039f840__generated);
    fn fake_unload_world(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_unload_world),
                ssx3_ee::s07::f_00278cd8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, UNLOAD_WORLD, ra);
        if cfg_at(c, CFG_NEW_ENGINE) != 0 {
            put32(c, gp_at_const(), ENGINE2);
        }
    }

    gated_stub!(fake_list_stop, LIST_STOP, s07, f_002790a0__generated);

    fn fake_is_load_done(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_load_done),
                ssx3_ee::s07::f_00278d58__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, IS_LOAD_DONE, ra);
        let v = cfg_at(c, CFG_LOAD_DONE);
        c.g[V0][0] = sx(v);
    }

    gated_stub!(fake_list_prepare, LIST_PREPARE, s07, f_00278f38__generated);
    gated_stub!(fake_list_add, LIST_ADD, s07, f_00278e20__generated);

    fn fake_list_add_choice(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_add_choice),
                ssx3_ee::s07::f_00278e50__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LIST_ADD_CHOICE, ra);
        let n = c.bus.read32(JOURNAL);
        c.bus.write32(JOURNAL, n + 1);
        let slot = JOURNAL + 0x20 + (n % 8) * 0x20;
        c.bus.write64(slot, c.g[T0][0]);
        c.bus.write64(slot + 8, c.g[T1][0]);
        c.bus.write64(slot + 16, c.g[T2][0]);
        c.bus.write64(slot + 24, c.g[T3][0]);
    }

    fn fake_list_get_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_get_state),
                ssx3_ee::s07::f_002791d8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LIST_GET_STATE, ra);
        let v = if c.g[A1][0] as u32 == 0 {
            cfg_at(c, CFG_STATE0)
        } else {
            cfg_at(c, CFG_STATE1)
        };
        c.g[V0][0] = v as u64;
    }

    fn fake_computer_slots(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_computer_slots),
                ssx3_ee::s00::f_0012abd0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, AI_COMPUTER_SLOTS, ra);
        let v = cfg_at(c, CFG_COMPUTER_SLOTS);
        c.g[V0][0] = sx(v);
    }

    fn fake_actor_slots(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_actor_slots),
                ssx3_ee::s00::f_0012acf8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, AI_ACTOR_SLOTS, ra);
        let v = cfg_at(c, CFG_ACTOR_SLOTS);
        c.g[V0][0] = sx(v);
    }

    gated_stub!(
        fake_gamemode_start_mode,
        GAMEMODE_START_MODE,
        s06,
        f_00238160__generated
    );
    gated_stub!(fake_set_num_ai, SET_NUM_AI, s01, f_00144d98__generated);
    gated_stub!(
        fake_player_set_char,
        PLAYER_SET_CHAR,
        s01,
        f_00147338__generated
    );
    gated_stub!(
        fake_player_set_alt,
        PLAYER_SET_ALT,
        s01,
        f_001473d0__generated
    );
    gated_stub!(
        fake_remove_computers,
        AI_REMOVE_COMPUTERS,
        s00,
        f_0012b030__generated
    );
    gated_stub!(
        fake_remove_actors,
        AI_REMOVE_ACTORS,
        s00,
        f_0012b000__generated
    );

    fn fake_setup_computers(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_setup_computers),
                ssx3_ee::s00::f_00128958__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, AI_SETUP_COMPUTERS, ra);
        let wt = cfg_at(c, CFG_NEW_WORLD_TYPE);
        if wt != 0 {
            put8(c, D_WORLD_TYPE, wt as u8);
            c.bus.write32(CFG + 4 * CFG_NEW_WORLD_TYPE, 0);
        }
    }

    gated_stub!(
        fake_setup_actors,
        AI_SETUP_ACTORS,
        s00,
        f_00128998__generated
    );

    fn fake_reset_default(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_default),
                ssx3_ee::s00::f_001289f0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, AI_RESET_DEFAULT, ra);
        if cfg_at(c, CFG_MUTATE_WORLD) != 0 {
            put32(c, GAME + MODULE_WORLD, WORLD2);
        }
    }

    gated_stub!(fake_reset_order, AI_RESET_ORDER, s00, f_00128a10__generated);
    gated_stub!(fake_load_next, AI_LOAD_NEXT, s00, f_001296f8__generated);

    fn fake_all_loaded(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_all_loaded),
                ssx3_ee::s00::f_0012a180__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, AI_ALL_LOADED, ra);
        let v = cfg_at(c, CFG_READY);
        c.g[V0][0] = sx(v);
    }

    gated_stub!(
        fake_game_state_load,
        GAME_STATE_LOAD,
        s06,
        f_00233b28__generated
    );
    gated_stub!(
        fake_streamer_set_view,
        STREAMER_SET_VIEW,
        s13,
        f_003a9658__generated
    );

    fn fake_streamer_clearance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_streamer_clearance),
                ssx3_ee::s13::f_003a9770__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, STREAMER_CLEARANCE, ra);
        let dist = cfg_at(c, CFG_DIST_BITS);
        let a3 = c.g[A3][0] as u32;
        put32(c, a3, dist);
    }

    fn fake_transition_man(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_transition_man),
                ssx3_ee::s06::f_00230698__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, TRANSITION_MAN, ra);
        c.g[V0][0] = sx(TRANS);
    }

    fn fake_active_field(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_active_field),
                ssx3_ee::s07::f_00279298__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, ACTIVE_FIELD, ra);
        let v = cfg_at(c, CFG_ACTIVE);
        c.g[V0][0] = sx(v);
    }

    fn fake_skip_finish(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_skip_finish),
                ssx3_ee::s07::f_0027a9f0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SKIP_FINISH, ra);
        if cfg_at(c, CFG_MUTATE_STREAM) != 0 {
            let vt = cfg_at(c, CFG_SKIP_VT);
            put32(c, STREAM + STREAM_VTABLE, vt);
        }
    }

    fn fake_finish_active(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_finish_active),
                ssx3_ee::s07::f_0027aa80__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, FINISH_ACTIVE, ra);
        let v = cfg_at(c, CFG_FINISH_ACTIVE);
        c.g[V0][0] = sx(v);
        let e = cfg_at(c, CFG_FINISH_NEW_ENGINE);
        if e != 0 {
            put32(c, gp_at_const(), ENGINE2);
        }
    }

    fn gp_at_const() -> u32 {
        GAME_GP.wrapping_sub(0x84c)
    }

    fn fake_list_play_status(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_play_status),
                ssx3_ee::s07::f_00279220__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LIST_PLAY_STATUS, ra);
        let v = cfg_at(c, CFG_PLAY_STATUS);
        c.g[V0][0] = sx(v);
    }

    fn fake_rider_start_pos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_start_pos),
                ssx3_ee::s00::f_00122c28__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, RIDER_START_POS, ra);
        if cfg_at(c, CFG_MUTATE_CACHE) != 0 {
            store32(c, WORLD, CACHE2);
        }
    }

    gated_stub!(
        fake_load_clear_busy,
        LOAD_CLEAR_BUSY,
        s04,
        f_001f36d8__generated
    );
    gated_stub!(fake_music_pause, MUSIC_PAUSE, s08, f_002b3a70__generated);
    gated_stub!(fake_play_peak, PLAY_PEAK, s07, f_0028cd48__generated);

    fn fake_visited_leaf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_visited_leaf),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, VISITED_LEAF, ra);
        c.g[V0][0] = 0;
    }

    fn fake_goto_next(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_goto_next),
                ssx3_ee::s06::f_00233aa0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GOTO_NEXT, ra);
        if cfg_at(c, CFG_MUTATE_STREAM) != 0 {
            let vt = cfg_at(c, CFG_GOTO_VT);
            put32(c, STREAM + STREAM_VTABLE, vt);
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_instance,
                prev_cell(fake_be_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_iface,
                prev_cell(fake_be_iface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144BC0),
                fake_track_info,
                prev_cell(fake_track_info),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022E098),
                fake_get_section,
                prev_cell(fake_get_section),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00309DD0),
                fake_table_has,
                prev_cell(fake_table_has),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00309E50),
                fake_table_call,
                prev_cell(fake_table_call),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00270280),
                fake_replay_paused,
                prev_cell(fake_replay_paused),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670),
                fake_str_hash,
                prev_cell(fake_str_hash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00234BE8),
                fake_play_script_event,
                prev_cell(fake_play_script_event),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039F9D8),
                fake_ui_find_state,
                prev_cell(fake_ui_find_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_audio_get,
                prev_cell(fake_audio_get),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_0029C7B0),
                fake_audio_gate,
                prev_cell(fake_audio_gate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028C8C0),
                fake_audio_countdown,
                prev_cell(fake_audio_countdown),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_0029C420),
                fake_audio_light,
                prev_cell(fake_audio_light),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00113B10),
                fake_ai_set_race_state,
                prev_cell(fake_ai_set_race_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DE68),
                fake_be_set_state,
                prev_cell(fake_be_set_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039F840),
                fake_ui_close_all,
                prev_cell(fake_ui_close_all),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278CD8),
                fake_unload_world,
                prev_cell(fake_unload_world),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002790A0),
                fake_list_stop,
                prev_cell(fake_list_stop),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278D58),
                fake_is_load_done,
                prev_cell(fake_is_load_done),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278F38),
                fake_list_prepare,
                prev_cell(fake_list_prepare),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278E20),
                fake_list_add,
                prev_cell(fake_list_add),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278E50),
                fake_list_add_choice,
                prev_cell(fake_list_add_choice),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002791D8),
                fake_list_get_state,
                prev_cell(fake_list_get_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012ABD0),
                fake_computer_slots,
                prev_cell(fake_computer_slots),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012ACF8),
                fake_actor_slots,
                prev_cell(fake_actor_slots),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00238160),
                fake_gamemode_start_mode,
                prev_cell(fake_gamemode_start_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144D98),
                fake_set_num_ai,
                prev_cell(fake_set_num_ai),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147338),
                fake_player_set_char,
                prev_cell(fake_player_set_char),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001473D0),
                fake_player_set_alt,
                prev_cell(fake_player_set_alt),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012B030),
                fake_remove_computers,
                prev_cell(fake_remove_computers),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012B000),
                fake_remove_actors,
                prev_cell(fake_remove_actors),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00128958),
                fake_setup_computers,
                prev_cell(fake_setup_computers),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00128998),
                fake_setup_actors,
                prev_cell(fake_setup_actors),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_001289F0),
                fake_reset_default,
                prev_cell(fake_reset_default),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00128A10),
                fake_reset_order,
                prev_cell(fake_reset_order),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_001296F8),
                fake_load_next,
                prev_cell(fake_load_next),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012A180),
                fake_all_loaded,
                prev_cell(fake_all_loaded),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00233B28),
                fake_game_state_load,
                prev_cell(fake_game_state_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A9658),
                fake_streamer_set_view,
                prev_cell(fake_streamer_set_view),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A9770),
                fake_streamer_clearance,
                prev_cell(fake_streamer_clearance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00230698),
                fake_transition_man,
                prev_cell(fake_transition_man),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00279298),
                fake_active_field,
                prev_cell(fake_active_field),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0027A9F0),
                fake_skip_finish,
                prev_cell(fake_skip_finish),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0027AA80),
                fake_finish_active,
                prev_cell(fake_finish_active),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00279220),
                fake_list_play_status,
                prev_cell(fake_list_play_status),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00122C28),
                fake_rider_start_pos,
                prev_cell(fake_rider_start_pos),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001F36D8),
                fake_load_clear_busy,
                prev_cell(fake_load_clear_busy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B3A70),
                fake_music_pause,
                prev_cell(fake_music_pause),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028CD48),
                fake_play_peak,
                prev_cell(fake_play_peak),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
                fake_visited_leaf,
                prev_cell(fake_visited_leaf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00233AA0),
                fake_goto_next,
                prev_cell(fake_goto_next),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(JOURNAL, 0);
        for i in 0..CFG_NEW_ENGINE + 1 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    fn clear_journal(c: &mut Cpu) {
        c.bus.write32(JOURNAL, 0);
        for i in 0..JOURNAL_ENTRIES {
            c.bus.write64(JOURNAL + 0x20 + 0x20 * i, 0);
            c.bus.write64(JOURNAL + 0x28 + 0x20 * i, 0);
            c.bus.write64(JOURNAL + 0x30 + 0x20 * i, 0);
            c.bus.write64(JOURNAL + 0x38 + 0x20 * i, 0);
        }
    }

    const JOURNAL_ENTRIES: u32 = 8;

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    fn world_chain(c: &mut Cpu) {
        put32(c, GAME_GP.wrapping_sub(0x848), APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, APP + APP_MODE_MAN, GM);
        put32(c, GAME + MODULE_SECTION_MAN, SECTION);
        put32(c, GAME + MODULE_RACE, RACE);
        put32(c, GAME + MODULE_WORLD, WORLD);
        put32(c, GAME + MODULE_VIEWS, VIEWS);
        put32(c, GAME + MODULE_UI, UI);
        put32(c, GAME + MODULE_REPLAY, REPLAY);
        put32(c, GAME_GP.wrapping_sub(0x488), GAME);
        put32(c, GAME_GP.wrapping_sub(0x84c), ENGINE);
        put32(c, WORLD, CACHE);
        hold_live::<World>(c, WORLD);
        put32(c, VIEWS + VIEWS_CAMERA0, CAM);
    }

    // --- GameState_PlayScriptEvent (0x0023_4be8). ----------------------------------------------
    // Branches: TableHasFunction nonzero (calls CallTableFunction) vs zero (skips it). Every
    // call is logged with whole 64-bit name lane (noncanonical high words in some seeds).

    pair_void!(
        old_play_script_event,
        new_play_script_event,
        ssx3_ee::s06::f_00234be8__generated,
        a_game_state_play_script_event
    );

    #[test]
    fn game_state_play_script_event_boundary() {
        fakes::boundary(
            old_play_script_event,
            new_play_script_event,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_4be8);
                world_chain(c);
                put32(c, GAME_GP.wrapping_add(0xce8 as u32), WS);
                put32(c, TRACK, 0x1000 + seed * 7);
                cfg(c, CFG_TABLE_HAS, if seed % 2 == 0 { 0 } else { 0x1234 });
                cfg(c, CFG_SECTION, 0x2000 + seed * 3);
                let hi = high_bits(&mut r, seed);
                c.g[A0][0] = ptr_hi(SELF, hi);
                let hi = high_bits(&mut r, seed + 1);
                c.g[A1][0] = ptr_hi(NAME, hi);
            },
        );
    }

    // --- GameStateCountdown_Update (0x0023_4c68). ----------------------------------------------
    // Branches: replay paused (early return), world mode 4 (early return), timer +0x1c <= 0 vs
    // > 0 (start script + audio/UI transition with the UI state object null and present), and
    // the division remainder zero vs nonzero (countdown display call with floored seconds),
    // including negative/zero/32-bit-boundary timers. Not reached: the wrapper's rate guard
    // (60 Hz boundary) and an unwinding callee.

    pair_void!(
        old_countdown_update,
        new_countdown_update,
        ssx3_ee::s06::f_00234c68__generated,
        a_game_state_countdown_update
    );

    #[test]
    fn game_state_countdown_update_boundary() {
        const FRAMES: [u32; 16] = [
            60,
            0,
            1,
            59,
            61,
            120,
            u32::MAX,
            (-60i32) as u32,
            3600,
            0x7fff_ffff,
            0x8000_0000,
            600,
            180,
            240,
            300,
            0xffff_fffe,
        ];
        fakes::boundary(
            old_countdown_update,
            new_countdown_update,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_4c68);
                world_chain(c);
                let kind = seed % 12;
                let q = (seed / 12) as usize;
                cfg(c, CFG_PAUSED, (kind == 0) as u32);
                let mode = if kind == 1 {
                    4
                } else {
                    [0u8, 1, 2, 3, 5][(seed / 12) as usize % 5]
                };
                put8(c, D_WORLD_TYPE, mode);
                let frames = FRAMES[q % FRAMES.len()];
                put32(c, RACE + AI_COUNTDOWN_FRAMES, frames);
                let obj = if q % 2 == 0 { OBJ } else { 0 };
                cfg(c, CFG_OBJ, obj);
                if obj == OBJ {
                    put32(c, OBJ + 0x8, TABLE);
                    put16(c, TABLE + 0xc0, (0x10i16 + (q as i16 & 0xf)) as u16);
                    put32(c, TABLE + 0xc4, fakes::FAKE);
                }
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- GameStateRace_Enter (0x0023_4e20). ----------------------------------------------------
    // Branches: world mode 4 (no race field reset) vs other (writes +0x14=1, +0x8c=0); replay
    // count in 1..9 (valid) vs 0 or >=10 (opens the finish screen). Not reached: unwinding
    // callees.

    pair_void!(
        old_race_enter,
        new_race_enter,
        ssx3_ee::s06::f_00234e20__generated,
        a_game_state_race_enter
    );

    #[test]
    fn game_state_race_enter_boundary() {
        fakes::boundary(old_race_enter, new_race_enter, 64, &|c, seed| {
            let _r = prepare(c, seed, 0x0023_4e20);
            world_chain(c);
            put32(c, GAME_GP.wrapping_sub(0x488), GAME);
            let mode = if seed % 4 == 0 {
                4
            } else {
                [0u8, 1, 5, 7][(seed / 4) as usize % 4]
            };
            put8(c, D_WORLD_TYPE, mode);
            let n = match (seed / 4) % 5 {
                0 => 0u32,
                1 => 1,
                2 => 9,
                3 => 10,
                _ => 0xffff_ffff,
            };
            put32(c, REPLAY, n);
            if seed % 2 == 0 {
                ssx3_game_base::replay::adopt_replay(c, REPLAY);
            }
        });
    }

    // --- GameStateReset_ctor (0x00234ef8). -----------------------------------------------------
    // Leaf (no guest calls): boundary_mapped with the kernel map and no skip. Covers clearing
    // the game-module pointer, both v-table stores, all fields and the whole 64-bit self result.

    pair_u64!(
        old_reset_ctor,
        new_reset_ctor,
        ssx3_ee::s06::f_00234ef8__generated,
        a_game_state_reset_ctor
    );

    #[test]
    fn game_state_reset_ctor_boundary() {
        fakes::boundary_mapped(
            old_reset_ctor,
            new_reset_ctor,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_4ef8);
                put32(c, GAME_GP.wrapping_sub(0x488), r.next_u32() | 1);
                fill(c, &mut r, SELF, 8);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateReset_OverlayUpdate (0x00235080). --------------------------------------------
    // Branches: step 0 load-not-done vs load-done; plain reset waitTransport/range combinations
    // (locations 13..17); peak branch location 14 (script 0x1d, peak music/pause, choices 0/1)
    // vs script 0x1e/0x1f and choices 0x10/0x11; step 1 list-state combinations (state 1,
    // state 0/1, done); step 2 early slot checks, restart mode below 6 / 6..11 / above 11, AI
    // counts negative/zero/one/two with the character/cheat loop, quick/typed actor setup
    // (mode 0 and 2 via a callee changing the mode word); step 3 not-ready, ready with both
    // allocation counts positive/zero/negative, world types 0/2/5 with quick flag; step 4 hold
    // flag/ticks below/at/above 180 and a negative tick count; step 5 and 6 (leave without
    // store). Not reached: event delivery at the loop back edge and unwinding callees.

    pair_void!(
        old_reset_overlay_update,
        new_reset_overlay_update,
        ssx3_ee::s06::f_00235080__generated,
        a_game_state_reset_overlay_update
    );

    #[test]
    fn game_state_reset_overlay_update_boundary() {
        fakes::boundary(
            old_reset_overlay_update,
            new_reset_overlay_update,
            272,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_5080);
                clear_journal(c);
                write_overlay_table(c);
                world_chain(c);
                put32(c, GAME_GP.wrapping_sub(0x488), GAME);
                put16(c, VT_RACE + IFACE_SUBMIT_SLOT, 0x10);
                put32(c, VT_RACE + IFACE_SUBMIT_SLOT + 4, fakes::FAKE);
                put16(c, VT_PLAYER + IFACE_SUBMIT_SLOT, 0x20);
                put32(c, VT_PLAYER + IFACE_SUBMIT_SLOT + 4, fakes::FAKE);
                put32(c, IFACE_RACE + IFACE_VTABLE, VT_RACE);
                put32(c, IFACE_PLAYER + IFACE_VTABLE, VT_PLAYER);
                fill(c, &mut r, SELF, 8);
                fill(c, &mut r, GM, 0x100 / 4);
                fill(c, &mut r, RACE, 0x100 / 4);
                fill(c, &mut r, SECTION, 0x200 / 4);
                put32(c, SECTION + SECTION_LOCATION, 10);
                put32(c, SECTION + SECTION_WAIT_TRANSPORT, 0);
                put32(c, APP + APP_MODE_MAN, GM);
                put32(c, GAME + MODULE_SECTION_MAN, SECTION);
                for i in 0..6u32 {
                    put32(c, GM + GM_CHARACTERS + 4 * i, 0x100 + i * 17 + seed);
                    put32(c, GM + GM_CHEAT_CHARACTERS + 4 * i, 0x200 + i * 19 + seed);
                }
                cfg(c, CFG_LOAD_DONE, 1);
                cfg(c, CFG_STATE0, 0);
                cfg(c, CFG_STATE1, 0);
                cfg(c, CFG_COMPUTER_SLOTS, 1);
                cfg(c, CFG_ACTOR_SLOTS, 1);
                cfg(c, CFG_READY, 1);
                put8(c, D_WORLD_TYPE, 0);
                put8(c, D_WORLD_QUICK, 0);
                put8(c, D_WORLD_EVENT_MODE, 10);
                put32(c, RACE + AI_PLAYER_BASE, 0);
                put32(c, RACE + AI_COMPUTER_ALLOCATED, 0);
                put32(c, RACE + AI_ACTORS_ALLOCATED, 0);
                put32(c, SELF + GS_STEP, 0);
                put32(c, SELF + GS_FLAG14, 0);
                put32(c, SELF + GS_COUNT18, seed);

                let case = seed % 34;
                match case {
                    0 => {
                        // step 0: plain reset, no transport wait.
                        put32(c, SELF + GS_FLAG14, 0);
                        put32(c, SECTION + SECTION_WAIT_TRANSPORT, 0);
                        put32(c, SECTION + SECTION_LOCATION, 10);
                    }
                    1 => {
                        put32(c, SELF + GS_FLAG14, 0);
                        put32(c, SECTION + SECTION_WAIT_TRANSPORT, 1);
                        put32(c, SECTION + SECTION_LOCATION, 13);
                    }
                    2 => {
                        put32(c, SELF + GS_FLAG14, 0);
                        put32(c, SECTION + SECTION_WAIT_TRANSPORT, 1);
                        put32(c, SECTION + SECTION_LOCATION, 14);
                    }
                    3 => {
                        put32(c, SELF + GS_FLAG14, 1);
                        put32(c, SECTION + SECTION_LOCATION, 14);
                    }
                    4 => {
                        put32(c, SELF + GS_FLAG14, 1);
                        put32(c, SECTION + SECTION_LOCATION, 15);
                    }
                    5 => {
                        put32(c, SELF + GS_FLAG14, 1);
                        put32(c, SECTION + SECTION_LOCATION, 16);
                    }
                    6 => {
                        cfg(c, CFG_LOAD_DONE, 0);
                    }
                    7 => {
                        put32(c, SELF + GS_STEP, 1);
                        cfg(c, CFG_STATE0, 1);
                    }
                    8 => {
                        put32(c, SELF + GS_STEP, 1);
                        cfg(c, CFG_STATE0, 0);
                        cfg(c, CFG_STATE1, 1);
                    }
                    9 => {
                        put32(c, SELF + GS_STEP, 1);
                        cfg(c, CFG_STATE0, 2);
                        cfg(c, CFG_STATE1, 0);
                    }
                    10 => {
                        put32(c, SELF + GS_STEP, 2);
                        cfg(c, CFG_COMPUTER_SLOTS, 0);
                    }
                    11 => {
                        put32(c, SELF + GS_STEP, 2);
                        cfg(c, CFG_COMPUTER_SLOTS, 1);
                        cfg(c, CFG_ACTOR_SLOTS, 0);
                    }
                    12 => {
                        put32(c, SELF + GS_STEP, 2);
                        put8(c, D_WORLD_EVENT_MODE, 5);
                        put32(c, GM + GM_NUMBER_AI, 3);
                        put32(c, GM + GM_SIM_AI, 2);
                        put32(c, RACE + AI_PLAYER_BASE, 1);
                        put8(c, D_WORLD_TYPE, 0);
                    }
                    13 => {
                        put32(c, SELF + GS_STEP, 2);
                        put8(c, D_WORLD_EVENT_MODE, 12);
                        put32(c, GM + GM_NUMBER_AI, 2);
                        put32(c, GM + GM_SIM_AI, 2);
                        put32(c, RACE + AI_PLAYER_BASE, 2);
                        put8(c, D_WORLD_TYPE, 0);
                        put8(c, D_WORLD_QUICK, 0);
                    }
                    14 => {
                        put32(c, SELF + GS_STEP, 2);
                        put8(c, D_WORLD_EVENT_MODE, 7);
                        put32(c, GM + GM_NUMBER_AI, 5);
                        put32(c, GM + GM_SIM_AI, 3);
                        put32(c, RACE + AI_PLAYER_BASE, 0);
                        put8(c, D_WORLD_TYPE, 3);
                    }
                    15 => {
                        put32(c, SELF + GS_STEP, 2);
                        put8(c, D_WORLD_EVENT_MODE, 11);
                        put32(c, GM + GM_NUMBER_AI, 0);
                        put32(c, GM + GM_SIM_AI, 0);
                        put32(c, RACE + AI_PLAYER_BASE, 3);
                        put8(c, D_WORLD_TYPE, 0);
                        put8(c, D_WORLD_QUICK, 1);
                    }
                    16 => {
                        put32(c, SELF + GS_STEP, 2);
                        put8(c, D_WORLD_EVENT_MODE, 6);
                        put32(c, GM + GM_NUMBER_AI, 0);
                        put32(c, GM + GM_SIM_AI, 0);
                        put32(c, RACE + AI_PLAYER_BASE, 0);
                        put8(c, D_WORLD_TYPE, 0);
                        put8(c, D_WORLD_QUICK, 0);
                        cfg(c, CFG_NEW_WORLD_TYPE, 1);
                    }
                    17 => {
                        put32(c, SELF + GS_STEP, 2);
                        put8(c, D_WORLD_EVENT_MODE, 7);
                        put32(c, GM + GM_NUMBER_AI, 1);
                        put32(c, GM + GM_SIM_AI, 3);
                        put32(c, RACE + AI_PLAYER_BASE, 2);
                        put8(c, D_WORLD_TYPE, 1);
                    }
                    18 => {
                        put32(c, SELF + GS_STEP, 3);
                        cfg(c, CFG_READY, 0);
                    }
                    19 => {
                        put32(c, SELF + GS_STEP, 3);
                        cfg(c, CFG_READY, 1);
                        put8(c, D_WORLD_TYPE, 0);
                        put32(c, RACE + AI_COMPUTER_ALLOCATED, 5);
                        put32(c, RACE + AI_ACTORS_ALLOCATED, 7);
                    }
                    20 => {
                        put32(c, SELF + GS_STEP, 3);
                        cfg(c, CFG_READY, 1);
                        put8(c, D_WORLD_TYPE, 0);
                        put32(c, RACE + AI_COMPUTER_ALLOCATED, 0);
                        put32(c, RACE + AI_ACTORS_ALLOCATED, 0);
                    }
                    21 => {
                        put32(c, SELF + GS_STEP, 3);
                        cfg(c, CFG_READY, 1);
                        put8(c, D_WORLD_TYPE, 0);
                        put32(c, RACE + AI_COMPUTER_ALLOCATED, 0xffff_ffff);
                        put32(c, RACE + AI_ACTORS_ALLOCATED, 1);
                    }
                    22 => {
                        put32(c, SELF + GS_STEP, 3);
                        cfg(c, CFG_READY, 1);
                        put8(c, D_WORLD_TYPE, 5);
                        put8(c, D_WORLD_QUICK, 0);
                    }
                    23 => {
                        put32(c, SELF + GS_STEP, 3);
                        cfg(c, CFG_READY, 1);
                        put8(c, D_WORLD_TYPE, 5);
                        put8(c, D_WORLD_QUICK, 1);
                    }
                    24 => {
                        put32(c, SELF + GS_STEP, 3);
                        cfg(c, CFG_READY, 1);
                        put8(c, D_WORLD_TYPE, 2);
                    }
                    25 => {
                        put32(c, SELF + GS_STEP, 4);
                        put32(c, SELF + GS_FLAG14, 0);
                        put32(c, SELF + GS_COUNT18, 250);
                    }
                    26 => {
                        put32(c, SELF + GS_STEP, 4);
                        put32(c, SELF + GS_FLAG14, 1);
                        put32(c, SELF + GS_COUNT18, 179);
                    }
                    27 => {
                        put32(c, SELF + GS_STEP, 4);
                        put32(c, SELF + GS_FLAG14, 1);
                        put32(c, SELF + GS_COUNT18, 180);
                    }
                    28 => {
                        put32(c, SELF + GS_STEP, 4);
                        put32(c, SELF + GS_FLAG14, 1);
                        put32(c, SELF + GS_COUNT18, 0xffff_ffff);
                    }
                    29 => {
                        put32(c, SELF + GS_STEP, 5);
                    }
                    30 => {
                        put32(c, SELF + GS_STEP, 6);
                    }
                    31 => {
                        put32(c, SELF + GS_STEP, 0);
                        put32(c, SELF + GS_FLAG14, 0);
                        put32(c, SECTION + SECTION_WAIT_TRANSPORT, 1);
                        put32(c, SECTION + SECTION_LOCATION, 17);
                    }
                    32 => {
                        put32(c, SELF + GS_STEP, 2);
                        put8(c, D_WORLD_EVENT_MODE, 7);
                        put32(c, GM + GM_NUMBER_AI, 1);
                        put32(c, GM + GM_SIM_AI, 3);
                        put32(c, RACE + AI_PLAYER_BASE, 2);
                        put8(c, D_WORLD_TYPE, 1);
                    }
                    _ => {
                        put32(c, SELF + GS_STEP, 3);
                        cfg(c, CFG_READY, 1);
                        put8(c, D_WORLD_TYPE, 0);
                        put32(c, RACE + AI_COMPUTER_ALLOCATED, 0);
                        put32(c, RACE + AI_ACTORS_ALLOCATED, 0xffff_ffff);
                    }
                }
                // Half the seeds: the game-mode manager is typed (its block stale).
                if (seed / 34) % 2 == 1 {
                    hold_live::<GameModeMan>(c, GM);
                }
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    fn write_overlay_table(c: &mut Cpu) {
        for (i, a) in [
            0x0023_50e0u32,
            0x0023_5280,
            0x0023_52c0,
            0x0023_5464,
            0x0023_551c,
            0x0023_5540,
        ]
        .iter()
        .enumerate()
        {
            put32(c, OVERLAY_TABLE + 4 * i as u32, *a);
        }
    }

    // --- GameStateReset_OverlayExit (0x00235570). ----------------------------------------------
    // No branches: unload scripts, stop list 1, store step 5. The fixture changes the script
    // engine global during the first call so the reload before the second call is observed.

    pair_void!(
        old_reset_overlay_exit,
        new_reset_overlay_exit,
        ssx3_ee::s06::f_00235570__generated,
        a_game_state_reset_overlay_exit
    );

    #[test]
    fn game_state_reset_overlay_exit_boundary() {
        fakes::boundary(
            old_reset_overlay_exit,
            new_reset_overlay_exit,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_5570);
                put32(c, GAME_GP.wrapping_sub(0x84c), ENGINE);
                cfg(c, CFG_NEW_ENGINE, (seed % 2) as u32);
                fill(c, &mut r, SELF, 8);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- GameStateReset_v08 (0x002355b0). ------------------------------------------------------
    // Leaf: true only for state word +0x10 == 5; covers zero, 4, 5, 0xffffffff and random words.

    pair_u64!(
        old_reset_v08,
        new_reset_v08,
        ssx3_ee::s06::f_002355b0__generated,
        a_game_state_reset_v08
    );

    #[test]
    fn game_state_reset_v08_boundary() {
        fakes::boundary_mapped(
            old_reset_v08,
            new_reset_v08,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_55b0);
                fill(c, &mut r, SELF, 8);
                let v = match seed {
                    0 | 4 => 5,
                    1 => 4,
                    2 => 0,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, SELF + GS_STEP, v);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameStateReset_Update (0x002357f8). --------------------------------------------------
    // Branches: reset flag clear vs set; finish-active nonzero (skip the reset signal) vs zero
    // (set section+0x1a4, clear flag); list-1 play status nonzero vs zero (GotoNext). The
    // finish-active fake changes the script-engine global for some seeds to check the reload.

    pair_void!(
        old_reset_update,
        new_reset_update,
        ssx3_ee::s06::f_002357f8__generated,
        a_game_state_reset_update
    );

    #[test]
    fn game_state_reset_update_boundary() {
        fakes::boundary(old_reset_update, new_reset_update, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_57f8);
            world_chain(c);
            put32(c, GAME_GP.wrapping_sub(0x488), GAME);
            fill(c, &mut r, SELF, 8);
            fill(c, &mut r, SECTION, 0x80 / 4);
            let case = seed % 8;
            put32(
                c,
                SELF + GS_FLAG1C,
                if case == 0 || case == 1 || case == 7 {
                    0
                } else {
                    1
                },
            );
            cfg(
                c,
                CFG_FINISH_ACTIVE,
                if case == 2 || case == 6 { 1 } else { 0 },
            );
            cfg(
                c,
                CFG_PLAY_STATUS,
                if case == 1 || case == 3 { 1 } else { 0 },
            );
            cfg(
                c,
                CFG_FINISH_NEW_ENGINE,
                if case == 4 || case == 7 { 1 } else { 0 },
            );
            c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
        });
    }

    // --- GameStateReset_LoadState (0x00235a18). ------------------------------------------------
    // No branches: load the base state and three vector reads through the stream's slot 2.
    // The fixture toggles the stream v-table pointer during slot calls for half the seeds, so
    // the re-read of `lw(stream)` every iteration and the slot targets/deltas are compared;
    // whole 64-bit self/data lanes carry noncanonical high words.

    pair_void!(
        old_gamestatereset_load_state,
        new_gamestatereset_load_state,
        ssx3_ee::s06::f_00235a18__generated,
        a_gamestatereset_load_state
    );

    #[test]
    fn game_state_reset_load_state_boundary() {
        fakes::boundary(
            old_gamestatereset_load_state,
            new_gamestatereset_load_state,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_5a18);
                put32(c, STREAM, STREAM_VT);
                put16(c, STREAM_VT + STREAM_SLOT2, 0x20);
                put32(c, STREAM_VT + STREAM_SLOT2 + 4, SKIP_FINISH);
                put16(c, STREAM_VT2 + STREAM_SLOT2, 0x30);
                put32(c, STREAM_VT2 + STREAM_SLOT2 + 4, GOTO_NEXT);
                cfg(c, CFG_MUTATE_STREAM, (seed % 2) as u32);
                cfg(c, CFG_SKIP_VT, STREAM_VT2);
                cfg(c, CFG_GOTO_VT, STREAM_VT);
                let hi_self = high_bits(&mut r, seed);
                let hi_data = high_bits(&mut r, seed + 1);
                c.g[A0][0] = ptr_hi(SELF, hi_self);
                c.g[A1][0] = ptr_hi(STREAM, hi_data);
            },
        );
    }

    // --- GameStateRestartRace_Update (0x00235cc8). --------------------------------------------
    // Branches: step negative, 0 (render-slot check 0/1, rider-count <2 vs >=2), 1 (riders
    // loaded 0/1, view index clear/not, cached world and reloaded cache), 2 (flag clear vs set;
    // clearance <, >= and == limit; ticks below, at and above 120 after the increment; list 0
    // state 1 vs other; active field nonzero vs zero; transition isBusy nonzero vs leaf zero;
    // transition +0x44 nonzero vs zero; all pass calls SkipFinishScript), 3 (GotoNext), and
    // 4/5 (leave). The fixture mutates the world pointer during ResetDefault and the cache
    // pointer during Rider_StartMarkerPos to check the generated reload points. Not reached:
    // event back-edges and unwinding callees.

    pair_void!(
        old_restart_race_update,
        new_restart_race_update,
        ssx3_ee::s06::f_00235cc8__generated,
        a_game_state_restart_race_update
    );

    #[test]
    fn game_state_restart_race_update_boundary() {
        let limit_bits = 20000.0f32.to_bits();
        fakes::boundary(
            old_restart_race_update,
            new_restart_race_update,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_5cc8);
                world_chain(c);
                put32(c, GAME + MODULE_WORLD, WORLD);
                put32(c, GAME_GP.wrapping_sub(0x488), GAME);
                put32(c, GAME_GP.wrapping_sub(0x848), APP);
                put32(c, GAME_GP.wrapping_sub(0x84c), ENGINE);
                put32(c, GAME_GP.wrapping_sub(0x5170), 45000.0f32.to_bits());
                put32(c, GAME_GP.wrapping_sub(0x516c), limit_bits);
                put32(c, WORLD, CACHE);
                hold_live::<World>(c, WORLD);
                put32(c, WORLD2, CACHE2);
                put32(c, RACE + AI_PLAYERS, PLAYER0);
                put32(c, PLAYER0 + PLAYER_RIDER, RIDER);
                put32(c, TRANS + 0x1c, TRANS_VT);
                put16(c, TRANS_VT + 0x40, 0x10);
                put32(c, TRANS_VT + 0x44, VISITED_LEAF);
                fill(c, &mut r, SELF, 8);
                fill(c, &mut r, RACE, 0x80 / 4);
                put32(c, RACE + AI_PLAYERS, PLAYER0);
                put32(c, RACE + AI_COMPUTERS_ACTIVE, r.next_u32());
                put32(c, RACE + AI_ACTORS_ACTIVE, r.next_u32());
                put32(c, SELF + GS_STEP, 0);
                put32(c, SELF + GS_FLAG14, 0);
                put32(c, SELF + GS_COUNT18, 0);
                put32(c, CAM + CAMERA_VIEW_ID, 0);
                cfg(c, CFG_COMPUTER_SLOTS, 1);
                cfg(c, CFG_READY, 1);
                cfg(c, CFG_DIST_BITS, 25000.0f32.to_bits());
                cfg(c, CFG_STATE0, 0);
                cfg(c, CFG_ACTIVE, 0);
                cfg(c, CFG_TRANS_FLAG, 0);
                put32(c, TRANS + 0x44, 0);
                put32(c, D_AI_RIDER_COUNT, 0);

                let case = seed % 24;
                match case {
                    0 => {
                        put32(c, SELF + GS_STEP, 0);
                        cfg(c, CFG_COMPUTER_SLOTS, 0);
                    }
                    1 => {
                        put32(c, SELF + GS_STEP, 0);
                        put32(c, D_AI_RIDER_COUNT, 0);
                    }
                    2 => {
                        put32(c, SELF + GS_STEP, 0);
                        put32(c, D_AI_RIDER_COUNT, 2);
                    }
                    3 => {
                        put32(c, SELF + GS_STEP, 0);
                        put32(c, D_AI_RIDER_COUNT, 0xffff_ffff);
                    }
                    4 => {
                        put32(c, SELF + GS_STEP, 0xffff_ffff);
                    }
                    5 => {
                        put32(c, SELF + GS_STEP, 1);
                        cfg(c, CFG_READY, 0);
                        put32(c, CAM + CAMERA_VIEW_ID, 0);
                    }
                    6 => {
                        put32(c, SELF + GS_STEP, 1);
                        cfg(c, CFG_READY, 1);
                        put32(c, CAM + CAMERA_VIEW_ID, 0);
                    }
                    7 => {
                        put32(c, SELF + GS_STEP, 1);
                        cfg(c, CFG_READY, 1);
                        put32(c, CAM + CAMERA_VIEW_ID, 5);
                        cfg(c, CFG_MUTATE_WORLD, 1);
                        cfg(c, CFG_MUTATE_CACHE, 1);
                    }
                    8 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 0);
                    }
                    9 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        cfg(c, CFG_DIST_BITS, 19999.0f32.to_bits());
                        put32(c, SELF + GS_FLAG14, 200);
                    }
                    10 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        cfg(c, CFG_DIST_BITS, 25000.0f32.to_bits());
                        put32(c, SELF + GS_FLAG14, 118);
                    }
                    11 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        cfg(c, CFG_DIST_BITS, 20000.0f32.to_bits());
                        put32(c, SELF + GS_FLAG14, 200);
                        cfg(c, CFG_STATE0, 1);
                    }
                    12 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        cfg(c, CFG_DIST_BITS, 20001.0f32.to_bits());
                        put32(c, SELF + GS_FLAG14, 200);
                        cfg(c, CFG_ACTIVE, 1);
                    }
                    13 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        put32(c, SELF + GS_FLAG14, 200);
                        put32(c, TRANS + 0x44, 1);
                    }
                    14 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        put32(c, SELF + GS_FLAG14, 200);
                        put32(c, TRANS_VT + 0x44, fakes::FAKE);
                    }
                    15 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        put32(c, SELF + GS_FLAG14, 200);
                    }
                    16 => {
                        put32(c, SELF + GS_STEP, 3);
                    }
                    17 => {
                        put32(c, SELF + GS_STEP, 4);
                    }
                    18 => {
                        put32(c, SELF + GS_STEP, 5);
                    }
                    19 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        put32(c, SELF + GS_FLAG14, 200);
                        cfg(c, CFG_DIST_BITS, limit_bits);
                    }
                    20 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        put32(c, SELF + GS_FLAG14, 119);
                    }
                    21 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        put32(c, SELF + GS_FLAG14, 118);
                        cfg(c, CFG_ACTIVE, 0);
                    }
                    22 => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        put32(c, SELF + GS_FLAG14, 200);
                        cfg(c, CFG_DIST_BITS, (-5.0f32).to_bits());
                    }
                    _ => {
                        put32(c, SELF + GS_STEP, 2);
                        put32(c, SELF + GS_COUNT18, 1);
                        put32(c, SELF + GS_FLAG14, 200);
                        cfg(c, CFG_TRANS_FLAG, 0);
                    }
                }
                if cfg_at(c, CFG_TRANS_FLAG) != 0 {
                    put32(c, TRANS + 0x44, 1);
                }
                // Half the seeds: the view manager is typed (its block stale).
                if (seed / 24) % 2 == 1 {
                    hold_live::<GameViewMan>(c, VIEWS);
                }
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                // Half the seeds: the player's rider word is a live typed virtual-base pointer.
                maybe_stale::<VbPtr>(c, &mut r, PLAYER0 + PLAYER_RIDER);
            },
        );
    }

    // --- GameStateRestartRace_Exit (0x00235f20). ----------------------------------------------
    // No branches: one LoadIndicator_ClearBusy(indicator, 3) call; indicator pointer words
    // include 0, a fixture pointer and a sign-bit word.

    pair_void!(
        old_restart_race_exit,
        new_restart_race_exit,
        ssx3_ee::s06::f_00235f20__generated,
        a_game_state_restart_race_exit
    );

    #[test]
    fn game_state_restart_race_exit_boundary() {
        fakes::boundary(
            old_restart_race_exit,
            new_restart_race_exit,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_5f20);
                world_chain(c);
                put32(
                    c,
                    GAME + 0x94,
                    [0u32, SELF, 0x8000_1234, r.next_u32()][seed as usize % 4],
                );
            },
        );
    }
}
