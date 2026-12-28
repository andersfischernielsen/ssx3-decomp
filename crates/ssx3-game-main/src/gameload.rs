//! `gameload` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-gameload-1`): the game module's reset/restart/section-unload/replay-
//! end/try-exit/save-state/advance/pause helpers, the transition-man getter, the front-end
//! module constructors and try-exit-when-loaded, the fade renderer, and the game mode
//! manager's reset-mode helper.
//!
//! `GameModule`, `AppModule`, `PreStartScreen`, the `GameModeMan` table, the replay state
//! stack and the pause flag words stay in guest RAM at their real addresses and layouts,
//! reached through the named offsets below. Calls into code that is still register-level
//! stay `call_full` calls by address with whole 64-bit argument lanes (same-unit calls
//! included, so the call logs match the generated bodies').
//!
//! Floats: `AppModule_RenderFade` does its fade comparisons, `fade * 5`, `min` and `1 <=
//! alpha` in [`FpuF32`] in the old operation order; `AppModule_TryExitWhenLoaded` compares
//! the loading progress with `100.0f` through [`FpuF32::eq_s`]. The other functions copy raw
//! float words without arithmetic.
//!
//! Scratch bridges under Rule 4 (typed-filled, lent to one call): `AppModule_RenderFade`'s
//! `0x70`-byte frame holds the eight-float rectangle/colour vectors at `frame+0..+0x2f`;
//! `GameModule_TryExit`'s `0x30`-byte frame holds the three zero words of the renderer's
//! clear vector at `frame+0..+8`.
//!
//! Not reproduced on purpose: cycle charges, the saved registers of the old frames (the
//! frame sizes and offsets above are kept only for the accepted scratch bridges), incidental
//! register/FPU leftovers (including the old `a2`/`a3` scratch lanes), stale argument lanes
//! for callees that ignore them, and event back-edge delivery timing (native code charges
//! no cycles; the 60 Hz boundary fixtures that set `next_event = 0` exercise the event
//! calls). The old body's host layout hook around the fade's rectangle (`menu_layout::fade`,
//! not guest state) is [`set_fade_cover`]. Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::input::read_input;
use ssx3_game_base::race::{Ai, GameModule, read_rider, with_focus_man, with_rider};
use ssx3_game_base::replay::read_replay;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PLAYBACK_MAN_DESTROY: u32 = 0x0026_ca90;
const SCRIPT_MAN_UNLOAD: u32 = 0x0030_9030;
const PROCESS_LIST_CLEAR: u32 = 0x0035_4c98;
const BUCKET_MAN_PURGE: u32 = 0x0035_5118;
const FOCUS_MAN_SET: u32 = 0x0010_3358;
const GAME_CALLBACK_2D9B40: u32 = 0x002d_9b40;
const WORLD_RESET_MAP: u32 = 0x003a_6800;
const SCRIPT_STATE_CLEAR: u32 = 0x0030_9f18;
const SCRIPT_MAN_RESET: u32 = 0x0030_8c60;

const GAME_MODULE_RESET_RACE: u32 = 0x0023_0180;
const GAME_MODE_MAN_RESET_MODE: u32 = 0x0023_82d8;
const GAME_MODULE_REQUEST_STATE: u32 = 0x0023_1250;
const SSX_AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const MODE_MAN_START_MODE: u32 = 0x0028_70a0;

const SECTION_MAN_HANDLE_UNLOAD: u32 = 0x0035_8700;
const WORLD_SECTION_UNLOAD: u32 = 0x0022_9408;
const CROWD_2D_SECTION_UNLOAD: u32 = 0x0034_3c08;
const CROWD_3D_SECTION_UNLOAD: u32 = 0x0035_7b90;
const BUCKET_MAN_PURGE_SECTION: u32 = 0x0035_51a8;
const FOCUS_MAN_SET_SECTION: u32 = 0x0010_3308;
const SCRIPT_MAN_SECTION_UNLOAD: u32 = 0x0030_8fe0;

const REPLAY_STOP: u32 = 0x0026_f980;
const REPLAY_UI_SHOW: u32 = 0x002c_c0b8;
const REPLAY_UI_CLOSE: u32 = 0x002c_c460;

const APP_MODULE_TRY_EXIT: u32 = 0x0023_1cf0;
const GAME_EXIT_CLEANUP: u32 = 0x0027_8718;
const LOAD_INDICATOR_CLEAR: u32 = 0x001f_3170;

const GAME_STATE_GOTO_NEXT: u32 = 0x0023_3aa0;

const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const INPUT_BINDING_EVAL_BOOL: u32 = 0x0032_0c48;
const BE_NEW_PLAYER_INT_GET_PAD_INDEX: u32 = 0x0014_7290;
const GAME_MODULE_CAN_RESTART_FROM_PAUSE: u32 = 0x0023_1ab8;

const RENDER_2D_DRAW_FILLED_RECT: u32 = 0x0038_ec40;

// --- Guest data, constants and field offsets. -------------------------------------------------

const GP_APP: u32 = 0x848; // gp-0x848: SSXApp*
const GP_RENDERER: u32 = 0x854; // gp-0x854: PS2GraphicsMan* / render context
const GP_PROCESS_LIST: u32 = 0x2898; // gp+0x2898: GameProcess priority list
const GP_WSCRIPT: u32 = 0xce8; // gp+0xce8: WScriptMan cache
const GP_SCRIPT_ENGINE: u32 = 0x84c; // gp-0x84c: script engine / world scripts
const GP_LOADING_SCREEN: u32 = 0x204; // gp-0x204: active loading screen
const GP_NO_CONFIRM: u32 = 0x254; // gp-0x254: disables confirm input evaluation
const GP_TIMER_BLOCK: u32 = 0x2a74; // gp+0x2a74: D_004A5B64 (clock/rate block)
const GP_FADE_FROM: u32 = 0x51b8; // gp-0x51b8: AppModule ctor fade start (0.2f)
const GP_PAUSE_DEPTH: u32 = 0x69c; // gp-0x69c: pause flag stack depth
const GP_PAUSE_MASK: u32 = 0x6a0; // gp-0x6a0: current pause flag mask

const GP_EXIT_FLAG_4324: u32 = 0x1234; // gp+0x1234: D_004A4324
const GP_EXIT_FLAG_43C8: u32 = 0x12d8; // gp+0x12d8: D_004A43C8
const GP_EXIT_FLAG_45D8: u32 = 0x14e8; // gp+0x14e8: D_004A45D8

const PAUSE_STACK_BASE: u32 = 0x0053_66e8; // D_005366E8 pause flag stack
const PAUSE_FLAGS_BASE: u32 = 0x0044_28f0; // D_004428F0 pause flag masks
const RESTART_FLAG: u32 = 0x0053_4b30; // D_00534B30 pending restart flag

/// `GameModule` fields (see `docs/investigation/structs/world.md`).
/// The fixtures' guest offsets of the typed `GameModule` and `Ai` fields.
#[cfg(test)]
#[allow(dead_code)]
mod layout {
    pub const MODULE_RACE_MAN: u32 = 0x0c;
    pub const MODULE_WORLD: u32 = 0x10;
    pub const MODULE_REPLAY: u32 = 0x28;
    pub const MODULE_SCRIPT_MAN: u32 = 0x30;
    pub const MODULE_PLAYBACK: u32 = 0x34;
    pub const MODULE_LOAD_INDICATOR: u32 = 0x94;
    pub const MODULE_STREAM_PAUSE: u32 = 0x98;
    pub const MODULE_UI: u32 = 0xa4;
    pub const MODULE_CUR_STATE: u32 = 0x200;
    pub const MODULE_READY_MASK: u32 = 0x224;
    pub const MODULE_PAUSE_SELECTION: u32 = 0x228;
    pub const MODULE_FLAGS_70: u32 = 0x70;
    pub const MODULE_SNOW_74: u32 = 0x74;
    pub const AI_RIDERS: u32 = 0x40;
    pub const AI_QUICK_RIDERS: u32 = 0x28;
    pub const AI_QUICK_RIDER_COUNT: u32 = 0x78;
    pub const AI_RIDER_COUNT: u32 = 0x7c;
    pub const AI_FOCUS_MAN: u32 = 0xa4;
}

const MODULE_PENDING_STATE_ID: u32 = 0x210;
const MODULE_CUR_STATE_ID: u32 = 0x214;
const MODULE_PREV_STATE_ID: u32 = 0x218;
const MODULE_PENDING_STATE_ARG: u32 = 0x21c;

/// `AppModule` fields and the mode manager's table.
const APP_MODE_MAN: u32 = 0xc0;
const APP_FADE_TIME: u32 = 0x4;
const APP_EXIT_FLAG: u32 = 0x8;
const APP_MODULE_VTABLE: u32 = 0x0047_d980;
const PRE_START_SCREEN_VTABLE: u32 = 0x0047_d938;
const GAME_MODE_TABLE: u32 = 0x0053_6668;
const GAME_MODE_HISTORY: u32 = 0x0053_66d0;

/// Race manager / player-rider fields.
const RIDER_PLAYER_DATA: u32 = 0x18;
const APP_PLAYER_OBJECTS: u32 = 0xb0;

/// `Replay` fields read by the pause request (`+0x28` object).
#[cfg(test)]
const REPLAY_SINGLE: u32 = 0x608;
#[cfg(test)]
const REPLAY_LOCAL_PLAYER: u32 = 0x28;

/// `GenericStreamPause` / renderer fields.
const STREAM_PAUSE_RENDER_SLOT: u32 = 0x18;
const RENDERER_EXIT_SLOT: u32 = 0x78;
const RENDERER_EXIT_FIELD: u32 = 0x270;
const RENDERER_VT: u32 = 0x10d8;
const RENDERER_STATE_TOP: u32 = 0xe84;
const RENDERER_VIEWPORT_SLOT: u32 = 0xd0;
const RENDERER_TEXTURE_SLOT: u32 = 0x110;
const RENDER_2D_PTR_GP: u32 = 0x844;
const DEFAULT_RENDER_STATE: u32 = 0x0050_1420;
const NO_TEXTURE: u32 = 0x004f_f1a0;
const DEFAULT_STATE_SIZE: u32 = 0x14;

/// Serialization vtable slots.
const SERIALIZE_SLOT: u32 = 0x60;
const STREAM_WRITE_SLOT: u32 = 0x8;

/// The `GameState*_SaveState` targets, in serialization order.
const GAME_STATE_SAVES: [(u32, u32); 15] = [
    (0xb0, 0x0023_4990),
    (0xd0, 0x0023_6d60),
    (0xe0, 0x0023_4de0),
    (0xf0, 0x0023_4eb8),
    (0x100, 0x0023_40b8),
    (0x118, 0x0023_3b90),
    (0x128, 0x0023_6ec8),
    (0x138, 0x0023_3bd0),
    (0x148, 0x0023_6b70),
    (0x158, 0x0023_5990),
    (0x178, 0x0023_6af8),
    (0x18c, 0x0023_6fa8),
    (0x19c, 0x0023_5f48),
    (0x1b8, 0x0023_6728),
    (0x1dc, 0x0023_61c8),
];

/// Loop back-edge heads.
const QUICK_RESTART_LOOP_HEAD: u32 = 0x0023_02e0;
const PAUSE_RIDER_LOOP_HEAD: u32 = 0x0023_1910;
const PAUSE_SEARCH_LOOP_HEAD: u32 = 0x0023_19d8;
const RESET_MODE_LOOP_HEAD: u32 = 0x0023_8320;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.lw(a) as u32)
}

