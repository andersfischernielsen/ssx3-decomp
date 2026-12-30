//! `gamestate_5` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-gamestate-5`): the event warp/select/switch-load states and the
//! `InputSync` teardown.
//!
//! The game-state objects, the app / game-module / world pointers and the script engine stay in
//! guest RAM at their real layouts and are reached through the named offsets below. Calls into
//! code that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes (same-unit calls included), so the call logs match the generated bodies'. Whole incoming
//! lanes (`self`, `mode`, flags) and whole callee results (script play status / entry type,
//! interface pointers) are preserved through their 64-bit comparisons and forwarded arguments.
//! The pause-mask stack (`0x5366e8` ids, `0x4428f0` masks) is read and written at its original
//! order.
//!
//! Floats: only `GameStateWarpToEvent_Enter` passes floats. Its `cTransitionMan_Start` call takes
//! three floats: the old body sets `f12 = 0.0f` (`mtc1 zero`), `f13 = f12`, and `f14 = 1.0f`
//! (through the saved `f20`); the typed body writes those exact IEEE-754 bit patterns to
//! `c.f[12..14]` before the call and does not touch the incoming `f20`. No arithmetic is done.
//!
//! Lent guest memory (`scratch::lend`): `InputSync_SendSample` lends the `0x20`-byte packed-sample
//! buffer written by the installed native `InputSync_PackSample`, read by
//! `InputSync_UnpackSample` and handed to `cGameComm_SendPacket`; `GameStateEventSwitchLoad_Update`
//! lends the start-position vector to the rider/streamer calls, and the position and clearance
//! distance (`+0`, `+0x10`) to the clearance call, reading the distance back for the compare.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), stale argument registers for callees that ignore them, the old unaligned
//! stack-quad copy of the transition-effect colour (written directly as its four `1.0f` words at
//! `obj+4..obj+0x13` after the ctor), and incidental `v0` leftovers on void paths. Kernel
//! services: none; `EA_MemFree`/`__builtin_delete` are ordinary guest calls by address.

use crate::abi::ret;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameCamera, GameModule, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::section_cache::{set_view_in_use, streamer};
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::view_man::view_camera;
use ssx3_game_base::world::world_cache;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WSCRIPT_MAN_DEACTIVATE_ALL: u32 = 0x0030_b7f8;
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BELIBRARY_SET_PHASE: u32 = 0x0014_de68;
const GAME_MODE_MAN_START_MODE: u32 = 0x0023_8160;
const GAME_MODULE_RESET_RACE: u32 = 0x0023_0180;
const GAME_MODULE_GET_TRANSITION_MAN: u32 = 0x0023_0698;
const GAME_MODULE_REQUEST_STATE: u32 = 0x0023_1250;
const GAME_STATE_GOTO_NEXT: u32 = 0x0023_3aa0;
const RIDER_PLACE_AT_MARKER: u32 = 0x0011_de60;
const RIDER_RESET_MOTION: u32 = 0x0011_df18;
const RIDER_RESET: u32 = 0x0011_d390;
const TRANSITION_EFFECT_ALLOC_DATA: u32 = 0x002e_4ce8;
const TRANSITION_EFFECT_CTOR: u32 = 0x002e_4d70;
const C_TRANSITION_MAN_START: u32 = 0x002e_4370;
const AI_SET_RACE_STATE: u32 = 0x0011_3b10;
const BE_GET_TRACK_INFO: u32 = 0x0014_4bc0;
const SCRIPT_ENGINE_LIST_ADD_CHOICE: u32 = 0x0027_8e50;
const SCRIPT_ENGINE_LIST_PREPARE: u32 = 0x0027_8f38;
const SCRIPT_ENGINE_LIST_START: u32 = 0x0027_8f68;
const SCRIPT_ENGINE_SET_SKIP_DELAY: u32 = 0x0027_8de8;
const SCRIPT_ENGINE_QUEUE_FINISH_SCRIPTS: u32 = 0x0027_a860;
const SCRIPT_ENGINE_LIST_GET_PLAY_STATUS: u32 = 0x0027_9220;
const SCRIPT_ENGINE_LIST_GET_ENTRY_TYPE: u32 = 0x0027_9148;
const GAME_UI_OPEN_SCREEN: u32 = 0x0020_ab50;
const SECTION_MAN_REQUEST_EVENT: u32 = 0x0022_cea8;
const LOAD_INDICATOR_SET_BUSY: u32 = 0x001f_36c0;
const REPLAY_RESET: u32 = 0x0026_f228;
const BENEW_PLAYER_INT_SET_FIRST_TIME_WC_FLAG: u32 = 0x0014_5cb0;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const INPUT_SYNC_PACK_SAMPLE: u32 = 0x0023_7b28;
const INPUT_SYNC_UNPACK_SAMPLE: u32 = 0x0023_7be8;
const GAME_COMM_SEND_PACKET: u32 = 0x0025_7e98;
const SECTION_MAN_IS_LOADED: u32 = 0x0022_d278;
const SECTION_MAN_ACTIVATE: u32 = 0x0022_d088;
const RIDER_GET_EVENT_SWITCH_START_POS: u32 = 0x0012_3f38;
const STREAMER_SET_VIEW: u32 = 0x003a_9658;
const STREAMER_CLEARANCE: u32 = 0x003a_9770;
const SCRIPT_ENGINE_IS_ACTIVE: u32 = 0x0027_9298;
const SCRIPT_ENGINE_END_TRANSPORT: u32 = 0x0027_a9f0;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `SSXApp*` pointer global (`gp - 0x848`, 0x4a28a8).
const GP_APP: u32 = 0x848;
/// `GameModule*` pointer global (`gp - 0x488`, 0x4a2c68).
const GP_GAME_MODULE: u32 = 0x488;
/// Script-engine pointer global (`gp - 0x84c`, 0x4a28a4).
const GP_SCRIPT_ENGINE: u32 = 0x84c;
/// `WScriptMan*` argument global (`gp + 0xce8`, 0x4a3dd8).
const GP_WSCRIPT_MAN: u32 = 0xce8;
/// Default event location word (`gp - 0x1f34`, 0x4a11bc).
const GP_DEFAULT_LOCATION: u32 = 0x1f34;
/// Event-select result word (`gp - 0xb5c`, 0x4a2594).
const GP_EVENT_SELECT_RESULT: u32 = 0xb5c;
/// Pause-stack depth (`gp - 0x69c`, 0x4a2a54).
const GP_PAUSE_DEPTH: u32 = 0x69c;
/// Pause-stack top mask (`gp - 0x6a0`, 0x4a2a50).
const GP_PAUSE_MASK: u32 = 0x6a0;

/// `gp - 0x204`: the `cGameComm*` singleton.
const GP_GAME_COMM: u32 = 0x204;
/// `gp - 0x5168` / `gp - 0x5164`: the streamer view distance (45000.0f) and clearance limit
/// (20000.0f).
const GP_STREAM_VIEW_DISTANCE: u32 = 0x5168;
const GP_STREAM_CLEARANCE_LIMIT: u32 = 0x5164;
/// `cGameComm` fields: packet count `+0`, error flag `+4`, connected flag `+0x40`.
const COMM_COUNT: u32 = 0x00;
const COMM_ERROR: u32 = 0x04;
const COMM_CONNECTED: u32 = 0x40;
/// `GameViewMan::PlayerCamera[0]` (the code reads it through `view_camera`).
#[cfg(test)]
const VIEWS_CAMERA0: u32 = 0x4;
/// `SectionMan+0x1bc` = location, `+0x1c8` = wait-transport flag.
const SECTION_LOCATION: u32 = 0x1bc;
const SECTION_WAIT_TRANSPORT: u32 = 0x1c8;
/// `TransitionMan` busy slot (`vt+0x40`/`vt+0x44`), vtable pointer `+0x1c`, playing flag `+0x44`.
const TRANSITION_BUSY_SLOT: u32 = 0x40;

/// `SSXApp+0x84` = `GameModule*`, and `+0xc0` = `GameModeMan*`.
const APP_GAME_MODULE: u32 = 0x84;
const APP_GAME_MODE_MAN: u32 = 0xc0;

/// `GameModule` fields: `+0x0c` race manager (AI), `+0x28` Replay, `+0x78` SectionMan, `+0x94`
/// LoadIndicator (the transition managers at `+0x5c` are read by the test fake of
/// `GameModule_GetTransitionMan`).
#[cfg(test)]
const GAME_MODULE_AI: u32 = 0x0c;
#[cfg(test)]
const GAME_MODULE_REPLAY: u32 = 0x28;
#[cfg(test)]
const GAME_MODULE_SECTION_MAN: u32 = 0x78;
#[cfg(test)]
const GAME_MODULE_LOAD_INDICATOR: u32 = 0x94;

/// `AI+0x40` = players[0]; `Player+0x18` = rider (the ground-motion part's virtual-base pointer,
/// read through `vbase`).
#[cfg(test)]
const AI_PLAYERS: u32 = 0x40;
const PLAYER_RIDER: u32 = 0x18;

/// The embedded `GameState` object fields (the state id/arg at `+0`/`+4` are not touched by
/// this unit).
const GS_DONE: u32 = 0x08;
const GS_STATE: u32 = 0x10;
const GS_MODE: u32 = 0x14;
const GS_LOCATION: u32 = 0x18;
const GS_LOCAL_1C: u32 = 0x1c;

/// Pause-stack arrays: ids at `0x5366e8`, masks at `0x4428f0`; push writes id 2.
const PAUSE_IDS: u32 = 0x0053_66e8;
const PAUSE_MASKS: u32 = 0x0044_28f0;
const PAUSE_PUSH_ID: u32 = 2;

/// Event-select globals: byte event type and event-type transition flag.
const EVENT_TYPE_BYTE: u32 = 0x0053_5c10;
const EVENT_TYPE_FLAG: u32 = 0x0053_5c11;

/// Event-switch-load global block (`0x535bc8`): flag byte `+0x49`, entry count `+0x30`.
const SWITCH_GLOBAL: u32 = 0x0053_5bc8;
const SWITCH_FLAG_49: u32 = 0x49;
const SWITCH_COUNT: u32 = 0x30;

