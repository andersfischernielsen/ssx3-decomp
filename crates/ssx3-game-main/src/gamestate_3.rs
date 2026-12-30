//! `gamestate_3` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-gamestate-3`): the countdown and reset state transitions, the results state entry,
//! the eight `*_LoadState` forwarding wrappers and `InputSync_AddRemotePad`.
//!
//! The main-module globals (`gp-0x488` GameModule, `gp-0x848` SSXApp, `gp-0x84c` script engine,
//! `gp-0x204` game comm, `gp+0xce8` global script manager), the race settings block at
//! `0x00535bc8`, the netplay flag at `0x00534b30` and the hash string at `0x0047c038` stay in
//! guest RAM at their real addresses and layouts, reached through the named offsets below.
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (`a0`..`a3`, `t0`..`t3`) and a whole 64-bit `v0`, so the call logs and
//! forwarded values match the generated bodies'.
//!
//! The void state entries whose generated epilogues leave a meaningful `v0` return it explicitly
//! as `u64`: `GameStateCountdown_Enter` and `GameStateResults_Enter` leave the last callee's whole
//! `v0`; `GameStateReset_OverlayEnter` and `GameStateReset_Exit` return the leftover loaded or
//! computed `v0` on every path. Floats: none.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and event delivery at the old loop back
//! edges (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//! `GameStateReset_OverlayEnter`'s rider virtual call is unary (`this` only; the old body leaves
//! the v-table pointer in `a1`, which the method does not take). The old `results` loop keeps the
//! old signed 64-bit count comparison and is driven only by the guest race-settings word. Kernel
//! services: none.

use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::with_audio;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::input::Input;
use ssx3_game_base::race::{Ai, GameCamera, GameModule};
use ssx3_game_base::section_cache::{VIEW_SIZE, set_view_in_use};
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::view_man::read_view_man;
use ssx3_game_base::world::world_cache;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GAME_COMM_ON_COUNTDOWN_START: u32 = 0x0025_8968;
const CBE_SET_STATE: u32 = 0x0014_de68;
const CBE_GET_BE: u32 = 0x0014_dc80;
const CBE_GET_INTERFACE: u32 = 0x0014_dd58;
const GAMEMODULE_RESET_SCRIPTS_AND_WORLD: u32 = 0x0023_00f0;
const GAMESTATE_GOTO_NEXT: u32 = 0x0023_3aa0;
const GAMESTATE_PLAY_SCRIPT_EVENT: u32 = 0x0023_4be8;
const GAMESTATE_LOAD_STATE: u32 = 0x0023_3b28;
const GAMECOMM_START: u32 = 0x0027_aaf8;
const GAMEMODEMAN_HANDLER_V06: u32 = 0x0023_8510;
const REPLAY_F228: u32 = 0x0026_f228;
const REPLAY_F7B8: u32 = 0x0026_f7b8;
const SCRIPT_F90A0: u32 = 0x0027_90a0;
const SCRIPT_F8CD8: u32 = 0x0027_8cd8;
const SCRIPT_F8B98: u32 = 0x0027_8b98;
const AI_RESET_COMPUTER_SLOTS: u32 = 0x0012_ab20;
const AI_RESET_ACTOR_SLOTS: u32 = 0x0012_ac48;
const AI_SET_AI_STATE: u32 = 0x0011_3b10;
const AUDIO_INSTANCE: u32 = 0x0028_b180;
const AUDIO_F9C418: u32 = 0x0029_c418;
const AUDIO_F9C420: u32 = 0x0029_c420;
const STR_HASH: u32 = 0x0031_7670;
const SCRIPT_F9F840: u32 = 0x0039_f840;
const CHAR_PROFILE_FLAG_CLEAR: u32 = 0x0014_5d38;
const PLAYER_F5CB0: u32 = 0x0014_5cb0;
const SCRIPT_MANAGER_F8F38: u32 = 0x0030_8f38;
const SCRIPT_MANAGER_F8C60: u32 = 0x0030_8c60;
const PLAYER_GET_INFO: u32 = 0x0014_4bc0;
const PLAYER_RESET_PLAYER: u32 = 0x0014_5dd0;
const GAMEUI_OPEN_SCREEN_FOR_STATE: u32 = 0x0020_a8f8;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const MEMSET: u32 = 0x003e_6448;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const VALUE_PAIR_SET_FIRST: u32 = 0x0024_4400;
const VALUE_PAIR_SET_SECOND: u32 = 0x0024_4408;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `gp - 0x488`: `D_004A2C68`, the current `GameModule*`.
const GP_GAME: u32 = 0x488;
/// `gp - 0x848`: `D_004A28A8`, the `SSXApp*`.
const GP_APP: u32 = 0x848;
/// `gp - 0x84c`: `D_004A28A4`, the script engine pointer.
const GP_ENGINE: u32 = 0x84c;
/// `gp - 0x204`: `D_004A2EEC`, the game comm singleton.
const GP_GAMECOMM: u32 = 0x204;
/// `gp + 0xce8`: `D_004A3DD8`, the global script manager passed to f308f38/f308c60.
const GP_SCRIPT_MANAGER: u32 = 0xce8;

/// The race settings block `D_00535BC8`: the player count at `+0x30`, the mode byte at `+0x48`
/// (`0x00535c10`) and the network flag byte at `+0x49` (`0x00535c11`).
const RACE_SETTINGS: u32 = 0x0053_5bc8;
const RACE_PLAYER_COUNT: u32 = 0x30;
const RACE_MODE: u32 = 0x48;
const RACE_NETWORK: u32 = 0x49;
const RACE_MODE_COUNTDOWN_MIN: u32 = 4;

/// `D_00534B30`: netplay/script-reset flag in `GameStateCountdown_Enter`.
const NETPLAY_FLAG: u32 = 0x0053_4b30;
/// `D_0047C038`: the countdown hash string passed to `StrHash`.
const COUNTDOWN_HASH: u32 = 0x0047_c038;

/// `GameModule`/`SSXApp`/`AI`/`Player`/`Rider`/`ViewMan`/`Camera` fields.
const APP_BE: u32 = 0x78;
const APP_GAME: u32 = 0x84;
const APP_MODE_MAN: u32 = 0xc0;
/// The player's rider: the ground-motion part's virtual-base pointer (`vbase`).
const PLAYER_RIDER: u32 = 0x18;
const RIDER_VTABLE: u32 = 0x6c0;
/// gcc 2.95 v-table slot 7 (`{i16 delta; i16; u32 fn}` at `vt + 7*8`).
const RIDER_SLOT7_DELTA: u32 = 0x38;
const RIDER_SLOT7_FN: u32 = 0x3c;
const SECTION_EVENT_INDEX: u32 = 0x1bc;
/// `GameViewMan::PlayerCamera[0]` and `m_uiNumView` (the code reads them through
/// `read_view_man`).
#[cfg(test)]
const VIEWS_CAMERA0: u32 = 0x04;
#[cfg(test)]
const VIEWS_FIELD_10: u32 = 0x10;

/// `GameStateReset` state-object fields written by the overlay entry and exit.
const RESET_OVERLAY_F10: u32 = 0x10;
const RESET_OVERLAY_F14: u32 = 0x14;
const RESET_OVERLAY_F18: u32 = 0x18;
/// `GameStateResults` state-object `done` flag cleared on entry.
const RESULTS_F08: u32 = 0x08;