/// `GameModule.ai`.
fn module_ai(c: &mut Cpu, this: u32) -> u32 {
    c.read_object::<GameModule, _>(this, |g| g.ai)
}

/// `Ai.focus_man`.
fn ai_focus_man(c: &mut Cpu, ai: u32) -> u32 {
    c.read_object::<Ai, _>(ai, |a| a.focus_man)
}

/// Which rider table of the AI an index walks.
#[derive(Clone, Copy)]
enum RiderTable {
    /// `riders` (`+0x28`, six entries).
    Riders,
    /// `players` (`+0x40`, two entries).
    Players,
}

/// Entry `i` of an AI rider table; an index past the table is a state the game never reaches.
fn ai_rider_entry(c: &mut Cpu, ai: u32, table: RiderTable, i: u32) -> u32 {
    let entry = c.read_object::<Ai, _>(ai, |a| match table {
        RiderTable::Riders => a.riders.get(i as usize).copied(),
        RiderTable::Players => a.players.get(i as usize).copied(),
    });
    match entry {
        Some(v) => v,
        None => {
            let pc = c.pc;
            c.fatal(pc, "AI rider table index past its end");
            0
        }
    }
}

#[inline]
fn gp_at(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` returns
/// normally and stays lowered when a call unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Copy `len` bytes from `src` to `dst` after reading all of them, matching the old
/// `ldl`/`ldr`/`sw` copy grouping (unaligned-safe and byte-exact).
fn copy_bytes(c: &mut Cpu, src: u32, dst: u32, len: u32) {
    let mut buf = [0u8; DEFAULT_STATE_SIZE as usize];
    for (i, b) in buf.iter_mut().enumerate().take(len as usize) {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in buf.iter().enumerate().take(len as usize) {
        c.bus.write8(dst.wrapping_add(i as u32), *b);
    }
}

// --- GameModule_ResetScriptsAndWorld (0x002300f0). ---------------------------------------------

/// `void GameModule_ResetScriptsAndWorld(GameModule* self)` (0x2300f0): tear down the
/// script/animation banks and reset the world map.
pub fn game_module_reset_scripts_and_world(c: &mut Cpu, this: u32) -> R<()> {
    let playback = sx(c.read_object::<GameModule, _>(this, |g| g.playback_man));
    call_full(c, PLAYBACK_MAN_DESTROY, [playback, 0, 0, 0, 0, 0, 0, 0])?;
    let script_man = sx(c.read_object::<GameModule, _>(this, |g| g.wscript_man));
    call_full(c, SCRIPT_MAN_UNLOAD, [script_man, 0, 0, 0, 0, 0, 0, 0])?;
    let process_list = sx(gp_at(c, GP_PROCESS_LIST));
    call_full(c, PROCESS_LIST_CLEAR, [process_list, 1, 0, 0, 0, 0, 0, 0])?;
    call_full(c, BUCKET_MAN_PURGE, [process_list, 1, 0, 0, 0, 0, 0, 0])?;
    call_full(c, BUCKET_MAN_PURGE, [process_list, 8, 0, 0, 0, 0, 0, 0])?;
    let race_man = module_ai(c, this);
    let focus_man = sx(ai_focus_man(c, race_man));
    call_full(c, FOCUS_MAN_SET, [focus_man, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, GAME_CALLBACK_2D9B40, [0; 8])?;
    let world = sx(c.read_object::<GameModule, _>(this, |g| g.world));
    call_full(c, WORLD_RESET_MAP, [world, 0, 0, 0, 0, 0, 0, 0])?;
    let wscript = c.lw(gp_at(c, GP_WSCRIPT));
    call_full(c, SCRIPT_STATE_CLEAR, [wscript, 0, 0, 0, 0, 0, 0, 0])?;
    let script_man = sx(c.read_object::<GameModule, _>(this, |g| g.wscript_man));
    call_full(c, SCRIPT_MAN_RESET, [script_man, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameModule_QuickRestart (0x002302a8). -----------------------------------------------------

/// `void GameModule_QuickRestart(GameModule* self)` (0x2302a8): reset the race and the game
/// mode, clear every rider's `+0x2f8` word, then request the restart state and re-enter the
/// menu flow.
pub fn game_module_quick_restart(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    call_full(c, GAME_MODULE_RESET_RACE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let app = c.lw(gp_minus(c, GP_APP));
    let mode_man = c.lw((app as u32).wrapping_add(APP_MODE_MAN));
    call_full(c, GAME_MODE_MAN_RESET_MODE, [mode_man, 0, 0, 0, 0, 0, 0, 0])?;

    let race0 = module_ai(c, this);
    let count = i64::from(c.read_object::<Ai, _>(race0, |a| a.riders_allocated));
    if count > 0 {
        let mut idx: i32 = 0;
        loop {
            let race_ptr = module_ai(c, this);
            let rider = ai_rider_entry(c, race_ptr, RiderTable::Riders, idx as u32);
            idx = idx.wrapping_add(1);
            with_rider(c, rider, |x| x.boost_power_bar = 0.0);
            let race_ptr = module_ai(c, this);
            let count_now = i64::from(c.read_object::<Ai, _>(race_ptr, |a| a.riders_allocated));
            let more = (idx as i64) < count_now;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, QUICK_RESTART_LOOP_HEAD);
            }
        }
    }

    call_full(
        c,
        GAME_MODULE_REQUEST_STATE,
        [this_full, 1, 2, 1, 0, 0, 0, 0],
    )?;
    let audio = call_full(c, SSX_AUDIO_GET_INSTANCE, [0; 8])?;
    call_full(c, MODE_MAN_START_MODE, [audio, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameModule_InvalidateFocus (0x00230338). --------------------------------------------------

/// `void GameModule_InvalidateFocus(GameModule* self)` (0x230338): drop the focused widget by
/// setting its focus timer (`+0xd0`) to `-1` (`0xffffffff` word).
pub fn game_module_invalidate_focus(c: &mut Cpu, this: u32) {
    let race_man = module_ai(c, this);
    if race_man != 0 {
        let focus = ai_focus_man(c, race_man);
        if focus != 0 {
            with_focus_man(c, focus, |f| f.last_update_tick = -1);
        }
    }
}

// --- GameModule_OnSectionUnload (0x00230360). --------------------------------------------------

/// `void GameModule_OnSectionUnload(GameModule* self, int section)` (0x230360): notify every
/// section manager and release the module's crowd and rail resources.
pub fn game_module_on_section_unload(c: &mut Cpu, this: u32, section_full: u64) -> R<()> {
    call_full(
        c,
        SECTION_MAN_HANDLE_UNLOAD,
        [section_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let process_list = sx(gp_at(c, GP_PROCESS_LIST));
    let crowd_2d = c.lw(gp_minus(c, 0x6f0));
    call_full(
        c,
        WORLD_SECTION_UNLOAD,
        [crowd_2d, section_full, 0, 0, 0, 0, 0, 0],
    )?;
    let crowd_3d = c.lw(gp_at(c, 0xf00));
    call_full(
        c,
        CROWD_2D_SECTION_UNLOAD,
        [crowd_3d, section_full, 0, 0, 0, 0, 0, 0],
    )?;
    let particles = c.lw(gp_at(c, 0xf38));
    call_full(
        c,
        CROWD_3D_SECTION_UNLOAD,
        [particles, section_full, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(c, PROCESS_LIST_CLEAR, [process_list, 1, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        BUCKET_MAN_PURGE_SECTION,
        [process_list, 1, section_full, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        BUCKET_MAN_PURGE_SECTION,
        [process_list, 8, section_full, 0, 0, 0, 0, 0],
    )?;

    let race_man = module_ai(c, this);
    if race_man != 0 {
        let focus = sx(ai_focus_man(c, race_man));
        if focus != 0 {
            call_full(
                c,
                FOCUS_MAN_SET_SECTION,
                [focus, section_full, 0, 0, 0, 0, 0, 0],
            )?;
            let race_man = module_ai(c, this);
            let focus = sx(ai_focus_man(c, race_man));
            call_full(c, FOCUS_MAN_SET_SECTION, [focus, 0x80, 0, 0, 0, 0, 0, 0])?;
        }
    }
    let script_man = sx(c.read_object::<GameModule, _>(this, |g| g.wscript_man));
    call_full(
        c,
        SCRIPT_MAN_SECTION_UNLOAD,
        [script_man, section_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- GameModule_EndReplayPlayback (0x002305c8). ------------------------------------------------

/// `void GameModule_EndReplayPlayback(GameModule* self)` (0x2305c8): stop replay playback,
/// hide and close the replay UI, then pop one entry off the pause flag stack and save it as
/// the current pause mask.
pub fn game_module_end_replay_playback(c: &mut Cpu, this: u32) -> R<()> {
    let replay = sx(c.read_object::<GameModule, _>(this, |g| g.replay));
    call_full(c, REPLAY_STOP, [replay, 0, 0, 0, 0, 0, 0, 0])?;
    let ui = sx(c.read_object::<GameModule, _>(this, |g| g.menu_sys));
    call_full(c, REPLAY_UI_SHOW, [ui, 1, 0, 0, 0, 0, 0, 0])?;
    let ui = sx(c.read_object::<GameModule, _>(this, |g| g.menu_sys));
    call_full(c, REPLAY_UI_CLOSE, [ui, 0, 0, 0, 0, 0, 0, 0])?;

    let depth = c.lw(gp_minus(c, GP_PAUSE_DEPTH)) as u32;
    let depth = depth.wrapping_sub(1);
    c.sw(gp_minus(c, GP_PAUSE_DEPTH), depth as u64);
    let entry_slot = PAUSE_STACK_BASE.wrapping_add(depth << 2);
    let entry = c.lw(entry_slot) as u32;
    let mask_slot = PAUSE_FLAGS_BASE.wrapping_add(entry << 2);
    let mask = c.lw(mask_slot);
    c.sw(gp_minus(c, GP_PAUSE_MASK), mask);
    Ok(())
}

// --- GameModule_GetTransitionMan (0x00230698). ------------------------------------------------

/// `void* GameModule_GetTransitionMan(GameModule* self, int index)` (0x230698):
/// `self->transition[index]` (word at `self + (index << 2) + 0x5c`), sign-extended.
pub fn game_module_get_transition_man(c: &mut Cpu, this_full: u64, index_full: u64) -> u64 {
    let this = this_full as u32;
    let shifted = (index_full as u32) << 2;
    match shifted {
        0 | 4 => {
            sx(c.read_object::<GameModule, _>(this, |g| g.transition_man[(shifted >> 2) as usize]))
        }
        // The game asks for the two managers only; the old body read whatever word the index
        // reached, so a wider index reads the written-back block.
        _ => {
            c.release_object(this);
            c.lw(this.wrapping_add(shifted).wrapping_add(0x5c))
        }
    }
}

// --- GameModule_TryExit (0x00230e98). ----------------------------------------------------------

/// `int GameModule_TryExit(GameModule* self)` (0x230e98): if the module's virtual "can exit"
/// lets it, shut the app module down and report success.
pub fn game_module_try_exit(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    with_frame(c, 0x30, |c, frame| -> R<u64> {
        let obj = sx(c.read_object::<GameModule, _>(this, |g| g.stream_pause));
        let vt = c.lw(obj as u32);
        let delta = c.lh((vt as u32).wrapping_add(STREAM_PAUSE_RENDER_SLOT)) as u32;
        let target = c.lw((vt as u32).wrapping_add(STREAM_PAUSE_RENDER_SLOT + 4)) as u32;
        let recv = sx((obj as u32).wrapping_add(delta));
        let can_exit = call_full(c, target, [recv, 0, 0, 0, 0, 0, 0, 0])?;
        if can_exit == 0 {
            return Ok(0);
        }
        let app_exit = call_full(c, APP_MODULE_TRY_EXIT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        let ctx = c.lw(gp_minus(c, GP_RENDERER));
        if app_exit == 0 {
            return Ok(0);
        }

        let ctx_low = ctx as u32;
        let vt2 = c.lw(ctx_low.wrapping_add(RENDERER_VT));
        let delta2 = c.lh((vt2 as u32).wrapping_add(RENDERER_EXIT_SLOT)) as u32;
        c.sw(frame, 0);
        c.sw(frame.wrapping_add(4), 0);
        c.sw(frame.wrapping_add(8), 0);
        let recv2 = sx(ctx_low.wrapping_add(delta2));
        let target2 = c.lw((vt2 as u32).wrapping_add(RENDERER_EXIT_SLOT + 4)) as u32;
        call_full(c, target2, [recv2, sx(frame), 0, 0, 0, 0, 0, 0])?;

        let ctx = c.lw(gp_minus(c, GP_RENDERER)) as u32;
        let engine = c.lw(gp_minus(c, GP_SCRIPT_ENGINE));
        c.sw(ctx.wrapping_add(RENDERER_EXIT_FIELD), 1);
        c.sw(gp_at(c, GP_EXIT_FLAG_4324), 0);
        c.sw(gp_at(c, GP_EXIT_FLAG_45D8), 0);
        c.sw(gp_at(c, GP_EXIT_FLAG_43C8), 0);
        call_full(c, GAME_EXIT_CLEANUP, [engine, 0, 0, 0, 0, 0, 0, 0])?;
        let load_indicator = sx(c.read_object::<GameModule, _>(this, |g| g.load_indicator));
        call_full(
            c,
            LOAD_INDICATOR_CLEAR,
            [load_indicator, 0, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(1)
    })
}

// --- GameModule_AdvanceState (0x00231320). ----------------------------------------------------

/// `void GameModule_AdvanceState(GameModule* self)` (0x231320): if the module has a pending
/// state at `+0x200`, ask it for the next state.
pub fn game_module_advance_state(c: &mut Cpu, this: u32) -> R<()> {
    let state = sx(c.read_object::<GameModule, _>(this, |g| g.current_state));
    if state != 0 {
        call_full(c, GAME_STATE_GOTO_NEXT, [state, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- GameModule_CheckPauseRequest (0x00231840). ------------------------------------------------

/// `void** PlayerObj_1840(int p)`: the player object pointer from `SSXApp+0xb0 + 4p`.
fn pause_player_obj(c: &mut Cpu, p: u32) -> u64 {
    let app = c.lw(gp_minus(c, GP_APP));
    let slot = (app as u32)
        .wrapping_add(APP_PLAYER_OBJECTS)
        .wrapping_add(p << 2);
    c.lw(slot)
}

/// `int IsReady_1840(cInput* o)`: the input has a pad and the pad has buttons (a connected
/// controller).
fn pause_is_ready(c: &mut Cpu, o: u64) -> bool {
    let pad = read_input(c, o as u32, |i| i.pad);
    pad != 0 && ssx3_game_input::pad::read(c, pad, |p| p.count != 0)
}

/// `int GameModule_CheckPauseRequest(GameModule* g)` (0x231840): decides which player the
/// pause menu selects. Returns 1 when the pause can be confirmed (a ready player is selected,
/// or a restart is permitted), 0 otherwise; the ready mask goes to `g+0x224` and the
/// selection to `g+0x228`.
pub fn game_module_check_pause_request(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let loading = c.lw(gp_minus(c, GP_LOADING_SCREEN));
    if loading != 0 {
        let frozen = c.lw((loading as u32).wrapping_add(0x8));
        if (frozen as i64) > 0 {
            return Ok(0);
        }
    }

    let mut mask: u32 = 0;
    let be = call_full(c, BE_GET_INSTANCE, [0; 8])?;
    let bi = call_full(c, BE_GET_INTERFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
    let game_cfg = c.read_object::<GameModule, _>(this, |g| g.replay);
    let single = read_replay(c, game_cfg, |r| r.loaded) != 0;
    let mut sel: u64 = u64::MAX;

    if single {
        let p_full = read_replay(c, game_cfg, |r| r.pad_num as i32 as i64 as u64);
        let p = p_full as u32;
        let o = pause_player_obj(c, p);
        if !pause_is_ready(c, o) {
            mask = 1u32 << (p & 31);
        } else if c.lw(gp_minus(c, GP_NO_CONFIRM)) == 0 {
            let ok = call_full(c, INPUT_BINDING_EVAL_BOOL, [o, 0x3c, 0, 0, 0, 0, 0, 0])?;
            if ok != 0 {
                sel = p_full;
            }
        }
    } else {
        let race = module_ai(c, this);
        let count = i64::from(c.read_object::<Ai, _>(race, |a| a.players_allocated));
        if count > 0 {
            let mut i: i32 = 0;
            loop {
                let race_ptr = module_ai(c, this);
                let rider = ai_rider_entry(c, race_ptr, RiderTable::Players, i as u32);
                let player = ssx3_game_base::vbase::vbase(c, rider.wrapping_add(RIDER_PLAYER_DATA));
                let active = read_rider(c, player, |x| x.is_local) != 0;
                if active {
                    let p_full = call_full(
                        c,
                        BE_NEW_PLAYER_INT_GET_PAD_INDEX,
                        [bi, sx(i as u32), 0, 0, 0, 0, 0, 0],
                    )?;
                    let p = p_full as u32;
                    let o = pause_player_obj(c, p);
                    if !pause_is_ready(c, o) {
                        mask |= 1u32 << (p & 31);
                    } else if (sel as i64) < 0 && c.lw(gp_minus(c, GP_NO_CONFIRM)) == 0 {
                        let ok =
                            call_full(c, INPUT_BINDING_EVAL_BOOL, [o, 0x3c, 0, 0, 0, 0, 0, 0])?;
                        if ok != 0 {
                            sel = p_full;
                        }
                    }
                }
                let race_now = module_ai(c, this);
                i = i.wrapping_add(1);
                let count_now =
                    i64::from(c.read_object::<Ai, _>(race_now, |a| a.players_allocated));
                let more = (i as i64) < count_now;
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, PAUSE_RIDER_LOOP_HEAD);
                }
            }
        }
    }

    c.object::<GameModule>(this).controller_unplugged = mask as i32;
    if mask != 0 {
        if (sel as i64) >= 0 {
            c.object::<GameModule>(this).pause_owner = sel as u32 as i32;
        } else {
            let race = module_ai(c, this);
            let count = i64::from(c.read_object::<Ai, _>(race, |a| a.players_allocated));
            let mut i: i32 = 0;
            sel = 0;
            if count <= 0 {
                c.object::<GameModule>(this).pause_owner = sel as u32 as i32;
            } else {
                loop {
                    let race_ptr = module_ai(c, this);
                    let rider = ai_rider_entry(c, race_ptr, RiderTable::Players, i as u32);
                    let player =
                        ssx3_game_base::vbase::vbase(c, rider.wrapping_add(RIDER_PLAYER_DATA));
                    let active = read_rider(c, player, |x| x.is_local) != 0;
                    if active {
                        let p_full = call_full(
                            c,
                            BE_NEW_PLAYER_INT_GET_PAD_INDEX,
                            [bi, sx(i as u32), 0, 0, 0, 0, 0, 0],
                        )?;
                        let p = p_full as u32;
                        let o = pause_player_obj(c, p);
                        if pause_is_ready(c, o) {
                            sel = p_full;
                            c.object::<GameModule>(this).pause_owner = sel as u32 as i32;
                            break;
                        }
                    }
                    let race_next = module_ai(c, this);
                    i = i.wrapping_add(1);
                    let count_now =
                        i64::from(c.read_object::<Ai, _>(race_next, |a| a.players_allocated));
                    let more = (i as i64) < count_now;
                    if more {
                        if event_due(c) {
                            deliver_event_here(c, PAUSE_SEARCH_LOOP_HEAD);
                        }
                        continue;
                    }
                    c.object::<GameModule>(this).pause_owner = sel as u32 as i32;
                    break;
                }
            }
        }
        return Ok(1);
    }

    if (sel as i64) < 0 {
        return Ok(0);
    }
    let be = call_full(c, BE_GET_INSTANCE, [0; 8])?;
    call_full(c, BE_GET_INTERFACE, [be, 7, 0, 0, 0, 0, 0, 0])?;
    if c.lw(RESTART_FLAG) != 0 {
        c.object::<GameModule>(this).pause_owner = sel as u32 as i32;
        return Ok(1);
    }
    let can_restart = call_full(
        c,
        GAME_MODULE_CAN_RESTART_FROM_PAUSE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if can_restart == 0 {
        return Ok(0);
    }
    c.object::<GameModule>(this).pause_owner = sel as u32 as i32;
    Ok(1)
}

// --- AppModule_TryExitWhenLoaded (0x00231c70). ------------------------------------------------

/// `int AppModule_TryExitWhenLoaded(AppModule* self)` (0x231c70): once the loading progress
/// global reaches 100%, ask the module to exit.
pub fn app_module_try_exit_when_loaded(c: &mut Cpu, this_full: u64) -> R<u64> {
    let loader = c.lw(gp_at(c, GP_TIMER_BLOCK)) as u32;
    let progress = rdf(c, loader.wrapping_add(0x38));
    let loaded = progress.eq_s(FpuF32(0x42c8_0000));
    if loaded {
        call_full(c, APP_MODULE_TRY_EXIT, [this_full, 0, 0, 0, 0, 0, 0, 0])
    } else {
        Ok(0)
    }
}

// --- AppModule_ctor (0x00231cd0). --------------------------------------------------------------

/// `AppModule* AppModule_ctor(AppModule* self)` (0x231cd0): install vtable `0x47d980`, zero
/// the flag at `+8`, copy the float at `gp-0x51b8` into `+4`, and return the whole incoming
/// `self`.
pub fn app_module_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let fade_addr = gp_minus(c, GP_FADE_FROM);
    let fade = rdf(c, fade_addr);
    c.sw(this.wrapping_add(APP_EXIT_FLAG), 0);
    c.sw(this, APP_MODULE_VTABLE as u64);
    c.sw(this.wrapping_add(APP_FADE_TIME), fade.0 as u64);
    this_full
}

// --- PreStartScreen_ctor (0x00232328). --------------------------------------------------------

/// `PreStartScreen* PreStartScreen_ctor(PreStartScreen* self)` (0x232328): vtable `0x47d938`,
/// zero `+4` and `+8`, and return the whole incoming `self`.
pub fn pre_start_screen_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this.wrapping_add(0x4), 0);
    c.sw(this, PRE_START_SCREEN_VTABLE as u64);
    c.sw(this.wrapping_add(0x8), 0);
    this_full
}

// --- GameModeMan_ResetMode (0x002382d8). -------------------------------------------------------

/// `void GameModeMan_ResetMode(GameModeMan* gm)` (0x2382d8): call the current mode object's
/// virtual slot 2 (`vt+0x10` delta, `vt+0x14` function) and clear the six mode-history words.
pub fn game_mode_man_reset_mode(c: &mut Cpu, this: u32) -> R<()> {
    let mode =
        ssx3_game_base::gamemode::read_game_mode_man(c, this, |m| m.curr_mode_handler) as u32;
    let table = GAME_MODE_TABLE.wrapping_add(mode << 2);
    let obj = c.lw(table);
    let vt = c.lw(obj as u32);
    let delta = c.lh((vt as u32).wrapping_add(0x10)) as u32;
    let target = c.lw((vt as u32).wrapping_add(0x14)) as u32;
    let recv = sx((obj as u32).wrapping_add(delta));
    call_full(c, target, [recv, 0, 0, 0, 0, 0, 0, 0])?;

    for k in (0..=5u32).rev() {
        c.sw(GAME_MODE_HISTORY.wrapping_add(k << 2), 0);
        if k != 0 && event_due(c) {
            deliver_event_here(c, RESET_MODE_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- AppModule_RenderFade (0x00231d60). --------------------------------------------------------

/// The host's layout for the fade's rectangle (`ssx3-game`'s responsive menus widen it to
/// the window), given whether it is opaque; what it returns lives for the draw.
pub type FadeCover = fn(opaque: bool) -> Option<Box<dyn std::any::Any>>;

static FADE_COVER: std::sync::OnceLock<FadeCover> = std::sync::OnceLock::new();

/// Installs the [`FadeCover`] hook (once; later calls are ignored).
pub fn set_fade_cover(cover: FadeCover) {
    let _ = FADE_COVER.set(cover);
}

/// `int AppModule_RenderFade(AppModule* m)` (0x231d60): while the module's fade timer runs,
/// push a copy of the 2D render state, reset it to the default with a full-screen viewport,
/// no texture and alpha blending, draw a full-screen black rectangle with alpha
/// `min(5 t, 1)` and pop the state. Returns whether the rectangle was fully opaque.
pub fn app_module_render_fade(c: &mut Cpu, this_full: u64) -> R<u64> {
    let module = this_full as u32;
    with_frame(c, 0x70, |c, frame| -> R<u64> {
        let fade = rdf(c, module.wrapping_add(APP_FADE_TIME));
        let ctx_a = c.lw(gp_minus(c, GP_RENDERER)) as u32;
        if !FpuF32::ZERO.lt(fade) {
            return Ok(0);
        }

        // Push the render state: copy the top 0x14-byte entry up by 0x14.
        let old_top = c.lw(ctx_a.wrapping_add(RENDERER_STATE_TOP)) as u32;
        copy_bytes(
            c,
            old_top,
            old_top.wrapping_add(DEFAULT_STATE_SIZE),
            DEFAULT_STATE_SIZE,
        );
        let new_top_base = c.lw(ctx_a.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let ctx_b = c.lw(gp_minus(c, GP_RENDERER)) as u32;
        let new_top = sx(new_top_base.wrapping_add(DEFAULT_STATE_SIZE));
        c.sw(ctx_a.wrapping_add(RENDERER_STATE_TOP), new_top);
        let default_top = c.lw(ctx_b.wrapping_add(RENDERER_STATE_TOP)) as u32;
        copy_bytes(c, DEFAULT_RENDER_STATE, default_top, DEFAULT_STATE_SIZE);

        // SetViewport arguments (a1=0, a2=0, f12..f17).
        c.f[12] = 0xbf80_0000;
        c.f[13] = 0xbf80_0000;
        c.f[14] = 0x3f80_0000;
        c.f[15] = 0x3f80_0000;
        c.f[16] = 0x0000_0000;
        c.f[17] = 0x3f80_0000;

        let obj = c.lw(gp_minus(c, GP_RENDERER));
        let vt = c.lw((obj as u32).wrapping_add(RENDERER_VT));
        let delta = c.lh((vt as u32).wrapping_add(RENDERER_VIEWPORT_SLOT)) as u32;
        let target = c.lw((vt as u32).wrapping_add(RENDERER_VIEWPORT_SLOT + 4)) as u32;
        let recv = sx((obj as u32).wrapping_add(delta));
        call_full(c, target, [recv, 0, 0, 0, 0, 0, 0, 0])?;

        let obj = c.lw(gp_minus(c, GP_RENDERER));
        let vt = c.lw((obj as u32).wrapping_add(RENDERER_VT));
        let delta = c.lh((vt as u32).wrapping_add(RENDERER_TEXTURE_SLOT)) as u32;
        let target = c.lw((vt as u32).wrapping_add(RENDERER_TEXTURE_SLOT + 4)) as u32;
        let recv = sx((obj as u32).wrapping_add(delta));
        call_full(c, target, [recv, sx(NO_TEXTURE), 0, 0, 0, 0, 0, 0])?;

        // Blend bits of the new state: alpha blend on, test/depth bits off.
        let ctx = c.lw(gp_minus(c, GP_RENDERER)) as u32;
        let mut top = c.lw(ctx.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let w = rd32(c, top.wrapping_add(0x8)) | 0x3e0;
        c.sw(top.wrapping_add(0x8), w as u64);
        top = c.lw(ctx.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let w = (rd32(c, top.wrapping_add(0x4)) & 0xfe7f_ffff) | 0x0100_0000;
        c.sw(top.wrapping_add(0x4), w as u64);
        top = c.lw(ctx.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let w = rd32(c, top.wrapping_add(0x4)) & 0xffcf_ffff;
        c.sw(top.wrapping_add(0x4), w as u64);
        top = c.lw(ctx.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let w = rd32(c, top.wrapping_add(0x4)) & 0xfff0_0fff;
        c.sw(top.wrapping_add(0x4), w as u64);

        // alpha = min(5 t, 1), zero when the comparison fails.
        let fade_now = rdf(c, module.wrapping_add(APP_FADE_TIME));
        let scaled = fade_now * FpuF32(0x40a0_0000);
        let alpha = if FpuF32::ZERO.le(scaled) {
            scaled.min(FpuF32(0x3f80_0000))
        } else {
            FpuF32::ZERO
        };

        // Render2D_DrawFilledRect(r2d, {-1,-1}, {1,1}, {alpha,0,0,0}, 0), under the host's
        // layout for it while `_cover` lives.
        let opaque = FpuF32::ONE.le(alpha);
        let _cover = FADE_COVER.get().and_then(|cover| cover(opaque));
        let r2d = c.lw(gp_minus(c, RENDER_2D_PTR_GP));
        c.f[12] = 0x0000_0000;
        c.f[13] = 0xbf80_0000;
        c.sw(frame.wrapping_add(0x4), 0xbf80_0000);
        c.sw(frame, 0xbf80_0000);
        c.sw(frame.wrapping_add(0x10), 0x3f80_0000);
        c.sw(frame.wrapping_add(0x14), 0x3f80_0000);
        c.sw(frame.wrapping_add(0x20), alpha.0 as u64);
        c.sw(frame.wrapping_add(0x24), 0);
        c.sw(frame.wrapping_add(0x28), 0);
        c.sw(frame.wrapping_add(0x2c), 0);
        let p0 = sx(frame);
        let p1 = sx(frame.wrapping_add(0x10));
        let col = sx(frame.wrapping_add(0x20));
        call_full(
            c,
            RENDER_2D_DRAW_FILLED_RECT,
            [r2d, p0, p1, col, 0, 0, 0, 0],
        )?;

        // Pop the state and report whether it was opaque.
        let ctx = c.lw(gp_minus(c, GP_RENDERER)) as u32;
        let popped = rd32(c, ctx.wrapping_add(RENDERER_STATE_TOP)).wrapping_sub(DEFAULT_STATE_SIZE);
        c.sw(ctx.wrapping_add(RENDERER_STATE_TOP), popped as u64);
        Ok(if opaque { 1 } else { 0 })
    })
}

// --- GameModule_SaveState (0x00231348). --------------------------------------------------------

/// `void GameModule_SaveState(GameModule* self, Stream* stream)` (0x231348): serialize the
/// module into a save stream: the two serializable members at `+0x70`/`+0x74` (virtual
/// `serialize`, slot `0x60`), the four words at `+0x214`, `+0x218`, `+0x210`, `+0x21c`
/// (`stream->write(p, 4)`, slot 8), then every game state's `SaveState`.
pub fn game_module_save_state(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    let members = c.read_object::<GameModule, _>(this, |g| [g.flag_manager, g.snow_fall]);
    for obj in members {
        let obj = sx(obj);
        let vt = c.lw((obj as u32).wrapping_add(0xc));
        let delta = c.lh((vt as u32).wrapping_add(SERIALIZE_SLOT)) as u32;
        let target = c.lw((vt as u32).wrapping_add(SERIALIZE_SLOT + 4)) as u32;
        let recv = sx((obj as u32).wrapping_add(delta));
        call_full(c, target, [recv, stream_full, 0, 0, 0, 0, 0, 0])?;
    }
    // The stream writes the state words straight from the block.
    c.release_object(this);
    for field in [
        MODULE_CUR_STATE_ID,
        MODULE_PREV_STATE_ID,
        MODULE_PENDING_STATE_ID,
        MODULE_PENDING_STATE_ARG,
    ] {
        let vt = c.lw(stream);
        let delta = c.lh((vt as u32).wrapping_add(STREAM_WRITE_SLOT)) as u32;
        let target = c.lw((vt as u32).wrapping_add(STREAM_WRITE_SLOT + 4)) as u32;
        let recv = sx(stream.wrapping_add(delta));
        call_full(
            c,
            target,
            [recv, sx(this.wrapping_add(field)), 4, 0, 0, 0, 0, 0],
        )?;
    }
    for (member, save) in GAME_STATE_SAVES {
        call_full(
            c,
            save,
            [sx(this.wrapping_add(member)), stream_full, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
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

fn a_game_module_reset_scripts_and_world(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_reset_scripts_and_world(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_game_module_quick_restart(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_quick_restart(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_game_module_invalidate_focus(c: &mut Cpu) {
    game_module_invalidate_focus(c, arg(c, 0));
    ret(c);
}

fn a_game_module_on_section_unload(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_on_section_unload(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_game_module_end_replay_playback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_end_replay_playback(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_game_module_get_transition_man(c: &mut Cpu) {
    let v = game_module_get_transition_man(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

fn a_game_module_try_exit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_try_exit(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_game_module_advance_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_advance_state(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_game_module_check_pause_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_check_pause_request(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_app_module_try_exit_when_loaded(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = app_module_try_exit_when_loaded(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_app_module_ctor(c: &mut Cpu) {
    let v = app_module_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_pre_start_screen_ctor(c: &mut Cpu) {
    let v = pre_start_screen_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_game_mode_man_reset_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_reset_mode(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_app_module_render_fade(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = app_module_render_fade(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_game_module_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_save_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_00f0,
        a_game_module_reset_scripts_and_world,
        "GameModule_ResetScriptsAndWorld",
    ),
    (
        0x0023_02a8,
        a_game_module_quick_restart,
        "GameModule_QuickRestart",
    ),
    (
        0x0023_0338,
        a_game_module_invalidate_focus,
        "GameModule_InvalidateFocus",
    ),
    (
        0x0023_0360,
        a_game_module_on_section_unload,
        "GameModule_OnSectionUnload",
    ),
    (
        0x0023_05c8,
        a_game_module_end_replay_playback,
        "GameModule_EndReplayPlayback",
    ),
    (
        0x0023_0698,
        a_game_module_get_transition_man,
        "GameModule_GetTransitionMan",
    ),
    (0x0023_0e98, a_game_module_try_exit, "GameModule_TryExit"),
    (
        0x0023_1320,
        a_game_module_advance_state,
        "GameModule_AdvanceState",
    ),
    (
        0x0023_1840,
        a_game_module_check_pause_request,
        "GameModule_CheckPauseRequest",
    ),
    (
        0x0023_1c70,
        a_app_module_try_exit_when_loaded,
        "AppModule_TryExitWhenLoaded",
    ),
    (0x0023_1cd0, a_app_module_ctor, "AppModule_ctor"),
    (0x0023_2328, a_pre_start_screen_ctor, "PreStartScreen_ctor"),
    (
        0x0023_82d8,
        a_game_mode_man_reset_mode,
        "GameModeMan_ResetMode",
    ),
    (
        0x0023_1d60,
        a_app_module_render_fade,
        "AppModule_RenderFade",
    ),
    (
        0x0023_1348,
        a_game_module_save_state,
        "GameModule_SaveState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::layout::*;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `gameload`).
    const GATE: u32 = DATA + 0x3430;
    const MAGIC: u32 = 0x5e24_0014;
    const RIDER_BOOST_METER: u32 = 0x2f8;

    /// This module's private fixture range: `DATA + 0xbc_0000 .. DATA + 0xc0_0000`.
    const FIX: u32 = DATA + 0xbc_0000;
    /// `Rider.is_local` (`+0x87c`), the fixture's "player is active" word.
    const PLAYER_DATA_ACTIVE: u32 = 0x87c;
    const RESULT: u32 = FIX + 0x3ff00;
    const CFG: u32 = FIX + 0x3e000;

    // CFG words (relative to CFG).
    const CFG_BE: u32 = 0x00; // u64
    const CFG_IFACE: u32 = 0x08; // u64
    const CFG_EVAL: u32 = 0x10; // u64
    const CFG_CAN_RESTART: u32 = 0x18; // u64
    const CFG_APP_EXIT: u32 = 0x20; // u64
    const CFG_AUDIO: u32 = 0x28; // u64
    const CFG_PAD_CNT: u32 = 0x30; // u32
    const CFG_PAD_TABLE: u32 = 0x40; // 8 x u64
    const CFG_TRY_EXIT: u32 = 0x80; // u64
    const CFG_GOTO_A0: u32 = 0x88; // u64
    const CFG_RF_VIEW: u32 = 0x100; // f12..f17, a1, a2
    const CFG_RF_TEX: u32 = 0x130; // f12..f17, a1
    const CFG_RF_DRAW: u32 = 0x160; // p0[2], p1[2], col[4]

    const ENTRY_RESET: u32 = 0x0023_00f0;
    const ENTRY_QUICK_RESTART: u32 = 0x0023_02a8;
    const ENTRY_INVALIDATE_FOCUS: u32 = 0x0023_0338;
    const ENTRY_SECTION_UNLOAD: u32 = 0x0023_0360;
    const ENTRY_END_REPLAY: u32 = 0x0023_05c8;
    const ENTRY_GET_TRANSITION_MAN: u32 = 0x0023_0698;
    const ENTRY_TRY_EXIT: u32 = 0x0023_0e98;
    const ENTRY_ADVANCE_STATE: u32 = 0x0023_1320;
    const ENTRY_CHECK_PAUSE: u32 = 0x0023_1840;
    const ENTRY_TRY_EXIT_LOADED: u32 = 0x0023_1c70;
    const ENTRY_APP_CTOR: u32 = 0x0023_1cd0;
    const ENTRY_PRESTART_CTOR: u32 = 0x0023_2328;
    const ENTRY_RESET_MODE: u32 = 0x0023_82d8;
    const ENTRY_RENDER_FADE: u32 = 0x0023_1d60;
    const ENTRY_SAVE_STATE: u32 = 0x0023_1348;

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

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn zero(c: &mut Cpu) {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    gated_fake!(fake_0026ca90, s07, f_0026ca90__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00309030, s10, f_00309030__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00354c98, s11, f_00354c98__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00355118, s11, f_00355118__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00103358, s00, f_00103358__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_002d9b40, s09, f_002d9b40__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_003a6800, s13, f_003a6800__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00309f18, s10, f_00309f18__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00308c60, s10, f_00308c60__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00230180, s06, f_00230180__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_002382d8, s06, f_002382d8__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00231250, s06, f_00231250__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_002870a0, s07, f_002870a0__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00358700, s11, f_00358700__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00229408, s05, f_00229408__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00343c08, s11, f_00343c08__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00357b90, s11, f_00357b90__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_003551a8, s11, f_003551a8__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00103308, s00, f_00103308__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00308fe0, s10, f_00308fe0__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_0026f980, s07, f_0026f980__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_002cc0b8, s09, f_002cc0b8__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_002cc460, s09, f_002cc460__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_00278718, s07, f_00278718__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_001f3170, s04, f_001f3170__generated, |c| {
        zero(c);
    });

    gated_fake!(fake_0028b180, s07, f_0028b180__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG + CFG_AUDIO);
        c.pc = c.g[RA][0] as u32;
    });
    gated_fake!(fake_00231cf0, s06, f_00231cf0__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG + CFG_APP_EXIT);
        c.pc = c.g[RA][0] as u32;
    });
    gated_fake!(fake_00233aa0, s06, f_00233aa0__generated, |c| {
        let a0 = c.g[A0][0];
        c.bus.write64(CFG + CFG_GOTO_A0, a0);
        zero(c);
    });
    gated_fake!(fake_0014dc80, s01, f_0014dc80__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG + CFG_BE);
        c.pc = c.g[RA][0] as u32;
    });
    gated_fake!(fake_0014dd58, s01, f_0014dd58__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG + CFG_IFACE);
        c.pc = c.g[RA][0] as u32;
    });
    gated_fake!(fake_00320c48, s10, f_00320c48__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG + CFG_EVAL);
        c.pc = c.g[RA][0] as u32;
    });
    gated_fake!(fake_00147290, s01, f_00147290__generated, |c| {
        let n = c.bus.read32(CFG + CFG_PAD_CNT);
        c.bus.write32(CFG + CFG_PAD_CNT, n.wrapping_add(1));
        let p = c.bus.read64(CFG + CFG_PAD_TABLE + 8 * (n & 7));
        c.g[V0][0] = p;
        c.pc = c.g[RA][0] as u32;
    });
    gated_fake!(fake_00231ab8, s06, f_00231ab8__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG + CFG_CAN_RESTART);
        c.pc = c.g[RA][0] as u32;
    });
    gated_fake!(fake_0038ec40, s12, f_0038ec40__generated, |c| {
        let p0 = c.g[A1][0] as u32;
        let p1 = c.g[A2][0] as u32;
        let col = c.g[A3][0] as u32;
        for i in 0..2u32 {
            let v0 = c.bus.read32(p0.wrapping_add(4 * i));
            let v1 = c.bus.read32(p1.wrapping_add(4 * i));
            c.bus.write32(CFG + CFG_RF_DRAW + 4 * i, v0);
            c.bus.write32(CFG + CFG_RF_DRAW + 8 + 4 * i, v1);
        }
        for i in 0..4u32 {
            let v = c.bus.read32(col.wrapping_add(4 * i));
            c.bus.write32(CFG + CFG_RF_DRAW + 0x10 + 4 * i, v);
        }
        zero(c);
    });

    gated_fake!(fake_save_pre_race_load, s06, f_00234990__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_save_pre_race_menu, s06, f_00236d60__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_save_countdown, s06, f_00234de0__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_save_race, s06, f_00234eb8__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_save_finish, s06, f_002340b8__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_save_quit, s06, f_00233b90__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_save_results, s06, f_00236ec8__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_save_idle, s06, f_00233bd0__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_save_reset_ai, s06, f_00236b70__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_save_reset, s06, f_00235990__generated, |c| {
        zero(c);
    });
    gated_fake!(
        fake_save_event_switch_load,
        s06,
        f_00236af8__generated,
        |c| {
            zero(c);
        }
    );
    gated_fake!(
        fake_save_finish_cinematic,
        s06,
        f_00236fa8__generated,
        |c| {
            zero(c);
        }
    );
    gated_fake!(fake_save_restart_race, s06, f_00235f48__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_save_event_select, s06, f_00236728__generated, |c| {
        zero(c);
    });
    gated_fake!(fake_save_warp_to_event, s06, f_002361c8__generated, |c| {
        zero(c);
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_fake {
                ($name:ident, $shard:ident, $slot:ident) => {
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                };
            }
            hook_fake!(fake_0026ca90, s07, OVERRIDE_0026CA90);
            hook_fake!(fake_00309030, s10, OVERRIDE_00309030);
            hook_fake!(fake_00354c98, s11, OVERRIDE_00354C98);
            hook_fake!(fake_00355118, s11, OVERRIDE_00355118);
            hook_fake!(fake_00103358, s00, OVERRIDE_00103358);
            hook_fake!(fake_002d9b40, s09, OVERRIDE_002D9B40);
            hook_fake!(fake_003a6800, s13, OVERRIDE_003A6800);
            hook_fake!(fake_00309f18, s10, OVERRIDE_00309F18);
            hook_fake!(fake_00308c60, s10, OVERRIDE_00308C60);
            hook_fake!(fake_00230180, s06, OVERRIDE_00230180);
            hook_fake!(fake_002382d8, s06, OVERRIDE_002382D8);
            hook_fake!(fake_00231250, s06, OVERRIDE_00231250);
            hook_fake!(fake_0028b180, s07, OVERRIDE_0028B180);
            hook_fake!(fake_002870a0, s07, OVERRIDE_002870A0);
            hook_fake!(fake_00358700, s11, OVERRIDE_00358700);
            hook_fake!(fake_00229408, s05, OVERRIDE_00229408);
            hook_fake!(fake_00343c08, s11, OVERRIDE_00343C08);
            hook_fake!(fake_00357b90, s11, OVERRIDE_00357B90);
            hook_fake!(fake_003551a8, s11, OVERRIDE_003551A8);
            hook_fake!(fake_00103308, s00, OVERRIDE_00103308);
            hook_fake!(fake_00308fe0, s10, OVERRIDE_00308FE0);
            hook_fake!(fake_0026f980, s07, OVERRIDE_0026F980);
            hook_fake!(fake_002cc0b8, s09, OVERRIDE_002CC0B8);
            hook_fake!(fake_002cc460, s09, OVERRIDE_002CC460);
            hook_fake!(fake_00231cf0, s06, OVERRIDE_00231CF0);
            hook_fake!(fake_00278718, s07, OVERRIDE_00278718);
            hook_fake!(fake_001f3170, s04, OVERRIDE_001F3170);
            hook_fake!(fake_00233aa0, s06, OVERRIDE_00233AA0);
            hook_fake!(fake_0014dc80, s01, OVERRIDE_0014DC80);
            hook_fake!(fake_0014dd58, s01, OVERRIDE_0014DD58);
            hook_fake!(fake_00320c48, s10, OVERRIDE_00320C48);
            hook_fake!(fake_00147290, s01, OVERRIDE_00147290);
            hook_fake!(fake_00231ab8, s06, OVERRIDE_00231AB8);
            hook_fake!(fake_0038ec40, s12, OVERRIDE_0038EC40);
            hook_fake!(fake_save_pre_race_load, s06, OVERRIDE_00234990);
            hook_fake!(fake_save_pre_race_menu, s06, OVERRIDE_00236D60);
            hook_fake!(fake_save_countdown, s06, OVERRIDE_00234DE0);
            hook_fake!(fake_save_race, s06, OVERRIDE_00234EB8);
            hook_fake!(fake_save_finish, s06, OVERRIDE_002340B8);
            hook_fake!(fake_save_quit, s06, OVERRIDE_00233B90);
            hook_fake!(fake_save_results, s06, OVERRIDE_00236EC8);
            hook_fake!(fake_save_idle, s06, OVERRIDE_00233BD0);
            hook_fake!(fake_save_reset_ai, s06, OVERRIDE_00236B70);
            hook_fake!(fake_save_reset, s06, OVERRIDE_00235990);
            hook_fake!(fake_save_event_switch_load, s06, OVERRIDE_00236AF8);
            hook_fake!(fake_save_finish_cinematic, s06, OVERRIDE_00236FA8);
            hook_fake!(fake_save_restart_race, s06, OVERRIDE_00235F48);
            hook_fake!(fake_save_event_select, s06, OVERRIDE_00236728);
            hook_fake!(fake_save_warp_to_event, s06, OVERRIDE_002361C8);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        for i in 0..(0x400 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    fn miss_try_exit(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        c.g[V0][0] = c.bus.read64(CFG + CFG_TRY_EXIT);
    }

    fn miss_render_fade(c: &mut Cpu, target: u32) {
        let off = if target == fakes::FAKE {
            CFG_RF_VIEW
        } else {
            CFG_RF_TEX
        };
        let base = CFG + off;
        for i in 0..6u32 {
            let v = c.f[12 + i as usize];
            c.bus.write32(base + 4 * i, v);
        }
        let a1 = c.g[A1][0] as u32;
        c.bus.write32(base + 0x18, a1);
        if target == fakes::FAKE {
            let a2 = c.g[A2][0] as u32;
            c.bus.write32(base + 0x1c, a2);
        }
        fakes::fake_call(c, target);
    }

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

    macro_rules! pair_result {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- GameModule_ResetScriptsAndWorld. ----------------------------------------------------
    // Straight line (9 calls): every seed reaches all nine callees, including the no-argument
    // callback whose old stale a0 is ignored.

    pair_void!(
        old_reset_scripts_and_world,
        new_reset_scripts_and_world,
        ssx3_ee::s06::f_002300f0__generated,
        a_game_module_reset_scripts_and_world
    );

    #[test]
    fn game_module_reset_scripts_and_world_boundary() {
        fakes::boundary(
            old_reset_scripts_and_world,
            new_reset_scripts_and_world,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_RESET);
                let gp = GAME_GP;
                let self_ = FIX + 0x1000;
                let race = FIX + 0x1200;
                let world = FIX + 0x1400;
                fill(c, &mut r, self_, 0x40 / 4);
                put32(c, self_ + MODULE_RACE_MAN, race);
                put32(c, self_ + MODULE_WORLD, world);
                put32(c, self_ + MODULE_SCRIPT_MAN, FIX + 0x1500 + 4 * (seed % 4));
                put32(c, self_ + MODULE_PLAYBACK, FIX + 0x1600 + 4 * (seed % 4));
                put32(c, race + AI_FOCUS_MAN, FIX + 0x1700 + 4 * (seed % 4));
                put32(
                    c,
                    gp.wrapping_add(GP_WSCRIPT),
                    FIX + 0x1800 + 4 * (seed % 4),
                );
                c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
            },
        );
    }

    // --- GameModule_QuickRestart. ------------------------------------------------------------
    // Branches: rider count zero/negative (skip loop), positive 1/2/4 (loop), and event due at
    // the back edge; whole 64-bit self forwarded to ResetRace/RequestState and the audio
    // instance forwarded whole to StartMode.

    pair_void!(
        old_quick_restart,
        new_quick_restart,
        ssx3_ee::s06::f_002302a8__generated,
        a_game_module_quick_restart
    );

    #[test]
    fn game_module_quick_restart_boundary() {
        fakes::boundary(old_quick_restart, new_quick_restart, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_QUICK_RESTART);
            let gp = GAME_GP;
            let self_ = FIX + 0x1000;
            let app = FIX + 0x2000;
            let mode_man = FIX + 0x2100;
            let race = FIX + 0x2200;
            fill(c, &mut r, self_, 0x40 / 4);
            put32(c, gp.wrapping_sub(GP_APP), app);
            put32(c, app + APP_MODE_MAN, mode_man);
            put32(c, self_ + MODULE_RACE_MAN, race);
            let count = match seed % 5 {
                0 => 0u32,
                1 => 0xffff_ffff,
                2 => 1,
                3 => 2,
                _ => 4,
            };
            put32(c, race + AI_QUICK_RIDER_COUNT, count);
            for i in 0..4u32 {
                let rider = FIX + 0x2300 + 0x40 * i;
                put32(c, race + AI_QUICK_RIDERS + 4 * i, rider);
                put32(c, rider + RIDER_BOOST_METER, r.next_u32());
            }
            let audio = match seed % 4 {
                0 => ptr_hi(FIX + 0x3000, 0),
                1 => ptr_hi(FIX + 0x3010, 0xdead_beef_0000_0000),
                2 => ptr_hi(FIX + 0x3020, 0xffff_ffff_0000_0000),
                _ => full64(&mut r) | 1,
            };
            put64(c, CFG + CFG_AUDIO, audio);
            c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
            c.next_event = if seed % 2 == 0 { 0 } else { u64::MAX };
        });
    }

    // --- GameModule_InvalidateFocus. ---------------------------------------------------------
    // Leaf. Branches: race manager null, focus null, focus present (writes -1 at +0xd0).

    pair_void!(
        old_invalidate_focus,
        new_invalidate_focus,
        ssx3_ee::s06::f_00230338__generated,
        a_game_module_invalidate_focus
    );

    #[test]
    fn game_module_invalidate_focus_boundary() {
        fakes::boundary_mapped(
            old_invalidate_focus,
            new_invalidate_focus,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_INVALIDATE_FOCUS);
                let self_ = FIX + 0x1000;
                fill(c, &mut r, self_, 0x20 / 4);
                match seed % 4 {
                    0 => put32(c, self_ + MODULE_RACE_MAN, 0),
                    1 => {
                        let race = FIX + 0x1100;
                        put32(c, self_ + MODULE_RACE_MAN, race);
                        put32(c, race + AI_FOCUS_MAN, 0);
                    }
                    _ => {
                        let race = FIX + 0x1100;
                        let focus = FIX + 0x1200;
                        put32(c, self_ + MODULE_RACE_MAN, race);
                        put32(c, race + AI_FOCUS_MAN, focus);
                        put32(c, focus + 0xd0, r.next_u32());
                    }
                }
                c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameModule_OnSectionUnload. ---------------------------------------------------------
    // Branches: race manager null, focus null, focus present (two FocusMan_SetSection calls),
    // whole 64-bit section forwarded to all calls.

    pair_void!(
        old_on_section_unload,
        new_on_section_unload,
        ssx3_ee::s06::f_00230360__generated,
        a_game_module_on_section_unload
    );

    #[test]
    fn game_module_on_section_unload_boundary() {
        fakes::boundary(
            old_on_section_unload,
            new_on_section_unload,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SECTION_UNLOAD);
                let gp = GAME_GP;
                let self_ = FIX + 0x1000;
                fill(c, &mut r, self_, 0x50 / 4);
                put32(c, gp.wrapping_sub(0x6f0), FIX + 0x1300);
                put32(c, gp.wrapping_add(0xf00), FIX + 0x1400);
                put32(c, gp.wrapping_add(0xf38), FIX + 0x1500);
                put32(c, self_ + MODULE_SCRIPT_MAN, FIX + 0x1200);
                match seed % 4 {
                    0 => put32(c, self_ + MODULE_RACE_MAN, 0),
                    1 => {
                        let race = FIX + 0x1600;
                        put32(c, self_ + MODULE_RACE_MAN, race);
                        put32(c, race + AI_FOCUS_MAN, 0);
                    }
                    _ => {
                        let race = FIX + 0x1600;
                        let focus = FIX + 0x1700;
                        put32(c, self_ + MODULE_RACE_MAN, race);
                        put32(c, race + AI_FOCUS_MAN, focus);
                    }
                }
                let section = match seed % 4 {
                    0 => 0u64,
                    1 => 0x5,
                    2 => 0xdead_beef_0000_0007,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
                c.g[A1][0] = section;
            },
        );
    }

    // --- GameModule_EndReplayPlayback. -------------------------------------------------------
    // Straight line (3 calls): pops the pause flag stack depth and copies the indexed mask into
    // gp-0x6a0; depth values 1..6 keep the indices in the seeded arrays.

    pair_void!(
        old_end_replay,
        new_end_replay,
        ssx3_ee::s06::f_002305c8__generated,
        a_game_module_end_replay_playback
    );

    #[test]
    fn game_module_end_replay_playback_boundary() {
        fakes::boundary(old_end_replay, new_end_replay, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_END_REPLAY);
            let gp = GAME_GP;
            let self_ = FIX + 0x1000;
            fill(c, &mut r, self_, 0x110 / 4);
            put32(c, self_ + MODULE_REPLAY, FIX + 0x1100);
            put32(c, self_ + MODULE_UI, FIX + 0x1200);
            for i in 0..8u32 {
                put32(c, PAUSE_STACK_BASE + 4 * i, r.next_u32() % 8);
                put32(c, PAUSE_FLAGS_BASE + 4 * i, r.next_u32());
            }
            put32(c, gp.wrapping_sub(GP_PAUSE_DEPTH), 1 + (seed % 6) as u32);
            put32(c, gp.wrapping_sub(GP_PAUSE_MASK), r.next_u32());
            c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
        });
    }

    // --- GameModule_GetTransitionMan. --------------------------------------------------------
    // Leaf; index values 0..15 with high bits on both pointers ignored in the address; result
    // is the sign-extended word and is compared whole.

    pair_result!(
        old_get_transition_man,
        new_get_transition_man,
        ssx3_ee::s06::f_00230698__generated,
        a_game_module_get_transition_man
    );

    #[test]
    fn game_module_get_transition_man_boundary() {
        fakes::boundary_mapped(
            old_get_transition_man,
            new_get_transition_man,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_TRANSITION_MAN);
                let self_ = FIX + 0x1000;
                fill(c, &mut r, self_, 0x100 / 4);
                let idx = (seed % 16) as u32;
                c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(idx, high_bits(&mut r, seed / 2));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameModule_TryExit. ----------------------------------------------------------------
    // Branches: virtual can-exit zero (return 0) vs nonzero (high-word-only included), then
    // AppModule_TryExit zero vs nonzero (high-word-only included), then the full renderer-clear
    // path with the stack zero vector; whole self forwarded to AppModule_TryExit.

    pair_result!(
        old_try_exit,
        new_try_exit,
        ssx3_ee::s06::f_00230e98__generated,
        a_game_module_try_exit
    );

    #[test]
    fn game_module_try_exit_boundary() {
        fakes::boundary(old_try_exit, new_try_exit, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_TRY_EXIT);
            c.hooks.miss = miss_try_exit;
            let gp = GAME_GP;
            let self_ = FIX + 0x1000;
            let pause = FIX + 0x1400;
            fill(c, &mut r, self_, 0x100 / 4);
            fill(c, &mut r, pause, 0x20 / 4);
            put32(c, self_ + MODULE_STREAM_PAUSE, pause);
            let vt = FIX + 0x1500;
            put32(c, pause, vt);
            let delta1 = match seed % 5 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                _ => i16::MIN,
            };
            put16(c, vt + STREAM_PAUSE_RENDER_SLOT, delta1 as u16);
            put32(c, vt + STREAM_PAUSE_RENDER_SLOT + 4, fakes::FAKE);

            let kind = seed % 8;
            let try_exit = match kind {
                0 | 1 => 0u64,
                _ => match (seed / 8) % 2 {
                    0 => 1,
                    _ => 0x0000_0001_0000_0000,
                },
            };
            let app_exit = match kind {
                2 | 3 => 0u64,
                4..=7 => match (seed / 16) % 2 {
                    0 => 1,
                    _ => 0x0000_0001_0000_0000,
                },
                _ => 0,
            };
            put64(c, CFG + CFG_TRY_EXIT, try_exit);
            put64(c, CFG + CFG_APP_EXIT, app_exit);

            let renderer = FIX + 0x2000;
            let rvt = FIX + 0x3000;
            put32(c, renderer + RENDERER_VT, rvt);
            put32(c, renderer + RENDERER_EXIT_FIELD, 0xdead_beef);
            let delta2 = match (seed / 8) % 5 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                _ => i16::MIN,
            };
            put16(c, rvt + RENDERER_EXIT_SLOT, delta2 as u16);
            put32(c, rvt + RENDERER_EXIT_SLOT + 4, fakes::FAKE + 0x10);
            put32(c, gp.wrapping_sub(GP_RENDERER), renderer);
            put32(c, gp.wrapping_sub(GP_SCRIPT_ENGINE), FIX + 0x4000);
            put32(c, self_ + MODULE_LOAD_INDICATOR, FIX + 0x4100);
            put32(c, gp.wrapping_add(GP_EXIT_FLAG_4324), r.next_u32() | 1);
            put32(c, gp.wrapping_add(GP_EXIT_FLAG_43C8), r.next_u32() | 1);
            put32(c, gp.wrapping_add(GP_EXIT_FLAG_45D8), r.next_u32() | 1);
            c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
        });
    }

    // --- GameModule_AdvanceState. ------------------------------------------------------------
    // Branches: current state zero (no call) vs nonzero (call, whole sign-extended lw forwarded;
    // the fake journals a0 into RAM so the whole lane is compared).

    pair_void!(
        old_advance_state,
        new_advance_state,
        ssx3_ee::s06::f_00231320__generated,
        a_game_module_advance_state
    );

    #[test]
    fn game_module_advance_state_boundary() {
        fakes::boundary(old_advance_state, new_advance_state, 60, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_ADVANCE_STATE);
            let self_ = FIX + 0x1000;
            fill(c, &mut r, self_, 0x210 / 4);
            let state = match seed % 5 {
                0 => 0u32,
                1 => 0xffff_ffff,
                2 => 0x8000_0000,
                3 => 0x7fff_ffff,
                _ => FIX + 0x1200,
            };
            put32(c, self_ + MODULE_CUR_STATE, state);
            c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
        });
    }

    // --- GameModule_CheckPauseRequest. ------------------------------------------------------
    // Sixteen seed kinds cover: loading stop; single not-ready with mask set and search loop
    // (found and not found); single ready skipped by NO_CONFIRM and by a false confirm result;
    // single ready selected with restart-flag / CanRestartFromPause / neither; loading nonzero
    // but not stopped; multi zero and negative rider counts; multi active/inactive riders with
    // not-ready masks and ready selection; mask!=0 with selection set; and the mask==0 restart
    // paths. High-word-only nonzero return values exercise the whole 64-bit compares, and
    // non-canonical pointers exercise whole forwarding.

    pair_result!(
        old_check_pause_request,
        new_check_pause_request,
        ssx3_ee::s06::f_00231840__generated,
        a_game_module_check_pause_request
    );

    #[test]
    fn game_module_check_pause_request_boundary() {
        fakes::boundary(
            old_check_pause_request,
            new_check_pause_request,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CHECK_PAUSE);
                let gp = GAME_GP;
                let self_ = FIX + 0x1000;
                let game_cfg = FIX + 0xc000;
                let race = FIX + 0x2100;
                let app = FIX + 0x3000;
                fill(c, &mut r, self_, 0x240 / 4);
                put32(c, self_ + MODULE_REPLAY, game_cfg);

                let kind = seed % 16;
                let variant = seed / 16;
                let p0 = variant % 4;
                let p1 = (p0 + 1) % 4;
                let (
                    single,
                    stopped,
                    loading_nonzero,
                    race_count,
                    active_mask,
                    pads,
                    ready_mask,
                    no_confirm,
                    eval_on,
                    restart_flag,
                    can_restart,
                ): (
                    bool,
                    bool,
                    bool,
                    i32,
                    u32,
                    [u32; 8],
                    u32,
                    bool,
                    bool,
                    u32,
                    bool,
                ) = match kind {
                    0 => (false, true, true, 0, 0, [p0; 8], 0, false, false, 0, false),
                    1 => (
                        true,
                        false,
                        false,
                        1,
                        0b1,
                        [p0; 8],
                        0b1111 & !(1 << p0),
                        false,
                        false,
                        0,
                        false,
                    ),
                    2 => (
                        true,
                        false,
                        false,
                        0,
                        0,
                        [p0; 8],
                        1 << p0,
                        true,
                        false,
                        0,
                        false,
                    ),
                    3 => (
                        true,
                        false,
                        false,
                        0,
                        0,
                        [p0; 8],
                        1 << p0,
                        false,
                        false,
                        0,
                        false,
                    ),
                    4 => (
                        true,
                        false,
                        false,
                        0,
                        0,
                        [p0; 8],
                        1 << p0,
                        false,
                        true,
                        1,
                        false,
                    ),
                    5 => (
                        true,
                        false,
                        false,
                        0,
                        0,
                        [p0; 8],
                        1 << p0,
                        false,
                        true,
                        0,
                        true,
                    ),
                    6 => (
                        true,
                        false,
                        false,
                        0,
                        0,
                        [p0; 8],
                        1 << p0,
                        false,
                        true,
                        0,
                        false,
                    ),
                    7 => (
                        true,
                        false,
                        false,
                        2,
                        0b11,
                        [p0, p1, p0, p1, p0, p1, p0, p1],
                        1 << p1,
                        false,
                        false,
                        0,
                        false,
                    ),
                    8 => (
                        false, false, false, 0, 0, [p0; 8], 0, false, false, 0, false,
                    ),
                    9 => (
                        false, false, false, -1, 0, [p0; 8], 0, false, false, 0, false,
                    ),
                    10 => (
                        false, false, false, 2, 0b01, [p0; 8], 0, false, true, 0, false,
                    ),
                    11 => (
                        false,
                        false,
                        false,
                        1,
                        0b1,
                        [p0; 8],
                        1 << p0,
                        false,
                        true,
                        1,
                        false,
                    ),
                    12 => (
                        false,
                        false,
                        false,
                        1,
                        0b1,
                        [p0; 8],
                        1 << p0,
                        true,
                        false,
                        0,
                        false,
                    ),
                    13 => (
                        false,
                        false,
                        false,
                        2,
                        0b11,
                        [p0, p1, p0, p1, p0, p1, p0, p1],
                        1 << p1,
                        false,
                        true,
                        0,
                        false,
                    ),
                    14 => (
                        false,
                        false,
                        false,
                        2,
                        0b11,
                        [p0, p1, p0, p1, p0, p1, p0, p1],
                        (1 << p0) | (1 << p1),
                        false,
                        true,
                        0,
                        true,
                    ),
                    _ => (
                        true,
                        false,
                        true,
                        0,
                        0,
                        [p0; 8],
                        1 << p0,
                        false,
                        true,
                        0,
                        false,
                    ),
                };

                put32(c, game_cfg + REPLAY_SINGLE, single as u32);
                put32(c, game_cfg + REPLAY_LOCAL_PLAYER, p0);
                if seed % 2 == 0 {
                    ssx3_game_base::replay::adopt_replay(c, game_cfg);
                }
                put32(c, race + AI_RIDER_COUNT, race_count as u32);
                for i in 0..4u32 {
                    let rider = FIX + 0x2200 + 0x40 * i;
                    put32(c, race + AI_RIDERS + 4 * i, rider);
                    let data = FIX + 0x2400 + 0x40 * i;
                    put32(c, rider + RIDER_PLAYER_DATA, data);
                    put32(
                        c,
                        data + PLAYER_DATA_ACTIVE,
                        ((active_mask >> i) & 1) as u32,
                    );
                }
                put32(c, gp.wrapping_sub(GP_APP), app);
                for p in 0..4u32 {
                    let ready = (ready_mask >> p) & 1 != 0;
                    let o = FIX + 0x3100 + 0x20 * p;
                    let v = FIX + 0x3300 + 0x20 * p;
                    put32(c, app + APP_PLAYER_OBJECTS + 4 * p, o);
                    if ready {
                        put32(c, o, v);
                        put32(c, v, 1);
                    } else if variant % 2 == 0 {
                        put32(c, o, 0);
                    } else {
                        put32(c, o, v);
                        put32(c, v, 0);
                    }
                }
                // Half the variants adopt the App's inputs (after every raw write), so the
                // pad word is read from the typed object.
                if (variant / 2) % 2 == 1 {
                    for p in 0..4u32 {
                        let o = FIX + 0x3100 + 0x20 * p;
                        c.note_block(o, 8);
                        c.object::<ssx3_game_base::input::Input>(o);
                    }
                }
                for (i, &p) in pads.iter().enumerate() {
                    put64(c, CFG + CFG_PAD_TABLE + 8 * i as u32, p as u64);
                }

                let loading = if loading_nonzero {
                    let screen = FIX + 0x1800;
                    put32(c, screen + 0x8, if stopped { 1 } else { 0xffff_ffff });
                    screen
                } else {
                    0
                };
                put32(c, gp.wrapping_sub(GP_LOADING_SCREEN), loading);
                put32(c, gp.wrapping_sub(GP_NO_CONFIRM), no_confirm as u32);

                let be = match variant % 3 {
                    0 => ptr_hi(FIX + 0x3a00, 0),
                    1 => ptr_hi(FIX + 0x3a10, 0xdead_beef_0000_0000),
                    _ => full64(&mut r) | 1,
                };
                let iface = match variant % 3 {
                    0 => ptr_hi(FIX + 0x3a20, 0),
                    1 => ptr_hi(FIX + 0x3a30, 0xffff_ffff_0000_0000),
                    _ => full64(&mut r) | 1,
                };
                put64(c, CFG + CFG_BE, be);
                put64(c, CFG + CFG_IFACE, iface);
                let eval = if eval_on {
                    if variant % 2 == 0 {
                        1
                    } else {
                        0x0000_0001_0000_0000u64
                    }
                } else {
                    0
                };
                put64(c, CFG + CFG_EVAL, eval);
                let can_restart = if can_restart {
                    if variant % 2 == 0 {
                        1
                    } else {
                        0x0000_0001_0000_0000u64
                    }
                } else {
                    0
                };
                put64(c, CFG + CFG_CAN_RESTART, can_restart);
                put32(
                    c,
                    RESTART_FLAG,
                    if restart_flag != 0 {
                        match variant % 3 {
                            0 => 1,
                            1 => 0x8000_0000,
                            _ => r.next_u32() | 1,
                        }
                    } else {
                        0
                    },
                );
                c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
                c.next_event = if seed % 2 == 0 { 0 } else { u64::MAX };
            },
        );
    }

    // --- AppModule_TryExitWhenLoaded. -------------------------------------------------------
    // Branches: progress equal to 100.0f (three bit patterns) calls AppModule_TryExit with
    // whole self and returns its whole result; unequal values (99.999977, 1, -100, +0, -0)
    // return 0 without a call. Return values include high-word-only nonzero.

    pair_result!(
        old_try_exit_when_loaded,
        new_try_exit_when_loaded,
        ssx3_ee::s06::f_00231c70__generated,
        a_app_module_try_exit_when_loaded
    );

    #[test]
    fn app_module_try_exit_when_loaded_boundary() {
        fakes::boundary(
            old_try_exit_when_loaded,
            new_try_exit_when_loaded,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_TRY_EXIT_LOADED);
                let gp = GAME_GP;
                let loader = FIX + 0x1000;
                let self_ = FIX + 0x1100;
                put32(c, gp.wrapping_add(GP_TIMER_BLOCK), loader);
                let progress = match seed % 8 {
                    0 | 1 | 2 => 0x42c8_0000u32,
                    3 => 0x42c7_ffff,
                    4 => 0x3f80_0000,
                    5 => 0xc2c8_0000,
                    6 => 0x0000_0000,
                    _ => 0x8000_0000,
                };
                put32(c, loader + 0x38, progress);
                let exit = match seed % 3 {
                    0 => 0u64,
                    1 => 1,
                    _ => 0x0000_0001_0000_0005u64,
                };
                put64(c, CFG + CFG_APP_EXIT, exit);
                c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
            },
        );
    }

    // --- AppModule_ctor. --------------------------------------------------------------------
    // Leaf. Reads gp-0x51b8 fade before any store (including an aliased self == gp-0x51b8 seed),
    // stores zero at +8, vtable at +0, fade at +4, and returns whole self.

    pair_result!(
        old_app_module_ctor,
        new_app_module_ctor,
        ssx3_ee::s06::f_00231cd0__generated,
        a_app_module_ctor
    );

    #[test]
    fn app_module_ctor_boundary() {
        fakes::boundary_mapped(
            old_app_module_ctor,
            new_app_module_ctor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_APP_CTOR);
                let gp = GAME_GP;
                let fade_addr = gp.wrapping_sub(GP_FADE_FROM);
                let self_ = if seed % 16 == 0 {
                    fade_addr
                } else {
                    FIX + 0x1000
                };
                if self_ != fade_addr {
                    fill(c, &mut r, self_, 4);
                }
                let fade = match seed % 6 {
                    0 => 0u32,
                    1 => 0x3f80_0000,
                    2 => 0xbf80_0000,
                    3 => 0x0000_0001,
                    4 => r.edge_f32(),
                    _ => r.next_u32(),
                };
                put32(c, fade_addr, fade);
                c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PreStartScreen_ctor. ---------------------------------------------------------------
    // Leaf. Stores zero at +4, vtable at +0, zero at +8, and returns whole self.

    pair_result!(
        old_pre_start_screen_ctor,
        new_pre_start_screen_ctor,
        ssx3_ee::s06::f_00232328__generated,
        a_pre_start_screen_ctor
    );

    #[test]
    fn pre_start_screen_ctor_boundary() {
        fakes::boundary_mapped(
            old_pre_start_screen_ctor,
            new_pre_start_screen_ctor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_PRESTART_CTOR);
                let self_ = FIX + 0x1000;
                fill(c, &mut r, self_, 0x20 / 4);
                c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameModeMan_ResetMode. -------------------------------------------------------------
    // Straight line plus the six-word clear loop (event due for half the seeds): every seed
    // calls the current mode object's vtable slot with varied deltas and clears all six words.

    pair_void!(
        old_reset_mode,
        new_reset_mode,
        ssx3_ee::s06::f_002382d8__generated,
        a_game_mode_man_reset_mode
    );

    #[test]
    fn game_mode_man_reset_mode_boundary() {
        fakes::boundary(old_reset_mode, new_reset_mode, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_RESET_MODE);
            let self_ = FIX + 0x1000;
            fill(c, &mut r, self_, 0x10 / 4);
            let mode = (seed % 4) as u32;
            put32(c, self_ + 4, mode);
            let vt = FIX + 0x1300;
            fill(c, &mut r, vt, 0x20 / 4);
            let delta = match seed % 5 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                _ => i16::MIN,
            };
            put16(c, vt + 0x10, delta as u16);
            put32(c, vt + 0x14, fakes::FAKE);
            for m in 0..4u32 {
                let obj = FIX + 0x1100 + 0x40 * m;
                put32(c, GAME_MODE_TABLE + 4 * m, obj);
                put32(c, obj, vt);
            }
            for i in 0..6u32 {
                put32(c, GAME_MODE_HISTORY + 4 * i, r.next_u32() | 1);
            }
            c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
            c.next_event = if seed % 2 == 0 { 0 } else { u64::MAX };
        });
    }

    // --- AppModule_RenderFade. --------------------------------------------------------------
    // Branches: fade timer -1, +0, -0 and denormal (early return 0); positive fades 0.1, 0.3,
    // 2.0 and 0.15 (render path; 0.3/2.0 saturate alpha to 1 and return 1, the others return
    // 0). The state-push, default-state copy, viewport/texture virtual calls, three blend-word
    // stores, stack rectangle/colour vectors and state pop all run. The alpha `else` arm is
    // unreachable for a positive PS2 float (the fixture records f12..f17 / a1/a2 of the virtual
    // calls and the rectangle/colour vectors in CFG RAM).

    pair_result!(
        old_render_fade,
        new_render_fade,
        ssx3_ee::s06::f_00231d60__generated,
        a_app_module_render_fade
    );

    #[test]
    fn app_module_render_fade_boundary() {
        fakes::boundary(old_render_fade, new_render_fade, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_RENDER_FADE);
            c.hooks.miss = miss_render_fade;
            let gp = GAME_GP;
            let module = FIX + 0x1000;
            let ctx = FIX + 0x2000;
            let stack = FIX + 0x8000;
            fill(c, &mut r, module, 4);
            let fade = match seed % 8 {
                0 => 0xbf80_0000u32,
                1 => 0x0000_0000,
                2 => 0x8000_0000,
                3 => 0x0000_0001,
                4 => 0x3dcc_cccd,
                5 => 0x3e99_999a,
                6 => 0x4000_0000,
                _ => 0x3e19_999a,
            };
            put32(c, module + APP_FADE_TIME, fade);
            fill(c, &mut r, stack, 0x60 / 4);
            let top = stack + 0x14 * (seed % 3) as u32;
            put32(c, ctx + RENDERER_STATE_TOP, top);
            put32(c, ctx + RENDERER_VT, FIX + 0xa000);
            let vt = FIX + 0xa000;
            fill(c, &mut r, vt, 0x120 / 4);
            let delta_v = match seed % 5 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                _ => i16::MIN,
            };
            let delta_t = match (seed / 5) % 5 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                _ => i16::MIN,
            };
            put16(c, vt + RENDERER_VIEWPORT_SLOT, delta_v as u16);
            put32(c, vt + RENDERER_VIEWPORT_SLOT + 4, fakes::FAKE);
            put16(c, vt + RENDERER_TEXTURE_SLOT, delta_t as u16);
            put32(c, vt + RENDERER_TEXTURE_SLOT + 4, fakes::FAKE + 0x10);
            put32(c, gp.wrapping_sub(GP_RENDERER), ctx);
            put32(c, gp.wrapping_sub(RENDER_2D_PTR_GP), FIX + 0x9000);
            for (i, w) in [0u32, 0x00b0_0294, 0x0000_0080, 0, 0xffff_ffff]
                .into_iter()
                .enumerate()
            {
                put32(c, DEFAULT_RENDER_STATE + 4 * i as u32, w);
            }
            c.g[A0][0] = ptr_hi(module, high_bits(&mut r, seed));
        });
    }

    // --- GameModule_SaveState. --------------------------------------------------------------
    // Straight line (2 serialize calls, 4 stream writes, 15 state SaveState calls): every seed
    // reaches all 21 calls; whole 64-bit stream is forwarded to both serializes and all states,
    // the four words are written in order 0x214, 0x218, 0x210, 0x21c, and virtual slot deltas
    // vary (including negative).

    pair_void!(
        old_save_state,
        new_save_state,
        ssx3_ee::s06::f_00231348__generated,
        a_game_module_save_state
    );

    #[test]
    fn game_module_save_state_boundary() {
        fakes::boundary(old_save_state, new_save_state, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SAVE_STATE);
            let self_ = FIX + 0x1000;
            let stream = FIX + 0x2000;
            let mem_a = FIX + 0x2200;
            let mem_b = FIX + 0x2300;
            let vt_a = FIX + 0x2400;
            let vt_b = FIX + 0x2500;
            let stream_vt = FIX + 0x2600;
            fill(c, &mut r, self_, 0x240 / 4);
            fill(c, &mut r, stream, 0x40 / 4);
            fill(c, &mut r, mem_a, 0x20 / 4);
            fill(c, &mut r, mem_b, 0x20 / 4);
            fill(c, &mut r, vt_a, 0x70 / 4);
            fill(c, &mut r, vt_b, 0x70 / 4);
            fill(c, &mut r, stream_vt, 0x20 / 4);
            put32(c, self_ + MODULE_FLAGS_70, mem_a);
            put32(c, self_ + MODULE_SNOW_74, mem_b);
            put32(c, mem_a + 0xc, vt_a);
            put32(c, mem_b + 0xc, vt_b);
            put32(c, stream, stream_vt);
            let delta = |k: u32| match k % 5 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                _ => i16::MIN,
            };
            let d_a = delta(seed);
            let d_b = delta(seed + 1);
            let d_s = delta(seed + 2);
            put16(c, vt_a + SERIALIZE_SLOT, d_a as u16);
            put32(c, vt_a + SERIALIZE_SLOT + 4, fakes::FAKE);
            put16(c, vt_b + SERIALIZE_SLOT, d_b as u16);
            put32(c, vt_b + SERIALIZE_SLOT + 4, fakes::FAKE + 0x10);
            put16(c, stream_vt + STREAM_WRITE_SLOT, d_s as u16);
            put32(c, stream_vt + STREAM_WRITE_SLOT + 4, fakes::FAKE + 0x20);
            c.g[A0][0] = ptr_hi(self_, high_bits(&mut r, seed));
            c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
        });
    }
}
