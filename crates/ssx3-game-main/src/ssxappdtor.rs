//! `ssxappdtor` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-ssxappdtor-1`): the app/process/game-state deleting destructors, the
//! pause stack setter, the generic stream-pause methods, the VFX/AIVFX update/render hooks, the
//! GM handler destructors, the stats process destructor and hooks, and the load-screen state
//! init/transition routines.
//!
//! Calls into code that is still register-level go through `call_full`/`call_ptr` by address
//! with whole 64-bit argument lanes (same-unit calls included, so the call logs match the
//! generated bodies'); the `a0`..`a3`, `t0`..`t3` registers are only the call ABI here.
//! Guest objects keep their addresses and layouts through the named offsets below.
//!
//! Floating point: `cGameLoadState_TransitionIn` reads the app timer word, converts it with
//! `cvt.w.s` through [`FpuF32::to_i32`] (the PS2 float helper) and passes the result to the
//! formatter as an integer argument; no other function performs float arithmetic.
//!
//! `cGameLoadState_TransitionIn` formats the hint text with the owned UTF-16 formatter
//! (`ssx3_game_sys::wprintf`): the line is a Rust value, lent as guest memory (`scratch::lend`) to the
//! register-level `UIText_SetWideStringInternal` (0x003a0e90) only.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the hint line's lent buffer), stale argument registers for callees that ignore them
//! (the virtual update/render hooks' temporary `a1` holding the object pointer), the stale
//! `v0` of void functions whose old epilogue leaves a callee result, and event delivery inside
//! loops (none here). Kernel services: none.

use crate::abi::arg64;
use crate::call::{Unwound, typed_vcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vfx_man::{read_ai_vfx_man, read_vfx_man};
use ssx3_game_sys::wprintf::{WArg, ustr_sprintf_ascii_checked};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const C_BX_STRING_DTOR: u32 = 0x0031_8260;
const C_APP_MAN_DTOR: u32 = 0x0031_6d28;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const STR_HASH: u32 = 0x0031_7670;
const GAME_PROCESS_DTOR: u32 = 0x0035_46c8;
const UI_ENGINE_ADD_SCREEN_BY_HASH_NAME: u32 = 0x0039_7cc0;
const UI_SCREEN_PLAY_FRAME: u32 = 0x0039_c870;
const UI_SCREEN_FIND_OBJECT: u32 = 0x0039_d860;
const UI_TEXT_SET_ASCII_STRING: u32 = 0x003a_0c50;
const UI_TEXT_SET_WIDE_STRING: u32 = 0x003a_0e90;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const BE_INSTANCE: u32 = 0x0014_dc80;
const BE_IFACE: u32 = 0x0014_dd58;
const GAME_LOAD_UPDATE_PLAYER_RANKING: u32 = 0x0024_6cf8;
const STATS_PROCESS_UPDATE_STUB: u32 = 0x002d_21b0;
const STATS_PROCESS_RENDER_STUB: u32 = 0x002d_21b8;

// --- Guest data, vtables and field offsets. ----------------------------------------------------

const APP_MODULE_VTABLE: u32 = 0x0046_d970;
const GAME_STATE_VTABLE: u32 = 0x0047_d6e8;
const GENERIC_STREAM_PAUSE_VTABLE: u32 = 0x0047_db28;
const VFX_PROCESS_VTABLE: u32 = 0x0047_d070;
const GM_HANDLER_VTABLE: u32 = 0x0047_d008;
const AIVFX_PROCESS_VTABLE: u32 = 0x0047_cb60;
const STATS_PROCESS_VTABLE: u32 = 0x0047_cae8;
const C_GAME_LOAD_STATE_VTABLE: u32 = 0x0047_c948;

const PROCESS_VTABLE: u32 = 0x0c;
const SELF_ENGINE: u32 = 0x10;
const SELF_SCREEN: u32 = 0x40;
const C_GAME_LOAD_STATE_VTABLE_FIELD: u32 = 0x08;

/// `SSXApp`'s three embedded `cBXString`s.
const APP_STRING_TRACK: u32 = 0xcc;
const APP_STRING_PASSWORD: u32 = 0xc8;
const APP_STRING_USER: u32 = 0xc4;
const STRING_DTOR_FLAGS: u64 = 2;

/// The pause stack record index (`gp-0x69c`), base cache (`gp-0x6a0`), flag table and record
/// table.
const GP_PAUSE_STACK_IDX: u32 = 0x69c;
const GP_PAUSE_STACK_BASE: u32 = 0x6a0;
const PAUSE_FLAGS_TABLE: u32 = 0x0044_28f0;
const PAUSE_STACK_RECORDS: u32 = 0x0053_66e8;

/// The process's owned object (`+0x10`): a `cPS2VisualEffectsMan` (VFX process, typed `VfxMan`,
/// vtable word at `+0x44`) or a `PS2AIVisualEffectsMan` (AI VFX process, typed `AiVfxMan`,
/// vtable word at `+0x4`).
const PROCESS_OWNED: u32 = 0x10;
#[cfg(test)]
const VFX_OBJECT_VTABLE: u32 = 0x44;
#[cfg(test)]
const AIVFX_OBJECT_VTABLE: u32 = 0x04;

/// gcc 2.9x vtable slots of the owned object (`{i16 delta; i16; u32 fn}`, 8 bytes each): the
/// destructor is slot 1, update slot 2, render slot 3.
const SLOT_DTOR: u32 = 1;
const SLOT_UPDATE: u32 = 2;
const SLOT_RENDER: u32 = 3;
#[cfg(test)]
const SLOT_DTOR_DELTA: u32 = 0x08;
#[cfg(test)]
const SLOT_UPDATE_DELTA: u32 = 0x10;
#[cfg(test)]
const SLOT_RENDER_DELTA: u32 = 0x18;
const DTOR_SLOT_ARG: u32 = 3;

/// `gp+0x2a74`: the app manager pointer; its float timer is at `+0x38`.
const GP_APP_MAN: u32 = 0x2a74;
const APP_MAN_TIMER: u32 = 0x38;

/// The world's game-mode byte (`0x535c11`) selects the load-screen hash: mode 2 uses the QP
/// screen hash, every other mode the ordinary loading-screen hash.
const WORLD_MODE_BYTE: u32 = 0x0053_5c11;
const LOAD_SCREEN_HASH_QP: u32 = 0x0047_ba28;
const LOAD_SCREEN_HASH_OTHER: u32 = 0x0047_ba38;
const FE_PROGRESSIVE_NAME: u32 = 0x004a_2ad8;
const FE_PROGRESSIVE_TEXT: u32 = 0x004a_2ac0;
const UI_TEXT_ASCII: u32 = 0x0047_b988;
const HINT_LOOKUP_NAME: u32 = 0x004a_2bc8;
const HINT_FORMAT: u32 = 0x004a_2bd0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_off(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The shared deleting-destructor body: republish `vtable` at `this + field` and call
/// `operator delete(this)` when bit 0 of `flags` is set.
fn deleting_dtor(c: &mut Cpu, this: u64, flags: u64, vtable: u32, field: u32) -> R<()> {
    c.g[V0][0] = sx(vtable);
    wr32(c, (this as u32).wrapping_add(field), vtable);
    if flags & 1 != 0 {
        call_full(c, OPERATOR_DELETE, [this, 1, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// The two owners of a process: which typed manager its owned object (`+0x10`) is.
#[derive(Clone, Copy)]
enum Owned {
    /// `cPS2VisualEffectsMan` (`VfxMan::vptr`).
    Vfx,
    /// `PS2AIVisualEffectsMan` (`AiVfxMan::vptr`).
    Ai,
}

impl Owned {
    /// The owned object's typed vtable word.
    fn vptr(self, c: &mut Cpu, obj: u32) -> u32 {
        match self {
            Owned::Vfx => read_vfx_man(c, obj, |m| m.vptr),
            Owned::Ai => read_ai_vfx_man(c, obj, |m| m.vptr),
        }
    }
}

/// The shared VFX/AIVFX process destructor body: store the class vtable, destroy the owned
/// effect object through its slot-1 virtual when present, then call the base process dtor.
fn process_dtor(c: &mut Cpu, this: u64, flags: u64, vtable: u32, owned: Owned) -> R<()> {
    let low = this as u32;
    wr32(c, low.wrapping_add(PROCESS_VTABLE), vtable);
    let obj = c.lw(low.wrapping_add(PROCESS_OWNED)) as u32;
    if obj != 0 {
        let vt = owned.vptr(c, obj);
        typed_vcall(c, obj, vt, SLOT_DTOR, &[DTOR_SLOT_ARG, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(c, GAME_PROCESS_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// The shared VFX/AIVFX update/render hook: call the owned object's virtual slot with the
/// delta-adjusted object pointer.
fn process_vcall(c: &mut Cpu, this: u32, owned: Owned, slot: u32) -> R<()> {
    let obj = c.lw(this.wrapping_add(PROCESS_OWNED)) as u32;
    let vt = owned.vptr(c, obj);
    typed_vcall(c, obj, vt, slot, &[0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- SSXApp destructor. ------------------------------------------------------------------------

/// `void SSXApp_dtor(SSXApp* self, int flags)` (0x2438f0): destroy the three embedded strings
/// (track, password, user) and run the app-manager base destructor with the whole incoming
/// `self` and `flags`.
pub fn ssx_app_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let low = this as u32;
    for off in [APP_STRING_TRACK, APP_STRING_PASSWORD, APP_STRING_USER] {
        let string = sx(low.wrapping_add(off));
        call_full(
            c,
            C_BX_STRING_DTOR,
            [string, STRING_DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
    }
    call_full(c, C_APP_MAN_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Deleting destructors: app modules. --------------------------------------------------------

pub fn app_module_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, APP_MODULE_VTABLE, 0)
}

pub fn pre_start_screen_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, APP_MODULE_VTABLE, 0)
}

pub fn app_module_vt47d818_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, APP_MODULE_VTABLE, 0)
}

pub fn start_screen_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, APP_MODULE_VTABLE, 0)
}

pub fn c_game_load_screen_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, APP_MODULE_VTABLE, 0)
}

pub fn c_fe_load_screen_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, APP_MODULE_VTABLE, 0)
}

// --- Deleting destructors: game states. --------------------------------------------------------

pub fn game_state_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_quit_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_idle_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_finish_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_reset_ai_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_pre_race_load_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_countdown_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_race_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_reset_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_restart_race_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_warp_to_event_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_event_select_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_event_switch_load_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_pre_race_menu_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_results_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_finish_cinematic_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

pub fn game_state_replay_playback_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GAME_STATE_VTABLE, PROCESS_VTABLE)
}

// --- Pause stack. ------------------------------------------------------------------------------

/// `void PauseStack_SetBase(int index)` (0x244240): look up the flag base in the table at
/// 0x4428f0 indexed by `index`, cache it at `gp-0x6a0` and store `index` in the record reached
/// through the table at `gp-0x69c`. Returns the loaded flag word (the old body's `v0`).
pub fn pause_stack_set_base(c: &mut Cpu, index: u32) -> u32 {
    let flag_at = PAUSE_FLAGS_TABLE.wrapping_add(index.wrapping_shl(2));
    let base = c.lw(flag_at) as u32;
    let record_index = c.lw(gp_off(c, -(GP_PAUSE_STACK_IDX as i32))) as u32;
    let record_at = PAUSE_STACK_RECORDS.wrapping_add(record_index.wrapping_shl(2));
    c.sw(gp_off(c, -(GP_PAUSE_STACK_BASE as i32)), base as u64);
    c.sw(record_at, index as u64);
    base
}

// --- Generic stream pause. ---------------------------------------------------------------------

pub fn generic_stream_pause_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GENERIC_STREAM_PAUSE_VTABLE, 0)
}

/// `int GenericStreamPause_v02(void* self, int value)` (0x2443f0): return the whole second
/// argument.
pub fn generic_stream_pause_v02(value: u64) -> u64 {
    value
}

// --- VFX process. ------------------------------------------------------------------------------

/// `void VfxProcess_dtor(VfxProcess* self, int flags)` (0x244410).
pub fn vfx_process_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    process_dtor(c, this, flags, VFX_PROCESS_VTABLE, Owned::Vfx)
}

