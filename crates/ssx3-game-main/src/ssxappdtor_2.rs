//! `ssxappdtor_2` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-ssxappdtor-2`): the load-state widget/transition helpers, the load-screen
//! constructors, the value-pair setters, the small game/UI update helpers, the section stream
//! update and the pause/UI frame update.
//!
//! Guest objects, globals and the pause stack stay in guest RAM at their original addresses and
//! layouts, reached through the named offsets below. Calls into code that is still register-level
//! go through `call_full`/`call_ptr` by address with whole 64-bit argument lanes (same-unit calls
//! included, so the call logs match the generated bodies').
//!
//! Floats: the two load-state hint transitions convert the timer word to an integer with
//! `FpuF32::to_i32` (`cvt.w.s`, in `ssxappdtor::set_hint_text`); `GameModule_UpdatePauseAndUI`
//! sets `f12 = 1.0f` for the audio fade call. No other function does float arithmetic.
//!
//! The load-state hint transitions put an owned UTF-16 line (`ssxappdtor::set_hint_text`) into
//! the hint text object; only the register-level setter sees a lent stack buffer.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the hint line's lent buffer), stale argument registers for callees that ignore them,
//! the incidental `v0` of void paths where the old epilogue leaves a callee result (the
//! adapters leave the last callee result untouched, except where a function returns a value),
//! and event delivery inside loops (none here). Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ssxappdtor::set_hint_text;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::input::with_input;
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::replay::replay_state;
use ssx3_game_base::section_cache::set_reader_throttled;
use ssx3_game_base::world::world_cache;
use ssx3_game_base::wscript_state::read_menu_queue;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const GAME_LOAD_STATE_SETUP_QP: u32 = 0x0024_64e8;
const GAME_LOAD_STATE_SETUP_MP: u32 = 0x0024_6278;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const STR_HASH: u32 = 0x0031_7670;
const UI_ENGINE_ADD_SCREEN: u32 = 0x0039_7cc0;
const UI_SCREEN_PLAY_FRAME: u32 = 0x0039_c870;
const UI_SCREEN_FIND_OBJECT: u32 = 0x0039_d860;
const APP_MODULE_CTOR: u32 = 0x0023_1cd0;
const VIEW_MAN_UPDATE_STREAM_FOCUS: u32 = 0x0022_e8b8;
const VIEW_MAN_IS_STREAM_READY: u32 = 0x0022_e920;
const VIEW_MAN_UPDATE_ALL: u32 = 0x0022_e840;
const WORLD_UPDATE: u32 = 0x003a_6928;
const SECTION_MAN_UPDATE: u32 = 0x0022_d8d8;
const PROCESS_STATE_CHANGE: u32 = 0x0023_0f40;
const WORLD_CACHE_FLUSH: u32 = 0x003a_88a8;
const GAME_COMM_UPDATE: u32 = 0x0025_70d8;
const NET_CONN_IDLE: u32 = 0x003f_42a0;
const APP_MODULE_UPDATE_FADE: u32 = 0x0023_1d18;
const MEM_ALLOC: u32 = 0x0031_7d70;
const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const UI_STATE_MGR_PUSH: u32 = 0x0039_f400;
const GAME_UI_UPDATE: u32 = 0x0020_cfd0;
const GAME_UI_ACTIVE_CHECK: u32 = 0x002c_c098;
const GAME_UI_DEACTIVATE: u32 = 0x002c_c0c0;
const SCRIPT_QUEUE_POP: u32 = 0x0030_c870;
const SCRIPT_QUEUE_POP_ONE: u32 = 0x0030_c820;
const SCRIPT_CALL: u32 = 0x0030_a868;
const GAME_UI_OPEN_SCREEN: u32 = 0x0020_ab50;
const UI_ENGINE_UPDATE: u32 = 0x0039_8038;
const UI_STATE_FIND: u32 = 0x0039_f9d8;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_FADE: u32 = 0x0029_ced8;
const AUDIO_STOP: u32 = 0x0029_ed18;
const AUDIO_SCREEN_OPEN: u32 = 0x0028_9b70;
const AUDIO_SCREEN_CLOSE: u32 = 0x0029_4f48;
const GAME_MODULE_CHECK_PAUSE: u32 = 0x0023_1840;
const GAME_UI_CAN_OPEN_PAUSE_MENU: u32 = 0x0020_cbe8;
const GAME_UI_OPEN_PAUSE_MENU: u32 = 0x0020_ca10;
const GAME_UI_IS_PAUSE_MENU_OPEN: u32 = 0x0020_cba0;
const PAD_QUEUE_HANDLE_326AE0: u32 = 0x0032_6ae0;
const PLAYBACK_UPDATE: u32 = 0x0026_c5f8;

// --- Guest data, vtables and field offsets. ----------------------------------------------------

const OUT_LODGE_VTABLE: u32 = 0x0047_c878;
const CONQUER_VTABLE: u32 = 0x0047_c7a8;
const LOAD_HINT_STATE_VTABLE: u32 = 0x0047_c6d8;
const C_LOAD_SCREEN_VTABLE: u32 = 0x0047_d818;
const C_GAME_LOAD_SCREEN_VTABLE: u32 = 0x0047_d788;
const C_FE_LOAD_SCREEN_VTABLE: u32 = 0x0047_d740;
const PROGRESSIVE_STATE_VTABLE: u32 = 0x0047_da58;

const STATE_VTABLE_FIELD: u32 = 0x08;
const STATE_ENGINE: u32 = 0x10;
const STATE_SCREEN: u32 = 0x40;
const UI_STATE_VTABLE_FIELD: u32 = 0x08;
const UI_STATE_FLAG: u32 = 0x48;
const UI_ENGINE_STACK: u32 = 0x18;
const GRAPHICS_VTABLE_FIELD: u32 = 0x10d8;

/// `AppModule` / load-screen fields cleared by the three constructors.
const APP_UI: u32 = 0x0c;
const LOAD_SCREEN_TEX0: u32 = 0x10;
const LOAD_SCREEN_TEX1: u32 = 0x14;

/// `GameModule` fields used by these routines.
#[cfg(test)]
const MODULE_LIST: u32 = 0x0c;
#[cfg(test)]
const MODULE_SCRIPT: u32 = 0x30;
#[cfg(test)]
const MODULE_PLAYBACK: u32 = 0x34;
#[cfg(test)]
const MODULE_UI: u32 = 0x48;
#[cfg(test)]
const MODULE_WORLD: u32 = 0x10;
#[cfg(test)]
const MODULE_SECTIONS: u32 = 0x78;
const MODULE_SECTIONS_READY: u32 = 0x1d0;
#[cfg(test)]
const MODULE_VIEW_MAN: u32 = 0x84;
#[cfg(test)]
const MODULE_PAUSED: u32 = 0x9c;
#[cfg(test)]
const MODULE_FLUSH: u32 = 0xa0;
#[cfg(test)]
const MODULE_FA4: u32 = 0xa4;
#[cfg(test)]
const MODULE_REPLAY: u32 = 0x28;
#[cfg(test)]
const MODULE_NODE_BYTE: u32 = 0x228;
const PLAYBACK_PAUSED: u32 = 0x70;
const GM_HOOK_FIELD: u32 = 0x78;
const GAME_STATE_FLAG40: u32 = 0x40;
const APP_POLL_FLAG: u32 = 0x08;
const APP_MAN_TIMER: u32 = 0x38;

/// `GameModule::ResetAllRiders` list layout.
#[cfg(test)]
const LIST_COUNT: u32 = 0x78;
const ENTRY_RIDER: u32 = 0x6c0;
const RIDER_DELTA: u32 = 0x98;
const RIDER_RESET_SLOT: u32 = 0x9c;

/// `cWScriptMan::MissionMenuQueue` (a typed `MissionMenuQueue`).
const MENU_QUEUE: u32 = 0x1c4;
/// The popped `tMissionMenuQueueEntry` (inside the typed queue): `MissionId`, `Cmd`, `Being`.
const ENTRY_MISSION_ID: u32 = 0x00;
const ENTRY_CMD: u32 = 0x04;
const ENTRY_BEING: u32 = 0x08;
const MESSAGE_HASH: u32 = 0x38;

/// `UIEngine`'s node pointer and the node's vtable pointer.
const UI_NODE: u32 = 0x0c;
const NODE_VTABLE: u32 = 0x08;

/// gcc 2.9x vtable slots.
const GRAPHICS_FLUSH_SLOT: u32 = 0x9c;
const GRAPHICS_FLUSH_DELTA: u32 = 0x98;
const GRAPHICS_FRAME_SLOT: u32 = 0x44;
const GRAPHICS_FRAME_DELTA: u32 = 0x40;
const UI_NODE_ACTION_SLOT: u32 = 0x164;
const UI_NODE_ACTION_DELTA: u32 = 0x160;

/// `gp`-relative globals.
const GP_WORLD: i32 = -0x848;
const GP_GRAPHICS_MAN: i32 = -0x854;
const GP_PAD_QUEUE: i32 = -0x850;
const GP_GAME_COMM: i32 = -0x204;
const GP_COMM_SYSTEM: i32 = -0x238;
const GP_PAUSE_DEPTH: i32 = -0x69c;
const GP_PAUSE_MASK: i32 = -0x6a0;
const GP_PENDING_PAUSE: i32 = -0x1024;
const GP_SCRIPT_MAN: i32 = 0xce8;
const GP_GRAPHICS_MAN_SLOT: i32 = 0x2a90;
const GP_APP_MAN: i32 = 0x2a74;

/// `D_00535C11`: the world mode byte.
const WORLD_MODE_BYTE: u32 = 0x0053_5c11;
/// The load-state hashes and hint format.
const OUT_LODGE_HASH: u32 = 0x0047_bcc8;
const PROGRESSIVE_YES: u32 = 0x004a_2ac8;
const PROGRESSIVE_FIND_NAME: u32 = 0x0047_b798;
const PROGRESSIVE_ALLOC_TAG: u32 = 0x0047_b9c0;
const HINT_LOOKUP_NAME: u32 = 0x004a_2bc8;

/// The pause-mask table and pause stack.
const PAUSE_FLAG_TABLE: u32 = 0x0044_28f0;
const PAUSE_STACK: u32 = 0x0053_66e8;