/// `InputSync` and its `0x18`-byte synced-pad records.
const SYNC_SEND_LIMIT: u32 = 0x00;
const SYNC_LATENCY: u32 = 0x04;
const SYNC_NUMSYNCEDPADS: u32 = 0x10;
const SYNC_PADS: u32 = 0x14;
const PAD_STRIDE: u32 = 0x18;
const PAD_SAMPLES: u32 = 0x00;
const PAD_READPOS: u32 = 0x04;
const PAD_WRITEPOS: u32 = 0x08;
const PAD_SOURCEPAD: u32 = 0x0c;
const PAD_TARGET: u32 = 0x10;
const PAD_INPUT: u32 = 0x14;
const SAMPLE_STRIDE: u32 = 0x64;
const SAMPLE_NUM_BUTTONS: u32 = 0x18;

/// Allocator sizes/tags used by `InputSync_AddRemotePad`.
const PAD_SAMPLE_SIZE: i32 = 100;
const PAD_TARGET_SIZE: u32 = 0x2a4;
const VALUE_PAIR_SIZE: u32 = 8;
const TAG_INPUT_SAMPLES: u64 = 0x0047_c078;
const TAG_SYNCED_PAD: u64 = 0x0047_c088;
const TAG_SYNCED_INPUT: u64 = 0x0047_c098;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// Call a register-level `cAI` function: it reads and writes the AI block itself, so the typed
/// view is written back and dropped first (`regs[0]` is the AI).
fn call_ai(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    c.release_object(regs[0] as u32);
    call_full(c, target, regs)
}

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    gp(c).wrapping_sub(off)
}

#[inline]
fn gp_plus(c: &Cpu, off: u32) -> u32 {
    gp(c).wrapping_add(off)
}

#[inline]
fn lw32(c: &mut Cpu, addr: u32) -> u32 {
    c.lw(addr) as u32
}

#[inline]
fn arg32(v: u32) -> u64 {
    sx(v)
}

// --- GameStateCountdown_Enter (0x00234ad0). ----------------------------------------------------

