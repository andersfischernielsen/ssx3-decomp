//! `gameload_6` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-gameload-6`): the fullscreen splash draw, race reset, quit-to-load-screen,
//! replay playback start, saved-state read, pause-restart check and the two empty app-module
//! leaves.
//!
//! The guest objects (`SSXApp` at `gp - 0x848`, the graphics manager at `gp - 0x854` with its
//! render-state top at `+0xe84` and its v-table at `+0x10d8`, the script engine at `gp - 0x84c`,
//! the bucket manager at `gp + 0x2898`, the comm/voip globals, the replay pause stack at
//! `0x0053_66e8` and the saved-state object at `self`) stay in guest RAM at their real layouts,
//! reached through the named offsets below because register-level code still reads them. Calls
//! into code that is still register-level stay `gcall` / `gvcall` / `call_full` by address:
//! whole 64-bit lanes are forwarded (the incoming `self` of `GameModule_QuitToLoadScreen` to
//! `GameModule_RequestState`, the `StrHash` result to `UIStateMgr_FindState`, the `EA_MemAllocNamed`
//! and constructor results to the next call, the `SSXAudioSystem_GetInstance` result to its
//! reset, and the `stream` argument of `GameModule_LoadState` to its virtual and state loads).
//!
//! Floats: none in the typed bodies (the splash quad's `1.0f` and `0x80` words are written as raw
//! bit patterns into the one-call stack scratch buffer, as the old body built them).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! splash buffer's untouched padding word, stale argument registers for callees that ignore
//! them, the old bodies' volatile FPU/scratch register leftovers, and the per-iteration event
//! checks in `cLoadScreen_drawSplash`'s fixed four-vertex loops (native code charges no cycles;
//! there is no resumable loop state to deliver). `GameModule_LoadState` keeps its dispatcher
//! shape through the generated entry wrapper: resume PCs other than `0x0023_14d0` still run the
//! generated body; the typed adapter is the entry body. Kernel services: none. No function is
//! held out of `TYPED`.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PLAYBACK_MAN_RESET: u32 = 0x0026_ca90;
const WSCRIPT_MAN_RESTART: u32 = 0x0030_9030;
const PROCESS_LIST_MERGE_PENDING: u32 = 0x0035_4c98;
const PROCESS_LIST_DELETE_PRIORITY: u32 = 0x0035_5118;
const AVALANCHE_DESTROY_ALL: u32 = 0x002d_9b40;
const GAME_VIEW_MAN_RESET_CAMERAS: u32 = 0x0022_e7c8;
const WORLD_RESET_SECTIONS: u32 = 0x003a_6800;
const REPLAY_RESET: u32 = 0x0026_f228;
const SCRIPT_ENGINE_STOP_LISTS: u32 = 0x0027_89e0;
const GAME_CAMERA_RESET_ALL: u32 = 0x0015_db58;
const CROWD_MAN2D_CLEAR: u32 = 0x0022_9498;
const CROWD_MAN3D_RESET: u32 = 0x0034_3bc0;
const MULTI_PARTICLE_MAN_CLEAR: u32 = 0x0035_7b38;
const STR_HASH: u32 = 0x0031_7670;
const UI_STATE_MGR_FIND_STATE: u32 = 0x0039_f9d8;
const WSCRIPT_MAN_SHUTDOWN: u32 = 0x0030_9f18;
const WSCRIPT_MAN_SPAWN_MISSIONS: u32 = 0x0030_8c60;
const SSX_AUDIO_SYSTEM_GET_INSTANCE: u32 = 0x0028_b180;
const SSX_AUDIO_SYSTEM_ON_RESET_RACE: u32 = 0x0028_7108;

const REPLAY_FINISH: u32 = 0x0027_06f0;
const GAME_MODULE_REQUEST_STATE: u32 = 0x0023_1250;
const GAME_COMM_QUIT_RACE: u32 = 0x0025_8ae0;
const C_VOIP_MAN_STOP: u32 = 0x0026_6df8;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const PRE_GAME_LOAD_SCREEN_CTOR: u32 = 0x0023_2720;
const PRE_FE_LOAD_SCREEN_CTOR: u32 = 0x0023_2738;
const APP_SET_NEXT_STATE: u32 = 0x0031_6ef8;

const REPLAY_BEGIN_PLAYBACK: u32 = 0x0026_f8a0;
const MENU_SYS_SET_ACTIVE: u32 = 0x002c_c0b8;

const SCRIPT_ENGINE_IS_ACTIVE_LIST_SKIPPABLE: u32 = 0x0027_8da0;