/// The pause-stack ids pushed by these bodies.
const PAUSE_ID_2: u32 = 2;
const PAUSE_ID_3: u32 = 3;
const PAUSE_ID_12: u32 = 0x0c;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_off(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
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

/// Push `id` on the pause flag stack (`gp-0x69c` depth, `gp-0x6a0` cached mask, `0x5366e8` ids).
fn push_pause(c: &mut Cpu, id: u32) {
    let depth = c.lw(gp_off(c, GP_PAUSE_DEPTH));
    let next = sx((depth as u32).wrapping_add(1));
    let mask = c.lw(PAUSE_FLAG_TABLE.wrapping_add(id.wrapping_shl(2)));
    let slot = PAUSE_STACK.wrapping_add((next as u32).wrapping_shl(2));
    c.sw(gp_off(c, GP_PAUSE_MASK), mask);
    c.sw(slot, id as u64);
    c.sw(gp_off(c, GP_PAUSE_DEPTH), next);
}

// --- cGameLoadState_OnWidgetCreated (0x0024_5598). ---------------------------------------------

/// `void cGameLoadState_OnWidgetCreated(self, widget)` (0x245598): tell the BE interface about
/// the widget, then run the QP or MP setup hook depending on the world-mode byte (`2` runs the
/// MP setup 0x246278, every other value the QP setup 0x2464e8) with the whole incoming self and
/// widget lanes.
pub fn c_game_load_state_on_widget_created(c: &mut Cpu, self_full: u64, widget_full: u64) -> R<()> {
    let be = call_full(c, BE_GET_INSTANCE, [0; 8])?;
    let _ = call_full(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let mode = c.lb(WORLD_MODE_BYTE);
    if mode == 2 {
        call_full(
            c,
            GAME_LOAD_STATE_SETUP_MP,
            [self_full, widget_full, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(
            c,
            GAME_LOAD_STATE_SETUP_QP,
            [self_full, widget_full, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- Load-state destructors. -------------------------------------------------------------------

/// Shared deleting-destructor body for the three load states: republish the class vtable at
/// `this + 8` and call `UIState_dtor(this, flags)` with both whole incoming lanes.
fn load_state_dtor(c: &mut Cpu, this_full: u64, flags_full: u64, vtable: u32) -> R<()> {
    c.sw(
        (this_full as u32).wrapping_add(STATE_VTABLE_FIELD),
        vtable as u64,
    );
    call_full(c, UI_STATE_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void cGameLoadStateOutLodge_dtor(self, flags)` (0x245600).
pub fn c_game_load_state_out_lodge_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    load_state_dtor(c, this_full, flags_full, OUT_LODGE_VTABLE)
}

/// `void cGameLoadStateConquer_dtor(self, flags)` (0x245708).
pub fn c_game_load_state_conquer_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    load_state_dtor(c, this_full, flags_full, CONQUER_VTABLE)
}

/// `void cFELoadHintState_dtor(self, flags)` (0x245928).
pub fn c_fe_load_hint_state_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    load_state_dtor(c, this_full, flags_full, LOAD_HINT_STATE_VTABLE)
}

// --- cGameLoadStateOutLodge_Init (0x0024_5628). ------------------------------------------------

/// Shared screen-initialisation body of the load states: hash `tag` (capturing the engine
/// before the call), create the screen through the UI engine with the whole self lane and the
/// whole hash result, store it at `self + 0x40`, and play frame 0 when the screen is non-null
/// (whole 64-bit test).
fn ui_init_screen(c: &mut Cpu, this_full: u64, tag: u32) -> R<()> {
    let low = this_full as u32;
    let engine = c.lw(low.wrapping_add(STATE_ENGINE));
    let hash = call_full(c, STR_HASH, [tag as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let screen = call_full(
        c,
        UI_ENGINE_ADD_SCREEN,
        [engine, this_full, hash, 0, 0, 0, 0, 0],
    )?;
    c.sw(low.wrapping_add(STATE_SCREEN), screen);
    if screen != 0 {
        call_full(c, UI_SCREEN_PLAY_FRAME, [screen, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void cGameLoadStateOutLodge_Init(self)` (0x245628).
pub fn c_game_load_state_out_lodge_init(c: &mut Cpu, this_full: u64) -> R<()> {
    ui_init_screen(c, this_full, OUT_LODGE_HASH)
}

// --- Load-state hint transitions. --------------------------------------------------------------

/// Shared `TransitionIn` body of the load states: look the hint object up by hash on the
/// screen at `self + 0x40`, and when found put the timer percentage text into it (the line is
/// an owned value, see `ssxappdtor::set_hint_text`); returns 0.
fn load_state_transition_in(c: &mut Cpu, this_full: u64) -> R<u64> {
    let hash = call_full(c, STR_HASH, [HINT_LOOKUP_NAME as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let screen = c.lw((this_full as u32).wrapping_add(STATE_SCREEN));
    let obj = call_full(c, UI_SCREEN_FIND_OBJECT, [screen, hash, 0, 0, 0, 0, 0, 0])?;
    if obj != 0 {
        let clock = c.lw(gp_off(c, GP_APP_MAN));
        let raw = c.lw((clock as u32).wrapping_add(APP_MAN_TIMER)) as u32;
        set_hint_text(c, obj, raw)?;
    }
    Ok(0)
}

/// `int cGameLoadStateOutLodge_TransitionIn(self)` (0x245698).
pub fn c_game_load_state_out_lodge_transition_in(c: &mut Cpu, this_full: u64) -> R<u64> {
    load_state_transition_in(c, this_full)
}

/// `int cGameLoadStateConquer_TransitionIn(self)` (0x2458b8).
pub fn c_game_load_state_conquer_transition_in(c: &mut Cpu, this_full: u64) -> R<u64> {
    load_state_transition_in(c, this_full)
}

// --- ValuePair setters. ------------------------------------------------------------------------

/// `void ValuePair_SetFirst(ValuePair* p, int v)` (0x244400): `p->first = v` (`cInput::setPad`:
/// the typed input when one lives at `p`, else the guest word).
pub fn value_pair_set_first(c: &mut Cpu, this_full: u64, value: u64) {
    with_input(c, this_full as u32, |i| i.pad = value as u32);
}

/// `void ValuePair_SetSecond(ValuePair* p, int v)` (0x244408): `p->second = v` (`cInput::setMap`:
/// the typed input when one lives at `p`, else the guest word).
pub fn value_pair_set_second(c: &mut Cpu, this_full: u64, value: u64) {
    with_input(c, this_full as u32, |i| i.map = value as u32);
}

// --- Load-screen constructors. -----------------------------------------------------------------

/// Shared constructor tail: the base `AppModule` constructor gets the whole incoming self,
/// then install `vtable` at `+0` and clear the four word fields; returns the whole self.
fn app_screen_ctor(c: &mut Cpu, this_full: u64, vtable: u32) -> R<u64> {
    let low = this_full as u32;
    call_full(c, APP_MODULE_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(low.wrapping_add(APP_UI), 0);
    c.sw(low, vtable as u64);
    c.sw(low.wrapping_add(LOAD_SCREEN_TEX0), 0);
    c.sw(low.wrapping_add(LOAD_SCREEN_TEX1), 0);
    Ok(this_full)
}

/// `cLoadScreen_cLoadScreen(self)` (0x243b18; `AppModuleVt47d818_ctor`): base constructor,
/// vtable `0x47d818` at `+0`, zero word at `+0xc`; returns the whole self.
pub fn app_module_vt47d818_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let low = this_full as u32;
    call_full(c, APP_MODULE_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(low.wrapping_add(APP_UI), 0);
    c.sw(low, C_LOAD_SCREEN_VTABLE as u64);
    Ok(this_full)
}

/// `cGameLoadScreen_cGameLoadScreen(self)` (0x243bb0): base constructor, vtable `0x47d788` at
/// `+0`, zero words at `+0xc`, `+0x10`, `+0x14`; returns the whole self.
pub fn c_game_load_screen_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    app_screen_ctor(c, this_full, C_GAME_LOAD_SCREEN_VTABLE)
}

/// `cFELoadScreen_cFELoadScreen(self)` (0x243c30): base constructor, vtable `0x47d740` at `+0`,
/// zero words at `+0xc`, `+0x10`, `+0x14`; returns the whole self.
pub fn cfe_load_screen_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    app_screen_ctor(c, this_full, C_FE_LOAD_SCREEN_VTABLE)
}

// --- GMHandler_CallHook78 (0x0024_4770). -------------------------------------------------------

/// `void GMHandler_CallHook78(this)` (0x244770): load the hook pointer at `this + 0x78` and
/// call it with the incoming self lane (the old body leaves `a0` live through the call).
pub fn gm_handler_call_hook78(c: &mut Cpu, this_full: u64) -> R<()> {
    let target = c.lw((this_full as u32).wrapping_add(GM_HOOK_FIELD)) as u32;
    call_full(c, target, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameStateFinish_ClearFlag40 (0x0024_4880). -----------------------------------------------

/// `void GameStateFinish_ClearFlag40(this)` (0x244880): clear the word at `+0x40`.
pub fn game_state_finish_clear_flag40(c: &mut Cpu, this_full: u64) {
    c.sw((this_full as u32).wrapping_add(GAME_STATE_FLAG40), 0);
}

// --- GameModule_WaitViewsReady (0x0024_4888). -------------------------------------------------

/// `int GameModule_WaitViewsReady(this)` (0x244888): focus the view manager's stream
/// (`0x22e8b8` on `self + 0x84`), return 0 immediately when `self + 0x9c` is nonzero, otherwise
/// ask whether the views are ready (`0x22e920` on the reloaded `self + 0x84`): nonzero returns 1;
/// zero sets both `+0x9c` and `+0xa0` to 1 and returns 0.
pub fn game_module_wait_views_ready(c: &mut Cpu, this_full: u64) -> R<u64> {
    let low = this_full as u32;
    let view_man = sx(c.read_object::<GameModule, _>(low, |g| g.view_man));
    call_full(
        c,
        VIEW_MAN_UPDATE_STREAM_FOCUS,
        [view_man, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if sx(c.read_object::<GameModule, _>(low, |g| g.stream_paused as u32)) != 0 {
        return Ok(0);
    }
    let view_man = sx(c.read_object::<GameModule, _>(low, |g| g.view_man));
    let ready = call_full(c, VIEW_MAN_IS_STREAM_READY, [view_man, 0, 0, 0, 0, 0, 0, 0])?;
    if ready != 0 {
        return Ok(1);
    }
    c.object::<GameModule>(low).flush_streamer = 1;
    c.object::<GameModule>(low).stream_paused = 1;
    Ok(0)
}

// --- cGameComm_UpdateIfActive / NetConn_IdleIfActive. -----------------------------------------

/// `void cGameComm_UpdateIfActive()` (0x245118): run `cGameComm_update` on the object at
/// `gp - 0x204` when there is one.
pub fn cgame_comm_update_if_active(c: &mut Cpu) -> R<()> {
    let comm = c.lw(gp_off(c, GP_GAME_COMM));
    if comm != 0 {
        call_full(c, GAME_COMM_UPDATE, [comm, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void NetConn_IdleIfActive()` (0x245140): call `NetConnIdle()` when the connection at
/// `gp - 0x238` exists; returns the loaded zero word on the skip path or the callee's whole
/// `v0` on the call path.
pub fn netconn_idle_if_active(c: &mut Cpu) -> R<u64> {
    let conn = c.lw(gp_off(c, GP_COMM_SYSTEM));
    if conn != 0 {
        call_full(c, NET_CONN_IDLE, [0; 8])?;
        return Ok(c.g[V0][0]);
    }
    Ok(0)
}

// --- AppModule_PollExitRequest (0x0024_5168). -------------------------------------------------

/// `int AppModule_PollExitRequest(this)` (0x245168): advance the fade (`0x231d18` with the
/// whole self lane), then report 0 (and set the flag at `this + 8`) while the world at
/// `gp - 0x848` has its flag at `+4` set; otherwise report 1.
pub fn app_module_poll_exit_request(c: &mut Cpu, this_full: u64) -> R<u64> {
    let low = this_full as u32;
    call_full(c, APP_MODULE_UPDATE_FADE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let world = c.lw(gp_off(c, GP_WORLD));
    let flag = c.lw((world as u32).wrapping_add(4));
    if flag != 0 {
        c.sw(low.wrapping_add(APP_POLL_FLAG), 1);
        Ok(0)
    } else {
        Ok(1)
    }
}

// --- GameModule_ResetAllRiders (0x0024_51B0). -------------------------------------------------

/// `void GameModule_ResetAllRiders(this)` (0x2451b0): walk the `this + 0xc` list's entries at
/// `list + 0x28` (count at `list + 0x78`, re-read after every callback), find each entry's
/// rider at `entry + 0x6c0` and call its virtual reset slot (`rider + 0x9c`, `this = entry +
/// lh(rider + 0x98)`) with the whole entry lane in `a1`. Returns the initial list pointer on
/// the empty/negative-count path, or 0 after the loop's false compare.
pub fn game_module_reset_all_riders(c: &mut Cpu, this_full: u64) -> R<u64> {
    let low = this_full as u32;
    let list_word = sx(c.read_object::<GameModule, _>(low, |g| g.ai));
    let count = sx(c.read_object::<Ai, _>(list_word as u32, |a| a.riders_allocated as u32));
    if (count as i64) <= 0 {
        return Ok(list_word);
    }
    let mut list_low = sx(c.read_object::<GameModule, _>(low, |g| g.ai)) as u32;
    let mut index: u32 = 0;
    loop {
        let offset = index.wrapping_shl(2);
        index = index.wrapping_add(1);
        // `ai.riders` holds six slots; the game never counts past them.
        let slot = (offset >> 2) as usize;
        if slot >= 6 {
            let pc = c.pc;
            (c.hooks.fatal)(
                c,
                pc,
                "GameModule_ResetAllRiders: rider index past Ai.riders",
            );
            return Ok(0);
        }
        let entry = sx(c.read_object::<Ai, _>(list_low, |a| a.riders[slot]));
        let entry_low = entry as u32;
        let rider = c.lw(entry_low.wrapping_add(ENTRY_RIDER));
        let rider_low = rider as u32;
        let delta = c.lh(rider_low.wrapping_add(RIDER_DELTA));
        let target = c.lw(rider_low.wrapping_add(RIDER_RESET_SLOT)) as u32;
        let call_this = sx(entry_low.wrapping_add(delta as u32));
        call_full(c, target, [call_this, entry, 0, 0, 0, 0, 0, 0])?;
        let list_now = sx(c.read_object::<GameModule, _>(low, |g| g.ai));
        let count_now = sx(c.read_object::<Ai, _>(list_now as u32, |a| a.riders_allocated as u32));
        let more = (sx(index) as i64) < (count_now as i64);
        if !more {
            return Ok(0);
        }
        list_low = sx(c.read_object::<GameModule, _>(low, |g| g.ai)) as u32;
        if crate::events::event_due(c) {
            crate::events::deliver_event_here(c, 0x0024_51d8);
        }
    }
}

// --- cFEStateProgressive_dtor (0x0024_5228). --------------------------------------------------

/// `void cFEStateProgressive_dtor(self, flags)` (0x245228): forward both whole incoming lanes
/// to `UIState_dtor`.
pub fn cfe_state_progressive_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    call_full(c, UI_STATE_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameModule_UpdateSections (0x0024_4A40). -------------------------------------------------

/// `int GameModule_UpdateSections(self)` (0x244a40): when the stream and the sections are both
/// ready, unpause the stream, run the world (`0x3a6928`) and section (`0x22d8d8`) updates and
/// return 1. Otherwise update the world and views, update the sections (after a state change)
/// when the sections are not ready, pause the stream, set the flush flag when the views are
/// still not ready, clear the state's flush flag after flushing (graphics slot `+0x9c`, view
/// focus, cache active pages), and return 0.
pub fn game_module_update_sections(c: &mut Cpu, this_full: u64) -> R<u64> {
    let low = this_full as u32;
    let views = sx(c.read_object::<GameModule, _>(low, |g| g.view_man));
    let stream_ready = call_full(c, VIEW_MAN_IS_STREAM_READY, [views, 0, 0, 0, 0, 0, 0, 0])?;
    let ready = if stream_ready != 0 {
        let sections = sx(c.read_object::<GameModule, _>(low, |g| g.section_man));
        c.lw((sections as u32).wrapping_add(MODULE_SECTIONS_READY)) != 0
    } else {
        false
    };
    let world = c.read_object::<GameModule, _>(low, |g| g.world);
    if ready {
        let cache = world_cache(c, world);
        set_reader_throttled(c, cache, true);
        c.object::<GameModule>(low).stream_paused = 0;
        let world = sx(c.read_object::<GameModule, _>(low, |g| g.world));
        c.object::<GameModule>(low).flush_streamer = 0;
        call_full(c, WORLD_UPDATE, [world, 0, 0, 0, 0, 0, 0, 0])?;
        let sections = sx(c.read_object::<GameModule, _>(low, |g| g.section_man));
        call_full(c, SECTION_MAN_UPDATE, [sections, 0, 0, 0, 0, 0, 0, 0])?;
        return Ok(1);
    }

    let cache = world_cache(c, world);
    set_reader_throttled(c, cache, false);
    let world = sx(c.read_object::<GameModule, _>(low, |g| g.world));
    call_full(c, WORLD_UPDATE, [world, 0, 0, 0, 0, 0, 0, 0])?;
    let views = sx(c.read_object::<GameModule, _>(low, |g| g.view_man));
    call_full(c, VIEW_MAN_UPDATE_ALL, [views, 0, 0, 0, 0, 0, 0, 0])?;
    let sections = sx(c.read_object::<GameModule, _>(low, |g| g.section_man));
    if c.lw((sections as u32).wrapping_add(MODULE_SECTIONS_READY)) == 0 {
        call_full(c, PROCESS_STATE_CHANGE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        let sections_now = sx(c.read_object::<GameModule, _>(low, |g| g.section_man));
        call_full(c, SECTION_MAN_UPDATE, [sections_now, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let paused = sx(c.read_object::<GameModule, _>(low, |g| g.stream_paused as u32)) != 0;
    if !paused {
        let views = sx(c.read_object::<GameModule, _>(low, |g| g.view_man));
        let view_ready = call_full(c, VIEW_MAN_IS_STREAM_READY, [views, 0, 0, 0, 0, 0, 0, 0])?;
        if view_ready == 0 {
            c.object::<GameModule>(low).flush_streamer = 1;
        }
    }
    let flush_flag = sx(c.read_object::<GameModule, _>(low, |g| g.flush_streamer as u32));
    c.object::<GameModule>(low).stream_paused = 1;
    if flush_flag != 0 {
        let gfx = c.lw(gp_off(c, GP_GRAPHICS_MAN));
        let vtbl = c.lw((gfx as u32).wrapping_add(GRAPHICS_VTABLE_FIELD));
        let delta = c.lh((vtbl as u32).wrapping_add(GRAPHICS_FLUSH_DELTA));
        let method = c.lw((vtbl as u32).wrapping_add(GRAPHICS_FLUSH_SLOT)) as u32;
        let this = sx((gfx as u32).wrapping_add(delta as u32));
        call_full(c, method, [this, 0, 0, 0, 0, 0, 0, 0])?;
        let views = sx(c.read_object::<GameModule, _>(low, |g| g.view_man));
        call_full(
            c,
            VIEW_MAN_UPDATE_STREAM_FOCUS,
            [views, 0, 0, 0, 0, 0, 0, 0],
        )?;
        let world = c.read_object::<GameModule, _>(low, |g| g.world);
        let cache = sx(world_cache(c, world));
        call_full(c, WORLD_CACHE_FLUSH, [cache, 0, 0, 0, 0, 0, 0, 0])?;
        c.object::<GameModule>(low).flush_streamer = 0;
    }
    Ok(0)
}

// --- cFEStateProgressive_OnWidgetAction (0x0024_52D8). ----------------------------------------

/// Allocate a `0x50`-byte UI state with the class vtable and flag byte, construct it with the
/// engine captured before construction, then push it on `engine->mStateStack` (`engine+0x18`
/// after re-reading the engine).
fn progressive_push_state(c: &mut Cpu, this_low: u32, flag: u8) -> R<()> {
    let alloc = call_full(
        c,
        MEM_ALLOC,
        [0x50, PROGRESSIVE_ALLOC_TAG as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let engine = c.lw(this_low.wrapping_add(STATE_ENGINE));
    call_full(c, UI_STATE_CTOR, [alloc, engine, 0, 0, 0, 0, 0, 0])?;
    let engine2 = c.lw(this_low.wrapping_add(STATE_ENGINE));
    let alloc_low = alloc as u32;
    c.sw(
        alloc_low.wrapping_add(UI_STATE_VTABLE_FIELD),
        PROGRESSIVE_STATE_VTABLE as u64,
    );
    c.sb(alloc_low.wrapping_add(UI_STATE_FLAG), flag as u64);
    let stack = sx((engine2 as u32).wrapping_add(UI_ENGINE_STACK));
    call_full(c, UI_STATE_MGR_PUSH, [stack, alloc, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void cFEStateProgressive_OnWidgetAction(self, msg, type)` (0x2452d8): ignore a null message
/// (whole lane) and every type except 5. For type 5, hash the string "yes" and compare it with
/// the message's word at `+0x38` (whole lane): a match pushes the state with flag 0 and calls
/// the graphics manager's frame slot (`vt[+0x40]`) with `1`; otherwise it pushes the state with
/// flag 1. Returns `Some(v0)` where the old body leaves a value (5 on the wrong-type path, the
/// last callee's result on type 5), or `None` when the null-message path leaves `v0` untouched.
pub fn fe_state_progressive_on_widget_action(
    c: &mut Cpu,
    this_full: u64,
    msg_full: u64,
    kind_full: u64,
) -> R<Option<u64>> {
    if msg_full == 0 {
        return Ok(None);
    }
    if kind_full != 5 {
        return Ok(Some(5));
    }
    let this_low = this_full as u32;
    let msg_low = msg_full as u32;
    let item_hash = c.lw(msg_low.wrapping_add(MESSAGE_HASH));
    let yes_hash = call_full(c, STR_HASH, [PROGRESSIVE_YES as u64, 0, 0, 0, 0, 0, 0, 0])?;
    if item_hash == yes_hash {
        progressive_push_state(c, this_low, 0)?;
        let gfx = c.lw(gp_off(c, GP_GRAPHICS_MAN_SLOT));
        let vtbl = c.lw((gfx as u32).wrapping_add(GRAPHICS_VTABLE_FIELD));
        let delta = c.lh((vtbl as u32).wrapping_add(GRAPHICS_FRAME_DELTA));
        let method = c.lw((vtbl as u32).wrapping_add(GRAPHICS_FRAME_SLOT)) as u32;
        let this = sx((gfx as u32).wrapping_add(delta as u32));
        call_full(c, method, [this, 1, 0, 0, 0, 0, 0, 0])?;
    } else {
        progressive_push_state(c, this_low, 1)?;
    }
    Ok(Some(c.g[V0][0]))
}

// --- GameModule_UpdatePauseAndUI (0x0024_4B48). -----------------------------------------------

/// The final update pass reached from the pause-request branches: capture the pause flag
/// (`mask_loaded & 1`), update the UI engine and check whether the pause menu is open, update
/// playback, re-check the active UI, and return 0 unless the UI was already paused and is still
/// paused (`mask & 1` re-read from `gp - 0x6a0`).
fn update_ui_finish(c: &mut Cpu, low: u32, mask_loaded: u64) -> R<u64> {
    let ui = sx(c.read_object::<GameModule, _>(low, |g| g.ui_engine));
    let was_paused = mask_loaded & 1;
    call_full(c, UI_ENGINE_UPDATE, [ui, 0, 0, 0, 0, 0, 0, 0])?;
    let open = call_full(c, GAME_UI_IS_PAUSE_MENU_OPEN, [0; 8])?;
    if open != 0 {
        return Ok(0);
    }
    let playback = sx(c.read_object::<GameModule, _>(low, |g| g.playback_man));
    call_full(c, PLAYBACK_UPDATE, [playback, 0, 0, 0, 0, 0, 0, 0])?;
    let fa4 = sx(c.read_object::<GameModule, _>(low, |g| g.menu_sys));
    let active = call_full(c, GAME_UI_ACTIVE_CHECK, [fa4, 0, 0, 0, 0, 0, 0, 0])?;
    if active != 0 {
        return Ok(0);
    }
    if was_paused == 0 {
        return Ok(1);
    }
    let current = c.lw(gp_off(c, GP_PAUSE_MASK));
    if current & 1 == 0 { Ok(0) } else { Ok(1) }
}

/// A word of the menu-queue entry the pop answered: the entry lies inside the typed queue (any
/// other address reads the guest word).
fn entry_word(c: &mut Cpu, entry: u32, field: u32) -> u64 {
    let at = entry.wrapping_add(field);
    c.peek_span(at, 4, |c| c.lw(at))
}

/// `bool GameModule_UpdatePauseAndUI(self)` (0x244b48): the per-frame UI update. Returns 1
/// when the game should simulate this frame, 0 otherwise.
pub fn game_module_update_pause_and_ui(c: &mut Cpu, this_full: u64) -> R<u64> {
    let low = this_full as u32;
    call_full(c, GAME_UI_UPDATE, [0; 8])?;
    let fa4 = sx(c.read_object::<GameModule, _>(low, |g| g.menu_sys));
    let active = call_full(c, GAME_UI_ACTIVE_CHECK, [fa4, 0, 0, 0, 0, 0, 0, 0])?;
    let mut pending_word = c.lw(gp_off(c, GP_PENDING_PAUSE));
    if active == 0 {
        let script = c.read_object::<GameModule, _>(low, |g| g.wscript_man);
        let queue = script.wrapping_add(MENU_QUEUE);
        let (current, next) = read_menu_queue(c, queue, |q| (q.current, q.next));
        if current != next {
            let msg = call_full(c, SCRIPT_QUEUE_POP, [sx(queue), 0, 0, 0, 0, 0, 0, 0])?;
            let msg_low = msg as u32;
            let kind = entry_word(c, msg_low, ENTRY_CMD);
            if kind == 8 {
                call_full(c, GAME_UI_OPEN_SCREEN, [0x1d, 0, 0, 0, 0, 0, 0, 0])?;
                push_pause(c, PAUSE_ID_3);
                let audio = call_full(c, AUDIO_GET_INSTANCE, [0; 8])?;
                c.f[12] = 0x3f80_0000;
                call_full(c, AUDIO_FADE, [audio, 4, 0, 0, 0, 0, 0, 0])?;
                return Ok(0);
            }
            if kind == 9 {
                let script_now = sx(c.read_object::<GameModule, _>(low, |g| g.wscript_man));
                let mission = entry_word(c, msg_low, ENTRY_MISSION_ID);
                let being = entry_word(c, msg_low, ENTRY_BEING);
                call_full(c, SCRIPT_CALL, [script_now, mission, 5, being, 0, 0, 0, 0])?;
                let ui = sx(c.read_object::<GameModule, _>(low, |g| g.ui_engine));
                let stack = sx((ui as u32).wrapping_add(UI_ENGINE_STACK));
                let hash = call_full(
                    c,
                    STR_HASH,
                    [PROGRESSIVE_FIND_NAME as u64, 0, 0, 0, 0, 0, 0, 0],
                )?;
                let state = call_full(c, UI_STATE_FIND, [stack, hash, 0, 0, 0, 0, 0, 0])?;
                if state != 0 {
                    let script_man = c.lw(gp_off(c, GP_SCRIPT_MAN));
                    let queue = sx((script_man as u32).wrapping_add(MENU_QUEUE));
                    call_full(c, SCRIPT_QUEUE_POP_ONE, [queue, 0, 0, 0, 0, 0, 0, 0])?;
                    return Ok(0);
                }
                call_full(c, GAME_UI_OPEN_SCREEN, [0x1e, 0, 0, 0, 0, 0, 0, 0])?;
                push_pause(c, PAUSE_ID_3);
                let ui = sx(c.read_object::<GameModule, _>(low, |g| g.ui_engine));
                call_full(c, UI_ENGINE_UPDATE, [ui, 0, 0, 0, 0, 0, 0, 0])?;
                return Ok(0);
            }
        }
        pending_word = c.lw(gp_off(c, GP_PENDING_PAUSE));
    }

    // `not v0` is zero only when the pending word was all ones; otherwise the pending
    // overlay block runs.
    let inverted = !pending_word;
    if inverted != 0 {
        call_full(c, GAME_UI_OPEN_SCREEN, [0x22, 0, 0, 0, 0, 0, 0, 0])?;
        push_pause(c, PAUSE_ID_12);
        c.sw(gp_off(c, GP_PENDING_PAUSE), 0xffff_ffffu32 as u64);
        let audio = call_full(c, AUDIO_GET_INSTANCE, [0; 8])?;
        call_full(c, AUDIO_STOP, [audio, 0, 0, 0, 0, 0, 0, 0])?;
        return Ok(0);
    }

    let fa4 = sx(c.read_object::<GameModule, _>(low, |g| g.menu_sys));
    let active2 = call_full(c, GAME_UI_ACTIVE_CHECK, [fa4, 0, 0, 0, 0, 0, 0, 0])?;
    if active2 != 0 {
        let ui = sx(c.read_object::<GameModule, _>(low, |g| g.ui_engine));
        call_full(c, UI_ENGINE_UPDATE, [ui, 0, 0, 0, 0, 0, 0, 0])?;
        let fa4 = sx(c.read_object::<GameModule, _>(low, |g| g.menu_sys));
        call_full(c, GAME_UI_DEACTIVATE, [fa4, 0, 0, 0, 0, 0, 0, 0])?;
        return Ok(0);
    }

    let pause_req = call_full(c, GAME_MODULE_CHECK_PAUSE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let mut mask_loaded = c.lw(gp_off(c, GP_PAUSE_MASK));
    if pause_req == 0 {
        return update_ui_finish(c, low, mask_loaded);
    }
    let replay = sx(c.read_object::<GameModule, _>(low, |g| g.replay));
    let replay_count = replay_state(c, replay as u32) as i32 as i64;
    let small = if replay_count == 0 {
        0u64
    } else {
        (replay_count < 10) as u64
    };
    mask_loaded = c.lw(gp_off(c, GP_PAUSE_MASK));
    if small != 0 {
        return update_ui_finish(c, low, mask_loaded);
    }
    let playback = sx(c.read_object::<GameModule, _>(low, |g| g.playback_man));
    let playback_flag = c.lw((playback as u32).wrapping_add(PLAYBACK_PAUSED)) ^ 1;
    mask_loaded = c.lw(gp_off(c, GP_PAUSE_MASK));
    if playback_flag == 0 {
        return update_ui_finish(c, low, mask_loaded);
    }
    let can_open = call_full(c, GAME_UI_CAN_OPEN_PAUSE_MENU, [0; 8])?;
    mask_loaded = c.lw(gp_off(c, GP_PAUSE_MASK));
    if can_open == 0 {
        return update_ui_finish(c, low, mask_loaded);
    }

    let pad = c.lw(gp_off(c, GP_PAD_QUEUE));
    call_full(c, PAD_QUEUE_HANDLE_326AE0, [pad, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, GAME_UI_OPEN_PAUSE_MENU, [0; 8])?;
    push_pause(c, PAUSE_ID_2);
    let ui = sx(c.read_object::<GameModule, _>(low, |g| g.ui_engine));
    let byte = (c.read_object::<GameModule, _>(low, |g| g.pause_owner) as u32 & 0xff) as u64;
    let node = c.lw((ui as u32).wrapping_add(UI_NODE));
    let vtbl = c.lw((node as u32).wrapping_add(NODE_VTABLE));
    let delta = c.lh((vtbl as u32).wrapping_add(UI_NODE_ACTION_DELTA));
    let method = c.lw((vtbl as u32).wrapping_add(UI_NODE_ACTION_SLOT)) as u32;
    let adjusted = sx((node as u32).wrapping_add(delta as u32));
    call_full(c, method, [adjusted, byte, 0, 0, 0, 0, 0, 0])?;
    let audio = call_full(c, AUDIO_GET_INSTANCE, [0; 8])?;
    call_full(c, AUDIO_SCREEN_OPEN, [audio, 0, 0, 0, 0, 0, 0, 0])?;
    let audio = call_full(c, AUDIO_GET_INSTANCE, [0; 8])?;
    call_full(c, AUDIO_SCREEN_CLOSE, [audio, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(0)
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn done_opt_u64(c: &mut Cpu, ra: u64, r: R<Option<u64>>) {
    if let Ok(v) = r {
        if let Some(v) = v {
            c.g[V0][0] = v;
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_game_load_state_on_widget_created(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_state_on_widget_created(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_game_load_state_out_lodge_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_state_out_lodge_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_game_load_state_out_lodge_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_state_out_lodge_init(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_load_state_out_lodge_transition_in(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_state_out_lodge_transition_in(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_game_load_state_conquer_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_state_conquer_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_game_load_state_conquer_transition_in(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_state_conquer_transition_in(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_fe_load_hint_state_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_fe_load_hint_state_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_value_pair_set_first(c: &mut Cpu) {
    value_pair_set_first(c, arg64(c, 0), arg64(c, 1));
    ret(c);
}

fn a_value_pair_set_second(c: &mut Cpu) {
    value_pair_set_second(c, arg64(c, 0), arg64(c, 1));
    ret(c);
}

fn a_app_module_vt47d818_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = app_module_vt47d818_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_game_load_screen_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_screen_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_cfe_load_screen_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cfe_load_screen_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_gm_handler_call_hook78(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler_call_hook78(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_game_state_finish_clear_flag40(c: &mut Cpu) {
    game_state_finish_clear_flag40(c, arg64(c, 0));
    ret(c);
}

fn a_game_module_wait_views_ready(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_wait_views_ready(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_cgame_comm_update_if_active(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cgame_comm_update_if_active(c);
    done_void(c, ra, r);
}

fn a_netconn_idle_if_active(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = netconn_idle_if_active(c);
    done_u64(c, ra, r);
}

fn a_app_module_poll_exit_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = app_module_poll_exit_request(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_game_module_reset_all_riders(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_reset_all_riders(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_cfe_state_progressive_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cfe_state_progressive_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_game_module_update_sections(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_update_sections(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_fe_state_progressive_on_widget_action(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fe_state_progressive_on_widget_action(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_opt_u64(c, ra, r);
}

fn a_game_module_update_pause_and_ui(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_update_pause_and_ui(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0024_5698,
        a_c_game_load_state_out_lodge_transition_in,
        "cGameLoadStateOutLodge_TransitionIn",
    ),
    (
        0x0024_58b8,
        a_c_game_load_state_conquer_transition_in,
        "cGameLoadStateConquer_TransitionIn",
    ),
    (
        0x0024_5598,
        a_c_game_load_state_on_widget_created,
        "cGameLoadState_OnWidgetCreated",
    ),
    (
        0x0024_5600,
        a_c_game_load_state_out_lodge_dtor,
        "cGameLoadStateOutLodge_dtor",
    ),
    (
        0x0024_5628,
        a_c_game_load_state_out_lodge_init,
        "cGameLoadStateOutLodge_Init",
    ),
    (
        0x0024_5708,
        a_c_game_load_state_conquer_dtor,
        "cGameLoadStateConquer_dtor",
    ),
    (
        0x0024_5928,
        a_c_fe_load_hint_state_dtor,
        "cFELoadHintState_dtor",
    ),
    (0x0024_4400, a_value_pair_set_first, "ValuePair_SetFirst"),
    (0x0024_4408, a_value_pair_set_second, "ValuePair_SetSecond"),
    (
        0x0024_3b18,
        a_app_module_vt47d818_ctor,
        "AppModuleVt47d818_ctor",
    ),
    (
        0x0024_3bb0,
        a_c_game_load_screen_ctor,
        "cGameLoadScreen_ctor",
    ),
    (0x0024_3c30, a_cfe_load_screen_ctor, "cFELoadScreen_ctor"),
    (
        0x0024_4770,
        a_gm_handler_call_hook78,
        "GMHandler_CallHook78",
    ),
    (
        0x0024_4880,
        a_game_state_finish_clear_flag40,
        "GameStateFinish_ClearFlag40",
    ),
    (
        0x0024_4888,
        a_game_module_wait_views_ready,
        "GameModule_WaitViewsReady",
    ),
    (
        0x0024_5118,
        a_cgame_comm_update_if_active,
        "cGameComm_UpdateIfActive",
    ),
    (
        0x0024_5140,
        a_netconn_idle_if_active,
        "NetConn_IdleIfActive",
    ),
    (
        0x0024_5168,
        a_app_module_poll_exit_request,
        "AppModule_PollExitRequest",
    ),
    (
        0x0024_51b0,
        a_game_module_reset_all_riders,
        "GameModule_ResetAllRiders",
    ),
    (
        0x0024_5228,
        a_cfe_state_progressive_dtor,
        "cFEStateProgressive_dtor",
    ),
    (
        0x0024_4a40,
        a_game_module_update_sections,
        "GameModule_UpdateSections",
    ),
    (
        0x0024_52d8,
        a_fe_state_progressive_on_widget_action,
        "cFEStateProgressive_OnWidgetAction",
    ),
    (
        0x0024_4b48,
        a_game_module_update_pause_and_ui,
        "GameModule_UpdatePauseAndUI",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use crate::ssx3_ee;
    use crate::ssxappdtor::hint_fixture;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::input::Input;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::MissionMenuQueue;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`).
    const GATE: u32 = DATA + 0x3640;
    const MAGIC: u32 = 0x5e24_0035;

    /// This module's private fixture range: `DATA + 0x140_0000 .. DATA + 0x144_0000`.
    const F: u32 = DATA + 0x140_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x200;

    const CFG_HASH: u32 = 0x00;
    const CFG_BE: u32 = 0x08;
    const CFG_IFACE: u32 = 0x10;
    const CFG_SCREEN: u32 = 0x18;
    const CFG_OBJ: u32 = 0x20;
    const CFG_MSG: u32 = 0x28;
    const CFG_ALLOC: u32 = 0x30;
    const CFG_AUDIO: u32 = 0x38;
    const CFG_FIND_STATE: u32 = 0x40;
    const CFG_PAUSE_REQ: u32 = 0x48;
    const CFG_PAUSE_OPEN: u32 = 0x50;
    const CFG_CAN_PAUSE: u32 = 0x58;
    const CFG_NET_IDLE: u32 = 0x60;
    const CFG_HASH_MUT_ADDR: u32 = 0x68;
    const CFG_HASH_MUT_VAL: u32 = 0x6c;
    const CFG_FOCUS_MUT_ADDR: u32 = 0x70;
    const CFG_FOCUS_MUT_VAL: u32 = 0x74;
    const CFG_SECTION_MUT_ADDR: u32 = 0x78;
    const CFG_SECTION_MUT_VAL: u32 = 0x7c;
    const CFG_CTOR_MUT_ADDR: u32 = 0x80;
    const CFG_CTOR_MUT_VAL: u32 = 0x84;
    const CFG_STATE_MUT_ADDR: u32 = 0x88;
    const CFG_STATE_MUT_VAL: u32 = 0x8c;
    const CFG_MASK_MUT_ADDR: u32 = 0x90;
    const CFG_MASK_MUT_VAL: u32 = 0x94;
    const CFG_READY_ANS: u32 = 0x100;
    const CFG_READY_N: u32 = 0x120;
    const CFG_ACTIVE_ANS: u32 = 0x128;
    const CFG_ACTIVE_N: u32 = 0x148;

    const SELF: u32 = F + 0x1000;
    const SELF2: u32 = F + 0x2000;
    const WORLD: u32 = F + 0x3000;
    const INNER: u32 = F + 0x4000;
    const SECTION: u32 = F + 0x5000;
    const SECTION2: u32 = F + 0x5800;
    const VIEW: u32 = F + 0x6000;
    const VIEW2: u32 = F + 0x7000;
    const GFX: u32 = F + 0x8000;
    const GFX_VT: u32 = F + 0x9200;
    const ENGINE: u32 = F + 0xa000;
    const ENGINE2: u32 = F + 0xa100;
    const MSG: u32 = F + 0xb000;
    const SCRIPT: u32 = F + 0xc000;
    const PLAYBACK: u32 = F + 0xd000;
    const UI: u32 = F + 0xe000;
    const NODE: u32 = F + 0xf000;
    const UI_VT: u32 = F + 0x10000;
    const APP: u32 = F + 0x11000;
    const REPLAY: u32 = F + 0x11800;
    const WSCRIPT: u32 = F + 0x12000;
    const PAD: u32 = F + 0x13000;
    const LIST: u32 = F + 0x14000;
    const LIST2: u32 = F + 0x14200;
    const ENTRY0: u32 = F + 0x15000;
    const RIDER0: u32 = F + 0x18000;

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

    fn whole_nonzero(r: &mut Rng, n: u32) -> u64 {
        match n % 5 {
            0 => 1,
            1 => 0x8000_0000_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            3 => 0x0000_0001_0000_0001,
            _ => full64(r) | 1,
        }
    }

    fn whole_any(r: &mut Rng, n: u32) -> u64 {
        match n % 5 {
            0 => 0,
            1 => 1,
            2 => 0x8000_0000_0000_0000,
            3 => 0xffff_ffff_0000_0001,
            _ => full64(r),
        }
    }

    fn delta_for(seed: u32) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (seed.wrapping_mul(0x9e37) as i16) & !3,
        }
    }

    fn apply_mut(c: &mut Cpu, addr_off: u32, val_off: u32) {
        let addr = c.bus.read32(CFG + addr_off);
        if addr != 0 {
            let val = c.bus.read32(CFG + val_off);
            c.bus.write32(addr, val);
        }
    }

    fn seq_answer(c: &mut Cpu, n_off: u32, ans_off: u32) -> u64 {
        let n = c.bus.read32(CFG + n_off);
        c.bus.write32(CFG + n_off, n.wrapping_add(1));
        let idx = (n as usize) & 3;
        c.bus.read64(CFG + ans_off + 8 * idx as u32)
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x200 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                    $c.pc = $c.g[RA][0] as u32;
                    for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
                        $c.g[r][0] = 0;
                    }
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_be_get s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_BE);
        };
        fake_be_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_IFACE);
        };
        fake_setup_qp s06 OVERRIDE_002464E8 f_002464e8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_setup_mp s06 OVERRIDE_00246278 f_00246278__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_ui_state_dtor s13 OVERRIDE_0039E390 f_0039e390__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_str_hash s10 OVERRIDE_00317670 f_00317670__generated |c| {
            apply_mut(c, CFG_HASH_MUT_ADDR, CFG_HASH_MUT_VAL);
            c.g[V0][0] = c.bus.read64(CFG + CFG_HASH);
        };
        fake_ui_add_screen s13 OVERRIDE_00397CC0 f_00397cc0__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_SCREEN);
        };
        fake_ui_play_frame s13 OVERRIDE_0039C870 f_0039c870__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_ui_find_object s13 OVERRIDE_0039D860 f_0039d860__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_OBJ);
        };
        fake_sprintf s08 OVERRIDE_002C27C0 f_002c27c0__generated |c| {
            // The typed side formats the hint line natively: run the real producer here and
            // leave its call out of the comparison (its text lands in the stack window).
            fakes::fold(c, ssx3_ee::s08::f_002c27c0__generated);
        };
        fake_ui_set_wide s13 OVERRIDE_003A0E90 f_003a0e90__generated |c| {
            hint_fixture::save_line(c, F + 0x300);
            c.g[V0][0] = 0;
        };
        fake_app_module_ctor s06 OVERRIDE_00231CD0 f_00231cd0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_view_focus s05 OVERRIDE_0022E8B8 f_0022e8b8__generated |c| {
            apply_mut(c, CFG_FOCUS_MUT_ADDR, CFG_FOCUS_MUT_VAL);
            c.g[V0][0] = 0;
        };
        fake_view_ready s05 OVERRIDE_0022E920 f_0022e920__generated |c| {
            c.g[V0][0] = seq_answer(c, CFG_READY_N, CFG_READY_ANS);
        };
        fake_view_update_all s05 OVERRIDE_0022E840 f_0022e840__generated |c| {
            apply_mut(c, CFG_SECTION_MUT_ADDR, CFG_SECTION_MUT_VAL);
            c.g[V0][0] = 0;
        };
        fake_world_update s13 OVERRIDE_003A6928 f_003a6928__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_section_update s05 OVERRIDE_0022D8D8 f_0022d8d8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_process_state_change s06 OVERRIDE_00230F40 f_00230f40__generated |c| {
            apply_mut(c, CFG_STATE_MUT_ADDR, CFG_STATE_MUT_VAL);
            c.g[V0][0] = 0;
        };
        fake_world_cache_flush s13 OVERRIDE_003A88A8 f_003a88a8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_game_comm_update s06 OVERRIDE_002570D8 f_002570d8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_net_conn_idle s14 OVERRIDE_003F42A0 f_003f42a0__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_NET_IDLE);
        };
        fake_app_update_fade s06 OVERRIDE_00231D18 f_00231d18__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_mem_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC);
        };
        fake_ui_state_ctor s13 OVERRIDE_0039E2A0 f_0039e2a0__generated |c| {
            apply_mut(c, CFG_CTOR_MUT_ADDR, CFG_CTOR_MUT_VAL);
            c.g[V0][0] = 0;
        };
        fake_ui_state_push s13 OVERRIDE_0039F400 f_0039f400__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_game_ui_update s05 OVERRIDE_0020CFD0 f_0020cfd0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_game_ui_active s09 OVERRIDE_002CC098 f_002cc098__generated |c| {
            c.g[V0][0] = seq_answer(c, CFG_ACTIVE_N, CFG_ACTIVE_ANS);
        };
        fake_game_ui_deactivate s09 OVERRIDE_002CC0C0 f_002cc0c0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_script_queue_pop s10 OVERRIDE_0030C870 f_0030c870__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_MSG);
        };
        fake_script_queue_pop_one s10 OVERRIDE_0030C820 f_0030c820__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_script_call s10 OVERRIDE_0030A868 f_0030a868__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_game_ui_open_screen s05 OVERRIDE_0020AB50 f_0020ab50__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_ui_engine_update s13 OVERRIDE_00398038 f_00398038__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_ui_state_find s13 OVERRIDE_0039F9D8 f_0039f9d8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_FIND_STATE);
        };
        fake_audio_get s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_AUDIO);
        };
        fake_audio_fade s08 OVERRIDE_0029CED8 f_0029ced8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_audio_stop s08 OVERRIDE_0029ED18 f_0029ed18__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_audio_screen_open s07 OVERRIDE_00289B70 f_00289b70__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_audio_screen_close s08 OVERRIDE_00294F48 f_00294f48__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_check_pause s06 OVERRIDE_00231840 f_00231840__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_PAUSE_REQ);
        };
        fake_can_open_pause s05 OVERRIDE_0020CBE8 f_0020cbe8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_CAN_PAUSE);
        };
        fake_open_pause_menu s05 OVERRIDE_0020CA10 f_0020ca10__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_is_pause_open s05 OVERRIDE_0020CBA0 f_0020cba0__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_PAUSE_OPEN);
        };
        fake_pad_326ae0 s10 OVERRIDE_00326AE0 f_00326ae0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_playback_update s07 OVERRIDE_0026C5F8 f_0026c5f8__generated |c| {
            apply_mut(c, CFG_MASK_MUT_ADDR, CFG_MASK_MUT_VAL);
            c.g[V0][0] = 0;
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

    // --- cGameLoadState_OnWidgetCreated (0x00245598). --------------------------------------
    // Branches: world-mode byte == 2 (MP setup 0x246278) vs 0/1/7/0x82 (QP setup 0x2464e8);
    // whole BE/interface/self/widget lanes (including noncanonical high words).

    pair_u64!(
        old_on_widget_created,
        new_on_widget_created,
        ssx3_ee::s06::f_00245598__generated,
        a_c_game_load_state_on_widget_created
    );

    #[test]
    fn c_game_load_state_on_widget_created_boundary() {
        fakes::boundary(
            old_on_widget_created,
            new_on_widget_created,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_5598);
                fill(c, &mut r, SELF, 0x40 / 4);
                fill(c, &mut r, SELF2, 0x40 / 4);
                let be = match (seed / 4) % 3 {
                    0 => 0,
                    1 => high_bits(&mut r, seed) | SELF2 as u64,
                    _ => full64(&mut r),
                };
                put64(c, CFG + CFG_BE, be);
                put64(c, CFG + CFG_IFACE, full64(&mut r));
                let mode = if seed % 2 == 0 {
                    2u8
                } else {
                    [0u8, 1, 7, 0x82][(seed / 2) as usize % 4]
                };
                put8(c, WORLD_MODE_BYTE, mode);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | SELF2 as u64;
            },
        );
    }

    // --- Load-state destructors (0x245600 / 0x245708 / 0x245928). --------------------------
    // Straight line: vtable at +8, UIState_dtor(this, flags) with whole 64-bit this and flags
    // (including high words).

    fn load_state_dtor_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, SELF, 0x40 / 4);
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
    }

    pair_u64!(
        old_out_lodge_dtor,
        new_out_lodge_dtor,
        ssx3_ee::s06::f_00245600__generated,
        a_c_game_load_state_out_lodge_dtor
    );

    #[test]
    fn c_game_load_state_out_lodge_dtor_boundary() {
        fakes::boundary(old_out_lodge_dtor, new_out_lodge_dtor, 16, &|c, seed| {
            load_state_dtor_fixture(c, seed, 0x0024_5600)
        });
    }

    pair_u64!(
        old_conquer_dtor,
        new_conquer_dtor,
        ssx3_ee::s06::f_00245708__generated,
        a_c_game_load_state_conquer_dtor
    );

    #[test]
    fn c_game_load_state_conquer_dtor_boundary() {
        fakes::boundary(old_conquer_dtor, new_conquer_dtor, 16, &|c, seed| {
            load_state_dtor_fixture(c, seed, 0x0024_5708)
        });
    }

    pair_u64!(
        old_fe_load_hint_dtor,
        new_fe_load_hint_dtor,
        ssx3_ee::s06::f_00245928__generated,
        a_c_fe_load_hint_state_dtor
    );

    #[test]
    fn c_fe_load_hint_state_dtor_boundary() {
        fakes::boundary(
            old_fe_load_hint_dtor,
            new_fe_load_hint_dtor,
            16,
            &|c, seed| load_state_dtor_fixture(c, seed, 0x0024_5928),
        );
    }

    // --- cGameLoadStateOutLodge_Init (0x00245628). ------------------------------------------
    // Branches: engine word captured before hash (mutated in the hash callback on some seeds),
    // screen result null vs non-null (including high-only noncanonical non-null); whole hash/self
    // lanes; sign-extended engine word.

    pair_u64!(
        old_out_lodge_init,
        new_out_lodge_init,
        ssx3_ee::s06::f_00245628__generated,
        a_c_game_load_state_out_lodge_init
    );

    #[test]
    fn c_game_load_state_out_lodge_init_boundary() {
        fakes::boundary(old_out_lodge_init, new_out_lodge_init, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_5628);
            fill(c, &mut r, SELF, 0x80 / 4);
            fill(c, &mut r, ENGINE, 0x20 / 4);
            fill(c, &mut r, ENGINE2, 0x20 / 4);
            let engine_word = if seed % 4 == 0 {
                0x8000_0000 | ENGINE
            } else {
                ENGINE
            };
            put32(c, SELF + STATE_ENGINE, engine_word);
            if seed % 4 == 1 || seed % 4 == 3 {
                put32(c, CFG + CFG_HASH_MUT_ADDR, SELF + STATE_ENGINE);
                put32(c, CFG + CFG_HASH_MUT_VAL, ENGINE2);
            }
            let screen = match (seed / 2) % 4 {
                0 => 0u64,
                1 => high_bits(&mut r, seed) | SELF2 as u64,
                2 => 0x8000_0000_0000_0000,
                _ => 0xffff_ffff_0000_0000 | SELF2 as u64,
            };
            put64(c, CFG + CFG_HASH, full64(&mut r));
            put64(c, CFG + CFG_SCREEN, screen);
            c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
        });
    }

    // --- Load-state hint transitions (0x245698 / 0x2458b8). --------------------
    // Branches: hint object null vs non-null (including high-only noncanonical non-null); the
    // clock float conversions through cvt.w.s (positive, negative fractional, signed zero, large
    // values); sign-extended screen word; the lent buffer pointer forwarded to setWide (the old sprintf runs folded).

    fn transition_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        let raw = hint_fixture::timer(c, seed);
        fill(c, &mut r, SELF, 0x100 / 4);
        fill(c, &mut r, APP, 0x40 / 4);
        let screen_word = if (seed / 4) % 3 == 0 {
            0x8000_0000 | SELF2
        } else {
            SELF2
        };
        put32(c, SELF + STATE_SCREEN, screen_word);
        put32(c, GAME_GP.wrapping_add(GP_APP_MAN as u32), APP);
        put32(c, APP + APP_MAN_TIMER, raw);
        put64(c, CFG + CFG_HASH, full64(&mut r));
        let obj = if seed % 2 == 0 {
            0u64
        } else {
            match (seed / 4) % 4 {
                0 => high_bits(&mut r, seed) | SELF2 as u64,
                1 => 0x8000_0000_0000_0000,
                2 => 0xffff_ffff_0000_0000 | SELF2 as u64,
                _ => SELF2 as u64,
            }
        };
        put64(c, CFG + CFG_OBJ, obj);
        c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
        r
    }

    pair_u64!(
        old_out_lodge_transition_in,
        new_out_lodge_transition_in,
        ssx3_ee::s06::f_00245698__generated,
        a_c_game_load_state_out_lodge_transition_in
    );

    #[test]
    fn c_game_load_state_out_lodge_transition_in_boundary() {
        fakes::boundary(
            old_out_lodge_transition_in,
            new_out_lodge_transition_in,
            64,
            &|c, seed| {
                transition_fixture(c, seed, 0x0024_5698);
            },
        );
    }

    pair_u64!(
        old_conquer_transition_in,
        new_conquer_transition_in,
        ssx3_ee::s06::f_002458b8__generated,
        a_c_game_load_state_conquer_transition_in
    );

    #[test]
    fn c_game_load_state_conquer_transition_in_boundary() {
        fakes::boundary(
            old_conquer_transition_in,
            new_conquer_transition_in,
            64,
            &|c, seed| {
                transition_fixture(c, seed, 0x0024_58b8);
            },
        );
    }

    // --- ValuePair setters (0x244400 / 0x244408). -------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip): store at +0 / +4 with the whole incoming value
    // word's low 32 bits and the low-32 self address; no branches.

    pair_u64!(
        old_set_first,
        new_set_first,
        ssx3_ee::s06::f_00244400__generated,
        a_value_pair_set_first
    );

    #[test]
    fn value_pair_set_first_boundary() {
        fakes::boundary_mapped(
            old_set_first,
            new_set_first,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_4400);
                fill(c, &mut r, SELF, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                if seed % 2 == 1 {
                    // A live typed input at the pair, its guest words overwritten.
                    c.object::<Input>(SELF);
                    c.bus.write32(SELF, full64(&mut r) as u32);
                    c.bus.write32(SELF + 4, full64(&mut r) as u32);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_set_second,
        new_set_second,
        ssx3_ee::s06::f_00244408__generated,
        a_value_pair_set_second
    );

    #[test]
    fn value_pair_set_second_boundary() {
        fakes::boundary_mapped(
            old_set_second,
            new_set_second,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_4408);
                fill(c, &mut r, SELF, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                if seed % 2 == 1 {
                    // A live typed input at the pair, its guest words overwritten.
                    c.object::<Input>(SELF);
                    c.bus.write32(SELF, full64(&mut r) as u32);
                    c.bus.write32(SELF + 4, full64(&mut r) as u32);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Load-screen constructors (0x243b18 / 0x243bb0 / 0x243c30). --------------------------
    // Straight line: base AppModule ctor with whole self, vtable and zero fields, returns whole
    // self.

    fn load_screen_ctor_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, SELF, 0x40 / 4);
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
    }

    pair_u64!(
        old_vt47d818_ctor,
        new_vt47d818_ctor,
        ssx3_ee::s06::f_00243b18__generated,
        a_app_module_vt47d818_ctor
    );

    #[test]
    fn app_module_vt47d818_ctor_boundary() {
        fakes::boundary(old_vt47d818_ctor, new_vt47d818_ctor, 16, &|c, seed| {
            load_screen_ctor_fixture(c, seed, 0x0024_3b18)
        });
    }

    pair_u64!(
        old_game_load_screen_ctor,
        new_game_load_screen_ctor,
        ssx3_ee::s06::f_00243bb0__generated,
        a_c_game_load_screen_ctor
    );

    #[test]
    fn c_game_load_screen_ctor_boundary() {
        fakes::boundary(
            old_game_load_screen_ctor,
            new_game_load_screen_ctor,
            16,
            &|c, seed| load_screen_ctor_fixture(c, seed, 0x0024_3bb0),
        );
    }

    pair_u64!(
        old_fe_load_screen_ctor,
        new_fe_load_screen_ctor,
        ssx3_ee::s06::f_00243c30__generated,
        a_cfe_load_screen_ctor
    );

    #[test]
    fn cfe_load_screen_ctor_boundary() {
        fakes::boundary(
            old_fe_load_screen_ctor,
            new_fe_load_screen_ctor,
            16,
            &|c, seed| load_screen_ctor_fixture(c, seed, 0x0024_3c30),
        );
    }

    // --- GMHandler_CallHook78 (0x244770). ---------------------------------------------------
    // Straight line: function pointer at +0x78 (synthetic miss-hook target), call with incoming
    // self lane live in a0; target both ways.

    pair_u64!(
        old_call_hook78,
        new_call_hook78,
        ssx3_ee::s06::f_00244770__generated,
        a_gm_handler_call_hook78
    );

    #[test]
    fn gm_handler_call_hook78_boundary() {
        fakes::boundary(old_call_hook78, new_call_hook78, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_4770);
            fill(c, &mut r, SELF, 0x100 / 4);
            let target = fakes::FAKE + if seed % 2 == 0 { 0 } else { 0x10 };
            put32(c, SELF + GM_HOOK_FIELD, target);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- GameStateFinish_ClearFlag40 (0x244880). --------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip): clears the word at +0x40; no branches.

    pair_u64!(
        old_clear_flag40,
        new_clear_flag40,
        ssx3_ee::s06::f_00244880__generated,
        a_game_state_finish_clear_flag40
    );

    #[test]
    fn game_state_finish_clear_flag40_boundary() {
        fakes::boundary_mapped(
            old_clear_flag40,
            new_clear_flag40,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_4880);
                fill(c, &mut r, SELF, 0x80 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameModule_WaitViewsReady (0x244888). ----------------------------------------------
    // Branches: +0x9c nonzero (returns 0 before the second call) vs zero; second call result
    // whole-nonzero (returns 1) vs zero (sets +0x9c/+0xa0 and returns 0); first callee mutates
    // +0x84 on some seeds to check the reload before the second call.

    pair_u64!(
        old_wait_views_ready,
        new_wait_views_ready,
        ssx3_ee::s06::f_00244888__generated,
        a_game_module_wait_views_ready
    );

    #[test]
    fn game_module_wait_views_ready_boundary() {
        fakes::boundary(
            old_wait_views_ready,
            new_wait_views_ready,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_4888);
                fill(c, &mut r, SELF, 0x100 / 4);
                let view_word = if seed % 4 == 0 {
                    0x8000_0000 | VIEW
                } else {
                    VIEW
                };
                put32(c, SELF + MODULE_VIEW_MAN, view_word);
                let paused_word = match seed % 4 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => 2,
                };
                put32(c, SELF + MODULE_PAUSED, paused_word);
                let answer = match (seed / 4) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x8000_0000_0000_0000,
                    _ => full64(&mut r),
                };
                put64(c, CFG + CFG_READY_ANS, answer);
                if (seed / 4) % 4 == 3 {
                    put32(c, CFG + CFG_FOCUS_MUT_ADDR, SELF + MODULE_VIEW_MAN);
                    put32(c, CFG + CFG_FOCUS_MUT_VAL, VIEW2);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
        );
    }

    // --- cGameComm_UpdateIfActive / NetConn_IdleIfActive (0x245118 / 0x245140). -------------
    // Branches: global pointer null (skip) vs non-null (call), including sign-bit words; the
    // NetConn call path returns the callee's whole result, the skip path 0.

    pair_u64!(
        old_comm_update,
        new_comm_update,
        ssx3_ee::s06::f_00245118__generated,
        a_cgame_comm_update_if_active
    );

    #[test]
    fn cgame_comm_update_if_active_boundary() {
        fakes::boundary(old_comm_update, new_comm_update, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_5118);
            let comm = match seed % 3 {
                0 => 0u32,
                1 => SELF,
                _ => 0x8000_0000 | SELF,
            };
            put32(c, GAME_GP.wrapping_sub(0x204), comm);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
        });
    }

    pair_u64!(
        old_netconn_idle,
        new_netconn_idle,
        ssx3_ee::s06::f_00245140__generated,
        a_netconn_idle_if_active
    );

    #[test]
    fn netconn_idle_if_active_boundary() {
        fakes::boundary(old_netconn_idle, new_netconn_idle, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_5140);
            let conn = match seed % 4 {
                0 => 0u32,
                1 => SELF,
                2 => 0x8000_0000 | SELF,
                _ => SELF2,
            };
            put32(c, GAME_GP.wrapping_sub(0x238), conn);
            let answer = match (seed / 4) % 3 {
                0 => 0u64,
                1 => 0x8000_0000_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, CFG + CFG_NET_IDLE, answer);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- AppModule_PollExitRequest (0x245168). ----------------------------------------------
    // Branches: world flag at +4 zero (returns 1, no store) vs nonzero (sets this+8=1, returns 0);
    // whole self lane forwarded to UpdateFade.

    pair_u64!(
        old_poll_exit,
        new_poll_exit,
        ssx3_ee::s06::f_00245168__generated,
        a_app_module_poll_exit_request
    );

    #[test]
    fn app_module_poll_exit_request_boundary() {
        fakes::boundary(old_poll_exit, new_poll_exit, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_5168);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, WORLD, 0x40 / 4);
            put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
            let flag = [0u32, 1, 0x8000_0000, 0xffff_ffff][(seed / 4) as usize % 4];
            put32(c, WORLD + 4, flag);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- GameModule_ResetAllRiders (0x2451b0). ----------------------------------------------
    // Branches: list count <= 0 (empty/zero/negative, returns the list pointer) vs positive (walk
    // entries, signed delta-adjusted virtual reset call with whole entry in a1, returns 0);
    // signed 16-bit deltas (0, +/-4, 0x7ffc, i16::MIN) and both miss-hook targets.

    pair_u64!(
        old_reset_all_riders,
        new_reset_all_riders,
        ssx3_ee::s06::f_002451b0__generated,
        a_game_module_reset_all_riders
    );

    #[test]
    fn game_module_reset_all_riders_boundary() {
        fakes::boundary(
            old_reset_all_riders,
            new_reset_all_riders,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_51b0);
                fill(c, &mut r, SELF, 0x80 / 4);
                fill(c, &mut r, LIST, 0x100 / 4);
                fill(c, &mut r, LIST2, 0x100 / 4);
                put32(c, SELF + MODULE_LIST, LIST);
                let count = match seed % 8 {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    3 => 1,
                    4 => 2,
                    5 => 3,
                    6 => 4,
                    _ => 2,
                };
                put32(c, LIST + LIST_COUNT, count);
                put32(c, LIST2 + LIST_COUNT, 0);
                for i in 0..4u32 {
                    let entry = ENTRY0 + 0x700 * i;
                    let rider = RIDER0 + 0x100 * i;
                    put32(c, LIST + 0x28 + 4 * i, entry);
                    put32(c, entry + ENTRY_RIDER, rider);
                    put16(
                        c,
                        rider.wrapping_add(RIDER_DELTA),
                        delta_for(seed + i * 3) as u16,
                    );
                    put32(
                        c,
                        rider.wrapping_add(RIDER_RESET_SLOT),
                        fakes::FAKE + if (seed + i) % 2 == 0 { 0 } else { 0x10 },
                    );
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
        );
    }

    // --- cFEStateProgressive_dtor (0x245228). -----------------------------------------------
    // Straight line: UIState_dtor with whole incoming self and flags.

    pair_u64!(
        old_progressive_dtor,
        new_progressive_dtor,
        ssx3_ee::s06::f_00245228__generated,
        a_cfe_state_progressive_dtor
    );

    #[test]
    fn cfe_state_progressive_dtor_boundary() {
        fakes::boundary(
            old_progressive_dtor,
            new_progressive_dtor,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_5228);
                fill(c, &mut r, SELF, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
            },
        );
    }

    // --- GameModule_UpdateSections (0x244a40). ----------------------------------------------
    // Branches: stream ready nonzero vs zero; sections +0x1d0 nonzero vs zero (ready vs not);
    // not-ready sections flag zero (ProcessStateChange + section update) vs nonzero; paused
    // +0x9c nonzero (skip second check) vs zero; second stream-ready answer zero (sets flush) vs
    // nonzero; pre-existing flush flag zero vs nonzero (flush path: graphics slot 0x9c, view
    // focus, cache flush, clear flush); mutations from the view-update and state-change callees
    // to check field reloads; whole noncanonical ready answers.

    pair_u64!(
        old_update_sections,
        new_update_sections,
        ssx3_ee::s06::f_00244a40__generated,
        a_game_module_update_sections
    );

    #[test]
    fn game_module_update_sections_boundary() {
        fakes::boundary(old_update_sections, new_update_sections, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_4a40);
            fill(c, &mut r, SELF, 0x300 / 4);
            fill(c, &mut r, WORLD, 0x40 / 4);
            fill(c, &mut r, INNER, 0x40 / 4);
            fill(c, &mut r, SECTION, 0x200 / 4);
            fill(c, &mut r, SECTION2, 0x200 / 4);
            fill(c, &mut r, VIEW, 0x40 / 4);
            fill(c, &mut r, VIEW2, 0x40 / 4);
            fill(c, &mut r, GFX, 0x1100 / 4);
            fill(c, &mut r, GFX_VT, 0x200 / 4);
            put32(c, SELF + MODULE_WORLD, WORLD);
            put32(c, WORLD, INNER);
            hold_live::<World>(c, WORLD);
            // The reader's throttle, cleared while the sections are not ready.
            put32(c, INNER + 0x3d4, 7);
            put32(c, SELF + MODULE_SECTIONS, SECTION);
            put32(c, SELF + MODULE_VIEW_MAN, VIEW);
            put32(c, GAME_GP.wrapping_sub(0x854), GFX);
            put32(c, GFX + GRAPHICS_VTABLE_FIELD, GFX_VT);
            put16(
                c,
                GFX_VT.wrapping_add(GRAPHICS_FLUSH_DELTA),
                delta_for(seed) as u16,
            );
            put32(
                c,
                GFX_VT.wrapping_add(GRAPHICS_FLUSH_SLOT),
                fakes::FAKE + if seed % 2 == 0 { 0 } else { 0x10 },
            );
            let k = seed % 12;
            let v = seed / 12;
            put32(c, SECTION + MODULE_SECTIONS_READY, 1);
            put32(c, SECTION2 + MODULE_SECTIONS_READY, 1);
            let ans0: u64;
            let mut ans1 = 1u64;
            let mut paused = 0u32;
            let mut flush = 0u32;
            match k {
                0 => {
                    ans0 = 1;
                    put32(c, SECTION + MODULE_SECTIONS_READY, 1);
                    paused = 1;
                    flush = 1;
                }
                1 => {
                    ans0 = whole_nonzero(&mut r, v);
                    put32(c, SECTION + MODULE_SECTIONS_READY, 0x8000_0000);
                }
                2 => {
                    ans0 = full64(&mut r) | 1;
                    put32(c, SECTION + MODULE_SECTIONS_READY, 1);
                    paused = (v % 2) as u32;
                    flush = (v / 2 % 2) as u32;
                }
                3 => {
                    ans0 = 0;
                    ans1 = 1;
                    put32(c, SECTION + MODULE_SECTIONS_READY, 1);
                }
                4 => {
                    ans0 = 0;
                    put32(c, SECTION + MODULE_SECTIONS_READY, 1);
                    paused = 1;
                    flush = 1;
                }
                5 => {
                    ans0 = 1;
                    ans1 = 0;
                    put32(c, SECTION + MODULE_SECTIONS_READY, 0);
                    put32(c, SECTION2 + MODULE_SECTIONS_READY, 1);
                }
                6 => {
                    ans0 = 0;
                    ans1 = whole_nonzero(&mut r, v);
                    put32(c, SECTION + MODULE_SECTIONS_READY, 0x8000_0000);
                }
                7 => {
                    ans0 = 0;
                    ans1 = whole_nonzero(&mut r, v);
                    put32(c, SECTION + MODULE_SECTIONS_READY, 1);
                    flush = 1;
                }
                8 => {
                    ans0 = 0;
                    put32(c, SECTION + MODULE_SECTIONS_READY, 1);
                    paused = 0x8000_0000;
                }
                9 => {
                    ans0 = 0;
                    ans1 = 1;
                    put32(c, SECTION + MODULE_SECTIONS_READY, 1);
                    put32(c, SECTION2 + MODULE_SECTIONS_READY, 0);
                    put32(c, CFG + CFG_SECTION_MUT_ADDR, SELF + MODULE_SECTIONS);
                    put32(c, CFG + CFG_SECTION_MUT_VAL, SECTION2);
                }
                10 => {
                    ans0 = 1;
                    ans1 = 1;
                    put32(c, SECTION + MODULE_SECTIONS_READY, 0);
                    put32(c, SECTION2 + MODULE_SECTIONS_READY, 1);
                    if v % 2 == 0 {
                        put32(c, CFG + CFG_STATE_MUT_ADDR, SELF + MODULE_PAUSED);
                        put32(c, CFG + CFG_STATE_MUT_VAL, 1);
                    } else {
                        put32(c, CFG + CFG_STATE_MUT_ADDR, SELF + MODULE_SECTIONS);
                        put32(c, CFG + CFG_STATE_MUT_VAL, SECTION2);
                    }
                }
                _ => {
                    ans0 = full64(&mut r) | 0x8000_0000_0000_0000;
                    put32(c, SECTION + MODULE_SECTIONS_READY, 1);
                    paused = (v % 2) as u32;
                    flush = (v % 3 == 0) as u32;
                }
            }
            put32(c, SELF + MODULE_PAUSED, paused);
            put32(c, SELF + MODULE_FLUSH, flush);
            put64(c, CFG + CFG_READY_ANS, ans0);
            put64(c, CFG + CFG_READY_ANS + 8, ans1);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- cFEStateProgressive_OnWidgetAction (0x2452d8). ------------------------------------
    // Branches: message whole-null vs non-null (including high-only non-null); type whole != 5
    // (leaves v0 = 5, including a low 5 with high bits) vs 5; yes hash equal (whole, including
    // sign-extended 32-bit values) vs unequal (whole high-only mismatch); push state with flag 0
    // + graphics frame slot(1) vs flag 1; allocation zero/pointer/high-only; engine reloaded
    // after the UI-state constructor mutation.

    pair_u64!(
        old_on_widget_action,
        new_on_widget_action,
        ssx3_ee::s06::f_002452d8__generated,
        a_fe_state_progressive_on_widget_action
    );

    #[test]
    fn fe_state_progressive_on_widget_action_boundary() {
        fakes::boundary(
            old_on_widget_action,
            new_on_widget_action,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_52d8);
                fill(c, &mut r, SELF, 0x80 / 4);
                fill(c, &mut r, MSG, 0x60 / 4);
                fill(c, &mut r, GFX, 0x1100 / 4);
                fill(c, &mut r, GFX_VT, 0x200 / 4);
                put32(c, SELF + STATE_ENGINE, ENGINE);
                put32(c, GAME_GP.wrapping_add(0x2a90), GFX);
                put32(c, GFX + GRAPHICS_VTABLE_FIELD, GFX_VT);
                put16(
                    c,
                    GFX_VT.wrapping_add(GRAPHICS_FRAME_DELTA),
                    delta_for(seed) as u16,
                );
                put32(
                    c,
                    GFX_VT.wrapping_add(GRAPHICS_FRAME_SLOT),
                    fakes::FAKE + if seed % 2 == 0 { 0 } else { 0x10 },
                );
                let k = seed % 8;
                let v = seed / 8;
                let (msg, kind) = match k {
                    0 => (0u64, 5u64),
                    1 => (0x8000_0000_0000_0000u64, 0u64),
                    2 => (
                        high_bits(&mut r, seed) | MSG as u64,
                        0x0000_0001_0000_0005u64,
                    ),
                    _ => (high_bits(&mut r, seed) | MSG as u64, 5u64),
                };
                if k >= 3 {
                    match k {
                        3 => {
                            put32(c, MSG + MESSAGE_HASH, 0x8000_0000);
                            put64(c, CFG + CFG_HASH, 0xffff_ffff_8000_0000u64);
                        }
                        4 => {
                            put32(c, MSG + MESSAGE_HASH, 0x10);
                            put64(c, CFG + CFG_HASH, 0x8000_0000_0000_0010u64);
                        }
                        5 => {
                            put32(c, MSG + MESSAGE_HASH, 0);
                            put64(c, CFG + CFG_HASH, 0);
                        }
                        _ => {
                            let h = 0x4000_0000u32 | (v as u32 & 0xffff);
                            put32(c, MSG + MESSAGE_HASH, h);
                            let full = 0x8000_0000_0000_0000u64 | h as u64;
                            put64(
                                c,
                                CFG + CFG_HASH,
                                if k % 2 == 0 { full } else { full | 0x1 },
                            );
                        }
                    }
                }
                let alloc = match v % 4 {
                    0 => 0u64,
                    1 => SELF2 as u64,
                    2 => 0x8000_0000_0000_0000u64 | SELF2 as u64,
                    _ => full64(&mut r) | SELF2 as u64,
                };
                put64(c, CFG + CFG_ALLOC, alloc);
                if v % 3 == 1 {
                    put32(c, CFG + CFG_CTOR_MUT_ADDR, SELF + STATE_ENGINE);
                    put32(c, CFG + CFG_CTOR_MUT_VAL, ENGINE2);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = msg;
                c.g[A2][0] = kind;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- GameModule_UpdatePauseAndUI (0x244b48). --------------------------------------------
    // Branches (reached by kinds 0..23 over 8 variants each):
    // - initial active check nonzero (skips messages) vs zero (message queue);
    // - script queue equal (no message) vs unequal -> message type 8, 9 (find nonzero/zero) and
    //   other types;
    // - pending word all ones (skip) vs other (push id 0xc, audio get, 0x29ed18, return 0),
    //   reached from both active and message paths;
    // - b_244d28 active check nonzero (UI update + deactivate) vs zero;
    // - CheckPauseRequest zero vs nonzero; replay count zero/nonzero <10/negative (skip) vs >=10;
    //   playback flag word ==1 (whole xor 1 skip) vs !=1; CanOpenPauseMenu zero vs nonzero;
    // - inner pause path (pad handle, open pause menu, push id 2, virtual node slot 0x160 with
    //   byte/whole lanes, audio get/open/close);
    // - final pass: pause menu open nonzero vs zero, playback update (mask mutation), final
    //   active check nonzero vs zero, paused mask 0/1 and mutation flipping the current bit.
    // Whole noncanonical callee answers are used in both true and false branches.

    pair_u64!(
        old_update_pause_and_ui,
        new_update_pause_and_ui,
        ssx3_ee::s06::f_00244b48__generated,
        a_game_module_update_pause_and_ui
    );

    fn set_active(c: &mut Cpu, idx: u32, val: u64) {
        put64(c, CFG + CFG_ACTIVE_ANS + 8 * idx, val);
    }

    #[test]
    fn game_module_update_pause_and_ui_boundary() {
        fakes::boundary(
            old_update_pause_and_ui,
            new_update_pause_and_ui,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_4b48);
                fill(c, &mut r, SELF, 0x300 / 4);
                fill(c, &mut r, REPLAY, 0x80 / 4);
                fill(c, &mut r, SCRIPT, 0x200 / 4);
                fill(c, &mut r, PLAYBACK, 0x100 / 4);
                fill(c, &mut r, UI, 0x100 / 4);
                fill(c, &mut r, NODE, 0x40 / 4);
                fill(c, &mut r, UI_VT, 0x200 / 4);
                fill(c, &mut r, MSG, 0x40 / 4);
                put32(c, SELF + MODULE_FA4, PAD);
                put32(c, SELF + MODULE_SCRIPT, SCRIPT);
                put32(c, SELF + MODULE_PLAYBACK, PLAYBACK);
                put32(c, SELF + MODULE_UI, UI);
                put32(c, SELF + MODULE_REPLAY, REPLAY);
                put8(
                    c,
                    SELF + MODULE_NODE_BYTE,
                    [0u8, 1, 0x80, 0xff][(seed % 4) as usize],
                );
                put32(c, UI + UI_NODE, NODE);
                put32(c, NODE + NODE_VTABLE, UI_VT);
                put16(
                    c,
                    UI_VT.wrapping_add(UI_NODE_ACTION_DELTA),
                    delta_for(seed) as u16,
                );
                put32(
                    c,
                    UI_VT.wrapping_add(UI_NODE_ACTION_SLOT),
                    fakes::FAKE + if seed % 2 == 0 { 0 } else { 0x10 },
                );
                put32(c, GAME_GP.wrapping_sub(0x850), PAD);
                put32(c, GAME_GP.wrapping_add(0xce8), WSCRIPT);
                put32(c, GAME_GP.wrapping_sub(0x69c), (seed % 4) as u32);
                put32(c, GAME_GP.wrapping_sub(0x6a0), 0);
                put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                put32(c, SCRIPT + MENU_QUEUE, 0);
                put32(c, SCRIPT + MENU_QUEUE + 4, 0);
                put32(c, PLAYBACK + PLAYBACK_PAUSED, 0);
                put32(c, MSG + ENTRY_CMD, 0);
                put32(c, REPLAY, 0);
                put64(c, CFG + CFG_HASH, full64(&mut r));
                put64(c, CFG + CFG_MSG, MSG as u64);
                put64(c, CFG + CFG_AUDIO, whole_any(&mut r, seed));

                let k = seed % 24;
                let v = seed / 24;
                match k {
                    0 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        set_active(c, 1, whole_nonzero(&mut r, v + 1));
                    }
                    1 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        put64(c, CFG + CFG_FIND_STATE, 0);
                    }
                    2 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        put32(c, GAME_GP.wrapping_sub(0x6a0), 1);
                    }
                    3 => {
                        put32(
                            c,
                            GAME_GP.wrapping_sub(0x1024),
                            [0u32, 0x7fff_ffff, 0x8000_0000, 1][(v % 4) as usize],
                        );
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        put64(c, CFG + CFG_AUDIO, whole_any(&mut r, v + 1));
                    }
                    4 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        put64(c, CFG + CFG_PAUSE_OPEN, whole_nonzero(&mut r, v));
                    }
                    5 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        set_active(c, 2, whole_nonzero(&mut r, v + 2));
                    }
                    6 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        put32(c, GAME_GP.wrapping_sub(0x6a0), 1);
                        put32(c, CFG + CFG_MASK_MUT_ADDR, GAME_GP.wrapping_sub(0x6a0));
                        put32(c, CFG + CFG_MASK_MUT_VAL, 0);
                    }
                    7 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        put32(c, GAME_GP.wrapping_sub(0x6a0), 1);
                        put32(c, CFG + CFG_MASK_MUT_ADDR, GAME_GP.wrapping_sub(0x6a0));
                        put32(c, CFG + CFG_MASK_MUT_VAL, 3);
                    }
                    8 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        put32(c, SCRIPT + MENU_QUEUE, 0);
                        put32(c, SCRIPT + MENU_QUEUE + 4, 0);
                    }
                    9 => {
                        put32(c, SCRIPT + MENU_QUEUE, 0);
                        put32(c, SCRIPT + MENU_QUEUE + 4, 1);
                        put64(c, CFG + CFG_MSG, high_bits(&mut r, seed) | MSG as u64);
                        put32(c, MSG + ENTRY_CMD, 8);
                        put64(c, CFG + CFG_AUDIO, whole_any(&mut r, v));
                    }
                    10 => {
                        put32(c, SCRIPT + MENU_QUEUE, 0);
                        put32(c, SCRIPT + MENU_QUEUE + 4, 1);
                        put64(c, CFG + CFG_MSG, high_bits(&mut r, seed) | MSG as u64);
                        put32(c, MSG + ENTRY_CMD, 9);
                        put64(c, CFG + CFG_HASH, whole_any(&mut r, v));
                        put64(c, CFG + CFG_FIND_STATE, whole_nonzero(&mut r, v + 1));
                    }
                    11 => {
                        put32(c, SCRIPT + MENU_QUEUE, 0);
                        put32(c, SCRIPT + MENU_QUEUE + 4, 1);
                        put64(c, CFG + CFG_MSG, MSG as u64);
                        put32(c, MSG + ENTRY_CMD, 9);
                        put64(c, CFG + CFG_HASH, whole_any(&mut r, v));
                        put64(c, CFG + CFG_FIND_STATE, 0);
                    }
                    12 => {
                        put32(c, SCRIPT + MENU_QUEUE, 0);
                        put32(c, SCRIPT + MENU_QUEUE + 4, 1);
                        put64(c, CFG + CFG_MSG, MSG as u64);
                        put32(
                            c,
                            MSG + ENTRY_CMD,
                            [7u32, 0, 10, 0xffff_ffff][(v % 4) as usize],
                        );
                    }
                    13 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        put64(c, CFG + CFG_PAUSE_REQ, whole_nonzero(&mut r, v + 1));
                        put32(c, GAME_GP.wrapping_sub(0x6a0), 1);
                        put32(
                            c,
                            REPLAY,
                            [1u32, 9, 0xffff_ffff, 0x8000_0000][(v % 4) as usize],
                        );
                    }
                    14 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        put64(c, CFG + CFG_PAUSE_REQ, whole_nonzero(&mut r, v + 1));
                        put32(c, REPLAY, [0u32, 10, 0x7fff_ffff][(v % 3) as usize]);
                        put32(c, PLAYBACK + PLAYBACK_PAUSED, 1);
                    }
                    15 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        put64(c, CFG + CFG_PAUSE_REQ, whole_nonzero(&mut r, v + 1));
                        put32(c, REPLAY, 10);
                        put32(
                            c,
                            PLAYBACK + PLAYBACK_PAUSED,
                            if v % 2 == 0 { 0 } else { 0xffff_ffff },
                        );
                    }
                    17 => {
                        put32(c, SCRIPT + MENU_QUEUE, 0);
                        put32(c, SCRIPT + MENU_QUEUE + 4, 1);
                        put64(c, CFG + CFG_MSG, MSG as u64);
                        put32(c, MSG + ENTRY_CMD, 7);
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0);
                        put64(c, CFG + CFG_AUDIO, whole_any(&mut r, v));
                    }
                    18 => {
                        put32(c, SCRIPT + MENU_QUEUE, 0);
                        put32(c, SCRIPT + MENU_QUEUE + 4, 0);
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 1, whole_nonzero(&mut r, v + 3));
                    }
                    16 | 19..=23 => {
                        put32(c, GAME_GP.wrapping_sub(0x1024), 0xffff_ffff);
                        set_active(c, 0, whole_nonzero(&mut r, v));
                        put64(c, CFG + CFG_PAUSE_REQ, whole_nonzero(&mut r, v + 1));
                        put32(c, REPLAY, 10);
                        put32(c, PLAYBACK + PLAYBACK_PAUSED, 0);
                        put64(c, CFG + CFG_CAN_PAUSE, whole_nonzero(&mut r, v + 2));
                        put64(c, CFG + CFG_AUDIO, whole_any(&mut r, v + k));
                    }
                    _ => {
                        // k == 16 or 19..=23 are covered above; this is unreachable.
                    }
                }
                if v % 4 == 2 && c.bus.read64(CFG + CFG_MSG) as u32 == MSG {
                    // The pop answers an entry inside the queue, as the typed ring does.
                    let entry = SCRIPT + MENU_QUEUE + 8 + 0xc * (r.next_u32() % 16);
                    for w in 0..3 {
                        let word = c.bus.read32(MSG + 4 * w);
                        put32(c, entry + 4 * w, word);
                    }
                    let high = c.bus.read64(CFG + CFG_MSG) & !0xffff_ffff;
                    put64(c, CFG + CFG_MSG, high | entry as u64);
                }
                if v % 2 == 0 {
                    adopt_stale::<MissionMenuQueue>(c, SCRIPT + MENU_QUEUE);
                }
                if seed % 2 == 0 {
                    ssx3_game_base::replay::adopt_replay(c, REPLAY);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