/// `void GameStateCountdown_Enter(GameState* self)` (0x234ad0): enter the race countdown state.
/// Calls the game-comm countdown notice when the comm singleton is present, resets the BE state,
/// opens BE interface 7, lets `GameModule_ResetScriptsAndWorld` run when `D_00534B30` is set,
/// resets the replay and BE interface 0, then either goes to the next state (mode byte 4..6) or
/// sets AI state 4, starts the countdown audio (`0x29c418`/`0x29c420`), plays the hash-named script
/// event and touches the UI engine. Returns the last callee's whole 64-bit `v0`.
pub fn game_state_countdown_enter(c: &mut Cpu, this: u64) -> R<u64> {
    let game = lw32(c, gp_minus(c, GP_GAME));
    let comm = lw32(c, gp_minus(c, GP_GAMECOMM));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    c.object::<Ai>(race).computer_actors_active = 0;
    if comm != 0 {
        let _ = call_full(
            c,
            GAME_COMM_ON_COUNTDOWN_START,
            [arg32(comm), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }

    let _ = call_full(c, CBE_SET_STATE, [0; 8])?;
    let app = lw32(c, gp_minus(c, GP_APP));
    let be7 = lw32(c, app.wrapping_add(APP_BE));
    let _ = call_full(c, CBE_GET_INTERFACE, [arg32(be7), 7, 0, 0, 0, 0, 0, 0])?;
    if lw32(c, NETPLAY_FLAG) != 0 {
        let game = lw32(c, gp_minus(c, GP_GAME));
        c.release_object(game);
        let _ = call_full(
            c,
            GAMEMODULE_RESET_SCRIPTS_AND_WORLD,
            [arg32(game), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }

    let game = lw32(c, gp_minus(c, GP_GAME));
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    let _ = call_full(c, REPLAY_F228, [arg32(replay), 0, 0, 0, 0, 0, 0, 0])?;
    let game = lw32(c, gp_minus(c, GP_GAME));
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    let _ = call_full(c, REPLAY_F7B8, [arg32(replay), 0, 0, 0, 0, 0, 0, 0])?;

    let be = call_full(c, CBE_GET_BE, [0; 8])?;
    let _ = call_full(c, CBE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;

    let mode = c.lb(RACE_SETTINGS.wrapping_add(RACE_MODE)) as u32;
    if mode.wrapping_sub(RACE_MODE_COUNTDOWN_MIN) < 3 {
        return call_full(c, GAMESTATE_GOTO_NEXT, [this, 0, 0, 0, 0, 0, 0, 0]);
    }

    let game = lw32(c, gp_minus(c, GP_GAME));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    let _ = call_ai(c, AI_SET_AI_STATE, [arg32(race), 4, 0, 0, 0, 0, 0, 0])?;
    let audio = call_full(c, AUDIO_INSTANCE, [0; 8])?;
    let _ = call_full(c, AUDIO_F9C418, [audio, 0, 0, 0, 0, 0, 0, 0])?;
    let audio = call_full(c, AUDIO_INSTANCE, [0; 8])?;
    let _ = call_full(c, AUDIO_F9C420, [audio, 3, 0, 0, 0, 0, 0, 0])?;
    let hash = call_full(c, STR_HASH, [COUNTDOWN_HASH as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(
        c,
        GAMESTATE_PLAY_SCRIPT_EVENT,
        [this, hash, 0, 0, 0, 0, 0, 0],
    )?;
    let game = lw32(c, gp_minus(c, GP_GAME));
    let ui = c.read_object::<GameModule, _>(game, |g| g.ui_engine);
    let ui_plus = sx(ui.wrapping_add(0x18));
    call_full(c, SCRIPT_F9F840, [ui_plus, 0, 0, 0, 0, 0, 0, 0])
}

// --- GameStateReset_OverlayEnter (0x00234f40). -------------------------------------------------

/// `void GameStateReset_OverlayEnter(GameStateReset* self)` (0x234f40): enter the reset overlay.
/// Clears `self+0x18`, resets the replay and the script engine's NIS/world scripts, opens BE
/// interface 0, clears `self+0x14`, resets the AI slots, and then either queues the intro scripts
/// (network byte `0x535c11` != 0) or, when the section event index is 14..=16, asks BE interface 1
/// through the rider's virtual slot 7 whether the character profile flag is clear; when it is,
/// sets the audio flags (`+0x5790 = 0`, `+0x6254 = 1`, `+0x578c = 1`) and `self+0x14 = 1`. Always
/// clears `self+0x10` (after the network call on that path). Returns the leftover `v0`: the
/// network call's whole `v0`, 0 on the two early-out paths, or the audio singleton's whole `v0`.
pub fn game_state_reset_overlay_enter(c: &mut Cpu, this: u64) -> R<u64> {
    let base = this as u32;
    let game = lw32(c, gp_minus(c, GP_GAME));
    c.sw(base.wrapping_add(RESET_OVERLAY_F18), 0);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    let _ = call_full(c, REPLAY_F228, [arg32(replay), 0, 0, 0, 0, 0, 0, 0])?;
    let engine = lw32(c, gp_minus(c, GP_ENGINE));
    let _ = call_full(c, SCRIPT_F90A0, [arg32(engine), 0, 0, 0, 0, 0, 0, 0])?;
    let engine = lw32(c, gp_minus(c, GP_ENGINE));
    let _ = call_full(c, SCRIPT_F8CD8, [arg32(engine), 0, 0, 0, 0, 0, 0, 0])?;
    let engine = lw32(c, gp_minus(c, GP_ENGINE));
    let _ = call_full(c, SCRIPT_F8B98, [arg32(engine), 0, 0, 0, 0, 0, 0, 0])?;
    let be = call_full(c, CBE_GET_BE, [0; 8])?;
    let _ = call_full(c, CBE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(base.wrapping_add(RESET_OVERLAY_F14), 0);
    let network = c.lb(RACE_SETTINGS.wrapping_add(RACE_NETWORK)) != 0;
    let game = lw32(c, gp_minus(c, GP_GAME));
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    let _ = call_ai(c, AI_RESET_COMPUTER_SLOTS, [arg32(ai), 0, 0, 0, 0, 0, 0, 0])?;
    let game = lw32(c, gp_minus(c, GP_GAME));
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    let _ = call_ai(c, AI_RESET_ACTOR_SLOTS, [arg32(ai), 0, 0, 0, 0, 0, 0, 0])?;
    let engine = lw32(c, gp_minus(c, GP_ENGINE));
    if network {
        let v = call_full(c, GAMECOMM_START, [arg32(engine), 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(base.wrapping_add(RESET_OVERLAY_F10), 0);
        return Ok(v);
    }
    let app = lw32(c, gp_minus(c, GP_APP));
    let game = lw32(c, app.wrapping_add(APP_GAME));
    let section = c.read_object::<GameModule, _>(game, |g| g.section_man);
    let location = c.lw(section.wrapping_add(SECTION_EVENT_INDEX));
    if (location as u32).wrapping_sub(0xe) >= 3 {
        c.sw(base.wrapping_add(RESET_OVERLAY_F10), 0);
        return Ok(0);
    }
    let be = call_full(c, CBE_GET_BE, [0; 8])?;
    let iface = call_full(c, CBE_GET_INTERFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
    let game = lw32(c, gp_minus(c, GP_GAME));
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    let players = c.read_object::<Ai, _>(ai, |a| a.players[0]);
    let player = vbase(c, players.wrapping_add(PLAYER_RIDER));
    let sub = player.wrapping_add(RIDER_VTABLE);
    let vtable = lw32(c, sub);
    let delta = c.lh(vtable.wrapping_add(RIDER_SLOT7_DELTA));
    let method = lw32(c, vtable.wrapping_add(RIDER_SLOT7_FN));
    let adjusted = sx(sub.wrapping_add(delta as u32));
    let vret = call_full(c, method, [adjusted, 0, 0, 0, 0, 0, 0, 0])?;
    let flag = call_full(
        c,
        CHAR_PROFILE_FLAG_CLEAR,
        [iface, vret, location, 0, 0, 0, 0, 0],
    )?;
    if flag == 0 {
        c.sw(base.wrapping_add(RESET_OVERLAY_F10), 0);
        return Ok(0);
    }
    let audio = call_full(c, AUDIO_INSTANCE, [0; 8])?;
    let audio_lo = audio as u32;
    with_audio(c, audio_lo, |a| {
        a.peak_intro_done = 0;
        a.in_transport = 1;
        a.first_time_on_peak = 1;
    });
    c.sw(base.wrapping_add(RESET_OVERLAY_F14), 1);
    c.sw(base.wrapping_add(RESET_OVERLAY_F10), 0);
    Ok(audio)
}

// --- GameStateReset_Exit (0x00235868). ---------------------------------------------------------

/// `void GameStateReset_Exit(GameStateReset* self)` (0x235868): leave the reset state. Stops the
/// global script manager (`f308f38`/`f308c60` on `gp+0xce8`), opens BE interface 0, resets the
/// replay, clears `self+0x14`, and when the network byte is 0 opens BE interface 1, reads the
/// track-info word and resets the player interface. Modes 5 and 6 run
/// `GameModeMan_HandlerV06(app->modeMan, 0, 0)`. Finally, when the view manager's `m_uiNumView`
/// is exactly 1, it clears cache slot `otherSide(PlayerCamera[0]+0xb0)` (`0x50` stride, `+0x250`
/// field) in the world cache table; `v0` is the sign-extended `m_uiNumView` unless that is 1,
/// then the selected slot offset (`0` or `0x50`).
pub fn game_state_reset_exit(c: &mut Cpu, this: u64) -> R<u64> {
    let base = this as u32;
    let ctrl = lw32(c, gp_plus(c, GP_SCRIPT_MANAGER));
    let _ = call_full(c, SCRIPT_MANAGER_F8F38, [arg32(ctrl), 0, 0, 0, 0, 0, 0, 0])?;
    let ctrl = lw32(c, gp_plus(c, GP_SCRIPT_MANAGER));
    let _ = call_full(c, SCRIPT_MANAGER_F8C60, [arg32(ctrl), 0, 0, 0, 0, 0, 0, 0])?;
    let be = call_full(c, CBE_GET_BE, [0; 8])?;
    let iface0 = call_full(c, CBE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let game = lw32(c, gp_minus(c, GP_GAME));
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    let _ = call_full(c, REPLAY_F228, [arg32(replay), 0, 0, 0, 0, 0, 0, 0])?;
    let game = lw32(c, gp_minus(c, GP_GAME));
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    let _ = call_full(c, REPLAY_F7B8, [arg32(replay), 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(base.wrapping_add(RESET_OVERLAY_F14), 0);
    let mode = if c.lb(RACE_SETTINGS.wrapping_add(RACE_NETWORK)) == 0 {
        let be = call_full(c, CBE_GET_BE, [0; 8])?;
        let iface1 = call_full(c, CBE_GET_INTERFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
        let info = call_full(c, PLAYER_GET_INFO, [iface0, 0, 0, 0, 0, 0, 0, 0])?;
        let word = c.lw(info as u32);
        let _ = call_full(c, PLAYER_RESET_PLAYER, [iface1, 0, 0, word, 0, 0, 0, 0])?;
        c.lb(RACE_SETTINGS.wrapping_add(RACE_MODE))
    } else {
        c.lb(RACE_SETTINGS.wrapping_add(RACE_MODE))
    };
    if mode == 5 || mode == 6 {
        let app = lw32(c, gp_minus(c, GP_APP));
        let mode_man = lw32(c, app.wrapping_add(APP_MODE_MAN));
        let _ = call_full(
            c,
            GAMEMODEMAN_HANDLER_V06,
            [arg32(mode_man), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let app = lw32(c, gp_minus(c, GP_APP));
    let game = lw32(c, app.wrapping_add(APP_GAME));
    let views = c.read_object::<GameModule, _>(game, |g| g.view_man);
    let (num_view, camera) = read_view_man(c, views, |v| (v.num_view, v.cameras[0]));
    let loaded = sx(num_view);
    if loaded != 1 {
        return Ok(loaded);
    }
    let world = c.read_object::<GameModule, _>(game, |g| g.world);
    let player_index = sx(c.read_object::<GameCamera, _>(camera, |g| g.stream_focus_id) as u32);
    let cache = world_cache(c, world);
    let view = u32::from(player_index == 0);
    set_view_in_use(c, cache, view, false);
    Ok(u64::from(view * VIEW_SIZE))
}

// --- GameStateResults_Enter (0x00236da0). ------------------------------------------------------

/// `void GameStateResults_Enter(GameStateResults* self)` (0x236da0): enter the post-event results
/// state. Opens BE interface 0; when the race network/flag byte `0x535c11` is 0 it opens BE
/// interface 1 and clears every rider's result (`f145cb0(iface1, i, 0)`) for the signed player
/// count at `0x535bf8`. Then calls `f2790a0(engine, 0)`, clears `self+8` and opens UI screen 7.
/// Returns the `GAMEUI_OPEN_SCREEN_FOR_STATE` callee's whole 64-bit `v0`.
pub fn game_state_results_enter(c: &mut Cpu, this: u64) -> R<u64> {
    let base = this as u32;
    let be = call_full(c, CBE_GET_BE, [0; 8])?;
    let _ = call_full(c, CBE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let flag = c.lb(RACE_SETTINGS.wrapping_add(RACE_NETWORK));
    if flag == 0 {
        let be = call_full(c, CBE_GET_BE, [0; 8])?;
        let iface1 = call_full(c, CBE_GET_INTERFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
        let count = c.lw(RACE_SETTINGS.wrapping_add(RACE_PLAYER_COUNT)) as i64;
        if count > 0 {
            let mut i: i32 = 0;
            loop {
                let index = i;
                i = i.wrapping_add(1);
                let _ = call_full(
                    c,
                    PLAYER_F5CB0,
                    [iface1, sx(index as u32), 0, 0, 0, 0, 0, 0],
                )?;
                let count_now = c.lw(RACE_SETTINGS.wrapping_add(RACE_PLAYER_COUNT)) as i64;
                if !((i as i64) < count_now) {
                    break;
                }
            }
        }
    }
    let engine = lw32(c, gp_minus(c, GP_ENGINE));
    let _ = call_full(c, SCRIPT_F90A0, [arg32(engine), 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(base.wrapping_add(RESULTS_F08), 0);
    call_full(c, GAMEUI_OPEN_SCREEN_FOR_STATE, [7, 0, 0, 0, 0, 0, 0, 0])
}

// --- GameState*_LoadState (0x00234e00 .. 0x00236fc8). ------------------------------------------

fn load_state(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
    call_full(c, GAMESTATE_LOAD_STATE, [a0, a1, 0, 0, 0, 0, 0, 0])
}

/// `void GameStateCountdown_LoadState(state)` (0x234e00): forward `(a0, a1)` whole to
/// `GameState_LoadState`; returns its whole `v0`.
pub fn game_state_countdown_load_state(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
    load_state(c, a0, a1)
}

/// `void GameStateRace_LoadState(state)` (0x234ed8).
pub fn game_state_race_load_state(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
    load_state(c, a0, a1)
}

/// `void GameStateWarpToEvent_LoadState(state)` (0x2361e8).
pub fn game_state_warp_to_event_load_state(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
    load_state(c, a0, a1)
}

/// `void GameStateEventSwitchLoad_LoadState(state)` (0x236b18).
pub fn game_state_event_switch_load_load_state(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
    load_state(c, a0, a1)
}

/// `void GameStateResetAI_LoadState(state)` (0x236b90).
pub fn game_state_reset_ai_load_state(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
    load_state(c, a0, a1)
}

/// `void GameStatePreRaceMenu_LoadState(state)` (0x236d80).
pub fn game_state_pre_race_menu_load_state(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
    load_state(c, a0, a1)
}

/// `void GameStateResults_LoadState(state)` (0x236ee8).
pub fn game_state_results_load_state(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
    load_state(c, a0, a1)
}

/// `void GameStateFinishCinematic_LoadState(state)` (0x236fc8).
pub fn game_state_finish_cinematic_load_state(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
    load_state(c, a0, a1)
}

// --- InputSync_AddRemotePad (0x00237280). ------------------------------------------------------

/// `cInputSync_SyncedPad* InputSync_AddRemotePad(InputSync* self (a0), void* input_map (a1))`
/// (0x237280; reference `cInputSync_createremoteinput`): appends a pad record at
/// `self + 0x14 + numsyncedpads * 0x18`, increments the count, allocates the sample buffer
/// (`latency * 100` bytes, tag `0x47c078`), clears it with `EA_MemSet`, sets each sample's
/// `NumButtons` word to `0x18`, then fills the record (`readpos = 0`, `writepos = *self`,
/// `sourcepad = 0`), allocates a `0x2a4`-byte destination pad (tag `0x47c088`, first word
/// cleared), allocates an 8-byte value pair (tag `0x47c098`), links it with
/// `ValuePair_SetFirst(object, record->target)` and `ValuePair_SetSecond(object, input_map)`,
/// stores it at `record+0x14` and returns the whole value-pair pointer in `v0`.
pub fn input_sync_add_remote_pad(c: &mut Cpu, this: u64, input_map: u64) -> R<u64> {
    let base = this as u32;
    let count_word = lw32(c, base.wrapping_add(SYNC_NUMSYNCEDPADS));
    let count = count_word as i32;
    let record = base
        .wrapping_add(SYNC_PADS)
        .wrapping_add(count.wrapping_mul(PAD_STRIDE as i32) as u32);
    let latency = lw32(c, base.wrapping_add(SYNC_LATENCY)) as i32;
    let sample_size = arg32(latency.wrapping_mul(PAD_SAMPLE_SIZE) as u32);
    c.sw(
        base.wrapping_add(SYNC_NUMSYNCEDPADS),
        count_word.wrapping_add(1) as u64,
    );
    let samples = call_full(
        c,
        OPERATOR_NEW,
        [sample_size, TAG_INPUT_SAMPLES, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(record.wrapping_add(PAD_SAMPLES), samples);
    let latency2 = lw32(c, base.wrapping_add(SYNC_LATENCY)) as i32;
    let sample_size2 = arg32(latency2.wrapping_mul(PAD_SAMPLE_SIZE) as u32);
    let _ = call_full(c, MEMSET, [samples, 0, sample_size2, 0, 0, 0, 0, 0])?;
    let latency_full = c.lw(base.wrapping_add(SYNC_LATENCY));
    if (latency_full as i64) > 0 {
        let mut index: i32 = 0;
        let mut offset: u32 = 0;
        loop {
            let frames = lw32(c, record.wrapping_add(PAD_SAMPLES));
            index = index.wrapping_add(1);
            let sample = offset.wrapping_add(frames);
            c.sw(sample, SAMPLE_NUM_BUTTONS as u64);
            let latency_now = c.lw(base.wrapping_add(SYNC_LATENCY)) as i64;
            let more = (index as i64) < latency_now;
            offset = offset.wrapping_add(SAMPLE_STRIDE);
            if !more {
                break;
            }
        }
    }
    c.sw(record.wrapping_add(PAD_READPOS), 0);
    let send_limit = c.lw(base.wrapping_add(SYNC_SEND_LIMIT));
    c.sw(record.wrapping_add(PAD_SOURCEPAD), 0);
    c.sw(record.wrapping_add(PAD_WRITEPOS), send_limit);
    let target = call_full(
        c,
        MEM_ALLOC_NAMED,
        [PAD_TARGET_SIZE as u64, TAG_SYNCED_PAD, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(record.wrapping_add(PAD_TARGET), target);
    ssx3_game_input::pad::pad(c, target as u32).count = 0;
    let object = call_full(
        c,
        MEM_ALLOC_NAMED,
        [VALUE_PAIR_SIZE as u64, TAG_SYNCED_INPUT, 0, 0, 0, 0, 0, 0],
    )?;
    if object as u32 != 0 {
        c.object::<Input>(object as u32);
    }
    let target_word = c.lw(record.wrapping_add(PAD_TARGET));
    let _ = call_full(
        c,
        VALUE_PAIR_SET_FIRST,
        [object, target_word, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        VALUE_PAIR_SET_SECOND,
        [object, input_map, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(record.wrapping_add(PAD_INPUT), object);
    Ok(object)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_game_state_countdown_enter(c: &mut Cpu) {
    adapt(c, e_game_state_countdown_enter)
}

fn e_game_state_countdown_enter(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_countdown_enter(c, a.d(0))?))
}

fn a_game_state_reset_overlay_enter(c: &mut Cpu) {
    adapt(c, e_game_state_reset_overlay_enter)
}

fn e_game_state_reset_overlay_enter(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_reset_overlay_enter(c, a.d(0))?))
}

fn a_game_state_reset_exit(c: &mut Cpu) {
    adapt(c, e_game_state_reset_exit)
}

fn e_game_state_reset_exit(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_reset_exit(c, a.d(0))?))
}

fn a_game_state_results_enter(c: &mut Cpu) {
    adapt(c, e_game_state_results_enter)
}

fn e_game_state_results_enter(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_results_enter(c, a.d(0))?))
}

fn a_game_state_countdown_load_state(c: &mut Cpu) {
    adapt(c, e_game_state_countdown_load_state)
}

fn e_game_state_countdown_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_countdown_load_state(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_game_state_race_load_state(c: &mut Cpu) {
    adapt(c, e_game_state_race_load_state)
}

fn e_game_state_race_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_race_load_state(c, a.d(0), a.d(1))?))
}

fn a_game_state_warp_to_event_load_state(c: &mut Cpu) {
    adapt(c, e_game_state_warp_to_event_load_state)
}

fn e_game_state_warp_to_event_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_warp_to_event_load_state(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_game_state_event_switch_load_load_state(c: &mut Cpu) {
    adapt(c, e_game_state_event_switch_load_load_state)
}

fn e_game_state_event_switch_load_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_event_switch_load_load_state(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_game_state_reset_ai_load_state(c: &mut Cpu) {
    adapt(c, e_game_state_reset_ai_load_state)
}

fn e_game_state_reset_ai_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_reset_ai_load_state(c, a.d(0), a.d(1))?))
}

fn a_game_state_pre_race_menu_load_state(c: &mut Cpu) {
    adapt(c, e_game_state_pre_race_menu_load_state)
}

fn e_game_state_pre_race_menu_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_pre_race_menu_load_state(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_game_state_results_load_state(c: &mut Cpu) {
    adapt(c, e_game_state_results_load_state)
}

fn e_game_state_results_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_results_load_state(c, a.d(0), a.d(1))?))
}

fn a_game_state_finish_cinematic_load_state(c: &mut Cpu) {
    adapt(c, e_game_state_finish_cinematic_load_state)
}

fn e_game_state_finish_cinematic_load_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_state_finish_cinematic_load_state(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_input_sync_add_remote_pad(c: &mut Cpu) {
    adapt(c, e_input_sync_add_remote_pad)
}

fn e_input_sync_add_remote_pad(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(input_sync_add_remote_pad(c, a.d(0), a.d(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// InputSync_AddRemotePad called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_input_sync_add_remote_pad(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00237280;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_input_sync_add_remote_pad)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = input_sync_add_remote_pad(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_4ad0,
        a_game_state_countdown_enter,
        "GameStateCountdown_Enter",
    ),
    (
        0x0023_4f40,
        a_game_state_reset_overlay_enter,
        "GameStateReset_OverlayEnter",
    ),
    (0x0023_5868, a_game_state_reset_exit, "GameStateReset_Exit"),
    (
        0x0023_6da0,
        a_game_state_results_enter,
        "GameStateResults_Enter",
    ),
    (
        0x0023_4e00,
        a_game_state_countdown_load_state,
        "GameStateCountdown_LoadState",
    ),
    (
        0x0023_4ed8,
        a_game_state_race_load_state,
        "GameStateRace_LoadState",
    ),
    (
        0x0023_61e8,
        a_game_state_warp_to_event_load_state,
        "GameStateWarpToEvent_LoadState",
    ),
    (
        0x0023_6b18,
        a_game_state_event_switch_load_load_state,
        "GameStateEventSwitchLoad_LoadState",
    ),
    (
        0x0023_6b90,
        a_game_state_reset_ai_load_state,
        "GameStateResetAI_LoadState",
    ),
    (
        0x0023_6d80,
        a_game_state_pre_race_menu_load_state,
        "GameStatePreRaceMenu_LoadState",
    ),
    (
        0x0023_6ee8,
        a_game_state_results_load_state,
        "GameStateResults_LoadState",
    ),
    (
        0x0023_6fc8,
        a_game_state_finish_cinematic_load_state,
        "GameStateFinishCinematic_LoadState",
    ),
    (
        0x0023_7280,
        a_input_sync_add_remote_pad,
        "InputSync_AddRemotePad",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const GM_AI: u32 = 0x0c;
    const GM_WORLD: u32 = 0x10;
    const GM_REPLAY: u32 = 0x28;
    const GM_UI: u32 = 0x48;
    const GM_SECTION_MAN: u32 = 0x78;
    const GM_VIEWS: u32 = 0x84;
    const AI_PLAYER0: u32 = 0x40;
    const CAMERA_PLAYER_INDEX: u32 = 0xb0;
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::view_man::GameViewMan;
    use ssx3_game_base::world::World;

    const WORLD_CACHE: u32 = 0x00;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `gamestate_3`).
    const GATE: u32 = DATA + 0x3530;
    const MAGIC: u32 = 0x5e24_0024;

    // Private fixture range: DATA + 0xfc_0000 .. DATA + 0x100_0000.
    const F: u32 = DATA + 0xfc_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x200;
    const LOG: u32 = F + 0x10000;
    const LOG_STRIDE: u32 = 0x30;

    // CFG words.
    const CFG_CALLS: u32 = 0x00;
    const CFG_UNWIND_AT: u32 = 0x04;
    const CFG_RET_BE: u32 = 0x08;
    const CFG_RET_IFACE0: u32 = 0x10;
    const CFG_RET_IFACE1: u32 = 0x18;
    const CFG_RET_AUDIO: u32 = 0x20;
    const CFG_RET_HASH: u32 = 0x28;
    const CFG_RET_PTR_144BC0: u32 = 0x30;
    const CFG_RET_ALLOC_SAMPLES: u32 = 0x38;
    const CFG_RET_ALLOC_TARGET: u32 = 0x40;
    const CFG_RET_ALLOC_OBJECT: u32 = 0x48;
    const CFG_RET_233B28: u32 = 0x50;
    const CFG_RET_145D38: u32 = 0x58;
    const CFG_RET_233AA0: u32 = 0x60;
    const CFG_RET_27AAF8: u32 = 0x68;
    const CFG_RET_20A8F8: u32 = 0x70;
    const CFG_RET_39F840: u32 = 0x78;
    const CFG_RET_GENERIC: u32 = 0x80;

    // Fixture objects.
    const GAME: u32 = F + 0x1000;
    const APP: u32 = F + 0x1200;
    const AI: u32 = F + 0x1400;
    const ENGINE: u32 = F + 0x1600;
    const REPLAY: u32 = F + 0x1800;
    const UI: u32 = F + 0x1a00;
    const COMM: u32 = F + 0x1c00;
    const PLAYER: u32 = F + 0x2000;
    const RIDER: u32 = F + 0x3000;
    const VTABLE: u32 = F + 0x4000;
    const SECTION: u32 = F + 0x5000;
    const VIEWS: u32 = F + 0x5200;
    const CAMERA: u32 = F + 0x5400;
    const WORLD: u32 = F + 0x5600;
    const INPUTSYNC: u32 = F + 0x5800;
    const MODE_MAN: u32 = F + 0x5a00;
    const PTR_144BC0: u32 = F + 0x5c00;
    const CTRL: u32 = F + 0x5d00;
    const SELF: u32 = F + 0x5e00;
    const BE_OBJ: u32 = F + 0x6000;
    const IFACE0_OBJ: u32 = F + 0x6100;
    const IFACE1_OBJ: u32 = F + 0x6200;
    const CACHE_TABLE: u32 = F + 0x7000;
    /// Audio base with room for the `+0x578c..+0x6254` writes below the sample buffers.
    const AUDIO: u32 = F + 0x24000;
    const SAMPLES: u32 = F + 0x30000;
    const TARGET: u32 = F + 0x31000;
    const OBJECT: u32 = F + 0x32000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_word(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    /// A full 64-bit answer with a nonzero high word (to catch narrowing of forwarded results).
    fn wide(r: &mut Rng, seed: u32) -> u64 {
        let hi = ((0x9e37_79b9u32 ^ seed) | 0x1000_0000) as u64;
        (hi << 32) | r.next_u32() as u64
    }

    fn clear_cfg(c: &mut Cpu) {
        for i in 0..0x100 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        put64(c, RESULT, 0);
        put32(c, CFG + CFG_UNWIND_AT, u32::MAX);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        clear_cfg(c);
        arm(c);
        r
    }

    /// Seed all fake-callee answer words. Pointer answers keep a valid low word plus varied high
    /// garbage; scalar answers are varied whole 64-bit values.
    fn seed_returns(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put64(c, CFG + CFG_RET_BE, high_word(r, seed) | BE_OBJ as u64);
        put64(
            c,
            CFG + CFG_RET_IFACE0,
            high_word(r, seed.wrapping_add(1)) | IFACE0_OBJ as u64,
        );
        put64(
            c,
            CFG + CFG_RET_IFACE1,
            high_word(r, seed.wrapping_add(2)) | IFACE1_OBJ as u64,
        );
        put64(
            c,
            CFG + CFG_RET_AUDIO,
            high_word(r, seed.wrapping_add(3)) | AUDIO as u64,
        );
        put64(c, CFG + CFG_RET_HASH, wide(r, seed));
        put64(
            c,
            CFG + CFG_RET_PTR_144BC0,
            high_word(r, seed.wrapping_add(4)) | PTR_144BC0 as u64,
        );
        put64(
            c,
            CFG + CFG_RET_ALLOC_SAMPLES,
            high_word(r, seed.wrapping_add(5)) | SAMPLES as u64,
        );
        put64(
            c,
            CFG + CFG_RET_ALLOC_TARGET,
            high_word(r, seed.wrapping_add(6)) | TARGET as u64,
        );
        put64(
            c,
            CFG + CFG_RET_ALLOC_OBJECT,
            high_word(r, seed.wrapping_add(7)) | OBJECT as u64,
        );
        for off in [
            CFG_RET_233B28,
            CFG_RET_233AA0,
            CFG_RET_27AAF8,
            CFG_RET_20A8F8,
            CFG_RET_39F840,
            CFG_RET_GENERIC,
        ] {
            put64(c, CFG + off, wide(r, seed ^ off));
        }
    }

    fn fake_enter(c: &mut Cpu, tag: u32, args: &[u64]) -> bool {
        let n = c.bus.read32(CFG + CFG_CALLS);
        c.bus.write32(CFG + CFG_CALLS, n.wrapping_add(1));
        let at = LOG.wrapping_add(n.wrapping_mul(LOG_STRIDE));
        c.bus.write32(at, tag);
        for (i, a) in args.iter().enumerate() {
            c.bus.write64(at + 8 + 8 * i as u32, *a);
        }
        if n == c.bus.read32(CFG + CFG_UNWIND_AT) {
            c.pc = 0xdead_0000 | (n << 4);
            false
        } else {
            true
        }
    }

    fn ret(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn ret_cfg(c: &mut Cpu, off: u32) {
        let v = c.bus.read64(CFG + off);
        ret(c, v);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            if !fake_enter(c, 0x0014_dc80, &[]) { return; }
            ret_cfg(c, CFG_RET_BE);
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let be = c.g[A0][0];
            let id = c.g[A1][0];
            if !fake_enter(c, 0x0014_dd58, &[be, id]) { return; }
            let v = match id as u32 {
                0 => c.bus.read64(CFG + CFG_RET_IFACE0),
                1 => c.bus.read64(CFG + CFG_RET_IFACE1),
                _ => c.bus.read64(CFG + CFG_RET_IFACE0),
            };
            ret(c, v);
        };
        fake_set_state s01 OVERRIDE_0014DE68 f_0014de68__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0014_de68, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_on_countdown_start s06 OVERRIDE_00258968 f_00258968__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0025_8968, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_reset_scripts_world s06 OVERRIDE_002300F0 f_002300f0__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0023_00f0, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_replay_reset s07 OVERRIDE_0026F228 f_0026f228__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0026_f228, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_replay_f7b8 s07 OVERRIDE_0026F7B8 f_0026f7b8__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0026_f7b8, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_script_f90a0 s07 OVERRIDE_002790A0 f_002790a0__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            if !fake_enter(c, 0x0027_90a0, &[a0, a1]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_script_f8cd8 s07 OVERRIDE_00278CD8 f_00278cd8__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0027_8cd8, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_script_f8b98 s07 OVERRIDE_00278B98 f_00278b98__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0027_8b98, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_ai_computer_slots s00 OVERRIDE_0012AB20 f_0012ab20__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0012_ab20, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_ai_actor_slots s00 OVERRIDE_0012AC48 f_0012ac48__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0012_ac48, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_gamecomm_start s07 OVERRIDE_0027AAF8 f_0027aaf8__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            if !fake_enter(c, 0x0027_aaf8, &[a0, a1]) { return; }
            ret_cfg(c, CFG_RET_27AAF8);
        };
        fake_char_profile_flag_clear s01 OVERRIDE_00145D38 f_00145d38__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            if !fake_enter(c, 0x0014_5d38, &[a0, a1, a2]) { return; }
            ret_cfg(c, CFG_RET_145D38);
        };
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            if !fake_enter(c, 0x0028_b180, &[]) { return; }
            ret_cfg(c, CFG_RET_AUDIO);
        };
        fake_game_state_goto_next s06 OVERRIDE_00233AA0 f_00233aa0__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0023_3aa0, &[a0]) { return; }
            ret_cfg(c, CFG_RET_233AA0);
        };
        fake_ai_set_state s00 OVERRIDE_00113B10 f_00113b10__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            if !fake_enter(c, 0x0011_3b10, &[a0, a1]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_audio_f9c418 s08 OVERRIDE_0029C418 f_0029c418__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0029_c418, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_audio_f9c420 s08 OVERRIDE_0029C420 f_0029c420__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            if !fake_enter(c, 0x0029_c420, &[a0, a1]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_str_hash s10 OVERRIDE_00317670 f_00317670__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0031_7670, &[a0]) { return; }
            ret_cfg(c, CFG_RET_HASH);
        };
        fake_play_script_event s06 OVERRIDE_00234BE8 f_00234be8__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            if !fake_enter(c, 0x0023_4be8, &[a0, a1]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_script_f9f840 s13 OVERRIDE_0039F840 f_0039f840__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0039_f840, &[a0]) { return; }
            ret_cfg(c, CFG_RET_39F840);
        };
        fake_script_manager_f8f38 s10 OVERRIDE_00308F38 f_00308f38__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0030_8f38, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_script_manager_f8c60 s10 OVERRIDE_00308C60 f_00308c60__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0030_8c60, &[a0]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_player_get_info s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0014_4bc0, &[a0]) { return; }
            ret_cfg(c, CFG_RET_PTR_144BC0);
        };
        fake_player_reset_player s01 OVERRIDE_00145DD0 f_00145dd0__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            if !fake_enter(c, 0x0014_5dd0, &[a0, a1, a2, a3]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_mode_man_handler_v06 s06 OVERRIDE_00238510 f_00238510__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            if !fake_enter(c, 0x0023_8510, &[a0, a1, a2]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_ui_open_screen s05 OVERRIDE_0020A8F8 f_0020a8f8__generated |c| {
            let a0 = c.g[A0][0];
            if !fake_enter(c, 0x0020_a8f8, &[a0]) { return; }
            ret_cfg(c, CFG_RET_20A8F8);
        };
        fake_player_f5cb0 s01 OVERRIDE_00145CB0 f_00145cb0__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            if !fake_enter(c, 0x0014_5cb0, &[a0, a1, a2]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_game_state_load_state s06 OVERRIDE_00233B28 f_00233b28__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            if !fake_enter(c, 0x0023_3b28, &[a0, a1]) { return; }
            ret_cfg(c, CFG_RET_233B28);
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            if !fake_enter(c, 0x0031_7e30, &[a0, a1, a2, a3]) { return; }
            ret_cfg(c, CFG_RET_ALLOC_SAMPLES);
        };
        fake_memset s14 OVERRIDE_003E6448 f_003e6448__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            if !fake_enter(c, 0x003e_6448, &[a0, a1, a2]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_mem_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            if !fake_enter(c, 0x0031_7d70, &[a0, a1, a2, a3]) { return; }
            if a0 as u32 == PAD_TARGET_SIZE {
                ret_cfg(c, CFG_RET_ALLOC_TARGET);
            } else {
                ret_cfg(c, CFG_RET_ALLOC_OBJECT);
            }
        };
        fake_value_pair_set_first s06 OVERRIDE_00244400 f_00244400__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            if !fake_enter(c, 0x0024_4400, &[a0, a1]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
        fake_value_pair_set_second s06 OVERRIDE_00244408 f_00244408__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            if !fake_enter(c, 0x0024_4408, &[a0, a1]) { return; }
            ret_cfg(c, CFG_RET_GENERIC);
        };
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                let ret_addr = c.g[RA][0] as u32;
                $adm(c);
                if c.pc == ret_addr {
                    let v = c.g[V0][0];
                    c.bus.write64(RESULT, v);
                }
            }
        };
    }

    pair!(new_countdown_enter, a_game_state_countdown_enter);
    pair!(new_reset_overlay_enter, a_game_state_reset_overlay_enter);
    pair!(new_reset_exit, a_game_state_reset_exit);
    pair!(new_results_enter, a_game_state_results_enter);
    pair!(new_countdown_load_state, a_game_state_countdown_load_state);
    pair!(new_race_load_state, a_game_state_race_load_state);
    pair!(
        new_warp_to_event_load_state,
        a_game_state_warp_to_event_load_state
    );
    pair!(
        new_event_switch_load_load_state,
        a_game_state_event_switch_load_load_state
    );
    pair!(new_reset_ai_load_state, a_game_state_reset_ai_load_state);
    pair!(
        new_pre_race_menu_load_state,
        a_game_state_pre_race_menu_load_state
    );
    pair!(new_results_load_state, a_game_state_results_load_state);
    pair!(
        new_finish_cinematic_load_state,
        a_game_state_finish_cinematic_load_state
    );
    pair!(new_input_sync_add_remote_pad, a_input_sync_add_remote_pad);

    // --- GameStateCountdown_Enter. ------------------------------------------------------------
    // Branches reached: comm present/absent; netplay flag clear/set; mode byte 4, 5, 6 (GotoNext
    // path) and 0, 3, 7, 0x80, 0xff (countdown path); whole-64 forwarding of the BE pointer, the
    // audio singleton, the hash result and the self argument; and an unwind out of every call
    // position 0..15. Not reached: event delivery (no cycles in native code; 60 Hz fixtures never
    // make one due).

    #[test]
    fn game_state_countdown_enter_boundary() {
        fakes::boundary(new_countdown_enter, 112, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_4ad0);
            seed_returns(c, &mut r, seed);
            put32(c, GAME_GP.wrapping_sub(GP_GAME), GAME);
            put32(c, GAME + GM_AI, AI);
            put32(c, GAME + GM_REPLAY, REPLAY);
            put32(c, GAME + GM_UI, UI);
            put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
            put32(c, APP + APP_BE, BE_OBJ);
            put32(
                c,
                GAME_GP.wrapping_sub(GP_GAMECOMM),
                if seed % 2 == 0 { COMM } else { 0 },
            );
            put32(c, NETPLAY_FLAG, if (seed / 2) % 2 == 0 { 1 } else { 0 });
            c.bus.write8(
                RACE_SETTINGS.wrapping_add(RACE_MODE),
                [0u8, 3, 4, 5, 6, 7, 0x80, 0xff][((seed / 4) % 8) as usize],
            );
            put32(
                c,
                CFG + CFG_UNWIND_AT,
                if seed % 7 == 0 {
                    (seed / 7) % 16
                } else {
                    u32::MAX
                },
            );
            c.g[A0][0] = high_word(&mut r, seed) | SELF as u64;
        });
    }

    // --- GameStateReset_OverlayEnter. ---------------------------------------------------------
    // Branches reached: network byte 0/1/0x80; section event index out of range (0xffffffff, 0,
    // 13, 17) and in 14, 15, 16; rider virtual slot with deltas 0, 8, -8, 0x7fff, 0x8000; the
    // profile-flag answer 0, 1, high-word-only nonzero, all-ones and random (whole-64 compare);
    // the audio flag writes on success; self+0x18, +0x14, +0x10; whole-64 forwarding of BE, the
    // interface, the virtual return and the section index; and an unwind out of every call
    // position 0..11. Not reached: event delivery.

    #[test]
    fn game_state_reset_overlay_enter_boundary() {
        fakes::boundary(new_reset_overlay_enter, 84, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_4f40);
            seed_returns(c, &mut r, seed);
            put32(c, GAME_GP.wrapping_sub(GP_GAME), GAME);
            put32(c, GAME + GM_REPLAY, REPLAY);
            put32(c, GAME + GM_AI, AI);
            put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
            put32(c, APP + APP_GAME, GAME);
            put32(c, GAME + GM_SECTION_MAN, SECTION);
            put32(c, GAME_GP.wrapping_sub(GP_ENGINE), ENGINE);
            put32(
                c,
                SECTION + SECTION_EVENT_INDEX,
                [0xffff_ffffu32, 0, 13, 14, 15, 16, 17][((seed / 2) % 7) as usize],
            );
            c.bus.write8(
                RACE_SETTINGS.wrapping_add(RACE_NETWORK),
                [0u8, 1, 0x80][(seed % 3) as usize],
            );
            put32(c, AI + AI_PLAYER0, PLAYER);
            put32(c, PLAYER + PLAYER_RIDER, RIDER);
            put32(c, RIDER + RIDER_VTABLE, VTABLE);
            put16(
                c,
                VTABLE + RIDER_SLOT7_DELTA,
                [0u16, 8, (-8i16) as u16, 0x7fff, 0x8000][((seed / 10) % 5) as usize],
            );
            put32(c, VTABLE + RIDER_SLOT7_FN, FAKE);
            put64(
                c,
                CFG + CFG_RET_145D38,
                [
                    0u64,
                    1,
                    0x1_0000_0000,
                    0xffff_ffff_0000_0000,
                    0xdead_beef_0000_0001,
                ][((seed / 14) % 5) as usize],
            );
            put32(
                c,
                CFG + CFG_UNWIND_AT,
                if seed % 7 == 0 {
                    (seed / 7) % 12
                } else {
                    u32::MAX
                },
            );
            c.g[A0][0] = high_word(&mut r, seed) | SELF as u64;
            // Half the seeds: the player's rider word is a live typed virtual-base pointer.
            maybe_stale::<VbPtr>(c, &mut r, PLAYER + PLAYER_RIDER);
        });
    }

    // --- GameStateReset_Exit. -----------------------------------------------------------------
    // Branches reached: the race network byte 0/1/0x80 (player-reset path or skip); mode byte 5,
    // 6 (HandlerV06) and 0, 4, 7, 0x80 (skip); view word `+0x10` = 1, 0, 2, 0xffffffff (whole-64
    // compare and leftover v0); `views+0x10 == 1` with camera player index 0 (`0x50` slot) and
    // 1, 0xffffffff, 0x80000000 (`0` slot); track-info word with sign extension into `a3`; and an
    // unwind out of every call position 0..10.

    #[test]
    fn game_state_reset_exit_boundary() {
        fakes::boundary(new_reset_exit, 84, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_5868);
            seed_returns(c, &mut r, seed);
            put32(c, GAME_GP.wrapping_sub(GP_GAME), GAME);
            put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
            put32(c, GAME_GP.wrapping_add(GP_SCRIPT_MANAGER), CTRL);
            put32(c, APP + APP_GAME, GAME);
            put32(c, APP + APP_MODE_MAN, MODE_MAN);
            put32(c, GAME + GM_REPLAY, REPLAY);
            put32(c, GAME + GM_VIEWS, VIEWS);
            put32(c, GAME + GM_WORLD, WORLD);
            put32(c, WORLD + WORLD_CACHE, CACHE_TABLE);
            hold_live::<World>(c, WORLD);
            // Both views in use: one is cleared.
            put32(c, CACHE_TABLE + 0x250, 7);
            put32(c, CACHE_TABLE + 0x2a0, 7);
            put32(c, VIEWS + VIEWS_CAMERA0, CAMERA);
            c.bus.write8(
                RACE_SETTINGS.wrapping_add(RACE_NETWORK),
                [0u8, 1, 0x80][(seed % 3) as usize],
            );
            c.bus.write8(
                RACE_SETTINGS.wrapping_add(RACE_MODE),
                [5u8, 6, 0, 4, 7, 0x80][((seed / 3) % 6) as usize],
            );
            put32(
                c,
                VIEWS + VIEWS_FIELD_10,
                if (seed / 18) % 2 == 0 {
                    1
                } else {
                    [0u32, 2, 0xffff_ffff][(seed % 3) as usize]
                },
            );
            put32(
                c,
                CAMERA + CAMERA_PLAYER_INDEX,
                if (seed / 6) % 2 == 0 {
                    0
                } else {
                    [1u32, 0xffff_ffff, 0x8000_0000][(seed % 3) as usize]
                },
            );
            put32(
                c,
                PTR_144BC0,
                match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0001,
                    _ => r.next_u32(),
                },
            );
            put32(
                c,
                CFG + CFG_UNWIND_AT,
                if seed % 7 == 0 {
                    (seed / 7) % 12
                } else {
                    u32::MAX
                },
            );
            // Half the seeds: the view manager is typed (its block stale).
            if (seed / 36) % 2 == 1 {
                hold_live::<GameViewMan>(c, VIEWS);
            }
            c.g[A0][0] = high_word(&mut r, seed) | SELF as u64;
        });
    }

    // --- GameStateResults_Enter. --------------------------------------------------------------
    // Branches reached: race network/flag byte 0 (second getBE/getInterface and result loop) and
    // 1/0x80 (skip); signed player count -2, 0, 1, 2, 4 (skip vs one to four `f145cb0` calls, with
    // whole-64 interface forwarding); the final engine call, `self+8 = 0` and UI screen 7; and an
    // unwind out of each call position 0..9 (including inside the loop). Not reached: event
    // delivery at the loop back edge.

    #[test]
    fn game_state_results_enter_boundary() {
        fakes::boundary(new_results_enter, 70, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_6da0);
            seed_returns(c, &mut r, seed);
            put32(c, GAME_GP.wrapping_sub(GP_ENGINE), ENGINE);
            c.bus.write8(
                RACE_SETTINGS.wrapping_add(RACE_NETWORK),
                [0u8, 1, 0x80][(seed % 3) as usize],
            );
            let count: i32 = [-2, 0, 1, 2, 4][((seed / 3) % 5) as usize];
            put32(c, RACE_SETTINGS + RACE_PLAYER_COUNT, count as u32);
            put32(
                c,
                CFG + CFG_UNWIND_AT,
                if seed % 7 == 0 {
                    (seed / 7) % 12
                } else {
                    u32::MAX
                },
            );
            c.g[A0][0] = high_word(&mut r, seed) | SELF as u64;
        });
    }

    // --- GameState*_LoadState wrappers. -------------------------------------------------------
    // Branches reached: the whole 64-bit forwarding of both incoming argument lanes and the
    // returned `v0` (high garbage in both), plus the callee-unwind early return (seed % 4 == 0).

    fn load_state_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        seed_returns(c, &mut r, seed);
        put32(
            c,
            CFG + CFG_UNWIND_AT,
            if seed % 4 == 0 { 0 } else { u32::MAX },
        );
        c.g[A0][0] = high_word(&mut r, seed) | (F + 0x6300) as u64;
        c.g[A1][0] = high_word(&mut r, seed.wrapping_add(9)) | (F + 0x6400) as u64;
    }

    macro_rules! load_state_test {
        ($name:ident, $old:ident, $new:ident, $entry:expr) => {
            #[test]
            fn $name() {
                fakes::boundary($new, 16, &|c, seed| {
                    load_state_setup(c, seed, $entry);
                });
            }
        };
    }

    load_state_test!(
        game_state_countdown_load_state_boundary,
        old_countdown_load_state,
        new_countdown_load_state,
        0x0023_4e00
    );
    load_state_test!(
        game_state_race_load_state_boundary,
        old_race_load_state,
        new_race_load_state,
        0x0023_4ed8
    );
    load_state_test!(
        game_state_warp_to_event_load_state_boundary,
        old_warp_to_event_load_state,
        new_warp_to_event_load_state,
        0x0023_61e8
    );
    load_state_test!(
        game_state_event_switch_load_load_state_boundary,
        old_event_switch_load_load_state,
        new_event_switch_load_load_state,
        0x0023_6b18
    );
    load_state_test!(
        game_state_reset_ai_load_state_boundary,
        old_reset_ai_load_state,
        new_reset_ai_load_state,
        0x0023_6b90
    );
    load_state_test!(
        game_state_pre_race_menu_load_state_boundary,
        old_pre_race_menu_load_state,
        new_pre_race_menu_load_state,
        0x0023_6d80
    );
    load_state_test!(
        game_state_results_load_state_boundary,
        old_results_load_state,
        new_results_load_state,
        0x0023_6ee8
    );
    load_state_test!(
        game_state_finish_cinematic_load_state_boundary,
        old_finish_cinematic_load_state,
        new_finish_cinematic_load_state,
        0x0023_6fc8
    );

    // --- InputSync_AddRemotePad. --------------------------------------------------------------
    // Branches reached: latency -1 and 0 (sample loop skipped), 1, 2 and 3 (one to three samples
    // written at `0x64` stride with `NumButtons = 0x18`); synced-pad count 0..3 (record offsets
    // `0x14 + 0x18*n`); both allocator calls with their tags/sizes; whole-64 sample/target/object
    // pointers stored low-word and forwarded whole; the input-map argument forwarded whole; and
    // an unwind out of each call position 0..5. Not reached: event delivery at the loop back edge.

    #[test]
    fn input_sync_add_remote_pad_boundary() {
        fakes::boundary(new_input_sync_add_remote_pad, 42, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_7280);
            seed_returns(c, &mut r, seed);
            let latency: i32 = [-1, 0, 1, 2, 3][(seed % 5) as usize];
            let count = (seed / 5) % 4;
            fill(c, &mut r, INPUTSYNC, 0x80 / 4);
            put32(c, INPUTSYNC + SYNC_SEND_LIMIT, r.next_u32());
            put32(c, INPUTSYNC + SYNC_LATENCY, latency as u32);
            put32(c, INPUTSYNC + SYNC_NUMSYNCEDPADS, count);
            put32(
                c,
                CFG + CFG_UNWIND_AT,
                if seed % 7 == 0 {
                    (seed / 7) % 8
                } else {
                    u32::MAX
                },
            );
            c.g[A0][0] = high_word(&mut r, seed) | INPUTSYNC as u64;
            c.g[A1][0] = high_word(&mut r, seed.wrapping_add(5)) | (F + 0x6500) as u64;
        });
    }
}