const GAME_STATE_PRERACE_LOAD: u32 = 0x0023_4a30;
const GAME_STATE_PRERACE_MENU: u32 = 0x0023_6d80;
const GAME_STATE_COUNTDOWN: u32 = 0x0023_4e00;
const GAME_STATE_RACE: u32 = 0x0023_4ed8;
const GAME_STATE_FINISH: u32 = 0x0023_4120;
const GAME_STATE_QUIT: u32 = 0x0023_3bb0;
const GAME_STATE_RESULTS: u32 = 0x0023_6ee8;
const GAME_STATE_IDLE: u32 = 0x0023_3bf0;
const GAME_STATE_RESET_AI: u32 = 0x0023_6b90;
const GAME_STATE_RESET: u32 = 0x0023_5a18;
const GAME_STATE_EVENT_SWITCH_LOAD: u32 = 0x0023_6b18;
const GAME_STATE_FINISH_CINEMATIC: u32 = 0x0023_6fc8;
const GAME_STATE_RESTART_RACE: u32 = 0x0023_5fd0;
const GAME_STATE_EVENT_SELECT: u32 = 0x0023_67c8;
const GAME_STATE_WARP_TO_EVENT: u32 = 0x0023_61e8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp`-relative globals and the replay pause stack.
const GP_GFX: u32 = 0x854;
const GP_APP: u32 = 0x848;
const GP_SCRIPT_ENGINE: u32 = 0x84c;
const GP_GAME_COMM: u32 = 0x204;
const GP_VOIP_MAN: u32 = 0x304;
const GP_BUCKET_MAN: u32 = 0x2898;
const GP_WSCRIPT_MAN_PTR: u32 = 0xce8;
const GP_PAUSE_STACK_COUNT: u32 = 0x69c;
const GP_PAUSE_FLAGS: u32 = 0x6a0;

const PAUSE_STACK: u32 = 0x0053_66e8;
const PAUSE_FLAGS_SOURCE: u32 = 0x0044_2910;
const HASH_STRING_004A2AB0: u32 = 0x004a_2ab0;
const NEW_RACE_ALLOC_ARENA: u32 = 0x0047_b770;
const FE_ALLOC_ARENA: u32 = 0x0047_b788;
const PAUSE_FLAG: u32 = 8;

/// Graphics manager: current render-state top and v-table.
const GFX_CUR_STATE: u32 = 0xe84;
const GFX_VTABLE: u32 = 0x10d8;
const GFX_DRAW_SLOT: u32 = 71;
const STATE_TEXID: u32 = 0x10;

/// `cGame` fields touched by the reset, replay and saved-state functions.
#[cfg(all(test, feature = "ee-reference"))]
const GAME_AI: u32 = 0x0c;
#[cfg(all(test, feature = "ee-reference"))]
const GAME_UI: u32 = 0x48;

/// AI object v-table at `+0xcc`, slot 5 (offset `0x28`) = partial reset.
const AI_VTABLE: u32 = 0xcc;
const AI_PARTIAL_RESET_SLOT: u32 = 5;

/// Found HUD/state object v-table pointer at `+0x8`, slot 24 (offset `0xc0`) = event 7.
const FOUND_VTABLE: u32 = 0x08;
const FOUND_STATE_EVENT_SLOT: u32 = 24;

/// Saved-state (`GameModule_LoadState`) fields.
#[cfg(all(test, feature = "ee-reference"))]
const STATE_LOAD_A: u32 = 0x70;
#[cfg(all(test, feature = "ee-reference"))]
const STATE_LOAD_B: u32 = 0x74;
const STATE_CUR_ID: u32 = 0x214;
const STATE_PREV_ID: u32 = 0x218;
const STATE_COUNTDOWN_ID: u32 = 0x210;
const STATE_NEXT_ARG: u32 = 0x21c;
const STATE_LOAD_VTABLE: u32 = 0x0c;
const STATE_LOAD_SLOT: u32 = 13;
const STREAM_VTABLE: u32 = 0x00;
const STREAM_READ_SLOT: u32 = 2;
const STREAM_READ_SIZE: u32 = 4;

/// The sixteen state objects embedded from `self + 0xb0`, in state-id order 1..16.
const STATE_PTR_OFFSETS: [u32; 16] = [
    0xb0, 0xd0, 0xe0, 0xf0, 0x100, 0x118, 0x128, 0x138, 0x148, 0x158, 0x178, 0x18c, 0x19c, 0x1b8,
    0x1dc, 0x1ec,
];

/// The fifteen per-state load calls after the stream reads, in old call order.
const STATE_LOAD_CALLS: [(u32, u32); 15] = [
    (GAME_STATE_PRERACE_LOAD, 0xb0),
    (GAME_STATE_PRERACE_MENU, 0xd0),
    (GAME_STATE_COUNTDOWN, 0xe0),
    (GAME_STATE_RACE, 0xf0),
    (GAME_STATE_FINISH, 0x100),
    (GAME_STATE_QUIT, 0x118),
    (GAME_STATE_RESULTS, 0x128),
    (GAME_STATE_IDLE, 0x138),
    (GAME_STATE_RESET_AI, 0x148),
    (GAME_STATE_RESET, 0x158),
    (GAME_STATE_EVENT_SWITCH_LOAD, 0x178),
    (GAME_STATE_FINISH_CINEMATIC, 0x18c),
    (GAME_STATE_RESTART_RACE, 0x19c),
    (GAME_STATE_EVENT_SELECT, 0x1b8),
    (GAME_STATE_WARP_TO_EVENT, 0x1dc),
];

/// `cLoadScreen_drawSplash`'s old `0xe0`-byte stack frame: four `0x30`-byte vertices at
/// `frame+0`, then the 16-byte temporary quad at `frame+0xc0`; the saved `ra` was at `+0xd0`.
const SPLASH_FRAME_SIZE: u32 = 0xe0;
const SPLASH_VTX_STRIDE: u32 = 0x30;
const SPLASH_VTX_COUNT: u32 = 4;
const SPLASH_TEMP: u32 = 0xc0;
const VTX_S: u32 = 0x00;
const VTX_T: u32 = 0x04;
const VTX_Q: u32 = 0x08;
const VTX_COL: u32 = 0x10;
const VTX_POS: u32 = 0x20;
const F_ONE: u32 = 0x3f80_0000;
const VTX_COL_WORD: u32 = 0x80;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, at: u32) -> u32 {
    c.lw(at) as u32
}

#[inline]
fn wr32(c: &mut Cpu, at: u32, v: u32) {
    c.sw(at, v as u64);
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

/// `gcall` with the whole 64-bit `v0` kept (the arguments still go as 32-bit words).
fn gcall_full(c: &mut Cpu, target: u32, args: &[u32]) -> R<u64> {
    gcall(c, target, args)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` returns normally
/// and left lowered when it unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Virtual call through `obj`'s v-table at `+vtoff`, slot `slot`, with the `this` pointer in
/// `a0` and a whole 64-bit `a1` (the other lanes zero).
fn vcall_full_a1(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32, a1: u64) -> R<u64> {
    let vt = rd32(c, obj.wrapping_add(vtoff));
    let at = vt.wrapping_add(slot.wrapping_mul(8));
    let delta = c.lh(at) as u32;
    let f = rd32(c, at.wrapping_add(4));
    call_full(c, f, [sx(obj.wrapping_add(delta)), a1, 0, 0, 0, 0, 0, 0])
}

// --- cLoadScreen_drawSplash (0x00231b50). ------------------------------------------------------

/// `void cLoadScreen::drawSplash(unsigned short fb)` (0x00231b50): build the four-vertex
/// fullscreen quad (s/t, colour `0x80` words, `1.0f` q, positions in `+0x20`), store `fb` into the
/// current render state's texture-id halfword at `+0x10`, and draw slot 71 with `(this, 4, vtx,
/// 0)`.
pub fn load_screen_draw_splash(c: &mut Cpu, fb: u16) -> R<()> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, SPLASH_FRAME_SIZE, |c, frame| {
        const POSITIONS: [[u32; 4]; 4] = [
            [0, 0, 0, F_ONE],
            [F_ONE, 0, 0, F_ONE],
            [0, F_ONE, 0, F_ONE],
            [F_ONE, F_ONE, 0, F_ONE],
        ];
        const ST: [[u32; 2]; 4] = [[0, 0], [F_ONE, 0], [0, F_ONE], [F_ONE, F_ONE]];
        for i in 0..SPLASH_VTX_COUNT {
            let v = frame.wrapping_add(i * SPLASH_VTX_STRIDE);
            wr32(c, v.wrapping_add(VTX_S), ST[i as usize][0]);
            wr32(c, v.wrapping_add(VTX_T), ST[i as usize][1]);
            wr32(c, v.wrapping_add(VTX_Q), F_ONE);
            for j in 0..4u32 {
                wr32(c, v.wrapping_add(VTX_COL + 4 * j), VTX_COL_WORD);
            }
            for (j, w) in POSITIONS[i as usize].into_iter().enumerate() {
                wr32(c, v.wrapping_add(VTX_POS + 4 * j as u32), w);
            }
        }
        let tmp = frame.wrapping_add(SPLASH_TEMP);
        for (j, w) in [F_ONE, F_ONE, 0, F_ONE].into_iter().enumerate() {
            wr32(c, tmp.wrapping_add(4 * j as u32), w);
        }

        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let state = rd32(c, gfx.wrapping_add(GFX_CUR_STATE));
        c.sh(state.wrapping_add(STATE_TEXID), fb as u64);

        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        gvcall(c, gfx, GFX_VTABLE, GFX_DRAW_SLOT, &[4, frame, 0])?;
        Ok(())
    })
}

// --- GameModule_ResetRace (0x00230180). --------------------------------------------------------