/// `SectionMan+0x1c8` event-switch fade pending.
const SECTION_FLAG_FADE: u32 = 0x1c8;

/// `BEInterface+0x10` event location / event flag slot.
const INTERFACE_FIELD_10: u32 = 0x10;

/// The `TransitionEffect` vtable stored after its ctor (`D_004880C0`); its colour record
/// `{r,g,b,a}` at `+4..+0x13` is fixed white `1.0f` each.
const TRANSITION_EFFECT_VTABLE: u32 = 0x0048_80c0;
const TRANSITION_EFFECT_COLOUR: u32 = 0x04;
const ONE_F32_BITS: u32 = 0x3f80_0000;

/// The event-switch-loop and InputSync-loop back-edge return addresses.
const LOOP_EVENT_SWITCH: u32 = 0x0023_6920;
const LOOP_INPUT_SYNC_DTOR: u32 = 0x0023_70d8;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// Push pause entry `2` with mask `masks[2]`: mask store, id store, depth store (the old order).
fn push_pause(c: &mut Cpu, gp: u32) {
    let depth = c.lw(gp.wrapping_sub(GP_PAUSE_DEPTH));
    let mask = c.lw(PAUSE_MASKS.wrapping_add(PAUSE_PUSH_ID * 4));
    let new_depth = sx((depth as u32).wrapping_add(1));
    let slot = PAUSE_IDS.wrapping_add((new_depth as u32).wrapping_shl(2));
    c.sw(gp.wrapping_sub(GP_PAUSE_MASK), mask);
    c.sw(slot, PAUSE_PUSH_ID as u64);
    c.sw(gp.wrapping_sub(GP_PAUSE_DEPTH), new_depth);
}

/// Pop one pause entry: decrement and store depth, reload its id, resolve its mask, store it.
fn pop_pause(c: &mut Cpu, gp: u32) {
    let depth = c.lw(gp.wrapping_sub(GP_PAUSE_DEPTH));
    let new_depth = sx((depth as u32).wrapping_sub(1));
    c.sw(gp.wrapping_sub(GP_PAUSE_DEPTH), new_depth);
    let id = c.lw(PAUSE_IDS.wrapping_add((new_depth as u32).wrapping_shl(2)));
    let mask = c.lw(PAUSE_MASKS.wrapping_add((id as u32).wrapping_shl(2)));
    c.sw(gp.wrapping_sub(GP_PAUSE_MASK), mask);
}

// --- GameStateWarpToEvent_Enter (0x00236058). --------------------------------------------------