/// `void VfxProcess_Update(VfxProcess* self)` (0x244478): slot `+0x10` of the owned object's
/// vtable.
pub fn vfx_process_update(c: &mut Cpu, this: u32) -> R<()> {
    process_vcall(c, this, Owned::Vfx, SLOT_UPDATE)
}

/// `void VfxProcess_Render(VfxProcess* self)` (0x2444a8): slot `+0x18` of the owned object's
/// vtable.
pub fn vfx_process_render(c: &mut Cpu, this: u32) -> R<()> {
    process_vcall(c, this, Owned::Vfx, SLOT_RENDER)
}

// --- GM handler destructors. -------------------------------------------------------------------

pub fn gm_handler_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GM_HANDLER_VTABLE, 0)
}

pub fn gm_handler0_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GM_HANDLER_VTABLE, 0)
}

pub fn gm_handler1_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GM_HANDLER_VTABLE, 0)
}

pub fn gm_handler8_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GM_HANDLER_VTABLE, 0)
}

pub fn gm_handler9_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GM_HANDLER_VTABLE, 0)
}

pub fn gm_handler2_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GM_HANDLER_VTABLE, 0)
}

pub fn gm_handler4_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GM_HANDLER_VTABLE, 0)
}

pub fn gm_handler5_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GM_HANDLER_VTABLE, 0)
}

pub fn gm_handler6_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GM_HANDLER_VTABLE, 0)
}

pub fn gm_handler7_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GM_HANDLER_VTABLE, 0)
}

pub fn gm_handler_unused_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags, GM_HANDLER_VTABLE, 0)
}

// --- AI VFX process. ---------------------------------------------------------------------------

/// `void AIVfxProcess_dtor(AIVfxProcess* self, int flags)` (0x2448e0).
pub fn aivfx_process_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    process_dtor(c, this, flags, AIVFX_PROCESS_VTABLE, Owned::Ai)
}

/// `void AIVfxProcess_Update(AIVfxProcess* self)` (0x244948): slot `+0x10` of the owned
/// object's vtable.
pub fn aivfx_process_update(c: &mut Cpu, this: u32) -> R<()> {
    process_vcall(c, this, Owned::Ai, SLOT_UPDATE)
}

/// `void AIVfxProcess_Render(AIVfxProcess* self)` (0x244978): slot `+0x18` of the owned
/// object's vtable.
pub fn aivfx_process_render(c: &mut Cpu, this: u32) -> R<()> {
    process_vcall(c, this, Owned::Ai, SLOT_RENDER)
}

// --- Stats process. ----------------------------------------------------------------------------