/// `void GameModule_ResetRace(cGame* self)` (0x00230180): reset the race for a restart
/// (playback, buckets, AI partial reset, avalanche, views, world, replay, scripts, camera,
/// crowds, particles, HUD/state event 7 when found, script missions, then the audio singleton's
/// reset).
pub fn game_module_reset_race(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let bm = gp.wrapping_add(GP_BUCKET_MAN);

    let arg = c.read_object::<GameModule, _>(this, |g| g.playback_man);
    gcall(c, PLAYBACK_MAN_RESET, [arg])?;
    let arg = c.read_object::<GameModule, _>(this, |g| g.wscript_man);
    gcall(c, WSCRIPT_MAN_RESTART, [arg])?;
    gcall(c, PROCESS_LIST_MERGE_PENDING, [bm, 1])?;
    gcall(c, PROCESS_LIST_DELETE_PRIORITY, [bm, 1])?;
    gcall(c, PROCESS_LIST_DELETE_PRIORITY, [bm, 8])?;

    let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
    gvcall(c, ai, AI_VTABLE, AI_PARTIAL_RESET_SLOT, &[3])?;

    gcall(c, AVALANCHE_DESTROY_ALL, [])?;
    let arg = c.read_object::<GameModule, _>(this, |g| g.view_man);
    gcall(c, GAME_VIEW_MAN_RESET_CAMERAS, [arg])?;
    let arg = c.read_object::<GameModule, _>(this, |g| g.world);
    gcall(c, WORLD_RESET_SECTIONS, [arg])?;
    let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
    gcall(c, REPLAY_RESET, [replay])?;
    let script_engine = rd32(c, gp.wrapping_sub(GP_SCRIPT_ENGINE));
    gcall(c, SCRIPT_ENGINE_STOP_LISTS, [script_engine])?;
    gcall(c, GAME_CAMERA_RESET_ALL, [])?;
    let arg = c.read_object::<GameModule, _>(this, |g| g.crowd_man_2d);
    gcall(c, CROWD_MAN2D_CLEAR, [arg])?;
    let arg = c.read_object::<GameModule, _>(this, |g| g.crowd_man_3d);
    gcall(c, CROWD_MAN3D_RESET, [arg])?;
    let arg = c.read_object::<GameModule, _>(this, |g| g.multi_particle_man);
    gcall(c, MULTI_PARTICLE_MAN_CLEAR, [arg])?;

    let list = c
        .read_object::<GameModule, _>(this, |g| g.ui_engine)
        .wrapping_add(0x18);
    let hash = gcall_full(c, STR_HASH, &[HASH_STRING_004A2AB0])?;
    let found = call_full(
        c,
        UI_STATE_MGR_FIND_STATE,
        [sx(list), hash, 0, 0, 0, 0, 0, 0],
    )?;
    if found != 0 {
        gvcall(
            c,
            found as u32,
            FOUND_VTABLE,
            FOUND_STATE_EVENT_SLOT,
            &[7, 0],
        )?;
    }

    let wscript = rd32(c, gp.wrapping_add(GP_WSCRIPT_MAN_PTR));
    gcall(c, WSCRIPT_MAN_SHUTDOWN, [wscript])?;
    let wscript = c.read_object::<GameModule, _>(this, |g| g.wscript_man);
    gcall(c, WSCRIPT_MAN_SPAWN_MISSIONS, [wscript])?;
    let audio = gcall_full(c, SSX_AUDIO_SYSTEM_GET_INSTANCE, &[])?;
    call_full(
        c,
        SSX_AUDIO_SYSTEM_ON_RESET_RACE,
        [audio, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- GameModule_QuitToLoadScreen (0x00230488). -------------------------------------------------

/// `void GameModule_QuitToLoadScreen(cGame* self, int toFrontEnd)` (0x00230488): stop auto
/// replay, request state 6, quit the comm race and voip when present, then allocate and
/// construct the pre-game or pre-FE load screen and make it the next state.
pub fn game_module_quit_to_load_screen(c: &mut Cpu, this_full: u64, to_front_end: bool) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let this = this_full as u32;
    let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
    gcall(c, REPLAY_FINISH, [replay])?;
    call_full(
        c,
        GAME_MODULE_REQUEST_STATE,
        [this_full, 6, 0, 0, 0, 0, 0, 0],
    )?;

    let comm = rd32(c, gp.wrapping_sub(GP_GAME_COMM));
    if comm != 0 {
        gcall(c, GAME_COMM_QUIT_RACE, [comm])?;
    }
    let voip = rd32(c, gp.wrapping_add(GP_VOIP_MAN));
    if voip != 0 {
        gcall(c, C_VOIP_MAN_STOP, [voip])?;
    }

    let (arena, ctor) = if to_front_end {
        (NEW_RACE_ALLOC_ARENA, PRE_GAME_LOAD_SCREEN_CTOR)
    } else {
        (FE_ALLOC_ARENA, PRE_FE_LOAD_SCREEN_CTOR)
    };
    let alloc = call_full(c, EA_MEM_ALLOC_NAMED, [8, sx(arena), 0x100, 0, 0, 0, 0, 0])?;
    let module = call_full(c, ctor, [alloc, 0, 0, 0, 0, 0, 0, 0])?;
    let app = rd32(c, gp.wrapping_sub(GP_APP));
    call_full(c, APP_SET_NEXT_STATE, [sx(app), module, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameModule_BeginReplayPlayback (0x00230558). ---------------------------------------------

/// `void GameModule_BeginReplayPlayback(cGame* self)` (0x00230558): push pause state 8 on the
/// pause stack (index at `gp - 0x69c`), copy the pause flags word from `0x0044_2910`, begin the
/// replay playback and activate the menu system.
pub fn game_module_begin_replay_playback(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let count = rd32(c, gp.wrapping_sub(GP_PAUSE_STACK_COUNT)).wrapping_add(1);
    let slot = PAUSE_STACK.wrapping_add(count.wrapping_mul(4));
    let flags = rd32(c, PAUSE_FLAGS_SOURCE);
    wr32(c, slot, PAUSE_FLAG);
    wr32(c, gp.wrapping_sub(GP_PAUSE_FLAGS), flags);
    wr32(c, gp.wrapping_sub(GP_PAUSE_STACK_COUNT), count);

    let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
    gcall(c, REPLAY_BEGIN_PLAYBACK, [replay, 0, 0, 0])?;
    let menu = c.read_object::<GameModule, _>(this, |g| g.menu_sys);
    gcall(c, MENU_SYS_SET_ACTIVE, [menu, 0])?;
    Ok(())
}

// --- GameModule_CanRestartFromPause (0x00231ab8). ---------------------------------------------

/// `bool GameModule_CanRestartFromPause(cGame* self)` (0x00231ab8): false while the pending
/// state is 5, 14, 1 or 10; otherwise the script engine's pause-list answer combined with the
/// same test on the current state.
pub fn game_module_can_restart_from_pause(c: &mut Cpu, this: u32) -> R<bool> {
    let pending = c.read_object::<GameModule, _>(this, |g| g.pending_state_id) as u32;
    if matches!(pending, 5 | 14 | 1 | 10) {
        return Ok(false);
    }
    let gp = c.g[GP][0] as u32;
    let script_engine = rd32(c, gp.wrapping_sub(GP_SCRIPT_ENGINE));
    let answer = gcall_full(c, SCRIPT_ENGINE_IS_ACTIVE_LIST_SKIPPABLE, &[script_engine])?;
    if answer == 0 {
        return Ok(false);
    }
    let cur = c.read_object::<GameModule, _>(this, |g| g.current_state_id) as u32;
    Ok(!matches!(cur, 5 | 14 | 1 | 10))
}

// --- GameModule_LoadState (0x002314d0). --------------------------------------------------------

/// `void GameModule_LoadState(cGame* self, cGameStream* stream)` (0x002314d0): load the two
/// state-loader objects, read the current/previous/next state words from the stream, call the
/// fifteen per-state loaders, then resolve the current and previous state pointers from the
/// current/previous ids (clearing an id that is out of range).
pub fn game_module_load_state(c: &mut Cpu, this: u32, stream_full: u64) -> R<()> {
    let stream = stream_full as u32;

    let load_a = c.read_object::<GameModule, _>(this, |g| g.flag_manager);
    vcall_full_a1(c, load_a, STATE_LOAD_VTABLE, STATE_LOAD_SLOT, stream_full)?;
    let load_b = c.read_object::<GameModule, _>(this, |g| g.snow_fall);
    vcall_full_a1(c, load_b, STATE_LOAD_VTABLE, STATE_LOAD_SLOT, stream_full)?;

    // The stream reads the four state words straight into the block.
    c.release_object(this);
    gvcall(
        c,
        stream,
        STREAM_VTABLE,
        STREAM_READ_SLOT,
        &[this.wrapping_add(STATE_CUR_ID), STREAM_READ_SIZE],
    )?;
    gvcall(
        c,
        stream,
        STREAM_VTABLE,
        STREAM_READ_SLOT,
        &[this.wrapping_add(STATE_PREV_ID), STREAM_READ_SIZE],
    )?;
    gvcall(
        c,
        stream,
        STREAM_VTABLE,
        STREAM_READ_SLOT,
        &[this.wrapping_add(STATE_COUNTDOWN_ID), STREAM_READ_SIZE],
    )?;
    gvcall(
        c,
        stream,
        STREAM_VTABLE,
        STREAM_READ_SLOT,
        &[this.wrapping_add(STATE_NEXT_ARG), STREAM_READ_SIZE],
    )?;

    for (target, off) in STATE_LOAD_CALLS.into_iter() {
        call_full(
            c,
            target,
            [sx(this.wrapping_add(off)), stream_full, 0, 0, 0, 0, 0, 0],
        )?;
    }

    let cur_id = c.read_object::<GameModule, _>(this, |g| g.current_state_id) as u32;
    match cur_id {
        0 => c.object::<GameModule>(this).current_state = 0,
        id @ 1..=16 => {
            let off = STATE_PTR_OFFSETS[(id - 1) as usize];
            c.object::<GameModule>(this).current_state = this.wrapping_add(off);
        }
        _ => {
            c.object::<GameModule>(this).current_state = 0;
            c.object::<GameModule>(this).current_state_id = 0;
        }
    }

    let prev_id = c.read_object::<GameModule, _>(this, |g| g.prev_state_id) as u32;
    match prev_id {
        0 => c.object::<GameModule>(this).prev_state = 0,
        id @ 1..=16 => {
            let off = STATE_PTR_OFFSETS[(id - 1) as usize];
            c.object::<GameModule>(this).prev_state = this.wrapping_add(off);
        }
        _ => {
            c.object::<GameModule>(this).prev_state_id = 0;
            c.object::<GameModule>(this).prev_state = 0;
        }
    }
    Ok(())
}

// --- AppModule_Unload / AppModule_Enter (0x001dc930 / 0x001dc938). ----------------------------

/// `void AppModule_Unload(void)` (0x001dc930): empty body.
pub fn app_module_unload() {}

/// `void AppModule_Enter(void)` (0x001dc938): empty body.
pub fn app_module_enter() {}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_load_screen_draw_splash(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = load_screen_draw_splash(c, arg(c, 1) as u16);
    done_void(c, ra, r);
}

fn a_game_module_reset_race(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_reset_race(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_game_module_quit_to_load_screen(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_quit_to_load_screen(c, arg64(c, 0), arg64(c, 1) != 0);
    done_void(c, ra, r);
}

fn a_game_module_begin_replay_playback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_begin_replay_playback(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_game_module_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_load_state(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_game_module_can_restart_from_pause(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = game_module_can_restart_from_pause(c, arg(c, 0)) {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_app_module_unload(c: &mut Cpu) {
    app_module_unload();
    ret(c);
}

fn a_app_module_enter(c: &mut Cpu) {
    app_module_enter();
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_1b50,
        a_load_screen_draw_splash,
        "cLoadScreen_drawSplash",
    ),
    (
        0x0023_0180,
        a_game_module_reset_race,
        "GameModule_ResetRace",
    ),
    (
        0x0023_0488,
        a_game_module_quit_to_load_screen,
        "GameModule_QuitToLoadScreen",
    ),
    (
        0x0023_0558,
        a_game_module_begin_replay_playback,
        "GameModule_BeginReplayPlayback",
    ),
    (
        0x0023_14d0,
        a_game_module_load_state,
        "GameModule_LoadState",
    ),
    (
        0x0023_1ab8,
        a_game_module_can_restart_from_pause,
        "GameModule_CanRestartFromPause",
    ),
    (0x001d_c930, a_app_module_unload, "AppModule_Unload"),
    (0x001d_c938, a_app_module_enter, "AppModule_Enter"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::funcs::{FnEntry, register_functions};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `gameload_6`).
    const GATE: u32 = DATA + 0x34d0;
    const MAGIC: u32 = 0x5e24_001e;

    // This module's private fixture range: DATA + 0xe4_0000 .. DATA + 0xe8_0000.
    const FIX: u32 = DATA + 0x0e4_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x0100;
    const JOURNAL: u32 = FIX + 0x0400;
    const SELF: u32 = FIX + 0x4000;
    const GFX: u32 = FIX + 0x5000;
    const STATE: u32 = FIX + 0x7000;
    const GFX_VT: u32 = FIX + 0x8000;
    const AI_OBJ: u32 = FIX + 0x9000;
    const AI_VT: u32 = FIX + 0x9100;
    const FOUND_OBJ: u32 = FIX + 0xa000;
    const FOUND_VT: u32 = FIX + 0xa100;
    const LOAD_A: u32 = FIX + 0xb000;
    const LOAD_B: u32 = FIX + 0xb100;
    const LOAD_VT_A: u32 = FIX + 0xb200;
    const LOAD_VT_B: u32 = FIX + 0xb300;
    const STREAM: u32 = FIX + 0xc000;
    const STREAM_VT: u32 = FIX + 0xc100;
    const APP: u32 = FIX + 0xd000;
    const APP2: u32 = FIX + 0xd100;
    const ALLOC_OBJ: u32 = FIX + 0xe000;
    const CTOR_OBJ: u32 = FIX + 0xe100;
    const SCRIPT_ENGINE: u32 = FIX + 0xf000;
    const COMM_OBJ: u32 = FIX + 0xf100;
    const VOIP_OBJ: u32 = FIX + 0xf200;
    const LIST_BASE: u32 = SELF + 0x800;

    /// Control words in `CFG`.
    const CFG_FIND_RET: u32 = 0x00;
    const CFG_HASH_RET: u32 = 0x08;
    const CFG_AUDIO_RET: u32 = 0x10;
    const CFG_ALLOC_RET: u32 = 0x18;
    const CFG_CTOR_RET: u32 = 0x20;
    const CFG_QUERY_RET: u32 = 0x28;
    const CFG_CTOR_APP_NEW: u32 = 0x30;
    const CFG_READ_SEQ: u32 = 0x34;

    const ENTRY_DRAW_SPLASH: u32 = 0x0023_1b50;
    const ENTRY_RESET_RACE: u32 = 0x0023_0180;
    const ENTRY_QUIT: u32 = 0x0023_0488;
    const ENTRY_BEGIN_REPLAY: u32 = 0x0023_0558;
    const ENTRY_LOAD_STATE: u32 = 0x0023_14d0;
    const ENTRY_CAN_RESTART: u32 = 0x0023_1ab8;

    /// Synthetic virtual targets for the saved-state loaders and stream reads (placed in the
    /// child-only custom table below; addresses below the first translated function).
    const VLOAD_A: u32 = fakes::FAKE + 0x100;
    const VLOAD_B: u32 = fakes::FAKE + 0x104;
    const VREAD: u32 = fakes::FAKE + 0x108;

    const SLOT_VLOAD_A: u32 = 46;
    const SLOT_VLOAD_B: u32 = 47;
    const SLOT_VREAD: u32 = 48;

    /// The saved-state dispatch tables in `.rodata` (read at their real addresses by the old
    /// body; 17 words each, 0..16; the gaps and following data are left untouched).
    const CUR_STATE_TABLE: u32 = 0x0047_b830;
    const PREV_STATE_TABLE: u32 = 0x0047_b880;
    const CUR_STATE_HANDLERS: [u32; 17] = [
        0x0023_1668,
        0x0023_1670,
        0x0023_167c,
        0x0023_1688,
        0x0023_1694,
        0x0023_16a0,
        0x0023_16ac,
        0x0023_16b8,
        0x0023_16c4,
        0x0023_16d0,
        0x0023_16dc,
        0x0023_16e8,
        0x0023_16f4,
        0x0023_1700,
        0x0023_170c,
        0x0023_1718,
        0x0023_1724,
    ];
    const PREV_STATE_HANDLERS: [u32; 17] = [
        0x0023_1824,
        0x0023_1760,
        0x0023_176c,
        0x0023_1778,
        0x0023_1784,
        0x0023_1790,
        0x0023_179c,
        0x0023_17a8,
        0x0023_17b4,
        0x0023_17c0,
        0x0023_17cc,
        0x0023_17d8,
        0x0023_17e4,
        0x0023_17f0,
        0x0023_17fc,
        0x0023_1808,
        0x0023_1814,
    ];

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

    fn delta_for(seed: u32, salt: u32, r: &mut Rng) -> i16 {
        match seed.wrapping_add(salt) % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    /// Write the selected full 64-bit argument lanes of one callee into its journal record in
    /// fixture RAM (so the RAM diff checks lanes the seven-word call log cannot distinguish).
    fn journal(c: &mut Cpu, slot: u32, lanes: &[u64]) {
        let at = JOURNAL + slot * 0x20;
        for (i, v) in lanes.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
    }

    macro_rules! gated_zero {
        ($name:ident, $gen:path, $slot:expr, [$($reg:ident),* $(,)?]) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let lanes: &[u64] = &[$(c.g[$reg][0]),*];
                journal(c, $slot, lanes);
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    macro_rules! gated_ret64 {
        ($name:ident, $gen:path, $slot:expr, [$($reg:ident),* $(,)?], $off:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let lanes: &[u64] = &[$(c.g[$reg][0]),*];
                journal(c, $slot, lanes);
                c.g[V0][0] = c.bus.read64(CFG + $off);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    // --- Gated fake callees (ResetRace). ------------------------------------------------------

    gated_zero!(
        fake_playback_man_reset,
        ssx3_ee::s07::f_0026ca90__generated,
        0,
        [A0]
    );
    gated_zero!(
        fake_wscript_man_restart,
        ssx3_ee::s10::f_00309030__generated,
        1,
        [A0]
    );
    gated_zero!(
        fake_process_list_merge_pending,
        ssx3_ee::s11::f_00354c98__generated,
        2,
        [A0, A1]
    );
    gated_zero!(
        fake_process_list_delete_priority,
        ssx3_ee::s11::f_00355118__generated,
        3,
        [A0, A1]
    );
    gated_zero!(
        fake_avalanche_destroy_all,
        ssx3_ee::s09::f_002d9b40__generated,
        4,
        []
    );
    gated_zero!(
        fake_game_view_man_reset_cameras,
        ssx3_ee::s05::f_0022e7c8__generated,
        5,
        [A0]
    );
    gated_zero!(
        fake_world_reset_sections,
        ssx3_ee::s13::f_003a6800__generated,
        6,
        [A0]
    );
    gated_zero!(
        fake_replay_reset,
        ssx3_ee::s07::f_0026f228__generated,
        7,
        [A0]
    );
    gated_zero!(
        fake_script_engine_stop_lists,
        ssx3_ee::s07::f_002789e0__generated,
        8,
        [A0]
    );
    gated_zero!(
        fake_game_camera_reset_all,
        ssx3_ee::s01::f_0015db58__generated,
        9,
        []
    );
    gated_zero!(
        fake_crowd_man2d_clear,
        ssx3_ee::s05::f_00229498__generated,
        10,
        [A0]
    );
    gated_zero!(
        fake_crowd_man3d_reset,
        ssx3_ee::s11::f_00343bc0__generated,
        11,
        [A0]
    );
    gated_zero!(
        fake_multi_particle_man_clear,
        ssx3_ee::s11::f_00357b38__generated,
        12,
        [A0]
    );
    gated_ret64!(
        fake_str_hash,
        ssx3_ee::s10::f_00317670__generated,
        13,
        [A0],
        CFG_HASH_RET
    );
    gated_ret64!(
        fake_ui_state_mgr_find_state,
        ssx3_ee::s13::f_0039f9d8__generated,
        14,
        [A0, A1],
        CFG_FIND_RET
    );
    gated_zero!(
        fake_wscript_man_shutdown,
        ssx3_ee::s10::f_00309f18__generated,
        15,
        [A0]
    );
    gated_zero!(
        fake_wscript_man_spawn_missions,
        ssx3_ee::s10::f_00308c60__generated,
        16,
        [A0]
    );
    gated_ret64!(
        fake_ssx_audio_get_instance,
        ssx3_ee::s07::f_0028b180__generated,
        17,
        [],
        CFG_AUDIO_RET
    );
    gated_zero!(
        fake_ssx_audio_on_reset_race,
        ssx3_ee::s07::f_00287108__generated,
        18,
        [A0]
    );

    // --- Gated fake callees (QuitToLoadScreen). -----------------------------------------------

    gated_zero!(
        fake_replay_finish,
        ssx3_ee::s07::f_002706f0__generated,
        20,
        [A0]
    );
    gated_zero!(
        fake_game_module_request_state,
        ssx3_ee::s06::f_00231250__generated,
        21,
        [A0, A1, A2, A3]
    );
    gated_zero!(
        fake_game_comm_quit_race,
        ssx3_ee::s06::f_00258ae0__generated,
        22,
        [A0]
    );
    gated_zero!(
        fake_c_voip_man_stop,
        ssx3_ee::s07::f_00266df8__generated,
        23,
        [A0]
    );
    gated_ret64!(
        fake_ea_mem_alloc_named,
        ssx3_ee::s10::f_00317d70__generated,
        24,
        [A0, A1, A2, A3],
        CFG_ALLOC_RET
    );
    gated_zero!(
        fake_app_set_next_state,
        ssx3_ee::s10::f_00316ef8__generated,
        27,
        [A0, A1]
    );

    fn fake_pre_game_load_screen_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pre_game_load_screen_ctor),
                ssx3_ee::s06::f_00232720__generated,
            );
        }
        let a0 = c.g[A0][0];
        journal(c, 25, &[a0]);
        let next_app = c.bus.read32(CFG + CFG_CTOR_APP_NEW);
        if next_app != 0 {
            c.bus.write32(GAME_GP.wrapping_sub(GP_APP), next_app);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_pre_fe_load_screen_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pre_fe_load_screen_ctor),
                ssx3_ee::s06::f_00232738__generated,
            );
        }
        let a0 = c.g[A0][0];
        journal(c, 26, &[a0]);
        let next_app = c.bus.read32(CFG + CFG_CTOR_APP_NEW);
        if next_app != 0 {
            c.bus.write32(GAME_GP.wrapping_sub(GP_APP), next_app);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees (BeginReplayPlayback / CanRestartFromPause). ---------------------

    gated_zero!(
        fake_replay_begin_playback,
        ssx3_ee::s07::f_0026f8a0__generated,
        28,
        [A0, A1, A2, A3]
    );
    gated_zero!(
        fake_menu_sys_set_active,
        ssx3_ee::s09::f_002cc0b8__generated,
        29,
        [A0, A1]
    );
    gated_ret64!(
        fake_script_engine_is_active_list_skippable,
        ssx3_ee::s07::f_00278da0__generated,
        30,
        [A0],
        CFG_QUERY_RET
    );

    // --- Gated fake callees (LoadState state loaders). ---------------------------------------

    gated_zero!(
        fake_game_state_prerace_load,
        ssx3_ee::s06::f_00234a30__generated,
        31,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_prerace_menu,
        ssx3_ee::s06::f_00236d80__generated,
        32,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_countdown,
        ssx3_ee::s06::f_00234e00__generated,
        33,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_race,
        ssx3_ee::s06::f_00234ed8__generated,
        34,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_finish,
        ssx3_ee::s06::f_00234120__generated,
        35,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_quit,
        ssx3_ee::s06::f_00233bb0__generated,
        36,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_results,
        ssx3_ee::s06::f_00236ee8__generated,
        37,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_idle,
        ssx3_ee::s06::f_00233bf0__generated,
        38,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_reset_ai,
        ssx3_ee::s06::f_00236b90__generated,
        39,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_reset,
        ssx3_ee::s06::f_00235a18__generated,
        40,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_event_switch_load,
        ssx3_ee::s06::f_00236b18__generated,
        41,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_finish_cinematic,
        ssx3_ee::s06::f_00236fc8__generated,
        42,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_restart_race,
        ssx3_ee::s06::f_00235fd0__generated,
        43,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_event_select,
        ssx3_ee::s06::f_002367c8__generated,
        44,
        [A0, A1]
    );
    gated_zero!(
        fake_game_state_warp_to_event,
        ssx3_ee::s06::f_002361e8__generated,
        45,
        [A0, A1]
    );

    // --- Saved-state virtual stubs (child-only custom function table). -----------------------

    fn vload_stub(c: &mut Cpu, target: u32, slot: u32) {
        ssx3_ee_rt::prof::enter(c, target);
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        journal(c, slot, &[a0, a1]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn vload_a_stub(c: &mut Cpu) {
        vload_stub(c, VLOAD_A, SLOT_VLOAD_A);
    }

    fn vload_b_stub(c: &mut Cpu) {
        vload_stub(c, VLOAD_B, SLOT_VLOAD_B);
    }

    fn vread_stub(c: &mut Cpu) {
        ssx3_ee_rt::prof::enter(c, VREAD);
        let n = c.bus.read32(CFG + CFG_READ_SEQ);
        c.bus.write32(CFG + CFG_READ_SEQ, n.wrapping_add(1));
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        journal(c, SLOT_VREAD + n.min(7), &[a0, a1, a2]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    static LOAD_TABLE: [FnEntry; 18] = [
        FnEntry {
            start: VLOAD_A,
            end: VLOAD_A + 4,
            f: vload_a_stub,
        },
        FnEntry {
            start: VLOAD_B,
            end: VLOAD_B + 4,
            f: vload_b_stub,
        },
        FnEntry {
            start: VREAD,
            end: VREAD + 4,
            f: vread_stub,
        },
        FnEntry {
            start: 0x0023_3bb0,
            end: 0x0023_3bb4,
            f: ssx3_ee::s06::f_00233bb0,
        },
        FnEntry {
            start: 0x0023_3bf0,
            end: 0x0023_3bf4,
            f: ssx3_ee::s06::f_00233bf0,
        },
        FnEntry {
            start: 0x0023_4120,
            end: 0x0023_4124,
            f: ssx3_ee::s06::f_00234120,
        },
        FnEntry {
            start: 0x0023_4a30,
            end: 0x0023_4a34,
            f: ssx3_ee::s06::f_00234a30,
        },
        FnEntry {
            start: 0x0023_4e00,
            end: 0x0023_4e04,
            f: ssx3_ee::s06::f_00234e00,
        },
        FnEntry {
            start: 0x0023_4ed8,
            end: 0x0023_4edc,
            f: ssx3_ee::s06::f_00234ed8,
        },
        FnEntry {
            start: 0x0023_5a18,
            end: 0x0023_5a1c,
            f: ssx3_ee::s06::f_00235a18,
        },
        FnEntry {
            start: 0x0023_5fd0,
            end: 0x0023_5fd4,
            f: ssx3_ee::s06::f_00235fd0,
        },
        FnEntry {
            start: 0x0023_61e8,
            end: 0x0023_61ec,
            f: ssx3_ee::s06::f_002361e8,
        },
        FnEntry {
            start: 0x0023_67c8,
            end: 0x0023_67cc,
            f: ssx3_ee::s06::f_002367c8,
        },
        FnEntry {
            start: 0x0023_6b18,
            end: 0x0023_6b1c,
            f: ssx3_ee::s06::f_00236b18,
        },
        FnEntry {
            start: 0x0023_6b90,
            end: 0x0023_6b94,
            f: ssx3_ee::s06::f_00236b90,
        },
        FnEntry {
            start: 0x0023_6d80,
            end: 0x0023_6d84,
            f: ssx3_ee::s06::f_00236d80,
        },
        FnEntry {
            start: 0x0023_6ee8,
            end: 0x0023_6eec,
            f: ssx3_ee::s06::f_00236ee8,
        },
        FnEntry {
            start: 0x0023_6fc8,
            end: 0x0023_6fcc,
            f: ssx3_ee::s06::f_00236fc8,
        },
    ];

    macro_rules! hook_fake {
        ($fake:ident, $ov:path) => {
            hook(addr_of_mut!($ov), $fake, prev_cell($fake));
        };
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook_fake!(fake_playback_man_reset, ssx3_ee::s07::OVERRIDE_0026CA90);
            hook_fake!(fake_wscript_man_restart, ssx3_ee::s10::OVERRIDE_00309030);
            hook_fake!(
                fake_process_list_merge_pending,
                ssx3_ee::s11::OVERRIDE_00354C98
            );
            hook_fake!(
                fake_process_list_delete_priority,
                ssx3_ee::s11::OVERRIDE_00355118
            );
            hook_fake!(fake_avalanche_destroy_all, ssx3_ee::s09::OVERRIDE_002D9B40);
            hook_fake!(
                fake_game_view_man_reset_cameras,
                ssx3_ee::s05::OVERRIDE_0022E7C8
            );
            hook_fake!(fake_world_reset_sections, ssx3_ee::s13::OVERRIDE_003A6800);
            hook_fake!(fake_replay_reset, ssx3_ee::s07::OVERRIDE_0026F228);
            hook_fake!(
                fake_script_engine_stop_lists,
                ssx3_ee::s07::OVERRIDE_002789E0
            );
            hook_fake!(fake_game_camera_reset_all, ssx3_ee::s01::OVERRIDE_0015DB58);
            hook_fake!(fake_crowd_man2d_clear, ssx3_ee::s05::OVERRIDE_00229498);
            hook_fake!(fake_crowd_man3d_reset, ssx3_ee::s11::OVERRIDE_00343BC0);
            hook_fake!(
                fake_multi_particle_man_clear,
                ssx3_ee::s11::OVERRIDE_00357B38
            );
            hook_fake!(fake_str_hash, ssx3_ee::s10::OVERRIDE_00317670);
            hook_fake!(
                fake_ui_state_mgr_find_state,
                ssx3_ee::s13::OVERRIDE_0039F9D8
            );
            hook_fake!(fake_wscript_man_shutdown, ssx3_ee::s10::OVERRIDE_00309F18);
            hook_fake!(
                fake_wscript_man_spawn_missions,
                ssx3_ee::s10::OVERRIDE_00308C60
            );
            hook_fake!(fake_ssx_audio_get_instance, ssx3_ee::s07::OVERRIDE_0028B180);
            hook_fake!(
                fake_ssx_audio_on_reset_race,
                ssx3_ee::s07::OVERRIDE_00287108
            );

            hook_fake!(fake_replay_finish, ssx3_ee::s07::OVERRIDE_002706F0);
            hook_fake!(
                fake_game_module_request_state,
                ssx3_ee::s06::OVERRIDE_00231250
            );
            hook_fake!(fake_game_comm_quit_race, ssx3_ee::s06::OVERRIDE_00258AE0);
            hook_fake!(fake_c_voip_man_stop, ssx3_ee::s07::OVERRIDE_00266DF8);
            hook_fake!(fake_ea_mem_alloc_named, ssx3_ee::s10::OVERRIDE_00317D70);
            hook_fake!(
                fake_pre_game_load_screen_ctor,
                ssx3_ee::s06::OVERRIDE_00232720
            );
            hook_fake!(
                fake_pre_fe_load_screen_ctor,
                ssx3_ee::s06::OVERRIDE_00232738
            );
            hook_fake!(fake_app_set_next_state, ssx3_ee::s10::OVERRIDE_00316EF8);

            hook_fake!(fake_replay_begin_playback, ssx3_ee::s07::OVERRIDE_0026F8A0);
            hook_fake!(fake_menu_sys_set_active, ssx3_ee::s09::OVERRIDE_002CC0B8);
            hook_fake!(
                fake_script_engine_is_active_list_skippable,
                ssx3_ee::s07::OVERRIDE_00278DA0
            );

            hook_fake!(
                fake_game_state_prerace_load,
                ssx3_ee::s06::OVERRIDE_00234A30
            );
            hook_fake!(
                fake_game_state_prerace_menu,
                ssx3_ee::s06::OVERRIDE_00236D80
            );
            hook_fake!(fake_game_state_countdown, ssx3_ee::s06::OVERRIDE_00234E00);
            hook_fake!(fake_game_state_race, ssx3_ee::s06::OVERRIDE_00234ED8);
            hook_fake!(fake_game_state_finish, ssx3_ee::s06::OVERRIDE_00234120);
            hook_fake!(fake_game_state_quit, ssx3_ee::s06::OVERRIDE_00233BB0);
            hook_fake!(fake_game_state_results, ssx3_ee::s06::OVERRIDE_00236EE8);
            hook_fake!(fake_game_state_idle, ssx3_ee::s06::OVERRIDE_00233BF0);
            hook_fake!(fake_game_state_reset_ai, ssx3_ee::s06::OVERRIDE_00236B90);
            hook_fake!(fake_game_state_reset, ssx3_ee::s06::OVERRIDE_00235A18);
            hook_fake!(
                fake_game_state_event_switch_load,
                ssx3_ee::s06::OVERRIDE_00236B18
            );
            hook_fake!(
                fake_game_state_finish_cinematic,
                ssx3_ee::s06::OVERRIDE_00236FC8
            );
            hook_fake!(
                fake_game_state_restart_race,
                ssx3_ee::s06::OVERRIDE_00235FD0
            );
            hook_fake!(
                fake_game_state_event_select,
                ssx3_ee::s06::OVERRIDE_002367C8
            );
            hook_fake!(
                fake_game_state_warp_to_event,
                ssx3_ee::s06::OVERRIDE_002361E8
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..(0x80u32 * 0x20 / 4) {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        arm(c);
        r
    }

    fn setup_draw_splash(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_DRAW_SPLASH);
        fill(c, &mut r, STATE, 0x20 / 4);
        let fb = (r.next_u32() & 0xffff) as u64;
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | (r.next_u32() as u64 & !0xffffu64) | fb;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        c.bus.write32(GAME_GP.wrapping_sub(GP_GFX), GFX);
        c.bus.write32(GFX.wrapping_add(GFX_CUR_STATE), STATE);
        c.bus.write32(GFX.wrapping_add(GFX_VTABLE), GFX_VT);
        let delta = delta_for(seed, 0, &mut r);
        c.bus.write16(GFX_VT.wrapping_add(0x238), delta as u16);
        c.bus.write32(GFX_VT.wrapping_add(0x23c), fakes::FAKE);
    }

    fn setup_reset_race(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_RESET_RACE);
        fill(c, &mut r, SELF, 0x1000 / 4);
        c.bus.write32(SELF.wrapping_add(GAME_AI), AI_OBJ);
        c.bus.write32(SELF.wrapping_add(GAME_UI), LIST_BASE);
        c.bus.write32(AI_OBJ.wrapping_add(AI_VTABLE), AI_VT);
        let ai_delta = delta_for(seed, 0, &mut r);
        c.bus.write16(AI_VT.wrapping_add(0x28), ai_delta as u16);
        c.bus.write32(AI_VT.wrapping_add(0x2c), fakes::FAKE);
        c.bus
            .write32(FOUND_OBJ.wrapping_add(FOUND_VTABLE), FOUND_VT);
        let found_delta = delta_for(seed, 1, &mut r);
        c.bus
            .write16(FOUND_VT.wrapping_add(0xc0), found_delta as u16);
        c.bus
            .write32(FOUND_VT.wrapping_add(0xc4), fakes::FAKE + 0x10);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), SCRIPT_ENGINE);
        c.bus
            .write32(GAME_GP.wrapping_add(GP_WSCRIPT_MAN_PTR), r.next_u32());
        c.bus.write64(CFG + CFG_HASH_RET, full64(&mut r));
        let found = if (seed / 2) % 2 == 0 {
            0
        } else {
            FOUND_OBJ as u64
        };
        c.bus.write64(CFG + CFG_FIND_RET, found);
        c.bus.write64(CFG + CFG_AUDIO_RET, full64(&mut r));
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    fn setup_quit_to_load_screen(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_QUIT);
        fill(c, &mut r, SELF, 0x1000 / 4);
        let comm = if seed & 1 != 0 { COMM_OBJ } else { 0 };
        let voip = if seed & 2 != 0 { VOIP_OBJ } else { 0 };
        let front = match (seed / 4) % 3 {
            0 => 0u64,
            1 => 1,
            _ => 0x0000_0001_0000_0000,
        };
        c.bus.write32(GAME_GP.wrapping_sub(GP_GAME_COMM), comm);
        c.bus.write32(GAME_GP.wrapping_add(GP_VOIP_MAN), voip);
        c.bus.write32(GAME_GP.wrapping_sub(GP_APP), APP);
        c.bus.write64(
            CFG + CFG_ALLOC_RET,
            (full64(&mut r) & 0xffff_0000_0000_0000) | ALLOC_OBJ as u64,
        );
        c.bus.write64(
            CFG + CFG_CTOR_RET,
            (full64(&mut r) & 0xffff_0000_0000_0000) | CTOR_OBJ as u64,
        );
        let next_app = if seed & 0x20 != 0 { APP2 } else { 0 };
        c.bus.write32(CFG + CFG_CTOR_APP_NEW, next_app);
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = front;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    fn setup_begin_replay(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_BEGIN_REPLAY);
        fill(c, &mut r, SELF, 0x1000 / 4);
        let counts = [0u32, 1, 2, 3, 0xffff_ffff];
        let count = counts[(seed as usize) % counts.len()];
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_PAUSE_STACK_COUNT), count);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_PAUSE_FLAGS), r.next_u32());
        c.bus.write32(PAUSE_FLAGS_SOURCE, r.next_u32());
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    fn setup_can_restart(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_CAN_RESTART);
        fill(c, &mut r, SELF, 0x1000 / 4);
        let states = [0u32, 5, 14, 1, 10, 2, 7, 16, 0xffff_ffff, 0x8000_0000];
        let pending = states[(seed as usize) % states.len()];
        let cur = states[((seed as usize) / 5 + (seed as usize)) % states.len()];
        c.bus
            .write32(SELF.wrapping_add(STATE_COUNTDOWN_ID), pending);
        c.bus.write32(SELF.wrapping_add(STATE_CUR_ID), cur);
        let qs = [
            0u64,
            1,
            0xffff_ffff,
            0x0000_0001_0000_0000,
            0xdead_beef_0000_0000,
        ];
        c.bus
            .write64(CFG + CFG_QUERY_RET, qs[((seed as usize) / 10) % qs.len()]);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), SCRIPT_ENGINE);
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    fn setup_load_state(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_LOAD_STATE as u64, 0);
        register_functions(&LOAD_TABLE);
        c.pc = ENTRY_LOAD_STATE;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..(0x80u32 * 0x20 / 4) {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        arm(c);
        for (i, word) in CUR_STATE_HANDLERS.into_iter().enumerate() {
            c.bus.write32(CUR_STATE_TABLE + 4 * i as u32, word);
        }
        for (i, word) in PREV_STATE_HANDLERS.into_iter().enumerate() {
            c.bus.write32(PREV_STATE_TABLE + 4 * i as u32, word);
        }

        fill(c, &mut r, SELF, 0x240 / 4);
        c.bus.write32(SELF.wrapping_add(STATE_LOAD_A), LOAD_A);
        c.bus.write32(SELF.wrapping_add(STATE_LOAD_B), LOAD_B);
        c.bus
            .write32(LOAD_A.wrapping_add(STATE_LOAD_VTABLE), LOAD_VT_A);
        c.bus
            .write32(LOAD_B.wrapping_add(STATE_LOAD_VTABLE), LOAD_VT_B);
        let da = delta_for(seed, 0, &mut r);
        let db = delta_for(seed, 1, &mut r);
        c.bus.write16(LOAD_VT_A.wrapping_add(0x68), da as u16);
        c.bus.write32(LOAD_VT_A.wrapping_add(0x6c), VLOAD_A);
        c.bus.write16(LOAD_VT_B.wrapping_add(0x68), db as u16);
        c.bus.write32(LOAD_VT_B.wrapping_add(0x6c), VLOAD_B);
        c.bus.write32(STREAM.wrapping_add(STREAM_VTABLE), STREAM_VT);
        let dr = delta_for(seed, 2, &mut r);
        c.bus.write16(STREAM_VT.wrapping_add(0x10), dr as u16);
        c.bus.write32(STREAM_VT.wrapping_add(0x14), VREAD);

        let cases = [
            0u32,
            1,
            2,
            3,
            4,
            5,
            6,
            7,
            8,
            9,
            10,
            11,
            12,
            13,
            14,
            15,
            16,
            17,
            0xffff_ffff,
            0x8000_0000,
        ];
        let cur = cases[(seed as usize) % cases.len()];
        let prev = cases[((seed as usize).wrapping_mul(7) + (seed as usize) / 20) % cases.len()];
        c.bus.write32(SELF.wrapping_add(STATE_CUR_ID), cur);
        c.bus.write32(SELF.wrapping_add(STATE_PREV_ID), prev);

        let stream_full = high_bits(&mut r, seed) | STREAM as u64;
        c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
        c.g[A1][0] = stream_full;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    fn setup_leaf(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.g[RA][0] = full64(&mut r) | 1;
    }

    macro_rules! pair_bool {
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

    pair_bool!(
        old_can_restart,
        new_can_restart,
        ssx3_ee::s06::f_00231ab8__generated,
        a_game_module_can_restart_from_pause
    );

    /// `cLoadScreen_drawSplash`: fixed four-vertex build, the texture-id halfword store into
    /// `gfx->curState+0x10`, and the slot-71 draw call with `a1 = 4`, the scratch frame pointer
    /// in `a2` and `a3 = 0`; deltas 0, +-4, 0x7ffc, i16::MIN and random aligned; low-16-bit
    /// `fb` with scrambled other bits in the incoming `a1`; scrambled `a2`/`a3`. No conditional
    /// branch in the old body is unreached (only its event checks and fixed loop counters).
    #[test]
    fn c_load_screen_draw_splash_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_00231b50__generated,
            a_load_screen_draw_splash,
            24,
            &|c, seed| setup_draw_splash(c, seed),
        );
    }

    /// `GameModule_ResetRace`: all calls in old order, with the HUD/state lookup result zero
    /// (no virtual event call) and nonzero (slot-24 virtual call with `a1 = 7`, `a2 = 0`, signed
    /// delta); the AI partial-reset slot-5 virtual call with signed delta; `ProcessList_DeletePriority`
    /// called with 1 then 8; the whole 64-bit `StrHash` result forwarded to `UIStateMgr_FindState`
    /// and the whole `SSXAudioSystem_GetInstance` result forwarded to `OnResetRace`; high-bit
    /// scrambled incoming registers.
    #[test]
    fn game_module_reset_race_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_00230180__generated,
            a_game_module_reset_race,
            32,
            &|c, seed| setup_reset_race(c, seed),
        );
    }

    /// `GameModule_QuitToLoadScreen`: comm present/absent, voip present/absent, toFrontEnd zero
    /// / low-word one / high-word-only nonzero; allocator and constructor results with
    /// noncanonical high words forwarded whole, the pre-game vs pre-FE arena/constructor pair,
    /// and the constructor changing `gp - 0x848` so the app pointer is read after the call.
    #[test]
    fn game_module_quit_to_load_screen_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_00230488__generated,
            a_game_module_quit_to_load_screen,
            64,
            &|c, seed| setup_quit_to_load_screen(c, seed),
        );
    }

    /// `GameModule_BeginReplayPlayback`: pause-stack index 0, 1, 2, 3 and `0xffff_ffff` (the
    /// increment wraps to 0), flags copied from `0x0044_2910`, and both calls with their
    /// arguments.
    #[test]
    fn game_module_begin_replay_playback_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_00230558__generated,
            a_game_module_begin_replay_playback,
            20,
            &|c, seed| setup_begin_replay(c, seed),
        );
    }

    /// `GameModule_CanRestartFromPause`: pending state 0 (query), 5/14/1/10 (early false, no
    /// query), 2/7/16/negative/0x8000_0000 (query); query answer zero, 1, 0xffff_ffff,
    /// high-word-only nonzero and random high nonzero; current state over all the same values
    /// (excluded and allowed), return value stored in RESULT and compared.
    #[test]
    fn game_module_can_restart_from_pause_boundary() {
        fakes::boundary(old_can_restart, new_can_restart, 120, &|c, seed| {
            setup_can_restart(c, seed)
        });
    }

    /// `GameModule_LoadState` (child process, because the saved-state virtual stubs need a
    /// custom function table): current state id 0..16 and defaults 17 / `0xffff_ffff` /
    /// `0x8000_0000`, previous state id 0..16 and the same defaults, every 15 state-loader call
    /// in old order with the whole 64-bit stream argument, both virtual loader calls and all
    /// four stream reads in `+0x214`, `+0x218`, `+0x210`, `+0x21c` order, with noncanonical high
    /// words in the forwarded stream pointer and signed v-table deltas.
    ///
    /// Not reached: resume PCs other than `0x0023_14d0` (the generated entry wrapper sends them
    /// to the generated body; native code charges no cycles so no event unwinds).
    #[test]
    fn game_module_load_state_boundary() {
        const CHILD_ENV: &str = "SSX3_MAIN_GAMELOAD_6_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary(
                ssx3_ee::s06::f_002314d0__generated,
                a_game_module_load_state,
                80,
                &|c, seed| setup_load_state(c, seed),
            );
            return;
        }
        let name = format!(
            "{}::game_module_load_state_boundary",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    /// `AppModule_Unload` (0x001dc930): no calls and no writes; the adapter returns to the full
    /// incoming `ra` low word.
    #[test]
    fn app_module_unload_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s04::f_001dc930__generated,
            a_app_module_unload,
            8,
            &|c, seed| setup_leaf(c, seed, 0x001d_c930),
            fakes::kernel_map,
            &[],
        );
        for seed in 0..4 {
            let mut a = crate::difftest::fresh();
            let mut b = crate::difftest::fresh();
            setup_leaf(&mut a, seed, 0x001d_c930);
            setup_leaf(&mut b, seed, 0x001d_c930);
            ssx3_ee::s04::f_001dc930__generated(&mut a);
            a_app_module_unload(&mut b);
            assert_eq!(a.pc, b.pc, "seed {seed}");
            assert_eq!(a.g, b.g, "seed {seed}");
        }
    }

    /// `AppModule_Enter` (0x001dc938): no calls and no writes; the adapter returns to the full
    /// incoming `ra` low word.
    #[test]
    fn app_module_enter_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s04::f_001dc938__generated,
            a_app_module_enter,
            8,
            &|c, seed| setup_leaf(c, seed, 0x001d_c938),
            fakes::kernel_map,
            &[],
        );
        for seed in 0..4 {
            let mut a = crate::difftest::fresh();
            let mut b = crate::difftest::fresh();
            setup_leaf(&mut a, seed, 0x001d_c938);
            setup_leaf(&mut b, seed, 0x001d_c938);
            ssx3_ee::s04::f_001dc938__generated(&mut a);
            a_app_module_enter(&mut b);
            assert_eq!(a.pc, b.pc, "seed {seed}");
            assert_eq!(a.g, b.g, "seed {seed}");
        }
    }
}