/// `void GameStateWarpToEvent_Enter(GameState* self)` (0x00236058): deactivate world scripts,
/// start game mode 0xc, reset the race and place/reset the first player's rider at the event
/// marker from BE interface 0xa, then start a one-second white `TransitionEffect` on transition
/// manager 0. The incoming `self` is not used by the body.
pub fn oc681_game_state_warp_to_event_enter(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let app = c.lw(gp.wrapping_sub(GP_APP)) as u32;
    let gm_man = c.lw(app.wrapping_add(APP_GAME_MODE_MAN));
    let script_man = c.lw(gp.wrapping_add(GP_WSCRIPT_MAN));
    let _ = call_full(
        c,
        WSCRIPT_MAN_DEACTIVATE_ALL,
        [script_man, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(c, GAME_MODE_MAN_START_MODE, [gm_man, 0xc, 0, 0, 0, 0, 0, 0])?;
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let iface = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0xa, 0, 0, 0, 0, 0, 0])?;
    let app = c.lw(gp.wrapping_sub(GP_APP)) as u32;
    let game = c.lw(app.wrapping_add(APP_GAME_MODULE));
    let _ = call_full(c, GAME_MODULE_RESET_RACE, [game, 0, 0, 0, 0, 0, 0, 0])?;

    let app = c.lw(gp.wrapping_sub(GP_APP)) as u32;
    let iface_lo = iface as u32;
    let marker = c.lw(iface_lo.wrapping_add(INTERFACE_FIELD_10));
    let game = c.lw(app.wrapping_add(APP_GAME_MODULE));
    let ai = sx(c.read_object::<GameModule, _>(game as u32, |g| g.ai));
    let player = sx(c.read_object::<Ai, _>(ai as u32, |a| a.players[0]));
    let rider = sx(vbase(c, (player as u32).wrapping_add(PLAYER_RIDER)));
    let _ = call_full(c, RIDER_PLACE_AT_MARKER, [rider, marker, 2, 0, 0, 0, 0, 0])?;

    let app = c.lw(gp.wrapping_sub(GP_APP)) as u32;
    let game = c.lw(app.wrapping_add(APP_GAME_MODULE));
    let ai = sx(c.read_object::<GameModule, _>(game as u32, |g| g.ai));
    let player = sx(c.read_object::<Ai, _>(ai as u32, |a| a.players[0]));
    let rider = sx(vbase(c, (player as u32).wrapping_add(PLAYER_RIDER)));
    let _ = call_full(c, RIDER_RESET_MOTION, [rider, 1, 0, 0, 0, 0, 0, 0])?;

    let app = c.lw(gp.wrapping_sub(GP_APP)) as u32;
    let game = c.lw(app.wrapping_add(APP_GAME_MODULE));
    let transition = call_full(
        c,
        GAME_MODULE_GET_TRANSITION_MAN,
        [game, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let obj = call_full(c, TRANSITION_EFFECT_ALLOC_DATA, [0x14, 0, 0, 0, 0, 0, 0, 0])?;
    let obj_lo = obj as u32;
    let _ = call_full(c, TRANSITION_EFFECT_CTOR, [obj, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(obj_lo, TRANSITION_EFFECT_VTABLE as u64);
    for i in 0..4u32 {
        c.sw(
            obj_lo.wrapping_add(TRANSITION_EFFECT_COLOUR + i * 4),
            ONE_F32_BITS as u64,
        );
    }
    c.f[12] = 0.0f32.to_bits();
    c.f[13] = 0.0f32.to_bits();
    c.f[14] = 1.0f32.to_bits();
    let _ = call_full(
        c,
        C_TRANSITION_MAN_START,
        [transition, 1, 0, obj, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- GameStateEventSelect_Enter (0x00236250). -------------------------------------------------

/// `void GameStateEventSelect_Enter(GameStateEventSelect* self, int mode)` (0x00236250): fail
/// the active mission's riders, set AI state 3, clear the first rider's boost meter, initialise
/// the select-state fields (`+0x18` location = 0x17, `+0x10` state = 0, `+0x14` mode, `+0x08`
/// done = 0, `+0x1c` = 0), with mode 1 marked done and taking its location from the default
/// location global; reset the race when the location equals the current track; then queue the
/// event-select script list for mode 0 (choices 0x16/0x17), mode 1..3 (choice 0xb unless mode 1,
/// prepare, rider reset, start with mode == 2) and return for other modes.
pub fn game_state_event_select_enter(c: &mut Cpu, self_full: u64, mode_full: u64) -> R<()> {
    let self_lo = self_full as u32;
    let gp = c.g[GP][0] as u32;
    let script_man = c.lw(gp.wrapping_add(GP_WSCRIPT_MAN));
    let _ = call_full(
        c,
        WSCRIPT_MAN_DEACTIVATE_ALL,
        [script_man, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let iface0 = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;

    let game = c.lw(gp.wrapping_sub(GP_GAME_MODULE));
    let ai = sx(c.read_object::<GameModule, _>(game as u32, |g| g.ai));
    let _ = call_full(c, AI_SET_RACE_STATE, [ai, 3, 0, 0, 0, 0, 0, 0])?;

    let game = c.lw(gp.wrapping_sub(GP_GAME_MODULE));
    let ai = sx(c.read_object::<GameModule, _>(game as u32, |g| g.ai));
    let player = sx(c.read_object::<Ai, _>(ai as u32, |a| a.players[0]));
    let rider = sx(vbase(c, (player as u32).wrapping_add(PLAYER_RIDER)));
    with_rider(c, rider as u32, |x| x.boost_power_bar = 0.0);

    c.sw(self_lo.wrapping_add(GS_LOCATION), 0x17);
    c.sw(self_lo.wrapping_add(GS_STATE), 0);
    c.sw(self_lo.wrapping_add(GS_MODE), mode_full);
    c.sw(self_lo.wrapping_add(GS_DONE), 0);
    let mode_is_one = mode_full == 1;
    c.sw(self_lo.wrapping_add(GS_LOCAL_1C), 0);
    if mode_is_one {
        c.sw(self_lo.wrapping_add(GS_DONE), mode_full);
        let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
        let _ = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
        let location = c.lw(gp.wrapping_sub(GP_DEFAULT_LOCATION));
        c.sw(self_lo.wrapping_add(GS_LOCATION), location);
    }

    let track_info = call_full(c, BE_GET_TRACK_INFO, [iface0, 0, 0, 0, 0, 0, 0, 0])?;
    let track = c.lw(track_info as u32);
    let location = c.lw(self_lo.wrapping_add(GS_LOCATION));
    if location == track {
        let app = c.lw(gp.wrapping_sub(GP_APP));
        let game = c.lw((app as u32).wrapping_add(APP_GAME_MODULE));
        let _ = call_full(c, GAME_MODULE_RESET_RACE, [game, 0, 0, 0, 0, 0, 0, 0])?;
    }

    let mode = c.lw(self_lo.wrapping_add(GS_MODE));
    if mode == 0 {
        let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        let _ = call_full(
            c,
            SCRIPT_ENGINE_LIST_ADD_CHOICE,
            [engine, 1, 0x16, 3, 0, u64::MAX, u64::MAX, u64::MAX],
        )?;
        let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        let _ = call_full(
            c,
            SCRIPT_ENGINE_LIST_ADD_CHOICE,
            [engine, 1, 0x17, 1, 0, u64::MAX, u64::MAX, u64::MAX],
        )?;
        let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        let _ = call_full(c, SCRIPT_ENGINE_LIST_PREPARE, [engine, 1, 0, 0, 0, 0, 0, 0])?;
        let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        let _ = call_full(c, SCRIPT_ENGINE_LIST_START, [engine, 1, 1, 0, 0, 0, 0, 0])?;
        return Ok(());
    }

    let mode_signed = mode as i64;
    if !(0..4).contains(&mode_signed) {
        return Ok(());
    }
    if mode != 1 {
        let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        let _ = call_full(
            c,
            SCRIPT_ENGINE_LIST_ADD_CHOICE,
            [engine, 1, 0xb, 3, 0, u64::MAX, u64::MAX, u64::MAX],
        )?;
    }
    let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
    let _ = call_full(c, SCRIPT_ENGINE_LIST_PREPARE, [engine, 1, 0, 0, 0, 0, 0, 0])?;
    let app = c.lw(gp.wrapping_sub(GP_APP));
    let game = c.lw((app as u32).wrapping_add(APP_GAME_MODULE));
    let ai = sx(c.read_object::<GameModule, _>(game as u32, |g| g.ai));
    let player = sx(c.read_object::<Ai, _>(ai as u32, |a| a.players[0]));
    let rider = sx(vbase(c, (player as u32).wrapping_add(PLAYER_RIDER)));
    let _ = call_full(c, RIDER_RESET, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let mode = c.lw(self_lo.wrapping_add(GS_MODE));
    let a2 = ((mode ^ 2) < 1) as u64;
    let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
    let _ = call_full(c, SCRIPT_ENGINE_LIST_START, [engine, 1, a2, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameStateEventSelect_Update (0x00236418). ------------------------------------------------

/// `void GameStateEventSelect_Update(GameStateEventSelect* self)` (0x00236418): state 0 waits
/// for the select script play status (4/5/0), opens screen 0x1f for mode 0 or checks the track
/// and opens 0x21 for mode 2, pushes pause mask 2 and moves to state 1; state 1 waits for the
/// done flag, sets skip delay 0x1e, pops the pause mask unless mode 1, moves to state 2 for
/// mode 0, and otherwise checks the selected track against the location (same non-special
/// location -> state 3, mark interface 0xa+0x10, request state 15; else clear done when the
/// event-type flag byte is 0 and queue finish scripts, then state 2); state 2 waits for entry
/// type 0xe/0x14 (start event switch / RequestEvent on first entry or arm the busy flag on a
/// second frame) or marks the load indicator busy for 0xd/0x13, and calls GotoNext when mode is 0.
pub fn game_state_event_select_update(c: &mut Cpu, self_full: u64) -> R<()> {
    let self_lo = self_full as u32;
    let gp = c.g[GP][0] as u32;
    let state = c.lw(self_lo.wrapping_add(GS_STATE)) as i64;

    if state == 1 {
        let done = c.lw(self_lo.wrapping_add(GS_DONE));
        if done == 0 {
            return Ok(());
        }
        let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        let _ = call_full(
            c,
            SCRIPT_ENGINE_SET_SKIP_DELAY,
            [engine, 0x1e, 0, 0, 0, 0, 0, 0],
        )?;
        let mode = c.lw(self_lo.wrapping_add(GS_MODE));
        if mode != 1 {
            pop_pause(c, gp);
        }
        let mode = c.lw(self_lo.wrapping_add(GS_MODE));
        if mode == 0 {
            c.sw(self_lo.wrapping_add(GS_STATE), 2);
            return Ok(());
        }
        let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
        let iface0 = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
        let track_info = call_full(c, BE_GET_TRACK_INFO, [iface0, 0, 0, 0, 0, 0, 0, 0])?;
        let track = c.lw(track_info as u32);
        let location = c.lw(self_lo.wrapping_add(GS_LOCATION));
        let track_in = (track as u32).wrapping_sub(0xe) < 3;
        let location_in = (location as u32).wrapping_sub(0xe) < 3;
        if location == track && !location_in {
            c.sw(self_lo.wrapping_add(GS_STATE), 3);
            let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
            let iface10 = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0xa, 0, 0, 0, 0, 0, 0])?;
            c.sw((iface10 as u32).wrapping_add(INTERFACE_FIELD_10), 1);
            let app = c.lw(gp.wrapping_sub(GP_APP));
            let game = c.lw((app as u32).wrapping_add(APP_GAME_MODULE));
            let _ = call_full(c, GAME_MODULE_REQUEST_STATE, [game, 0xf, 0, 0, 0, 0, 0, 0])?;
            return Ok(());
        }
        if location_in && c.lb(EVENT_TYPE_FLAG) == 0 {
            c.sw(self_lo.wrapping_add(GS_DONE), 0);
        }
        let a1 = (!location_in && !track_in) as u64;
        let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        let _ = call_full(
            c,
            SCRIPT_ENGINE_QUEUE_FINISH_SCRIPTS,
            [engine, a1, 1, 0, 0, 0, 0, 0],
        )?;
        c.sw(self_lo.wrapping_add(GS_STATE), 2);
        return Ok(());
    }

    if state >= 2 {
        if state != 2 {
            return Ok(());
        }
        let mode = c.lw(self_lo.wrapping_add(GS_MODE));
        if mode == 0 {
            let _ = call_full(c, GAME_STATE_GOTO_NEXT, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
            c.sw(self_lo.wrapping_add(GS_STATE), 3);
            return Ok(());
        }
        let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        let entry = call_full(
            c,
            SCRIPT_ENGINE_LIST_GET_ENTRY_TYPE,
            [engine, 1, 0, 0, 0, 0, 0, 0],
        )?;
        if entry == 0xe || entry == 0x14 {
            let done = c.lw(self_lo.wrapping_add(GS_DONE));
            if done != 0 {
                c.sw(self_lo.wrapping_add(GS_LOCAL_1C), 0);
                let app = c.lw(gp.wrapping_sub(GP_APP));
                let game = c.lw((app as u32).wrapping_add(APP_GAME_MODULE));
                let section = sx(c.read_object::<GameModule, _>(game as u32, |g| g.section_man));
                c.sw((section as u32).wrapping_add(SECTION_FLAG_FADE), 1);
                let game = c.lw((app as u32).wrapping_add(APP_GAME_MODULE));
                let section = sx(c.read_object::<GameModule, _>(game as u32, |g| g.section_man));
                let location = c.lw(self_lo.wrapping_add(GS_LOCATION));
                let _ = call_full(
                    c,
                    SECTION_MAN_REQUEST_EVENT,
                    [section, location, 7, 0, 0, 0, 0, 0],
                )?;
                c.sw(self_lo.wrapping_add(GS_STATE), 3);
                return Ok(());
            }
            let busy = c.lw(self_lo.wrapping_add(GS_LOCAL_1C));
            if busy != 0 {
                return Ok(());
            }
            c.sw(self_lo.wrapping_add(GS_DONE), 1);
            c.sw(self_lo.wrapping_add(GS_LOCAL_1C), 1);
            return Ok(());
        }
        if entry == 0xd || entry == 0x13 {
            let app = c.lw(gp.wrapping_sub(GP_APP));
            let game = c.lw((app as u32).wrapping_add(APP_GAME_MODULE));
            let indicator = sx(c.read_object::<GameModule, _>(game as u32, |g| g.load_indicator));
            let _ = call_full(c, LOAD_INDICATOR_SET_BUSY, [indicator, 0, 0, 0, 0, 0, 0, 0])?;
        }
        return Ok(());
    }

    if state != 0 {
        return Ok(());
    }

    let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
    let play = call_full(
        c,
        SCRIPT_ENGINE_LIST_GET_PLAY_STATUS,
        [engine, 1, 0, 0, 0, 0, 0, 0],
    )?;
    let ok = (play as u32).wrapping_sub(4) < 2;
    if !ok && play != 0 {
        return Ok(());
    }
    let mode = c.lw(self_lo.wrapping_add(GS_MODE));
    if mode == 0 {
        let _ = call_full(c, GAME_UI_OPEN_SCREEN, [0x1f, 0, 0, 0, 0, 0, 0, 0])?;
        push_pause(c, gp);
        c.sw(self_lo.wrapping_add(GS_DONE), 0);
        c.sw(self_lo.wrapping_add(GS_STATE), 1);
        return Ok(());
    }
    if mode != 2 {
        c.sw(self_lo.wrapping_add(GS_STATE), 1);
        return Ok(());
    }
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let iface0 = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let track_info = call_full(c, BE_GET_TRACK_INFO, [iface0, 0, 0, 0, 0, 0, 0, 0])?;
    let track = c.lw(track_info as u32) as i64;
    let result: u64 = if track < 17 {
        4
    } else if c.lb(EVENT_TYPE_BYTE) ^ 4 == 0 {
        3
    } else {
        4
    };
    c.sw(gp.wrapping_sub(GP_EVENT_SELECT_RESULT), result);
    let _ = call_full(c, GAME_UI_OPEN_SCREEN, [0x21, 0, 0, 0, 0, 0, 0, 0])?;
    push_pause(c, gp);
    c.sw(self_lo.wrapping_add(GS_DONE), 0);
    c.sw(self_lo.wrapping_add(GS_STATE), 1);
    Ok(())
}

// --- InputSync_dtor (0x002370a0). --------------------------------------------------------------

/// `void InputSync_dtor(InputSync* self, int flags)` (0x002370a0): for each of `self->count`
/// channels (`self+0x10`, channel records `0x18` bytes at `self+0x14`), free the sample ring
/// (`chan+0` through `EA_MemFree`) when non-null, delete the synced pad (`chan+0x10`) and the
/// input binding (`chan+0x14`), then delete `self` itself when `flags & 1`.
pub fn input_sync_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let self_lo = self_full as u32;
    let count = c.lw(self_lo.wrapping_add(0x10)) as i64;
    if count > 0 {
        let mut chan = self_lo.wrapping_add(0x14);
        let mut i: i64 = 0;
        let mut samples = c.lw(chan);
        loop {
            if samples == 0 {
                let synced = c.lw(chan.wrapping_add(0x10));
                let _ = call_full(c, BUILTIN_DELETE, [synced, 0, 0, 0, 0, 0, 0, 0])?;
            } else {
                let _ = call_full(c, EA_MEM_FREE, [samples, 0, 0, 0, 0, 0, 0, 0])?;
                let synced = c.lw(chan.wrapping_add(0x10));
                let _ = call_full(c, BUILTIN_DELETE, [synced, 0, 0, 0, 0, 0, 0, 0])?;
            }
            i += 1;
            let binding = c.lw(chan.wrapping_add(0x14));
            chan = chan.wrapping_add(0x18);
            let _ = call_full(c, BUILTIN_DELETE, [binding, 0, 0, 0, 0, 0, 0, 0])?;
            let n = c.lw(self_lo.wrapping_add(0x10)) as i64;
            if i < n {
                samples = c.lw(chan);
                if event_due(c) {
                    deliver_event_here(c, LOOP_INPUT_SYNC_DTOR);
                }
                continue;
            }
            break;
        }
    }
    if flags_full & 1 != 0 {
        let _ = call_full(c, BUILTIN_DELETE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- GameStateEventSwitchLoad_Enter (0x002368a0). ----------------------------------------------

/// `void GameStateEventSwitchLoad_Enter(GameStateEventSwitchLoad* self)` (0x002368a0): set BE
/// phase 0, reset the replay, call `BELibrary_GetInterface(BELibrary_GetInstance(), 0)`, and
/// unless the switch global's flag byte `+0x49` is set, call
/// `BENewPlayerInt_SetFirstTimeWCFlag(iface1, i, 0)` for `i` in `0..count` (`iface1` from
/// interface id 1); clear `self+0x10`.
pub fn game_state_event_switch_load_enter(c: &mut Cpu, self_full: u64) -> R<()> {
    let self_lo = self_full as u32;
    let gp = c.g[GP][0] as u32;
    let _ = call_full(c, BELIBRARY_SET_PHASE, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let game = c.lw(gp.wrapping_sub(GP_GAME_MODULE));
    let replay = sx(c.read_object::<GameModule, _>(game as u32, |g| g.replay));
    let _ = call_full(c, REPLAY_RESET, [replay, 0, 0, 0, 0, 0, 0, 0])?;
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;

    let flag = c.lb(SWITCH_GLOBAL.wrapping_add(SWITCH_FLAG_49));
    if flag == 0 {
        let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
        let iface1 = call_full(c, BELIBRARY_GET_INTERFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
        let count = c.lw(SWITCH_GLOBAL.wrapping_add(SWITCH_COUNT)) as i64;
        if count > 0 {
            let mut i: u64 = 0;
            loop {
                let a1 = i;
                i = sx((i as u32).wrapping_add(1));
                let _ = call_full(
                    c,
                    BENEW_PLAYER_INT_SET_FIRST_TIME_WC_FLAG,
                    [iface1, a1, 0, 0, 0, 0, 0, 0],
                )?;
                let n = c.lw(SWITCH_GLOBAL.wrapping_add(SWITCH_COUNT)) as i64;
                if (i as i64) < n {
                    if event_due(c) {
                        deliver_event_here(c, LOOP_EVENT_SWITCH);
                    }
                    continue;
                }
                break;
            }
        }
    }
    c.sw(self_lo.wrapping_add(GS_STATE), 0);
    Ok(())
}

// --- InputSync_SendSample (0x00237a98). --------------------------------------------------------

/// `void InputSync_SendSample(InputSync* self, Sample* src)` (0x237a98, `cInputSync::sendClientInput`):
/// pack the sample into a 0x20-byte scratch buffer, unpack it back into `self` (the local copy)
/// and send the packet through `cGameComm` when it is connected, error-free and has a nonzero
/// count (`sltu 0 < count`: a negative count sends too).
pub fn input_sync_send_sample(c: &mut Cpu, self_full: u64, src_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    // The packed sample goes to the three callees by address.
    lend(c, 0x20, |c, buf| -> R<()> {
        let len = call_full(
            c,
            INPUT_SYNC_PACK_SAMPLE,
            [self_full, src_full, sx(buf), 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            INPUT_SYNC_UNPACK_SAMPLE,
            [self_full, src_full, sx(buf), 0, 0, 0, 0, 0],
        )?;
        let comm = c.lw(gp.wrapping_sub(GP_GAME_COMM));
        let comm_lo = comm as u32;
        let ready = c.lw(comm_lo.wrapping_add(COMM_CONNECTED)) != 0
            && c.lw(comm_lo.wrapping_add(COMM_ERROR)) == 0
            && c.lw(comm_lo.wrapping_add(COMM_COUNT)) != 0;
        let comm = c.lw(gp.wrapping_sub(GP_GAME_COMM));
        if ready {
            call_full(
                c,
                GAME_COMM_SEND_PACKET,
                [comm, 0, sx(buf), len, 0, 0, 0, 0],
            )?;
        }
        Ok(())
    })
}

// --- GameStateEventSwitchLoad_Update (0x00236960). ---------------------------------------------

/// `void GameStateEventSwitchLoad_Update(GameState* self)` (0x236960, `cGFSectionLoadState_update`):
/// while the section manager waits for the transport (`+0x1c8`) it steps `self->state` (`+0x10`):
/// state 0 waits for the section to be loaded, then puts the world-view stream focus (slot
/// `idx`, the one the player camera does not use) at the NIS end position (view distance
/// 45000) and moves to state 1; state 1 waits until the focus is closer than 20000 and the
/// transition manager, the NIS transition and the script engine are idle, then ends the
/// transport sequence, activates the section (7) and moves to state 2.
pub fn game_state_event_switch_load_update(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let gp = c.g[GP][0] as u32;
    let app = c.lw(gp.wrapping_sub(GP_APP));
    let game = c.lw((app as u32).wrapping_add(APP_GAME_MODULE)) as u32;
    let section_man = c.read_object::<GameModule, _>(game, |g| g.section_man);
    if c.lw(section_man.wrapping_add(SECTION_WAIT_TRANSPORT)) == 0 {
        return Ok(());
    }
    let state = c.lw(this.wrapping_add(GS_STATE));
    let (views, world) = c.read_object::<GameModule, _>(game, |g| (g.view_man, g.world));
    let cam0 = view_camera(c, views, 0);
    let focus = c.read_object::<GameCamera, _>(cam0, |g| g.stream_focus_id);
    let idx = (sx(focus as u32) < 1) as u64;
    if state == 1 {
        // The streamer reads the position (never filled here: stale stack words) and
        // fills the clearance distance, read back right after the call.
        let cache = world_cache(c, world);
        let (answered, dist) = lend(c, 0x20, |c, frame| -> R<(u64, u32)> {
            let answered = call_full(
                c,
                STREAMER_CLEARANCE,
                [
                    sx(streamer(cache)),
                    idx,
                    sx(frame),
                    sx(frame.wrapping_add(0x10)),
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            Ok((answered, c.bus.read32(frame.wrapping_add(0x10))))
        })?;
        // 0: the view is not in use and no distance was written (the game compares whatever its
        // stack holds), or the distance is not above 0. Keep waiting.
        if answered == 0 {
            return Ok(());
        }
        let limit = c.bus.read32(gp.wrapping_sub(GP_STREAM_CLEARANCE_LIMIT));
        if FpuF32(dist).lt(FpuF32(limit)) {
            return Ok(());
        }
        let app = c.lw(gp.wrapping_sub(GP_APP));
        let game = c.lw((app as u32).wrapping_add(APP_GAME_MODULE));
        let trans = call_full(
            c,
            GAME_MODULE_GET_TRANSITION_MAN,
            [game, 0, 0, 0, 0, 0, 0, 0],
        )? as u32;
        let vt = c.lw(trans.wrapping_add(0x1c)) as u32;
        let delta = c.lh(vt.wrapping_add(TRANSITION_BUSY_SLOT));
        let func = c.lw(vt.wrapping_add(TRANSITION_BUSY_SLOT + 4)) as u32;
        let object = trans.wrapping_add(0x10);
        let busy = call_full(
            c,
            func,
            [sx(object.wrapping_add(delta as u32)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        if busy != 0 {
            return Ok(());
        }
        if c.lw(trans.wrapping_add(0x44)) != 0 {
            return Ok(());
        }
        let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        let active = call_full(c, SCRIPT_ENGINE_IS_ACTIVE, [engine, 0, 0, 0, 0, 0, 0, 0])?;
        if active != 0 {
            return Ok(());
        }
        let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        call_full(
            c,
            SCRIPT_ENGINE_END_TRANSPORT,
            [engine, 0, 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(section_man.wrapping_add(SECTION_WAIT_TRANSPORT), 0);
        let location = c.lw(section_man.wrapping_add(SECTION_LOCATION));
        call_full(
            c,
            SECTION_MAN_ACTIVATE,
            [sx(section_man), location, 7, 0, 0, 0, 0, 0],
        )?;
        c.sw(this.wrapping_add(GS_STATE), 2);
        return Ok(());
    }
    if state != 0 {
        return Ok(());
    }
    // State 0: wait for the section to be loaded, then focus the NIS end position.
    let location = c.lw(section_man.wrapping_add(SECTION_LOCATION));
    let loaded = call_full(
        c,
        SECTION_MAN_IS_LOADED,
        [sx(section_man), location, 0, 0, 0, 0, 0, 0],
    )?;
    if loaded == 0 {
        return Ok(());
    }
    let app = c.lw(gp.wrapping_sub(GP_APP));
    let game = c.lw((app as u32).wrapping_add(APP_GAME_MODULE)) as u32;
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    let player = c.read_object::<Ai, _>(ai, |a| a.players[0]);
    let rider = sx(vbase(c, player.wrapping_add(PLAYER_RIDER)));
    // The rider fills the start position; the streamer reads it.
    lend(c, 0x10, |c, frame| {
        call_full(
            c,
            RIDER_GET_EVENT_SWITCH_START_POS,
            [sx(frame), rider, 0, 0, 0, 0, 0, 0],
        )?;
        let view_distance = c.bus.read32(gp.wrapping_sub(GP_STREAM_VIEW_DISTANCE));
        let cache = world_cache(c, world);
        set_view_in_use(c, cache, idx as u32, true);
        c.f[12] = view_distance;
        call_full(
            c,
            STREAMER_SET_VIEW,
            [sx(streamer(cache)), idx, sx(frame), 0, 0, 0, 0, 0],
        )
    })?;
    c.sw(this.wrapping_add(GS_STATE), 1);
    Ok(())
}

// --- Leaf exits (0x00236af0, 0x00237030). ------------------------------------------------------

/// `void GameStateEventSwitchLoad_Exit(GameStateEventSwitchLoad* self)` (0x00236af0): leaf
/// return.
pub fn game_state_event_switch_load_exit() {}

/// `void GameStateReplayPlayback_Update(GameStateReplayPlayback* self)` (0x00237030): leaf
/// return.
pub fn game_state_replay_playback_update() {}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_game_state_warp_to_event_enter(c: &mut Cpu) {
    adapt(c, e_game_state_warp_to_event_enter)
}

fn e_game_state_warp_to_event_enter(c: &mut Cpu, _: &Args) -> Done {
    oc681_game_state_warp_to_event_enter(c)?;
    Ok(Out::VOID)
}

fn a_game_state_event_select_enter(c: &mut Cpu) {
    adapt(c, e_game_state_event_select_enter)
}

fn e_game_state_event_select_enter(c: &mut Cpu, a: &Args) -> Done {
    game_state_event_select_enter(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_event_select_update(c: &mut Cpu) {
    adapt(c, e_game_state_event_select_update)
}

fn e_game_state_event_select_update(c: &mut Cpu, a: &Args) -> Done {
    game_state_event_select_update(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_input_sync_dtor(c: &mut Cpu) {
    adapt(c, e_input_sync_dtor)
}

fn e_input_sync_dtor(c: &mut Cpu, a: &Args) -> Done {
    input_sync_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_event_switch_load_enter(c: &mut Cpu) {
    adapt(c, e_game_state_event_switch_load_enter)
}

fn e_game_state_event_switch_load_enter(c: &mut Cpu, a: &Args) -> Done {
    game_state_event_switch_load_enter(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_input_sync_send_sample(c: &mut Cpu) {
    adapt(c, e_input_sync_send_sample)
}

fn e_input_sync_send_sample(c: &mut Cpu, a: &Args) -> Done {
    input_sync_send_sample(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_event_switch_load_update(c: &mut Cpu) {
    adapt(c, e_game_state_event_switch_load_update)
}

fn e_game_state_event_switch_load_update(c: &mut Cpu, a: &Args) -> Done {
    game_state_event_switch_load_update(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_game_state_event_switch_load_exit(c: &mut Cpu) {
    game_state_event_switch_load_exit();
    ret(c);
}

fn a_game_state_replay_playback_update(c: &mut Cpu) {
    game_state_replay_playback_update();
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// InputSync_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_input_sync_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002370a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_input_sync_dtor)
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
        let r = input_sync_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_6058,
        a_game_state_warp_to_event_enter,
        "GameStateWarpToEvent_Enter",
    ),
    (
        0x0023_6250,
        a_game_state_event_select_enter,
        "GameStateEventSelect_Enter",
    ),
    (
        0x0023_6418,
        a_game_state_event_select_update,
        "GameStateEventSelect_Update",
    ),
    (0x0023_70a0, a_input_sync_dtor, "InputSync_dtor"),
    (
        0x0023_68a0,
        a_game_state_event_switch_load_enter,
        "GameStateEventSwitchLoad_Enter",
    ),
    (
        0x0023_7a98,
        a_input_sync_send_sample,
        "InputSync_SendSample",
    ),
    (
        0x0023_6960,
        a_game_state_event_switch_load_update,
        "GameStateEventSwitchLoad_Update",
    ),
    (
        0x0023_6af0,
        a_game_state_event_switch_load_exit,
        "GameStateEventSwitchLoad_Exit",
    ),
    (
        0x0023_7030,
        a_game_state_replay_playback_update,
        "GameStateReplayPlayback_Update",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, maybe_stale};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::view_man::GameViewMan;
    use ssx3_game_base::world::World;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `gamestate_5`).
    const GATE: u32 = DATA + 0x3550;
    const MAGIC: u32 = 0x5e24_0026;

    /// Private fixture range: DATA + 0x104_0000 .. DATA + 0x108_0000.
    const F: u32 = DATA + 0x0104_0000;
    const CFG: u32 = F + 0x100;
    const JOURNAL: u32 = F + 0x1000;

    const CFG_BE: u32 = 0x00;
    const CFG_IFACE_HIGH: u32 = 0x08;
    const CFG_PLAY_STATUS: u32 = 0x10;
    const CFG_ENTRY_TYPE: u32 = 0x18;
    const CFG_OBJ: u32 = 0x20;
    const CFG_N_ADD_CHOICE: u32 = 0x28;

    const GAME_MODULE_TRANSITION: u32 = 0x5c;

    const J_START: u32 = 0;
    const J_ADD_CHOICE: u32 = 2;

    // Fixture objects (all 16-byte aligned).
    const SELF: u32 = F + 0x2000;
    const APP: u32 = F + 0x2100;
    const GAME_MODULE: u32 = F + 0x2400;
    const AI: u32 = F + 0x2700;
    const PLAYER: u32 = F + 0x2900;
    const RIDER: u32 = F + 0x2b00;
    const SECTION: u32 = F + 0x2e00;
    const INDICATOR: u32 = F + 0x3100;
    const REPLAY: u32 = F + 0x3300;
    const SCRIPT_ENGINE: u32 = F + 0x3500;
    const WSCRIPT: u32 = F + 0x3700;
    const GM_MAN: u32 = F + 0x3900;
    const TRANSITION: u32 = F + 0x3b00;
    const TRANSITION_OBJ: u32 = F + 0x3d00;
    const TRACK_INFO: u32 = F + 0x3f00;
    const IFACE_BASE: u32 = F + 0x4000;
    const BE: u32 = F + 0x5000;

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

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn journal(c: &mut Cpu, slot: u32, idx: u32, v: u64) {
        c.bus.write64(JOURNAL + slot * 0x40 + idx * 8, v);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    { $body }
                    $c.pc = $c.g[RA][0] as u32;
                    for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
                        $c.g[r][0] = 0;
                    }
                }
            )*

            fn install_fakes() {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
            }
        };
    }

    gated_fakes! {
        fake_deactivate_all s10 OVERRIDE_0030B7F8 f_0030b7f8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_BE);
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let id = c.g[A1][0] as u32;
            let low = IFACE_BASE.wrapping_add(id.wrapping_mul(0x100));
            let high = c.bus.read64(CFG + CFG_IFACE_HIGH) & 0xffff_ffff_0000_0000;
            c.g[V0][0] = high | sx(low);
        };
        fake_set_phase s01 OVERRIDE_0014DE68 f_0014de68__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_set_first_time_wc s01 OVERRIDE_00145CB0 f_00145cb0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_start_mode s06 OVERRIDE_00238160 f_00238160__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_reset_race s06 OVERRIDE_00230180 f_00230180__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_get_transition_man s06 OVERRIDE_00230698 f_00230698__generated |c| {
            let a0 = c.g[A0][0] as u32;
            let a1 = c.g[A1][0] as u32;
            let v = c.lw(
                a0.wrapping_add(GAME_MODULE_TRANSITION)
                    .wrapping_add(a1.wrapping_mul(4)),
            );
            c.g[V0][0] = v;
        };
        fake_request_state s06 OVERRIDE_00231250 f_00231250__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_goto_next s06 OVERRIDE_00233AA0 f_00233aa0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_place_at_marker s00 OVERRIDE_0011DE60 f_0011de60__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_reset_motion s00 OVERRIDE_0011DF18 f_0011df18__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_rider_reset s00 OVERRIDE_0011D390 f_0011d390__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_set_ai_state s00 OVERRIDE_00113B10 f_00113b10__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_alloc_data s09 OVERRIDE_002E4CE8 f_002e4ce8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_OBJ);
        };
        fake_effect_ctor s09 OVERRIDE_002E4D70 f_002e4d70__generated |c| {
            let o = c.g[A0][0] as u32;
            c.sw(o, 0x0048_80e0);
            c.g[V0][0] = c.g[A0][0];
        };
        fake_transition_start s09 OVERRIDE_002E4370 f_002e4370__generated |c| {
            for (i, r) in [A0, A1, A2, A3, T0, T1].into_iter().enumerate() {
                let v = c.g[r][0];
                journal(c, J_START, i as u32, v);
            }
            let f12 = c.f[12] as u64;
            let f13 = c.f[13] as u64;
            let f14 = c.f[14] as u64;
            journal(c, J_START, 6, f12);
            journal(c, J_START, 7, f13);
            journal(c, J_START, 8, f14);
            c.g[V0][0] = 0;
        };
        fake_get_track_info s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| {
            c.g[V0][0] = sx(TRACK_INFO);
        };
        fake_list_add_choice s07 OVERRIDE_00278E50 f_00278e50__generated |c| {
            let n = c.bus.read32(CFG + CFG_N_ADD_CHOICE);
            c.bus.write32(CFG + CFG_N_ADD_CHOICE, n.wrapping_add(1));
            for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                let v = c.g[r][0];
                journal(c, J_ADD_CHOICE + n, i as u32, v);
            }
            c.g[V0][0] = 0;
        };
        fake_list_prepare s07 OVERRIDE_00278F38 f_00278f38__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_list_start s07 OVERRIDE_00278F68 f_00278f68__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_list_play_status s07 OVERRIDE_00279220 f_00279220__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_PLAY_STATUS);
        };
        fake_list_entry_type s07 OVERRIDE_00279148 f_00279148__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ENTRY_TYPE);
        };
        fake_set_skip_delay s07 OVERRIDE_00278DE8 f_00278de8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_queue_finish s07 OVERRIDE_0027A860 f_0027a860__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_replay_reset s07 OVERRIDE_0026F228 f_0026f228__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_open_screen s05 OVERRIDE_0020AB50 f_0020ab50__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_request_event s05 OVERRIDE_0022CEA8 f_0022cea8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_set_busy s04 OVERRIDE_001F36C0 f_001f36c0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            c.g[V0][0] = 0;
        };
    }

    // Logging fakes (`fakes::fake`): the boundary oracle compares their calls and arguments; their
    // answers come from `pick_map`.
    macro_rules! logged_fakes {
        ($($name:ident $target:expr, $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $target, ra);
                }
            )*

            fn install_logged_fakes() {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
            }
        };
    }

    logged_fakes! {
        fake_pack_sample INPUT_SYNC_PACK_SAMPLE, s06 OVERRIDE_00237B28 f_00237b28__generated;
        fake_unpack_sample INPUT_SYNC_UNPACK_SAMPLE, s06 OVERRIDE_00237BE8 f_00237be8__generated;
        fake_send_packet GAME_COMM_SEND_PACKET, s06 OVERRIDE_00257E98 f_00257e98__generated;
        fake_is_loaded SECTION_MAN_IS_LOADED, s05 OVERRIDE_0022D278 f_0022d278__generated;
        fake_section_activate SECTION_MAN_ACTIVATE, s05 OVERRIDE_0022D088 f_0022d088__generated;
        fake_start_pos RIDER_GET_EVENT_SWITCH_START_POS, s00 OVERRIDE_00123F38 f_00123f38__generated;
        fake_set_view STREAMER_SET_VIEW, s13 OVERRIDE_003A9658 f_003a9658__generated;
        fake_clearance STREAMER_CLEARANCE, s13 OVERRIDE_003A9770 f_003a9770__generated;
        fake_is_active SCRIPT_ENGINE_IS_ACTIVE, s07 OVERRIDE_00279298 f_00279298__generated;
        fake_end_transport SCRIPT_ENGINE_END_TRANSPORT, s07 OVERRIDE_0027A9F0 f_0027a9f0__generated;
    }

    fn arm(c: &mut Cpu) {
        install_fakes();
        install_logged_fakes();
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..0x40u32 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x200u32 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        arm(c);
        r
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- GameStateWarpToEvent_Enter. -----------------------------------------------------------
    // Straight line (no branches): deactivate -> start mode 0xc -> get BE/interface 0xa ->
    // reset race -> place rider at marker -> reset motion -> get transition 0 -> alloc/ctor
    // effect -> write vtable/white colour -> start transition with f12/f13=0, f14=1. The fixture
    // varies the chain pointers and high bits where the lane is not dereferenced.

    pair_void!(new_warp, a_game_state_warp_to_event_enter);

    #[test]
    fn game_state_warp_to_event_enter_boundary() {
        fakes::boundary(new_warp, 40, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_6058);
            put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
            put32(c, APP + APP_GAME_MODE_MAN, GM_MAN);
            put32(c, APP + APP_GAME_MODULE, GAME_MODULE);
            put32(c, GAME_GP.wrapping_add(GP_WSCRIPT_MAN), WSCRIPT);
            put32(c, GAME_MODULE + GAME_MODULE_AI, AI);
            put32(c, AI + AI_PLAYERS, PLAYER);
            put32(c, PLAYER + PLAYER_RIDER, RIDER);
            put32(c, GAME_MODULE + GAME_MODULE_TRANSITION, TRANSITION);
            put64(c, CFG + CFG_BE, high_bits(&mut r, seed) | BE as u64);
            put64(c, CFG + CFG_IFACE_HIGH, high_bits(&mut r, seed));
            put64(c, CFG + CFG_OBJ, sx(TRANSITION_OBJ));
            let iface10 = IFACE_BASE.wrapping_add(0xa * 0x100);
            put32(c, iface10 + INTERFACE_FIELD_10, r.next_u32());
            // Half the seeds: the player's rider word is a live typed virtual-base pointer.
            maybe_stale::<VbPtr>(c, &mut r, PLAYER + PLAYER_RIDER);
        });
    }

    // --- GameStateEventSelect_Enter. -----------------------------------------------------------
    // Branches: mode == 1 (full 64-bit compare) vs not; location == track vs not; mode 0/1/2/3,
    // negative and >= 4; mode 0 two choices/start(1); mode 1 no choice/start(0); mode 2
    // choice/start(1); mode 3 choice/start(0); mode == 1 default location and second GetInterface.
    // The track id and location pairs cover both the equal and unequal reset branch.

    pair_void!(new_select_enter, a_game_state_event_select_enter);

    #[test]
    fn game_state_event_select_enter_boundary() {
        fakes::boundary(new_select_enter, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_6250);
            put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
            put32(c, APP + APP_GAME_MODULE, GAME_MODULE);
            put32(c, GAME_GP.wrapping_sub(GP_GAME_MODULE), GAME_MODULE);
            put32(c, GAME_MODULE + GAME_MODULE_AI, AI);
            put32(c, AI + AI_PLAYERS, PLAYER);
            put32(c, PLAYER + PLAYER_RIDER, RIDER);
            put32(c, GAME_GP.wrapping_add(GP_WSCRIPT_MAN), WSCRIPT);
            put32(
                c,
                GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE),
                0x8000_0000u32 | SCRIPT_ENGINE,
            );
            let default_location = r.next_u32();
            put32(
                c,
                GAME_GP.wrapping_sub(GP_DEFAULT_LOCATION),
                default_location,
            );
            put64(c, CFG + CFG_BE, high_bits(&mut r, seed) | BE as u64);
            put64(c, CFG + CFG_IFACE_HIGH, high_bits(&mut r, seed));
            let mode = match seed % 8 {
                0 => 0u64,
                1 => 1u64,
                2 => 2u64,
                3 => 3u64,
                4 => 4u64,
                5 => (-1i64) as u64,
                6 => 0xdead_beef_0000_0001u64,
                _ => (seed as u64) >> 1,
            };
            let track = match seed % 5 {
                0 => 0x17,
                1 => 0,
                2 => 0x1f,
                3 => r.next_u32(),
                _ if mode == 1 => default_location,
                _ => 0x18,
            };
            put32(c, TRACK_INFO, track);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = mode;
            // Half the seeds: the player's rider word is a live typed virtual-base pointer.
            maybe_stale::<VbPtr>(c, &mut r, PLAYER + PLAYER_RIDER);
        });
    }

    // --- GameStateEventSelect_Update. ----------------------------------------------------------
    // Branches: state 0 with play status 4/5/0 vs other (including noncanonical high bits), mode
    // 0 (screen 0x1f, push pause) / mode 2 (track < 17 vs >= 17 with event-type byte 4 vs other,
    // screen 0x21) / mode 1 or 3 (state 1 only); state 1 done 0 vs nonzero, mode 0 (pop, state 2)
    // vs mode 1 (skip pop) / mode 2 or 3 (pop), equal special location (state 3, interface mark,
    // RequestState 15), equal in-range location (event-type flag clear vs set), unequal with all
    // four combinations of in-range location/track; state 2 mode 0 (GotoNext, state 3), mode != 0
    // entry 0xe/0x14 with done 1 (RequestEvent, state 3) and done 0 busy 1/0, entry 0xd and 0x13
    // (SetBusy), other including noncanonical high bits (return), state 3 and -1 (return).
    // The loops' event back edges are not reached at 60 Hz.

    pair_void!(new_select_update, a_game_state_event_select_update);

    #[test]
    fn game_state_event_select_update_boundary() {
        fakes::boundary(new_select_update, 256, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_6418);
            put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
            put32(c, APP + APP_GAME_MODULE, GAME_MODULE);
            put32(
                c,
                GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE),
                0x8000_0000u32 | SCRIPT_ENGINE,
            );
            put32(c, GAME_MODULE + GAME_MODULE_AI, AI);
            put32(c, GAME_MODULE + GAME_MODULE_SECTION_MAN, SECTION);
            put32(c, GAME_MODULE + GAME_MODULE_LOAD_INDICATOR, INDICATOR);
            put32(c, AI + AI_PLAYERS, PLAYER);
            put32(c, PLAYER + PLAYER_RIDER, RIDER);
            for i in 0..5u32 {
                put32(c, PAUSE_IDS + 4 * i, (i + 1) % 3);
                put32(c, PAUSE_MASKS + 4 * i, 0x1000 + i);
            }
            for off in [GS_DONE, GS_STATE, GS_MODE, GS_LOCATION, GS_LOCAL_1C] {
                put32(c, SELF + off, 0);
            }
            put64(c, CFG + CFG_BE, high_bits(&mut r, seed) | BE as u64);
            put64(c, CFG + CFG_IFACE_HIGH, high_bits(&mut r, seed));
            put64(c, CFG + CFG_PLAY_STATUS, high_bits(&mut r, seed) | 4);
            put64(c, CFG + CFG_ENTRY_TYPE, high_bits(&mut r, seed) | 0xe);
            put32(c, TRACK_INFO, 0x18);
            c.bus.write8(EVENT_TYPE_BYTE, 0);
            c.bus.write8(EVENT_TYPE_FLAG, 0);

            let scenario = seed % 32;
            match scenario {
                0 => {
                    put32(c, SELF + GS_STATE, 0);
                    put32(c, SELF + GS_MODE, 0);
                    put64(c, CFG + CFG_PLAY_STATUS, high_bits(&mut r, seed) | 4);
                    put32(c, GAME_GP.wrapping_sub(GP_PAUSE_DEPTH), (seed / 32) % 3);
                }
                1 => {
                    put32(c, SELF + GS_STATE, 0);
                    put32(c, SELF + GS_MODE, 0);
                    put64(c, CFG + CFG_PLAY_STATUS, sx(5));
                    put32(c, GAME_GP.wrapping_sub(GP_PAUSE_DEPTH), (seed / 32) % 3);
                }
                2 => {
                    put32(c, SELF + GS_STATE, 0);
                    put32(c, SELF + GS_MODE, 0);
                    put64(c, CFG + CFG_PLAY_STATUS, 0);
                }
                3 => {
                    put32(c, SELF + GS_STATE, 0);
                    put32(c, SELF + GS_MODE, 0);
                    put64(c, CFG + CFG_PLAY_STATUS, sx(1));
                }
                4 => {
                    put32(c, SELF + GS_STATE, 0);
                    put32(c, SELF + GS_MODE, 0);
                    put64(c, CFG + CFG_PLAY_STATUS, 0xdead_beef_0000_0000u64);
                }
                5 => {
                    put32(c, SELF + GS_STATE, 0);
                    put32(c, SELF + GS_MODE, 2);
                    put64(c, CFG + CFG_PLAY_STATUS, 0);
                    put32(c, TRACK_INFO, 10);
                    put32(c, GAME_GP.wrapping_sub(GP_PAUSE_DEPTH), (seed / 32) % 3);
                }
                6 => {
                    put32(c, SELF + GS_STATE, 0);
                    put32(c, SELF + GS_MODE, 2);
                    put64(c, CFG + CFG_PLAY_STATUS, sx(4));
                    put32(c, TRACK_INFO, 20);
                    c.bus.write8(EVENT_TYPE_BYTE, 4);
                    put32(c, GAME_GP.wrapping_sub(GP_PAUSE_DEPTH), (seed / 32) % 3);
                }
                7 => {
                    put32(c, SELF + GS_STATE, 0);
                    put32(c, SELF + GS_MODE, 2);
                    put64(c, CFG + CFG_PLAY_STATUS, sx(5));
                    put32(c, TRACK_INFO, 20);
                    c.bus.write8(EVENT_TYPE_BYTE, 5);
                    put32(c, GAME_GP.wrapping_sub(GP_PAUSE_DEPTH), (seed / 32) % 3);
                }
                8 => {
                    put32(c, SELF + GS_STATE, 0);
                    put32(c, SELF + GS_MODE, 2);
                    put64(c, CFG + CFG_PLAY_STATUS, sx(4));
                    put32(c, TRACK_INFO, (-1i32) as u32);
                    put32(c, GAME_GP.wrapping_sub(GP_PAUSE_DEPTH), (seed / 32) % 3);
                }
                9 => {
                    put32(c, SELF + GS_STATE, 0);
                    put32(c, SELF + GS_MODE, 1);
                    put64(c, CFG + CFG_PLAY_STATUS, sx(4));
                }
                10 => {
                    put32(c, SELF + GS_STATE, 0);
                    put32(c, SELF + GS_MODE, 3);
                    put64(c, CFG + CFG_PLAY_STATUS, 0);
                }
                11 => {
                    put32(c, SELF + GS_STATE, 1);
                    put32(c, SELF + GS_DONE, 0);
                    put32(c, SELF + GS_MODE, 0);
                }
                12 => {
                    put32(c, SELF + GS_STATE, 1);
                    put32(c, SELF + GS_DONE, 1);
                    put32(c, SELF + GS_MODE, 0);
                    put32(c, GAME_GP.wrapping_sub(GP_PAUSE_DEPTH), 1 + (seed / 32) % 3);
                }
                13 => {
                    put32(c, SELF + GS_STATE, 1);
                    put32(c, SELF + GS_DONE, 1);
                    put32(c, SELF + GS_MODE, 1);
                    put32(c, SELF + GS_LOCATION, 0x17);
                    put32(c, TRACK_INFO, 0x17);
                    put32(c, GAME_GP.wrapping_sub(GP_PAUSE_DEPTH), 0);
                }
                14 => {
                    put32(c, SELF + GS_STATE, 1);
                    put32(c, SELF + GS_DONE, 1);
                    put32(c, SELF + GS_MODE, 1);
                    put32(c, SELF + GS_LOCATION, 0xe);
                    put32(c, TRACK_INFO, 0xe);
                    c.bus.write8(EVENT_TYPE_FLAG, 0);
                }
                15 => {
                    put32(c, SELF + GS_STATE, 1);
                    put32(c, SELF + GS_DONE, 1);
                    put32(c, SELF + GS_MODE, 1);
                    put32(c, SELF + GS_LOCATION, 0xe);
                    put32(c, TRACK_INFO, 0xe);
                    c.bus.write8(EVENT_TYPE_FLAG, 7);
                }
                16 => {
                    put32(c, SELF + GS_STATE, 1);
                    put32(c, SELF + GS_DONE, 1);
                    put32(c, SELF + GS_MODE, 1);
                    put32(c, SELF + GS_LOCATION, 0x17);
                    put32(c, TRACK_INFO, 0x18);
                }
                17 => {
                    put32(c, SELF + GS_STATE, 1);
                    put32(c, SELF + GS_DONE, 1);
                    put32(c, SELF + GS_MODE, 1);
                    put32(c, SELF + GS_LOCATION, 0xf);
                    put32(c, TRACK_INFO, 0x18);
                    c.bus.write8(EVENT_TYPE_FLAG, 0);
                }
                18 => {
                    put32(c, SELF + GS_STATE, 1);
                    put32(c, SELF + GS_DONE, 1);
                    put32(c, SELF + GS_MODE, 1);
                    put32(c, SELF + GS_LOCATION, 0x17);
                    put32(c, TRACK_INFO, 0xf);
                    c.bus.write8(EVENT_TYPE_FLAG, 0);
                }
                19 => {
                    put32(c, SELF + GS_STATE, 1);
                    put32(c, SELF + GS_DONE, 1);
                    put32(c, SELF + GS_MODE, 2);
                    put32(c, SELF + GS_LOCATION, 0x17);
                    put32(c, TRACK_INFO, 0x18);
                    put32(c, GAME_GP.wrapping_sub(GP_PAUSE_DEPTH), 1 + (seed / 32) % 3);
                }
                20 => {
                    put32(c, SELF + GS_STATE, 1);
                    put32(c, SELF + GS_DONE, 1);
                    put32(c, SELF + GS_MODE, 3);
                    put32(c, SELF + GS_LOCATION, 0x17);
                    put32(c, TRACK_INFO, 0x18);
                    put32(c, GAME_GP.wrapping_sub(GP_PAUSE_DEPTH), 1 + (seed / 32) % 3);
                }
                21 => {
                    put32(c, SELF + GS_STATE, 2);
                    put32(c, SELF + GS_MODE, 0);
                }
                22 => {
                    put32(c, SELF + GS_STATE, 2);
                    put32(c, SELF + GS_MODE, 1);
                    put32(c, SELF + GS_DONE, 1);
                    put64(c, CFG + CFG_ENTRY_TYPE, sx(0xe));
                    put32(c, SELF + GS_LOCATION, 3 + (seed / 32) % 16);
                }
                23 => {
                    put32(c, SELF + GS_STATE, 2);
                    put32(c, SELF + GS_MODE, 2);
                    put32(c, SELF + GS_DONE, 1);
                    put64(c, CFG + CFG_ENTRY_TYPE, sx(0x14));
                    put32(c, SELF + GS_LOCATION, 3 + (seed / 32) % 16);
                }
                24 => {
                    put32(c, SELF + GS_STATE, 2);
                    put32(c, SELF + GS_MODE, 1);
                    put32(c, SELF + GS_DONE, 0);
                    put32(c, SELF + GS_LOCAL_1C, 1);
                    put64(c, CFG + CFG_ENTRY_TYPE, sx(0xe));
                }
                25 => {
                    put32(c, SELF + GS_STATE, 2);
                    put32(c, SELF + GS_MODE, 3);
                    put32(c, SELF + GS_DONE, 0);
                    put32(c, SELF + GS_LOCAL_1C, 0);
                    put64(c, CFG + CFG_ENTRY_TYPE, sx(0x14));
                }
                26 => {
                    put32(c, SELF + GS_STATE, 2);
                    put32(c, SELF + GS_MODE, 1);
                    put64(c, CFG + CFG_ENTRY_TYPE, sx(0xd));
                }
                27 => {
                    put32(c, SELF + GS_STATE, 2);
                    put32(c, SELF + GS_MODE, 2);
                    put64(c, CFG + CFG_ENTRY_TYPE, sx(0x13));
                }
                28 => {
                    put32(c, SELF + GS_STATE, 2);
                    put32(c, SELF + GS_MODE, 1);
                    put64(c, CFG + CFG_ENTRY_TYPE, sx(0x15));
                }
                29 => {
                    put32(c, SELF + GS_STATE, 2);
                    put32(c, SELF + GS_MODE, 1);
                    put64(c, CFG + CFG_ENTRY_TYPE, 0x1234_0000_0000_000e);
                }
                30 => {
                    put32(c, SELF + GS_STATE, 3);
                    put32(c, SELF + GS_MODE, 0);
                }
                _ => {
                    put32(c, SELF + GS_STATE, (-1i32) as u32);
                    put32(c, SELF + GS_MODE, 0);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            // Half the seeds: the player's rider word is a live typed virtual-base pointer.
            maybe_stale::<VbPtr>(c, &mut r, PLAYER + PLAYER_RIDER);
        });
    }

    // --- InputSync_dtor. -----------------------------------------------------------------------
    // Branches: numChannels <= 0 vs positive; per channel samples non-null (EA_MemFree) vs null;
    // loop back edge with the count reload and loop exit; flags bit 0 clear vs set (final delete
    // of the whole incoming self lane). Every pointer is sign-extended via lw; high bits of self
    // and flags exercise whole-lane forwarding.

    pair_void!(new_input_sync_dtor, a_input_sync_dtor);

    #[test]
    fn input_sync_dtor_boundary() {
        fakes::boundary(new_input_sync_dtor, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_70a0);
            for off in 0..0x44u32 {
                c.bus.write8(SELF + off, 0);
            }
            let count: i32 = match seed % 8 {
                0 => 0,
                1 => -1,
                2 => 1,
                3 => 2,
                4 => 3,
                5 => -5,
                6 => 2,
                _ => 1,
            };
            put32(c, SELF + 0x10, count as u32);
            for i in 0..5u32 {
                let chan = SELF + 0x14 + i * 0x18;
                let samples = if (seed.wrapping_add(i as u32) % 3) == 0 {
                    0
                } else {
                    0x8000_0000u32 | (0x1000 + i)
                };
                put32(c, chan, samples);
                put32(c, chan + 0x10, 0xffff_fff0u32.wrapping_add(i));
                put32(c, chan + 0x14, 0x1234_0000u32 | i);
            }
            let flags = match seed % 4 {
                0 => 0u64,
                1 => 1u64,
                2 => 0x8000_0000u64 | 1,
                _ => 0xdead_beef_0000_0000u64,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = flags;
        });
    }

    // --- GameStateEventSwitchLoad_Enter. -------------------------------------------------------
    // Branches: flag byte +0x49 nonzero (skip); zero with count <= 0 (no loop); zero with count
    // positive (loop over 1..3 entries, both back-edge taken and exit); high bits of interface
    // and self lanes are varied. The loop event back edge is not reached at 60 Hz.

    pair_void!(new_switch_enter, a_game_state_event_switch_load_enter);

    #[test]
    fn game_state_event_switch_load_enter_boundary() {
        fakes::boundary(new_switch_enter, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0023_68a0);
            put32(c, GAME_GP.wrapping_sub(GP_GAME_MODULE), GAME_MODULE);
            put32(c, GAME_MODULE + GAME_MODULE_REPLAY, REPLAY);
            put64(c, CFG + CFG_BE, high_bits(&mut r, seed) | BE as u64);
            put64(c, CFG + CFG_IFACE_HIGH, high_bits(&mut r, seed));
            let mode = seed % 8;
            let flag = if mode < 3 {
                match mode {
                    0 => 1u8,
                    1 => 0xff,
                    _ => 0x80,
                }
            } else {
                0
            };
            c.bus.write8(SWITCH_GLOBAL + SWITCH_FLAG_49, flag);
            let count: i32 = match mode {
                3 => 0,
                4 => -1,
                5 => 1,
                6 => 2,
                _ => 3,
            };
            put32(c, SWITCH_GLOBAL + SWITCH_COUNT, count as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- InputSync_SendSample. -----------------------------------------------------------------
    // Branches: connected flag zero / nonzero, error flag nonzero / zero, packet count zero / nonzero
    // (a negative count sends too: `sltu 0 < count`; all three guards), so the send is skipped on each
    // guard and taken once; pack returns a varied length (forced by the map); whole incoming `self`/`src` lanes carry high bits. The
    // pack/unpack/send fakes log their arguments (the buffer is a stack address on both sides).

    const COMM: u32 = F + 0x6000;
    const SEND_CFG_LEN: u32 = 0x30;
    /// Not 0: the clearance call answers 0 and writes no distance.
    const VIEW_NOT_IN_USE: u32 = 0x58;

    fn pick_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            INPUT_SYNC_PACK_SAMPLE => fakes::Map::AsWith(*r, c.bus.read64(CFG + SEND_CFG_LEN)),
            SECTION_MAN_IS_LOADED => fakes::Map::AsWith(*r, c.bus.read64(CFG + 0x38)),
            SCRIPT_ENGINE_IS_ACTIVE => fakes::Map::AsWith(*r, c.bus.read64(CFG + 0x40)),
            STREAMER_CLEARANCE if c.bus.read32(CFG + VIEW_NOT_IN_USE) != 0 => {
                fakes::Map::AsWith(*r, 0)
            }
            STREAMER_CLEARANCE => {
                let a3 = r[4] as u32;
                let dist = c.bus.read32(CFG + 0x48);
                c.bus.write32(a3, dist);
                fakes::Map::Keep
            }
            BUSY_FN => fakes::Map::AsWith(*r, c.bus.read64(CFG + 0x50)),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn input_sync_send_sample_boundary() {
        fakes::boundary_mapped(
            a_input_sync_send_sample,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_7a98);
                put32(c, GAME_GP.wrapping_sub(GP_GAME_COMM), COMM);
                let case = seed % 12;
                let connected = [0u32, 1, 1, 1, 1, 1][(case % 6) as usize];
                let error = [0u32, 0, 1, 0, 0, 0][(case % 6) as usize];
                let count = [1u32, 1, 1, 0, 0xffff_ffff, 5][(case % 6) as usize];
                put32(c, COMM + COMM_CONNECTED, connected);
                put32(c, COMM + COMM_ERROR, error);
                put32(c, COMM + COMM_COUNT, count);
                put64(
                    c,
                    CFG + SEND_CFG_LEN,
                    (r.next_u32() as u64) | (case as u64 & 1) << 32,
                );
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | (F + 0x6800) as u64;
            },
            pick_map,
            &[],
        );
    }

    // --- GameStateEventSwitchLoad_Update. ------------------------------------------------------
    // Branches: wait-transport flag zero (return); state 0 / 1 / 2 / -1; state 0: section not
    // loaded vs loaded (view slot flag and set-view call with f12 = 45000.0f and idx 0 or 1 from
    // the camera stream focus 0 / other); state 1: distance below / not below the clearance limit,
    // transition busy / not, transition playing / not, script engine active / not (the
    // activation path); the view not in use. Event delivery is not reached.
    //
    // For a view not in use the original compares what its stack holds. It gets a distance of 0
    // there, so it waits; the typed side gets one past the limit and has to wait all the same.

    const BUSY_FN: u32 = F + 0x7000;
    const VIEWS: u32 = F + 0x6100;
    const CAMERA: u32 = F + 0x6200;
    const WORLD_OBJ: u32 = F + 0x6300;
    const CACHE_OBJ: u32 = F + 0x6400;
    const TRANS_VT: u32 = F + 0x6c00;

    fn fill_stack(c: &mut Cpu, distance: f32) {
        let sp = c.g[SP][0] as u32;
        for i in 1..=0x40u32 {
            put32(c, sp.wrapping_sub(4 * i), distance.to_bits());
        }
    }

    fn new_switch_load_update(c: &mut Cpu) {
        fill_stack(c, 30000.0);
        a_game_state_event_switch_load_update(c);
    }

    #[test]
    fn game_state_event_switch_load_update_boundary() {
        fakes::boundary_mapped(
            new_switch_load_update,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_6960);
                put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
                put32(c, APP + APP_GAME_MODULE, GAME_MODULE);
                put32(c, GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), SCRIPT_ENGINE);
                put32(c, GAME_MODULE + 0x78, SECTION);
                put32(c, GAME_MODULE + 0x84, VIEWS);
                put32(c, GAME_MODULE + 0x10, WORLD_OBJ);
                put32(c, GAME_MODULE + GAME_MODULE_AI, AI);
                put32(c, AI + AI_PLAYERS, PLAYER);
                put32(c, PLAYER + PLAYER_RIDER, RIDER);
                put32(c, VIEWS + VIEWS_CAMERA0, CAMERA);
                put32(c, WORLD_OBJ, CACHE_OBJ);
                hold_live::<World>(c, WORLD_OBJ);
                put32(c, GAME_MODULE + GAME_MODULE_TRANSITION, TRANSITION);
                put32(c, TRANSITION + 0x1c, TRANS_VT);
                put32(
                    c,
                    GAME_GP.wrapping_sub(GP_STREAM_VIEW_DISTANCE),
                    45000.0f32.to_bits(),
                );
                put32(
                    c,
                    GAME_GP.wrapping_sub(GP_STREAM_CLEARANCE_LIMIT),
                    20000.0f32.to_bits(),
                );
                c.bus
                    .write16(TRANS_VT + 0x40, [0u16, 8, 0xfff8][(seed % 3) as usize]);
                put32(c, TRANS_VT + 0x44, BUSY_FN);
                put32(c, SECTION + SECTION_LOCATION, r.next_u32());
                let case = seed % 16;
                let waiting = case != 0;
                put32(c, SECTION + SECTION_WAIT_TRANSPORT, waiting as u32);
                let state =
                    [0u32, 0, 0, 1, 1, 1, 1, 1, 1, 1, 2, 0xffff_ffff, 1, 1, 0, 3][case as usize];
                put32(c, SELF + GS_STATE, state);
                put32(
                    c,
                    CAMERA + 0xb0,
                    [0u32, 1, 0xffff_ffff, 2][(seed / 16 % 4) as usize],
                );
                put64(
                    c,
                    CFG + 0x38,
                    [0u64, 1, 0x1_0000_0000][(seed / 3 % 3) as usize],
                );
                // Distance: below the limit for cases 3 and 4, otherwise at/above.
                let dist = match case {
                    3 => 100.0f32,
                    4 => 19999.0,
                    5 => 20000.0,
                    _ => 30000.0,
                };
                put32(c, CFG + 0x48, dist.to_bits());
                put32(c, CFG + VIEW_NOT_IN_USE, (case == 12) as u32);
                // Busy: nonzero for case 6, zero otherwise; playing: nonzero for case 7;
                // script engine active: nonzero for case 8.
                put64(c, CFG + 0x50, (case == 6) as u64);
                put32(c, TRANSITION + 0x44, (case == 7) as u32);
                put64(c, CFG + 0x40, if case == 8 { 1 } else { 0 });
                // Half the seeds: the view manager is typed (its block stale).
                if (seed / 64) % 2 == 1 {
                    hold_live::<GameViewMan>(c, VIEWS);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                // Half the seeds: the player's rider word is a live typed virtual-base pointer.
                maybe_stale::<VbPtr>(c, &mut r, PLAYER + PLAYER_RIDER);
            },
            pick_map,
            &[],
        );
    }

    // --- Leaf exits. ---------------------------------------------------------------------------
    // Both leaves return to ra without touching RAM or making calls. boundary_mapped with the
    // kernel map avoids the fake-call coverage floor; no branches.

    #[test]
    fn game_state_event_switch_load_exit_boundary() {
        fn new(c: &mut Cpu) {
            a_game_state_event_switch_load_exit(c);
        }
        fakes::boundary_mapped(
            new,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_6af0);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn game_state_replay_playback_update_boundary() {
        fn new(c: &mut Cpu) {
            a_game_state_replay_playback_update(c);
        }
        fakes::boundary_mapped(
            new,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_7030);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