/// `void StatsProcess_dtor(StatsProcess* self, int flags)` (0x2449a8): republish the class
/// vtable, delete the owned processor at `+0x10`, then run the base process dtor.
pub fn stats_process_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let low = this as u32;
    wr32(c, low.wrapping_add(PROCESS_VTABLE), STATS_PROCESS_VTABLE);
    let owned = c.lw(low.wrapping_add(PROCESS_OWNED));
    call_full(c, OPERATOR_DELETE, [owned, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, GAME_PROCESS_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void StatsProcess_Update(StatsProcess* self)` (0x2449f8): forward to the update stub on
/// the owned processor at `+0x10`.
pub fn stats_process_update(c: &mut Cpu, this: u32) -> R<()> {
    let owned = c.lw(this.wrapping_add(PROCESS_OWNED));
    call_full(c, STATS_PROCESS_UPDATE_STUB, [owned, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void StatsProcess_Render(StatsProcess* self)` (0x244a18): forward to the render stub on
/// the owned processor at `+0x10`.
pub fn stats_process_render(c: &mut Cpu, this: u32) -> R<()> {
    let owned = c.lw(this.wrapping_add(PROCESS_OWNED));
    call_full(c, STATS_PROCESS_RENDER_STUB, [owned, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Progressive front-end state. --------------------------------------------------------------

/// `void cFEStateProgressive_Init(self)` (0x245248): add the state's screen to the UI engine
/// by hash name, play it when present, then set the instruction text.
pub fn c_fe_state_progressive_init(c: &mut Cpu, self_full: u64) -> R<()> {
    let low = self_full as u32;
    let engine = c.lw(low.wrapping_add(SELF_ENGINE));
    let hash = call_full(
        c,
        STR_HASH,
        [FE_PROGRESSIVE_NAME as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let screen = call_full(
        c,
        UI_ENGINE_ADD_SCREEN_BY_HASH_NAME,
        [engine, self_full, hash, 0, 0, 0, 0, 0],
    )?;
    c.sw(low.wrapping_add(SELF_SCREEN), screen);
    if screen != 0 {
        call_full(c, UI_SCREEN_PLAY_FRAME, [screen, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let hash = call_full(
        c,
        STR_HASH,
        [FE_PROGRESSIVE_TEXT as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let stored_screen = c.lw(low.wrapping_add(SELF_SCREEN));
    let text = call_full(
        c,
        UI_SCREEN_FIND_OBJECT,
        [stored_screen, hash, 0, 0, 0, 0, 0, 0],
    )?;
    if text != 0 {
        call_full(
            c,
            UI_TEXT_SET_ASCII_STRING,
            [text, UI_TEXT_ASCII as u64, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `int cFEStateProgressive_OnWidgetNotify(void* self, int widget, u64 id)` (0x2453e0):
/// 0x101 when the whole 64-bit widget id equals 6, else 0.
pub fn c_fe_state_progressive_on_widget_notify(widget_id: u64) -> u32 {
    if (widget_id ^ 6) == 0 { 0x101 } else { 0 }
}

// --- Game load state. --------------------------------------------------------------------------

/// `void cGameLoadState_dtor(cGameLoadState* self, int flags)` (0x2453f0): store the derived
/// vtable at `+8` and run `UIState_dtor(self, flags)`.
pub fn c_game_load_state_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let low = this as u32;
    c.g[V0][0] = sx(C_GAME_LOAD_STATE_VTABLE);
    wr32(
        c,
        low.wrapping_add(C_GAME_LOAD_STATE_VTABLE_FIELD),
        C_GAME_LOAD_STATE_VTABLE,
    );
    call_full(c, UI_STATE_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void cGameLoadState_Init(self)` (0x245418): initialise the game loader state: ask the BE
/// for its instance and interface, add the loading screen selected by the world mode byte
/// (mode 2 uses the QP screen hash, every other mode the ordinary one), play it when present,
/// then refresh both player rankings.
pub fn c_game_load_state_init(c: &mut Cpu, self_full: u64) -> R<()> {
    let low = self_full as u32;
    let be = call_full(c, BE_INSTANCE, [0; 8])?;
    call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let mode = c.lb(WORLD_MODE_BYTE) as i64;
    let engine = c.lw(low.wrapping_add(SELF_ENGINE));
    let hash_at = if mode == 2 {
        LOAD_SCREEN_HASH_QP
    } else {
        LOAD_SCREEN_HASH_OTHER
    };
    let hash = call_full(c, STR_HASH, [hash_at as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let screen = call_full(
        c,
        UI_ENGINE_ADD_SCREEN_BY_HASH_NAME,
        [engine, self_full, hash, 0, 0, 0, 0, 0],
    )?;
    c.sw(low.wrapping_add(SELF_SCREEN), screen);
    if screen != 0 {
        call_full(c, UI_SCREEN_PLAY_FRAME, [screen, 0, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(
        c,
        GAME_LOAD_UPDATE_PLAYER_RANKING,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        GAME_LOAD_UPDATE_PLAYER_RANKING,
        [self_full, 1, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// The hint line of the load states, as an owned value: the app timer word (`cvt.w.s`) through
/// the `HINT_FORMAT` text (`UStr_SprintfAsciiFmt_2`, owned UTF-16 formatter), without the NUL.
fn hint_text(c: &mut Cpu, timer_raw: u32) -> R<Vec<u16>> {
    let mut format = Vec::new();
    loop {
        let byte = c.lbu(HINT_FORMAT.wrapping_add(format.len() as u32)) as u8;
        if byte == 0 || format.len() >= 0x400 {
            break;
        }
        format.push(byte);
    }
    let converted = FpuF32(timer_raw).to_i32() as u32;
    match ustr_sprintf_ascii_checked(&format, &[WArg::Int(converted)]) {
        Ok(units) => Ok(units),
        Err(fault) => {
            c.fatal(0x0024_54f8, &format!("load hint text: {fault:?}"));
            Err(Unwound)
        }
    }
}

/// Put the hint line `timer_raw` formats to into the text object `obj` with
/// `UIText_SetWideStringInternal` (0x3a0e90). The formatted line is a Rust value; it is lent to
/// the register-level setter in lent guest memory (`scratch::lend`, an ABI view for that one
/// call).
pub(crate) fn set_hint_text(c: &mut Cpu, obj: u64, timer_raw: u32) -> R<()> {
    let units = hint_text(c, timer_raw)?;
    lend(c, 2 * (units.len() as u32 + 1), |c, buf| -> R<()> {
        for (k, &unit) in units.iter().enumerate() {
            c.sh(buf.wrapping_add(2 * k as u32), u64::from(unit));
        }
        c.sh(buf.wrapping_add(2 * units.len() as u32), 0);
        call_full(c, UI_TEXT_SET_WIDE_STRING, [obj, sx(buf), 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

/// `int cGameLoadState_TransitionIn(self, refresh)` (0x2454f8): look the hint object up by hash
/// on the screen at `self + 0x40`, put the timer percentage text into it, and with `refresh`
/// refresh both player rankings; returns 0.
pub fn c_game_load_state_transition_in(c: &mut Cpu, self_full: u64, refresh: u64) -> R<u32> {
    let hash = call_full(c, STR_HASH, [HINT_LOOKUP_NAME as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let screen = c.lw((self_full as u32).wrapping_add(SELF_SCREEN));
    let obj = call_full(c, UI_SCREEN_FIND_OBJECT, [screen, hash, 0, 0, 0, 0, 0, 0])?;
    if obj != 0 {
        let app = c.lw(gp_off(c, GP_APP_MAN as i32)) as u32;
        let raw = c.lw(app.wrapping_add(APP_MAN_TIMER)) as u32;
        set_hint_text(c, obj, raw)?;
    }
    if refresh != 0 {
        call_full(
            c,
            GAME_LOAD_UPDATE_PLAYER_RANKING,
            [self_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            GAME_LOAD_UPDATE_PLAYER_RANKING,
            [self_full, 1, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = sx(v);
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

fn a_ssx_app_dtor(c: &mut Cpu) {
    adapt(c, e_ssx_app_dtor)
}

fn e_ssx_app_dtor(c: &mut Cpu, a: &Args) -> Done {
    ssx_app_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_app_module_dtor(c: &mut Cpu) {
    adapt(c, e_app_module_dtor)
}

fn e_app_module_dtor(c: &mut Cpu, a: &Args) -> Done {
    app_module_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_pre_start_screen_dtor(c: &mut Cpu) {
    adapt(c, e_pre_start_screen_dtor)
}

fn e_pre_start_screen_dtor(c: &mut Cpu, a: &Args) -> Done {
    pre_start_screen_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_app_module_vt47d818_dtor(c: &mut Cpu) {
    adapt(c, e_app_module_vt47d818_dtor)
}

fn e_app_module_vt47d818_dtor(c: &mut Cpu, a: &Args) -> Done {
    app_module_vt47d818_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_start_screen_dtor(c: &mut Cpu) {
    adapt(c, e_start_screen_dtor)
}

fn e_start_screen_dtor(c: &mut Cpu, a: &Args) -> Done {
    start_screen_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_game_load_screen_dtor(c: &mut Cpu) {
    adapt(c, e_c_game_load_screen_dtor)
}

fn e_c_game_load_screen_dtor(c: &mut Cpu, a: &Args) -> Done {
    c_game_load_screen_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_fe_load_screen_dtor(c: &mut Cpu) {
    adapt(c, e_c_fe_load_screen_dtor)
}

fn e_c_fe_load_screen_dtor(c: &mut Cpu, a: &Args) -> Done {
    c_fe_load_screen_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_dtor(c: &mut Cpu) {
    adapt(c, e_game_state_dtor)
}

fn e_game_state_dtor(c: &mut Cpu, a: &Args) -> Done {
    game_state_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_quit_v01(c: &mut Cpu) {
    adapt(c, e_game_state_quit_v01)
}

fn e_game_state_quit_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_quit_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_idle_v01(c: &mut Cpu) {
    adapt(c, e_game_state_idle_v01)
}

fn e_game_state_idle_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_idle_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_finish_v01(c: &mut Cpu) {
    adapt(c, e_game_state_finish_v01)
}

fn e_game_state_finish_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_finish_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_reset_ai_v01(c: &mut Cpu) {
    adapt(c, e_game_state_reset_ai_v01)
}

fn e_game_state_reset_ai_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_reset_ai_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_pre_race_load_v01(c: &mut Cpu) {
    adapt(c, e_game_state_pre_race_load_v01)
}

fn e_game_state_pre_race_load_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_pre_race_load_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_countdown_v01(c: &mut Cpu) {
    adapt(c, e_game_state_countdown_v01)
}

fn e_game_state_countdown_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_countdown_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_race_v01(c: &mut Cpu) {
    adapt(c, e_game_state_race_v01)
}

fn e_game_state_race_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_race_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_reset_v01(c: &mut Cpu) {
    adapt(c, e_game_state_reset_v01)
}

fn e_game_state_reset_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_reset_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_restart_race_v01(c: &mut Cpu) {
    adapt(c, e_game_state_restart_race_v01)
}

fn e_game_state_restart_race_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_restart_race_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_warp_to_event_v01(c: &mut Cpu) {
    adapt(c, e_game_state_warp_to_event_v01)
}

fn e_game_state_warp_to_event_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_warp_to_event_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_event_select_v01(c: &mut Cpu) {
    adapt(c, e_game_state_event_select_v01)
}

fn e_game_state_event_select_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_event_select_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_event_switch_load_v01(c: &mut Cpu) {
    adapt(c, e_game_state_event_switch_load_v01)
}

fn e_game_state_event_switch_load_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_event_switch_load_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_pre_race_menu_v01(c: &mut Cpu) {
    adapt(c, e_game_state_pre_race_menu_v01)
}

fn e_game_state_pre_race_menu_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_pre_race_menu_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_results_v01(c: &mut Cpu) {
    adapt(c, e_game_state_results_v01)
}

fn e_game_state_results_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_results_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_finish_cinematic_v01(c: &mut Cpu) {
    adapt(c, e_game_state_finish_cinematic_v01)
}

fn e_game_state_finish_cinematic_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_finish_cinematic_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_game_state_replay_playback_v01(c: &mut Cpu) {
    adapt(c, e_game_state_replay_playback_v01)
}

fn e_game_state_replay_playback_v01(c: &mut Cpu, a: &Args) -> Done {
    game_state_replay_playback_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_pause_stack_set_base(c: &mut Cpu) {
    adapt(c, e_pause_stack_set_base)
}

fn e_pause_stack_set_base(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(pause_stack_set_base(c, a.w(0))))
}

fn a_generic_stream_pause_v01(c: &mut Cpu) {
    adapt(c, e_generic_stream_pause_v01)
}

fn e_generic_stream_pause_v01(c: &mut Cpu, a: &Args) -> Done {
    generic_stream_pause_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_generic_stream_pause_v02(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = generic_stream_pause_v02(arg64(c, 1));
    done_u64(c, ra, Ok(v));
}

fn a_vfx_process_dtor(c: &mut Cpu) {
    adapt(c, e_vfx_process_dtor)
}

fn e_vfx_process_dtor(c: &mut Cpu, a: &Args) -> Done {
    vfx_process_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_vfx_process_update(c: &mut Cpu) {
    adapt(c, e_vfx_process_update)
}

fn e_vfx_process_update(c: &mut Cpu, a: &Args) -> Done {
    vfx_process_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_vfx_process_render(c: &mut Cpu) {
    adapt(c, e_vfx_process_render)
}

fn e_vfx_process_render(c: &mut Cpu, a: &Args) -> Done {
    vfx_process_render(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_gm_handler_dtor(c: &mut Cpu) {
    adapt(c, e_gm_handler_dtor)
}

fn e_gm_handler_dtor(c: &mut Cpu, a: &Args) -> Done {
    gm_handler_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_gm_handler0_v01(c: &mut Cpu) {
    adapt(c, e_gm_handler0_v01)
}

fn e_gm_handler0_v01(c: &mut Cpu, a: &Args) -> Done {
    gm_handler0_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_gm_handler1_v01(c: &mut Cpu) {
    adapt(c, e_gm_handler1_v01)
}

fn e_gm_handler1_v01(c: &mut Cpu, a: &Args) -> Done {
    gm_handler1_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_gm_handler8_v01(c: &mut Cpu) {
    adapt(c, e_gm_handler8_v01)
}

fn e_gm_handler8_v01(c: &mut Cpu, a: &Args) -> Done {
    gm_handler8_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_gm_handler9_v01(c: &mut Cpu) {
    adapt(c, e_gm_handler9_v01)
}

fn e_gm_handler9_v01(c: &mut Cpu, a: &Args) -> Done {
    gm_handler9_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_gm_handler2_v01(c: &mut Cpu) {
    adapt(c, e_gm_handler2_v01)
}

fn e_gm_handler2_v01(c: &mut Cpu, a: &Args) -> Done {
    gm_handler2_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_gm_handler4_v01(c: &mut Cpu) {
    adapt(c, e_gm_handler4_v01)
}

fn e_gm_handler4_v01(c: &mut Cpu, a: &Args) -> Done {
    gm_handler4_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_gm_handler5_v01(c: &mut Cpu) {
    adapt(c, e_gm_handler5_v01)
}

fn e_gm_handler5_v01(c: &mut Cpu, a: &Args) -> Done {
    gm_handler5_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_gm_handler6_v01(c: &mut Cpu) {
    adapt(c, e_gm_handler6_v01)
}

fn e_gm_handler6_v01(c: &mut Cpu, a: &Args) -> Done {
    gm_handler6_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_gm_handler7_v01(c: &mut Cpu) {
    adapt(c, e_gm_handler7_v01)
}

fn e_gm_handler7_v01(c: &mut Cpu, a: &Args) -> Done {
    gm_handler7_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_gm_handler_unused_v01(c: &mut Cpu) {
    adapt(c, e_gm_handler_unused_v01)
}

fn e_gm_handler_unused_v01(c: &mut Cpu, a: &Args) -> Done {
    gm_handler_unused_v01(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_aivfx_process_dtor(c: &mut Cpu) {
    adapt(c, e_aivfx_process_dtor)
}

fn e_aivfx_process_dtor(c: &mut Cpu, a: &Args) -> Done {
    aivfx_process_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_aivfx_process_update(c: &mut Cpu) {
    adapt(c, e_aivfx_process_update)
}

fn e_aivfx_process_update(c: &mut Cpu, a: &Args) -> Done {
    aivfx_process_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_aivfx_process_render(c: &mut Cpu) {
    adapt(c, e_aivfx_process_render)
}

fn e_aivfx_process_render(c: &mut Cpu, a: &Args) -> Done {
    aivfx_process_render(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_stats_process_dtor(c: &mut Cpu) {
    adapt(c, e_stats_process_dtor)
}

fn e_stats_process_dtor(c: &mut Cpu, a: &Args) -> Done {
    stats_process_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_stats_process_update(c: &mut Cpu) {
    adapt(c, e_stats_process_update)
}

fn e_stats_process_update(c: &mut Cpu, a: &Args) -> Done {
    stats_process_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_stats_process_render(c: &mut Cpu) {
    adapt(c, e_stats_process_render)
}

fn e_stats_process_render(c: &mut Cpu, a: &Args) -> Done {
    stats_process_render(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_c_fe_state_progressive_init(c: &mut Cpu) {
    adapt(c, e_c_fe_state_progressive_init)
}

fn e_c_fe_state_progressive_init(c: &mut Cpu, a: &Args) -> Done {
    c_fe_state_progressive_init(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_c_fe_state_progressive_on_widget_notify(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_fe_state_progressive_on_widget_notify(arg64(c, 2));
    done_u32(c, ra, Ok(v));
}

fn a_c_game_load_state_dtor(c: &mut Cpu) {
    adapt(c, e_c_game_load_state_dtor)
}

fn e_c_game_load_state_dtor(c: &mut Cpu, a: &Args) -> Done {
    c_game_load_state_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_game_load_state_init(c: &mut Cpu) {
    adapt(c, e_c_game_load_state_init)
}

fn e_c_game_load_state_init(c: &mut Cpu, a: &Args) -> Done {
    c_game_load_state_init(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_c_game_load_state_transition_in(c: &mut Cpu) {
    adapt(c, e_c_game_load_state_transition_in)
}

fn e_c_game_load_state_transition_in(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_game_load_state_transition_in(
        c,
        a.d(0),
        a.d(1),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0024_54f8,
        a_c_game_load_state_transition_in,
        "cGameLoadState_TransitionIn",
    ),
    (0x0024_38f0, a_ssx_app_dtor, "SSXApp_dtor"),
    (0x0024_3a40, a_app_module_dtor, "AppModule_dtor"),
    (0x0024_3a80, a_pre_start_screen_dtor, "PreStartScreen_dtor"),
    (
        0x0024_3ae8,
        a_app_module_vt47d818_dtor,
        "AppModuleVt47d818_dtor",
    ),
    (0x0024_3b50, a_start_screen_dtor, "StartScreen_dtor"),
    (
        0x0024_3b80,
        a_c_game_load_screen_dtor,
        "cGameLoadScreen_dtor",
    ),
    (0x0024_3c00, a_c_fe_load_screen_dtor, "cFELoadScreen_dtor"),
    (0x0024_3c80, a_game_state_dtor, "GameState_dtor"),
    (0x0024_3cf0, a_game_state_quit_v01, "GameStateQuit_v01"),
    (0x0024_3d58, a_game_state_idle_v01, "GameStateIdle_v01"),
    (0x0024_3d88, a_game_state_finish_v01, "GameStateFinish_v01"),
    (
        0x0024_3db8,
        a_game_state_reset_ai_v01,
        "GameStateResetAI_v01",
    ),
    (
        0x0024_3e20,
        a_game_state_pre_race_load_v01,
        "GameStatePreRaceLoad_v01",
    ),
    (
        0x0024_3e50,
        a_game_state_countdown_v01,
        "GameStateCountdown_v01",
    ),
    (0x0024_3eb8, a_game_state_race_v01, "GameStateRace_v01"),
    (0x0024_3f20, a_game_state_reset_v01, "GameStateReset_v01"),
    (
        0x0024_3f50,
        a_game_state_restart_race_v01,
        "GameStateRestartRace_v01",
    ),
    (
        0x0024_3fc0,
        a_game_state_warp_to_event_v01,
        "GameStateWarpToEvent_v01",
    ),
    (
        0x0024_4028,
        a_game_state_event_select_v01,
        "GameStateEventSelect_v01",
    ),
    (
        0x0024_4060,
        a_game_state_event_switch_load_v01,
        "GameStateEventSwitchLoad_v01",
    ),
    (
        0x0024_4090,
        a_game_state_pre_race_menu_v01,
        "GameStatePreRaceMenu_v01",
    ),
    (
        0x0024_40f8,
        a_game_state_results_v01,
        "GameStateResults_v01",
    ),
    (
        0x0024_4160,
        a_game_state_finish_cinematic_v01,
        "GameStateFinishCinematic_v01",
    ),
    (
        0x0024_41c8,
        a_game_state_replay_playback_v01,
        "GameStateReplayPlayback_v01",
    ),
    (0x0024_4240, a_pause_stack_set_base, "PauseStack_SetBase"),
    (
        0x0024_43c0,
        a_generic_stream_pause_v01,
        "GenericStreamPause_v01",
    ),
    (
        0x0024_43f0,
        a_generic_stream_pause_v02,
        "GenericStreamPause_v02",
    ),
    (0x0024_4410, a_vfx_process_dtor, "VfxProcess_dtor"),
    (0x0024_4478, a_vfx_process_update, "VfxProcess_Update"),
    (0x0024_44a8, a_vfx_process_render, "VfxProcess_Render"),
    (0x0024_44f0, a_gm_handler_dtor, "GMHandler_dtor"),
    (0x0024_4560, a_gm_handler0_v01, "GMHandler0_v01"),
    (0x0024_4590, a_gm_handler1_v01, "GMHandler1_v01"),
    (0x0024_45c0, a_gm_handler8_v01, "GMHandler8_v01"),
    (0x0024_45f0, a_gm_handler9_v01, "GMHandler9_v01"),
    (0x0024_4630, a_gm_handler2_v01, "GMHandler2_v01"),
    (0x0024_4660, a_gm_handler4_v01, "GMHandler4_v01"),
    (0x0024_4690, a_gm_handler5_v01, "GMHandler5_v01"),
    (0x0024_46c0, a_gm_handler6_v01, "GMHandler6_v01"),
    (0x0024_46f0, a_gm_handler7_v01, "GMHandler7_v01"),
    (0x0024_4720, a_gm_handler_unused_v01, "GMHandlerUnused_v01"),
    (0x0024_48e0, a_aivfx_process_dtor, "AIVfxProcess_dtor"),
    (0x0024_4948, a_aivfx_process_update, "AIVfxProcess_Update"),
    (0x0024_4978, a_aivfx_process_render, "AIVfxProcess_Render"),
    (0x0024_49a8, a_stats_process_dtor, "StatsProcess_dtor"),
    (0x0024_49f8, a_stats_process_update, "StatsProcess_Update"),
    (0x0024_4a18, a_stats_process_render, "StatsProcess_Render"),
    (
        0x0024_5248,
        a_c_fe_state_progressive_init,
        "cFEStateProgressive_Init",
    ),
    (
        0x0024_53e0,
        a_c_fe_state_progressive_on_widget_notify,
        "cFEStateProgressive_OnWidgetNotify",
    ),
    (0x0024_53f0, a_c_game_load_state_dtor, "cGameLoadState_dtor"),
    (0x0024_5418, a_c_game_load_state_init, "cGameLoadState_Init"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod hint_fixture {
    use super::*;
    use crate::difftest::{elf_image, put_c_str};

    pub(crate) fn timer(c: &mut Cpu, seed: u32) -> u32 {
        elf_image(c);
        put_c_str(c, HINT_FORMAT, "%3d%%");
        // Even seeds skip the setter. Exercise every conversion on the odd seeds.
        [
            0x3f80_0000, // 1.0
            0xc060_0000, // -3.5
            0x0000_0000, // 0.0
            0x8000_0000, // -0.0
            0x4b7f_ffff, // 16777215.0
            0xcf00_0000, // -2147483648.0
            0x3e4c_cccd, // 0.2
            0xc47a_0000, // -1000.0
        ][(seed / 2 % 8) as usize]
    }

    // The stack is skipped. Save the line while the setter has it, including the NUL.
    pub(crate) fn save_line(c: &mut Cpu, dest: u32) {
        let text = c.g[ssx3_ee_rt::cpu::reg::A1][0] as u32;
        const MAX_HINT_UNITS: u32 = 11 + 1 + 1; // Signed i32, percent sign and NUL.
        for i in 0..MAX_HINT_UNITS {
            let unit = c.bus.read16(text + 2 * i);
            c.bus.write16(dest + 2 * i, unit);
            if unit == 0 {
                return;
            }
        }
        panic!("load hint exceeds a signed decimal word and a percent sign");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`).
    const GATE: u32 = DATA + 0x3630;
    const MAGIC: u32 = 0x5e24_0034;

    /// This module's private fixture range: DATA + 0x13c_0000 .. DATA + 0x140_0000.
    const F: u32 = DATA + 0x13c_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;

    const CFG_HASH: u32 = 0x00;
    const CFG_SCREEN: u32 = 0x08;
    const CFG_OBJ: u32 = 0x10;
    const CFG_BE: u32 = 0x18;
    const CFG_IFACE: u32 = 0x20;

    const OBJ: u32 = F + 0x1000;
    const OBJ2: u32 = F + 0x2000;
    const ENGINE: u32 = F + 0x3000;
    const VT: u32 = F + 0x4000;
    const APP: u32 = F + 0x5000;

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

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    /// About half the seeds adopt the owned manager (after every raw write), so the typed
    /// vtable word is read from the live object on those; the rest read the guest words.
    fn adopt_manager(c: &mut Cpu, seed: u32, vfx: bool) {
        if seed % 4 < 2 {
            return;
        }
        if vfx {
            c.note_block(OBJ2, 0x48);
            c.object::<ssx3_game_base::vfx_man::VfxMan>(OBJ2);
        } else {
            c.note_block(OBJ2, 8);
            c.object::<ssx3_game_base::vfx_man::AiVfxMan>(OBJ2);
        }
    }

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt + off, delta as u16);
        put32(c, vt + off + 4, target);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x40 / 8 {
            put64(c, CFG + 8 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    /// Each fake `black_box`es its own name: in the skeleton build every `__generated` body is
    /// the same panic stub, so fakes with the same body (all the `v0 = 0` ones, among them
    /// `fake_stats_update` and `fake_stats_render`) would be folded into one function, and
    /// `hook`, which knows a fake by its address, would leave all but the first slot
    /// running their ports. `arm` asserts that the addresses differ.
    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    std::hint::black_box(concat!(module_path!(), "::", stringify!($name)));
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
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
                    let all: &[fn(&mut Cpu)] = &[$($name),*];
                    for (i, f) in all.iter().enumerate() {
                        for g in &all[..i] {
                            assert_ne!(
                                *f as usize,
                                *g as usize,
                                "two ssxappdtor fakes were folded into one"
                            );
                        }
                    }
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_c_bx_string_dtor s10 OVERRIDE_00318260 f_00318260__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_c_app_man_dtor s10 OVERRIDE_00316D28 f_00316d28__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_operator_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_str_hash s10 OVERRIDE_00317670 f_00317670__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_HASH);
        };
        fake_game_process_dtor s11 OVERRIDE_003546C8 f_003546c8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_be_get s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_BE);
        };
        fake_be_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_IFACE);
        };
        fake_update_player_ranking s06 OVERRIDE_00246CF8 f_00246cf8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_sprintf s08 OVERRIDE_002C27C0 f_002c27c0__generated |c| {
            // The typed side formats the hint line natively: run the real producer here and
            // leave its call out of the comparison (its text lands in the stack window).
            fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        };
        fake_stats_update s09 OVERRIDE_002D21B0 f_002d21b0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_stats_render s09 OVERRIDE_002D21B8 f_002d21b8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_ui_state_dtor s13 OVERRIDE_0039E390 f_0039e390__generated |c| {
            c.g[V0][0] = 0;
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
        fake_ui_set_ascii s13 OVERRIDE_003A0C50 f_003a0c50__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_ui_set_wide s13 OVERRIDE_003A0E90 f_003a0e90__generated |c| {
            hint_fixture::save_line(c, F + 0x300);
            c.g[V0][0] = 0;
        };
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    fn dtor_flags(seed: u32) -> u64 {
        const FLAGS: [u64; 8] = [0, 1, 2, 3, 0x1_0001, 0xffff_ffff, 0xffff_fffe, 0x8000_0000];
        FLAGS[(seed as usize) % FLAGS.len()]
    }

    macro_rules! deleting_tests {
        ($(($test:ident, $addr:expr, $gen:ident, $adapter:ident)),* $(,)?) => {
            $(
                /// Deleting destructor branches: `flags & 1` both ways (even/odd low bit, with
                /// high bits in `a1`), whole 64-bit `self` forwarded to the delete call and its
                /// low word used for the vtable store.
                #[test]
                fn $test() {
                    fn new(c: &mut Cpu) {
                        $adapter(c);
                    }
                    fakes::boundary( new, 32, &|c, seed| {
                        let mut r = prepare(c, seed, $addr);
                        fill(c, &mut r, OBJ, 0x40 / 4);
                        c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                        c.g[A1][0] = dtor_flags(seed);
                    });
                }
            )*
        };
    }

    // --- SSXApp_dtor. -------------------------------------------------------------------------
    // Straight line: three string destructors at +0xcc/+0xc8/+0xc4 with flags 2, then the app
    // manager base destructor with the whole incoming self and flags; high bits on self are
    // dropped for the string addresses and kept for the base call.

    pair_u64!(new_ssx_app_dtor, a_ssx_app_dtor);

    #[test]
    fn ssx_app_dtor_boundary() {
        fakes::boundary(new_ssx_app_dtor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_38f0);
            fill(c, &mut r, OBJ, 0x100 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- App/load-screen destructors. --------------------------------------------------------
    // Branches: `flags & 1` both ways (even/odd, high bits included), whole self delete lane.

    deleting_tests!(
        (
            app_module_dtor_boundary,
            0x0024_3a40,
            f_00243a40__generated,
            a_app_module_dtor
        ),
        (
            pre_start_screen_dtor_boundary,
            0x0024_3a80,
            f_00243a80__generated,
            a_pre_start_screen_dtor
        ),
        (
            app_module_vt47d818_dtor_boundary,
            0x0024_3ae8,
            f_00243ae8__generated,
            a_app_module_vt47d818_dtor
        ),
        (
            start_screen_dtor_boundary,
            0x0024_3b50,
            f_00243b50__generated,
            a_start_screen_dtor
        ),
        (
            c_game_load_screen_dtor_boundary,
            0x0024_3b80,
            f_00243b80__generated,
            a_c_game_load_screen_dtor
        ),
        (
            c_fe_load_screen_dtor_boundary,
            0x0024_3c00,
            f_00243c00__generated,
            a_c_fe_load_screen_dtor
        ),
    );

    // --- GameState destructors. --------------------------------------------------------------
    // Branches: `flags & 1` both ways; vtable store at `this+0xc` with whole self delete lane.

    deleting_tests!(
        (
            game_state_dtor_boundary,
            0x0024_3c80,
            f_00243c80__generated,
            a_game_state_dtor
        ),
        (
            game_state_quit_v01_boundary,
            0x0024_3cf0,
            f_00243cf0__generated,
            a_game_state_quit_v01
        ),
        (
            game_state_idle_v01_boundary,
            0x0024_3d58,
            f_00243d58__generated,
            a_game_state_idle_v01
        ),
        (
            game_state_finish_v01_boundary,
            0x0024_3d88,
            f_00243d88__generated,
            a_game_state_finish_v01
        ),
        (
            game_state_reset_ai_v01_boundary,
            0x0024_3db8,
            f_00243db8__generated,
            a_game_state_reset_ai_v01
        ),
        (
            game_state_pre_race_load_v01_boundary,
            0x0024_3e20,
            f_00243e20__generated,
            a_game_state_pre_race_load_v01
        ),
        (
            game_state_countdown_v01_boundary,
            0x0024_3e50,
            f_00243e50__generated,
            a_game_state_countdown_v01
        ),
        (
            game_state_race_v01_boundary,
            0x0024_3eb8,
            f_00243eb8__generated,
            a_game_state_race_v01
        ),
        (
            game_state_reset_v01_boundary,
            0x0024_3f20,
            f_00243f20__generated,
            a_game_state_reset_v01
        ),
        (
            game_state_restart_race_v01_boundary,
            0x0024_3f50,
            f_00243f50__generated,
            a_game_state_restart_race_v01
        ),
        (
            game_state_warp_to_event_v01_boundary,
            0x0024_3fc0,
            f_00243fc0__generated,
            a_game_state_warp_to_event_v01
        ),
        (
            game_state_event_select_v01_boundary,
            0x0024_4028,
            f_00244028__generated,
            a_game_state_event_select_v01
        ),
        (
            game_state_event_switch_load_v01_boundary,
            0x0024_4060,
            f_00244060__generated,
            a_game_state_event_switch_load_v01
        ),
        (
            game_state_pre_race_menu_v01_boundary,
            0x0024_4090,
            f_00244090__generated,
            a_game_state_pre_race_menu_v01
        ),
        (
            game_state_results_v01_boundary,
            0x0024_40f8,
            f_002440f8__generated,
            a_game_state_results_v01
        ),
        (
            game_state_finish_cinematic_v01_boundary,
            0x0024_4160,
            f_00244160__generated,
            a_game_state_finish_cinematic_v01
        ),
        (
            game_state_replay_playback_v01_boundary,
            0x0024_41c8,
            f_002441c8__generated,
            a_game_state_replay_playback_v01
        ),
    );

    // --- PauseStack_SetBase (0x244240). ------------------------------------------------------
    // Leaf: no branches. Table index wraps 32-bit, record index read from gp-0x69c shifts
    // left by 2, flag base stored at gp-0x6a0 and the index in the record; both whole
    // incoming a0 high bits and sign-extended table word result are checked.

    pair_u64!(new_pause_stack_set_base, a_pause_stack_set_base);

    #[test]
    fn pause_stack_set_base_boundary() {
        fakes::boundary_mapped(
            new_pause_stack_set_base,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_4240);
                let index = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 7,
                    5 => 0xffff_ffff,
                    6 => 0x4000_0000,
                    _ => seed,
                };
                let table_at = PAUSE_FLAGS_TABLE.wrapping_add(index.wrapping_shl(2));
                let word = if seed % 4 == 0 {
                    0x8000_0000 | r.next_u32()
                } else {
                    r.next_u32()
                };
                put32(c, table_at, word);
                put32(
                    c,
                    GAME_GP.wrapping_sub(GP_PAUSE_STACK_IDX),
                    (seed as u32) % 5,
                );
                fill(c, &mut r, PAUSE_STACK_RECORDS, 8);
                c.g[A0][0] = high_bits(&mut r, seed) | index as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GenericStreamPause_v01 (0x2443c0). --------------------------------------------------
    // Branches: `flags & 1` both ways; vtable store at this+0 with whole self delete lane.

    deleting_tests!((
        generic_stream_pause_v01_boundary,
        0x0024_43c0,
        f_002443c0__generated,
        a_generic_stream_pause_v01
    ),);

    // --- GenericStreamPause_v02 (0x2443f0). --------------------------------------------------
    // Leaf: no branches; returns the whole 64-bit second argument (noncanonical high words
    // included).

    pair_u64!(new_generic_stream_pause_v02, a_generic_stream_pause_v02);

    #[test]
    fn generic_stream_pause_v02_boundary() {
        fakes::boundary_mapped(
            new_generic_stream_pause_v02,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_43f0);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VfxProcess_dtor (0x244410). ---------------------------------------------------------
    // Branches: owned object at +0x10 null vs non-null; slot-1 virtual with signed delta edges
    // (the virtual target is the fixture stand-in `fakes::FAKE`); whole incoming self/flags
    // reach the base process dtor.

    pair_u64!(new_vfx_process_dtor, a_vfx_process_dtor);

    #[test]
    fn vfx_process_dtor_boundary() {
        fakes::boundary(new_vfx_process_dtor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_4410);
            fill(c, &mut r, OBJ, 0x40 / 4);
            fill(c, &mut r, OBJ2, 0x60 / 4);
            fill(c, &mut r, VT, 0x40 / 4);
            let obj = if seed % 2 == 0 { 0 } else { OBJ2 };
            put32(c, OBJ + PROCESS_OWNED, obj);
            put32(c, OBJ2 + VFX_OBJECT_VTABLE, VT);
            adopt_manager(c, seed, true);
            set_slot(c, VT, SLOT_DTOR_DELTA, delta_for(seed, &mut r), fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- VfxProcess_Update / Render (0x244478 / 0x2444a8). -----------------------------------
    // Straight line: owned object at +0x10, vtable pointer at object+0x44, slot +0x10 or
    // +0x18 with signed delta edges; virtual target is the fixture stand-in `fakes::FAKE`.

    pair_u64!(new_vfx_process_update, a_vfx_process_update);

    #[test]
    fn vfx_process_update_boundary() {
        fakes::boundary(new_vfx_process_update, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_4478);
            fill(c, &mut r, OBJ, 0x40 / 4);
            fill(c, &mut r, OBJ2, 0x60 / 4);
            fill(c, &mut r, VT, 0x40 / 4);
            put32(c, OBJ + PROCESS_OWNED, OBJ2);
            put32(c, OBJ2 + VFX_OBJECT_VTABLE, VT);
            adopt_manager(c, seed, true);
            set_slot(
                c,
                VT,
                SLOT_UPDATE_DELTA,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            c.g[A0][0] = OBJ as u64;
        });
    }

    pair_u64!(new_vfx_process_render, a_vfx_process_render);

    #[test]
    fn vfx_process_render_boundary() {
        fakes::boundary(new_vfx_process_render, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_44a8);
            fill(c, &mut r, OBJ, 0x40 / 4);
            fill(c, &mut r, OBJ2, 0x60 / 4);
            fill(c, &mut r, VT, 0x40 / 4);
            put32(c, OBJ + PROCESS_OWNED, OBJ2);
            put32(c, OBJ2 + VFX_OBJECT_VTABLE, VT);
            adopt_manager(c, seed, true);
            set_slot(
                c,
                VT,
                SLOT_RENDER_DELTA,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            c.g[A0][0] = OBJ as u64;
        });
    }

    // --- GMHandler destructors. --------------------------------------------------------------
    // Branches: `flags & 1` both ways; vtable store at this+0 with whole self delete lane.

    deleting_tests!(
        (
            gm_handler_dtor_boundary,
            0x0024_44f0,
            f_002444f0__generated,
            a_gm_handler_dtor
        ),
        (
            gm_handler0_v01_boundary,
            0x0024_4560,
            f_00244560__generated,
            a_gm_handler0_v01
        ),
        (
            gm_handler1_v01_boundary,
            0x0024_4590,
            f_00244590__generated,
            a_gm_handler1_v01
        ),
        (
            gm_handler8_v01_boundary,
            0x0024_45c0,
            f_002445c0__generated,
            a_gm_handler8_v01
        ),
        (
            gm_handler9_v01_boundary,
            0x0024_45f0,
            f_002445f0__generated,
            a_gm_handler9_v01
        ),
        (
            gm_handler2_v01_boundary,
            0x0024_4630,
            f_00244630__generated,
            a_gm_handler2_v01
        ),
        (
            gm_handler4_v01_boundary,
            0x0024_4660,
            f_00244660__generated,
            a_gm_handler4_v01
        ),
        (
            gm_handler5_v01_boundary,
            0x0024_4690,
            f_00244690__generated,
            a_gm_handler5_v01
        ),
        (
            gm_handler6_v01_boundary,
            0x0024_46c0,
            f_002446c0__generated,
            a_gm_handler6_v01
        ),
        (
            gm_handler7_v01_boundary,
            0x0024_46f0,
            f_002446f0__generated,
            a_gm_handler7_v01
        ),
        (
            gm_handler_unused_v01_boundary,
            0x0024_4720,
            f_00244720__generated,
            a_gm_handler_unused_v01
        ),
    );

    // --- AIVfxProcess_dtor (0x2448e0). -------------------------------------------------------
    // Branches: owned object at +0x10 null vs non-null; vtable pointer at object+0x4, slot-1
    // virtual with signed delta edges; whole self/flags reach the base process dtor.

    pair_u64!(new_aivfx_process_dtor, a_aivfx_process_dtor);

    #[test]
    fn aivfx_process_dtor_boundary() {
        fakes::boundary(new_aivfx_process_dtor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_48e0);
            fill(c, &mut r, OBJ, 0x40 / 4);
            fill(c, &mut r, OBJ2, 0x60 / 4);
            fill(c, &mut r, VT, 0x40 / 4);
            let obj = if seed % 2 == 0 { 0 } else { OBJ2 };
            put32(c, OBJ + PROCESS_OWNED, obj);
            put32(c, OBJ2 + AIVFX_OBJECT_VTABLE, VT);
            adopt_manager(c, seed, false);
            set_slot(c, VT, SLOT_DTOR_DELTA, delta_for(seed, &mut r), fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- AIVfxProcess_Update / Render (0x244948 / 0x244978). --------------------------------
    // Straight line: owned object at +0x10, vtable pointer at object+0x4, slot +0x10 or +0x18
    // with signed delta edges.

    pair_u64!(new_aivfx_process_update, a_aivfx_process_update);

    #[test]
    fn aivfx_process_update_boundary() {
        fakes::boundary(new_aivfx_process_update, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_4948);
            fill(c, &mut r, OBJ, 0x40 / 4);
            fill(c, &mut r, OBJ2, 0x60 / 4);
            fill(c, &mut r, VT, 0x40 / 4);
            put32(c, OBJ + PROCESS_OWNED, OBJ2);
            put32(c, OBJ2 + AIVFX_OBJECT_VTABLE, VT);
            adopt_manager(c, seed, false);
            set_slot(
                c,
                VT,
                SLOT_UPDATE_DELTA,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            c.g[A0][0] = OBJ as u64;
        });
    }

    pair_u64!(new_aivfx_process_render, a_aivfx_process_render);

    #[test]
    fn aivfx_process_render_boundary() {
        fakes::boundary(new_aivfx_process_render, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_4978);
            fill(c, &mut r, OBJ, 0x40 / 4);
            fill(c, &mut r, OBJ2, 0x60 / 4);
            fill(c, &mut r, VT, 0x40 / 4);
            put32(c, OBJ + PROCESS_OWNED, OBJ2);
            put32(c, OBJ2 + AIVFX_OBJECT_VTABLE, VT);
            adopt_manager(c, seed, false);
            set_slot(
                c,
                VT,
                SLOT_RENDER_DELTA,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            c.g[A0][0] = OBJ as u64;
        });
    }

    // --- StatsProcess_dtor (0x2449a8). ------------------------------------------------------
    // Straight line: vtable at +0xc, operator_delete on the word at +0x10 (null, sign-extended
    // and random), then base process dtor with whole self/flags.

    pair_u64!(new_stats_process_dtor, a_stats_process_dtor);

    #[test]
    fn stats_process_dtor_boundary() {
        fakes::boundary(new_stats_process_dtor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_49a8);
            fill(c, &mut r, OBJ, 0x40 / 4);
            let owned = match seed % 4 {
                0 => 0,
                1 => OBJ2,
                2 => 0x8000_0000 | (seed & 0xff),
                _ => r.next_u32(),
            };
            put32(c, OBJ + PROCESS_OWNED, owned);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- StatsProcess_Update / Render (0x2449f8 / 0x244a18). --------------------------------
    // Straight line: load the word at this+0x10 (sign-extended) and forward it to the stub.

    pair_u64!(new_stats_process_update, a_stats_process_update);

    #[test]
    fn stats_process_update_boundary() {
        fakes::boundary(new_stats_process_update, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_49f8);
            fill(c, &mut r, OBJ, 0x20 / 4);
            let owned = match seed % 4 {
                0 => 0,
                1 => OBJ2,
                2 => 0x8000_0000 | (seed & 0xff),
                _ => r.next_u32(),
            };
            put32(c, OBJ + PROCESS_OWNED, owned);
            c.g[A0][0] = OBJ as u64;
        });
    }

    pair_u64!(new_stats_process_render, a_stats_process_render);

    #[test]
    fn stats_process_render_boundary() {
        fakes::boundary(new_stats_process_render, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_4a18);
            fill(c, &mut r, OBJ, 0x20 / 4);
            let owned = match seed % 4 {
                0 => 0,
                1 => OBJ2,
                2 => 0x8000_0000 | (seed & 0xff),
                _ => r.next_u32(),
            };
            put32(c, OBJ + PROCESS_OWNED, owned);
            c.g[A0][0] = OBJ as u64;
        });
    }

    // --- cFEStateProgressive_Init (0x245248). ------------------------------------------------
    // Branches: created screen null vs non-null (calls play frame), found text object null vs
    // non-null (calls set-ascii). High-only noncanonical 64-bit screen/text answers test the
    // whole-register zero checks; engine loaded from +0x10 is sign-extended and forwarded.

    pair_u64!(
        new_c_fe_state_progressive_init,
        a_c_fe_state_progressive_init
    );

    #[test]
    fn c_fe_state_progressive_init_boundary() {
        fakes::boundary(new_c_fe_state_progressive_init, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_5248);
            fill(c, &mut r, OBJ, 0x80 / 4);
            fill(c, &mut r, ENGINE, 0x20 / 4);
            let engine_word = if seed % 4 == 0 {
                0x8000_0000 | ENGINE
            } else {
                ENGINE
            };
            put32(c, OBJ + SELF_ENGINE, engine_word);
            let (screen, text) = match seed % 8 {
                0 => (0u64, 0u64),
                1 => (0, high_bits(&mut r, seed) | OBJ2 as u64),
                2 => (high_bits(&mut r, seed) | OBJ2 as u64, 0),
                3 => (0x8000_0000_0000_0000, 0x4000_0000_0000_0000),
                4 => (
                    0xffff_ffff_0000_0000 | OBJ2 as u64,
                    0xffff_ffff_0000_0000 | OBJ2 as u64,
                ),
                5 => (OBJ2 as u64, 0x8000_0000_0000_0000),
                6 => (0x8000_0000_0000_0000, OBJ2 as u64),
                _ => (OBJ2 as u64, OBJ2 as u64),
            };
            put64(c, CFG + CFG_HASH, full64(&mut r));
            put64(c, CFG + CFG_SCREEN, screen);
            put64(c, CFG + CFG_OBJ, text);
            c.g[A0][0] = high_bits(&mut r, seed / 2) | OBJ as u64;
        });
    }

    // --- cFEStateProgressive_OnWidgetNotify (0x2453e0). -------------------------------------
    // Leaf: no branches apart from the whole 64-bit widget id == 6 test; fixtures include 6,
    // wrong ids and ids with a zero low word but nonzero high word.

    pair_u64!(
        new_c_fe_state_progressive_on_widget_notify,
        a_c_fe_state_progressive_on_widget_notify
    );

    #[test]
    fn c_fe_state_progressive_on_widget_notify_boundary() {
        fakes::boundary_mapped(
            new_c_fe_state_progressive_on_widget_notify,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0024_53e0);
                let ids = [
                    6u64,
                    0,
                    7,
                    0x1_0000_0006,
                    0x1_0000_0000,
                    0xffff_ffff_0000_0006,
                    0xffff_ffff_ffff_ffff,
                    0x8000_0000_0000_0006,
                ];
                c.g[A2][0] = ids[(seed as usize) % ids.len()];
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cGameLoadState_dtor (0x2453f0). -----------------------------------------------------
    // Straight line: vtable at +8, then UIState_dtor(this, flags) with whole 64-bit this and
    // flags (including high bits).

    pair_u64!(new_c_game_load_state_dtor, a_c_game_load_state_dtor);

    #[test]
    fn c_game_load_state_dtor_boundary() {
        fakes::boundary(new_c_game_load_state_dtor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_53f0);
            fill(c, &mut r, OBJ, 0x40 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- cGameLoadState_Init (0x245418). -----------------------------------------------------
    // Branches: world mode byte == 2 (QP screen hash 0x47ba28) vs other modes 0/1/7/0x82 (0x47ba38);
    // created screen null vs non-null (and high-only noncanonical non-null), whole BE/hash/self
    // lanes forwarded, sign-extended engine word, both ranking refreshes.

    pair_u64!(new_c_game_load_state_init, a_c_game_load_state_init);

    #[test]
    fn c_game_load_state_init_boundary() {
        fakes::boundary(new_c_game_load_state_init, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_5418);
            fill(c, &mut r, OBJ, 0x80 / 4);
            let engine_word = if seed % 4 == 0 {
                0x8000_0000 | ENGINE
            } else {
                ENGINE
            };
            put32(c, OBJ + SELF_ENGINE, engine_word);
            let mode = if seed % 2 == 0 {
                2u8
            } else {
                [0u8, 1, 7, 0x82][(seed / 2) as usize % 4]
            };
            put8(c, WORLD_MODE_BYTE, mode);
            let screen = match (seed / 2) % 4 {
                0 => 0u64,
                1 => high_bits(&mut r, seed) | OBJ2 as u64,
                2 => 0x8000_0000_0000_0000,
                _ => 0xffff_ffff_0000_0000 | OBJ2 as u64,
            };
            put64(c, CFG + CFG_BE, high_bits(&mut r, seed / 3) | ENGINE as u64);
            put64(c, CFG + CFG_IFACE, full64(&mut r));
            put64(c, CFG + CFG_HASH, full64(&mut r));
            put64(c, CFG + CFG_SCREEN, screen);
            c.g[A0][0] = high_bits(&mut r, seed / 2) | OBJ as u64;
        });
    }

    // --- cGameLoadState_TransitionIn (0x2454f8). ---------------------------------------------
    // The hint line is formatted natively (the old sprintf runs folded); only the setter call
    // sees the lent buffer.
    // Branches: found hint object null vs non-null (skips/does sprintf + wide-string setter);
    // high-only noncanonical non-null object tests the whole-register zero check; refresh
    // zero vs non-zero (high-only included) refreshes both rankings; sign-extended screen word
    // from +0x40; float timer conversions through cvt.w.s (positive, negative fractional,
    // signed zero, large values).

    pair_u64!(
        new_c_game_load_state_transition_in,
        a_c_game_load_state_transition_in
    );

    #[test]
    fn c_game_load_state_transition_in_boundary() {
        fakes::boundary(new_c_game_load_state_transition_in, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0024_54f8);
            let raw = hint_fixture::timer(c, seed);
            fill(c, &mut r, OBJ, 0x80 / 4);
            fill(c, &mut r, APP, 0x40 / 4);
            put32(c, GAME_GP.wrapping_add(GP_APP_MAN), APP);
            put32(c, APP + APP_MAN_TIMER, raw);
            let screen_word = if (seed / 4) % 3 == 0 {
                0x8000_0000 | OBJ2
            } else {
                OBJ2
            };
            put32(c, OBJ + SELF_SCREEN, screen_word);
            let obj = if seed % 2 == 0 {
                0u64
            } else {
                match (seed / 4) % 4 {
                    0 => high_bits(&mut r, seed) | OBJ2 as u64,
                    1 => 0x8000_0000_0000_0000,
                    2 => 0xffff_ffff_0000_0000 | OBJ2 as u64,
                    _ => OBJ2 as u64,
                }
            };
            let refresh = if (seed / 2) % 2 == 0 {
                0u64
            } else {
                match (seed / 4) % 4 {
                    0 => 1,
                    1 => 0x8000_0000_0000_0000,
                    2 => 0xffff_ffff_0000_0001,
                    _ => full64(&mut r),
                }
            };
            put64(c, CFG + CFG_HASH, high_bits(&mut r, seed / 3) | 0x1357_2468);
            put64(c, CFG + CFG_OBJ, obj);
            c.g[A0][0] = high_bits(&mut r, seed / 2) | OBJ as u64;
            c.g[A1][0] = refresh;
        });
    }
}
