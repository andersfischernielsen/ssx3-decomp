//! `gameload_2` (main): the game module's state machine, frame update, app-module
//! fade wrapper and try-exit (`GameModule_ProcessStateChange`, `AppModule_TryExit`,
//! `GameModule_Update`, `AppModule_Update`).
//!
//! The module, its state objects, the state stack and the GP globals stay in guest RAM at
//! their original layouts, reached through the named offsets below. Calls into code that is
//! still register-level (including same-shard functions) go through `gcall`/`gvcall` by
//! address, forwarding whole 64-bit lanes where the generated bodies forward the incoming
//! `GameModule*` whole; the virtual state, UI, rider and audio methods use the gcc 2.9x table
//! slots.
//!
//! `AppModule_TryExit` compares two FPU single values with the PS2 total order ([`FpuF32::le`]);
//! the state machine and update are integer/pointer code. The view manager is typed
//! (`ssx3_game_base::view_man`); the view and rider loops are plain loops (no event back edges).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! FPU register/condition-code leftovers of `AppModule_TryExit` and of the sky-fog compare
//! (`f0` is still read where the old compare reads it), the jump-table `jump_out` on an
//! out-of-range table word (halted with a diagnostic instead of resuming at an arbitrary pc),
//! and stale argument lanes for callees that do not read them. Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::replay::replay_state;
use ssx3_game_base::section_cache::set_reader_throttled;
use ssx3_game_base::view_man::{view_camera, view_count};
use ssx3_game_base::world::world_cache;
use ssx3_game_base::wscript_state::{MissionMenuQueue, WScriptMan, read_menu_queue};

type R<T> = Result<T, Unwound>;

// --- Guest memory helpers. --------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `gp + off`.
#[inline]
fn gp_off(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The fixtures' guest offsets of the typed `GameModule` fields.
#[cfg(test)]
#[allow(dead_code)]
mod layout {
    pub const GM_HALTED: u32 = 0x8;
    pub const GM_RIDERS: u32 = 0xc;
    pub const GM_WORLD_REF: u32 = 0x10;
    pub const GM_RACE: u32 = 0x28;
    pub const GM_WSCRIPT: u32 = 0x30;
    pub const GM_PLAYBACK: u32 = 0x34;
    pub const GM_CROWD_2D: u32 = 0x38;
    pub const GM_CROWD_3D: u32 = 0x3c;
    pub const GM_PARTICLES: u32 = 0x40;
    pub const GM_UI: u32 = 0x48;
    pub const GM_WORLD_SOUND: u32 = 0x4c;
    pub const GM_SECTION_MAN: u32 = 0x78;
    pub const GM_INPUT_SYNC: u32 = 0x7c;
    pub const GM_VIEW_MAN: u32 = 0x84;
    pub const GM_LOAD_INDICATOR: u32 = 0x94;
    pub const GM_WAS_HELD: u32 = 0x9c;
    pub const GM_PREFETCH: u32 = 0xa0;
    pub const GM_MENU: u32 = 0xa4;
    pub const GM_FRAME: u32 = 0xac;
    pub const GM_MODE: u32 = 0x214;
    pub const GM_PAUSE_ARG: u32 = 0x228;
    pub const PS_LOADER: u32 = 0x84;
    pub const PS_PREV: u32 = 0x1fc;
    pub const PS_CUR: u32 = 0x200;
    pub const PS_PENDING: u32 = 0x204;
    pub const PS_PENDING_ID: u32 = 0x208;
    pub const PS_ENTERED_ID: u32 = 0x20c;
    pub const PS_NEXT_ID: u32 = 0x210;
    pub const PS_CUR_ID: u32 = 0x214;
    pub const PS_PREV_ID: u32 = 0x218;
    pub const PS_NEXT_ARG: u32 = 0x21c;
    pub const PS_HOLD: u32 = 0x224;
}

// --- GameModule fields and GP globals. ---------------------------------------------------------

// `GameModule_ProcessStateChange` state-machine fields.

/// The state objects for ids 1..16, relative to the `GameModule`.
const PS_STATES: [u32; 16] = [
    0xb0, 0xd0, 0xe0, 0xf0, 0x100, 0x118, 0x128, 0x138, 0x148, 0x158, 0x178, 0x18c, 0x19c, 0x1b8,
    0x1dc, 0x1ec,
];

/// State vtable slots (byte offsets of `{ i16 delta; i16; u32 fn }` in the table at +0xc).
const VT_ENTER: u32 = 0x10;
const VT_UPDATE: u32 = 0x18;
const VT_START: u32 = 0x28;
const VT_TICK: u32 = 0x30;
const VT_EXIT: u32 = 0x38;

/// The two `switch` jump tables (pending id, next id) and their case labels.
const PENDING_TABLE: u32 = 0x0047_b7b0;
const NEXT_TABLE: u32 = 0x0047_b7f0;
const PENDING_CASE0: u32 = 0x0023_0ffc;
const NEXT_CASE0: u32 = 0x0023_1124;

/// The GP-relative globals the frame update reads.
const GP_FOG: i32 = 0x2a74;
const GP_SKY_FOG_MIN: i32 = -0x51bc;
const GP_GAME_COMM: i32 = -0x204;
const GP_SCRIPT_ENGINE: i32 = -0x84c;
const GP_WORLD: i32 = -0x848;
const GP_AUDIO_HOST: i32 = -0x854;
const GP_PAD_QUEUE: i32 = -0x850;
const GP_NET_CONN: i32 = -0x238;
const GP_STATE_DEPTH: i32 = -0x69c;
const GP_STATE_FLAGS: i32 = -0x6a0;
const GP_PENDING_OVERLAY: i32 = -0x1024;
const GP_PROCESS_LIST: i32 = 0x2898;
const GP_WSCRIPT: i32 = 0xce8;

/// The state stack (`D_005366E8`) and per-state flag words (`D_004428F0`).
const STATE_STACK: u32 = 0x0053_66e8;
const STATE_FLAGS_2: u32 = 0x0044_28f8;
const STATE_FLAGS_3: u32 = 0x0044_28fc;
const STATE_FLAGS_12: u32 = 0x0044_2920;

/// The UI state name hashed for the mission event (`D_0047B798`).
const MISSION_STATE_NAME: u32 = 0x0047_b798;

// --- 1. GameModule_ProcessStateChange (0x230f40). ---------------------------------------------

/// `state->vt[slot](state, ...)` (state vtable at `+0xc`).
fn state_call(c: &mut Cpu, state: u32, slot: u32, extra: &[u32]) -> R<()> {
    gvcall(c, state, 0xc, slot / 8, extra)?;
    Ok(())
}

/// `void GameModule_ProcessStateChange(GameModule* m)` (0x230f40): the game's state machine
/// step: tick the current state (not while state 3 waits for no switch while a next state is
/// requested), enter a pending state and keep updating it, then on a requested switch exit the
/// current state, remember it as previous, select the next (ids 1..16), drop the pending state
/// if it is the one now current, refresh the split screen and start the new state with the
/// request's argument. Unless held (the global run flag at 0x534b30 clear with `hold` set, or
/// flag 0x20 at `gp-0x6a0`).
pub fn game_module_process_state_change(c: &mut Cpu, m: u32) -> R<()> {
    let world = rd32(c, gp_off(c, GP_WORLD));
    let _iface_arg = rd32(c, world.wrapping_add(0x78));
    ssx3_game_be::library::call_be_library_get_interface(c, 7)?;

    let running = rd32(c, 0x0053_4b30) != 0;
    if !running && c.read_object::<GameModule, _>(m, |g| g.controller_unplugged) as u32 != 0 {
        return Ok(());
    }
    if rd32(c, gp_off(c, GP_STATE_FLAGS)) & 0x20 != 0 {
        return Ok(());
    }

    // Tick the current state.
    let cur = c.read_object::<GameModule, _>(m, |g| g.current_state);
    if cur != 0 {
        let cur_id = c.read_object::<GameModule, _>(m, |g| g.current_state_id) as u32;
        let skip_tick =
            cur_id == 3 && c.read_object::<GameModule, _>(m, |g| g.pending_state_id) as u32 != 0;
        if !skip_tick {
            state_call(c, cur, VT_TICK, &[])?;
        }
    }

    // Enter the pending state.
    let pending_id = c.read_object::<GameModule, _>(m, |g| g.pending_preload_state_id) as u32;
    if pending_id != 0 {
        let idx = pending_id.wrapping_sub(1);
        if (idx as i32) >= 0 && (idx as i32) < 16 {
            let target = rd32(c, PENDING_TABLE.wrapping_add(idx.wrapping_shl(2)));
            let d = target.wrapping_sub(PENDING_CASE0);
            if !d.is_multiple_of(8) || d / 8 >= 16 {
                (c.hooks.fatal)(
                    c,
                    target,
                    "GameModule_ProcessStateChange: pending jump target outside its table",
                );
                return Ok(());
            }
            let k = (d / 8) as usize;
            c.object::<GameModule>(m).preloading_state = m.wrapping_add(PS_STATES[k]);
        }
        let id = c.read_object::<GameModule, _>(m, |g| g.pending_preload_state_id) as u32;
        c.object::<GameModule>(m).pending_preload_state_id = 0;
        c.object::<GameModule>(m).preload_state_id = id as i32;
        let pending = c.read_object::<GameModule, _>(m, |g| g.preloading_state);
        state_call(c, pending, VT_ENTER, &[])?;
    }

    // Update the pending state.
    let pending = c.read_object::<GameModule, _>(m, |g| g.preloading_state);
    if pending != 0 {
        state_call(c, pending, VT_UPDATE, &[])?;
    }

    let next_id = c.read_object::<GameModule, _>(m, |g| g.pending_state_id) as u32;
    if next_id == 0 {
        return Ok(());
    }

    // Switch: exit the current state, remember it, select the next one.
    let cur = c.read_object::<GameModule, _>(m, |g| g.current_state);
    let next_arg = c.read_object::<GameModule, _>(m, |g| g.pending_state_startup) as u32;
    if cur != 0 {
        state_call(c, cur, VT_EXIT, &[])?;
    }
    let cur_id = c.read_object::<GameModule, _>(m, |g| g.current_state_id) as u32;
    let prev = c.read_object::<GameModule, _>(m, |g| g.current_state);
    let idx = next_id.wrapping_sub(1);
    let in_range = (idx as i32) >= 0 && (idx as i32) < 16;
    c.object::<GameModule>(m).prev_state_id = cur_id as i32;
    c.object::<GameModule>(m).prev_state = prev;
    if in_range {
        let target = rd32(c, NEXT_TABLE.wrapping_add(idx.wrapping_shl(2)));
        let d = target.wrapping_sub(NEXT_CASE0);
        if !d.is_multiple_of(0xc) || d / 0xc >= 16 {
            (c.hooks.fatal)(
                c,
                target,
                "GameModule_ProcessStateChange: next jump target outside its table",
            );
            return Ok(());
        }
        let k = (d / 0xc) as usize;
        c.object::<GameModule>(m).current_state = m.wrapping_add(PS_STATES[k]);
        c.object::<GameModule>(m).current_state_id = k as i32 + 1;
    }

    let entered_id = c.read_object::<GameModule, _>(m, |g| g.preload_state_id) as u32;
    let cur_id = c.read_object::<GameModule, _>(m, |g| g.current_state_id) as u32;
    c.object::<GameModule>(m).pending_state_id = 0;
    let differ = entered_id != cur_id;
    c.object::<GameModule>(m).pending_state_startup = 0;
    if !differ {
        c.object::<GameModule>(m).preload_state_id = 0;
        c.object::<GameModule>(m).preloading_state = 0;
    }
    let cur = c.read_object::<GameModule, _>(m, |g| g.current_state);
    if cur == 0 {
        return Ok(());
    }
    let loader = c.read_object::<GameModule, _>(m, |g| g.view_man);
    crate::gamerender::call_game_view_man_update_split_screen(c, loader)?;
    let cur = c.read_object::<GameModule, _>(m, |g| g.current_state);
    state_call(c, cur, VT_START, &[next_arg])?;
    Ok(())
}

// --- 2. AppModule_TryExit (0x231cf0). ---------------------------------------------------------

/// `bool AppModule_TryExit(AppModule* self)` (0x231cf0): mark the flag at `+8` and report
/// whether the fade value at `+4` has reached the threshold at `gp-0x51b4`.
const APP_FADE: u32 = 0x4;
const APP_EXIT_FLAG: u32 = 0x8;

pub fn app_module_try_exit(c: &mut Cpu, this: u32) -> bool {
    let threshold = FpuF32(rd32(c, gp_off(c, -0x51b4)));
    let current = FpuF32(rd32(c, this.wrapping_add(APP_FADE)));
    let done = threshold.le(current);
    wr32(c, this.wrapping_add(APP_EXIT_FLAG), 1);
    done
}

// --- 3. GameModule_Update (0x2306b8). ---------------------------------------------------------

#[inline]
/// `Ai.riders[i]`; an index past the table is a state the game never reaches.
fn ai_rider_entry(c: &mut Cpu, ai: u32, i: u32) -> u32 {
    match c.read_object::<Ai, _>(ai, |a| a.riders.get(i as usize).copied()) {
        Some(v) => v,
        None => {
            let pc = c.pc;
            c.fatal(pc, "GameModule_Update: AI rider index past its table");
            0
        }
    }
}

fn gmu_process_list(c: &mut Cpu, target: u32, list: u32) -> R<()> {
    let a0 = gp_off(c, GP_PROCESS_LIST);
    gcall(c, target, [a0, list])?;
    Ok(())
}

fn gmu_hold(c: &mut Cpu, m_full: u64) -> R<()> {
    let m = m_full as u32;
    let world_ref = c.read_object::<GameModule, _>(m, |g| g.world);
    let cache = world_cache(c, world_ref);
    set_reader_throttled(c, cache, false);
    let world_ref = c.read_object::<GameModule, _>(m, |g| g.world);
    ssx3_game_world::world_update::call_update_world(c, world_ref)?;
    let view_man = c.read_object::<GameModule, _>(m, |g| g.view_man);
    crate::view_cameras::call_update_cameras(c, view_man)?;
    let section_man = c.read_object::<GameModule, _>(m, |g| g.section_man);
    if rd32(c, section_man.wrapping_add(0x1d0)) == 0 {
        call_full(c, 0x0023_0f40, [m_full, 0, 0, 0, 0, 0, 0, 0])?;
        let section_man = c.read_object::<GameModule, _>(m, |g| g.section_man);
        crate::game_2::call_section_man_update(c, section_man)?;
    }
    let was_held = c.read_object::<GameModule, _>(m, |g| g.stream_paused) as u32 != 0;
    if !was_held {
        let view_man = c.read_object::<GameModule, _>(m, |g| g.view_man);
        let views_ready = crate::view_cameras::call_all_views_ready(c, view_man)? != 0;
        if !views_ready {
            c.object::<GameModule>(m).flush_streamer = 1;
        }
    }
    let prefetch = c.read_object::<GameModule, _>(m, |g| g.flush_streamer) as u32 != 0;
    c.object::<GameModule>(m).stream_paused = 1;
    if prefetch {
        let audio = rd32(c, gp_off(c, GP_AUDIO_HOST));
        let vt = rd32(c, audio.wrapping_add(0x10d8));
        let delta = c.lh(vt.wrapping_add(0x98));
        let method = rd32(c, vt.wrapping_add(0x9c));
        gcall(c, method, [audio.wrapping_add(delta as u32)])?;
        let view_man = c.read_object::<GameModule, _>(m, |g| g.view_man);
        crate::gamerender::call_game_view_man_prefetch_views(c, view_man)?;
        let world_ref = c.read_object::<GameModule, _>(m, |g| g.world);
        let cache = world_cache(c, world_ref);
        ssx3_game_world::worldcache_3::call_c_world_cache_flush_hull_pages_2(c, cache)?;
        c.object::<GameModule>(m).flush_streamer = 0;
    }
    Ok(())
}

fn gmu_resume(c: &mut Cpu, m_full: u64) -> R<()> {
    let m = m_full as u32;
    let world_ref = c.read_object::<GameModule, _>(m, |g| g.world);
    let cache = world_cache(c, world_ref);
    set_reader_throttled(c, cache, true);
    c.object::<GameModule>(m).stream_paused = 0;
    c.object::<GameModule>(m).flush_streamer = 0;
    let world_ref = c.read_object::<GameModule, _>(m, |g| g.world);
    ssx3_game_world::world_update::call_update_world(c, world_ref)?;
    let section_man = c.read_object::<GameModule, _>(m, |g| g.section_man);
    crate::game_2::call_section_man_update(c, section_man)?;
    Ok(())
}

fn gmu_event_overlay(c: &mut Cpu) -> R<()> {
    ssx3_game_fe::menu_ui_support::call_open_screen_adapter(c, 0x1d)?;
    let depth = rd32(c, gp_off(c, GP_STATE_DEPTH)).wrapping_add(1);
    let flags3 = rd32(c, STATE_FLAGS_3);
    wr32(c, gp_off(c, GP_STATE_FLAGS), flags3);
    wr32(c, STATE_STACK.wrapping_add(depth.wrapping_shl(2)), 3);
    wr32(c, gp_off(c, GP_STATE_DEPTH), depth);
    let screen = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    ssx3_game_sound::soundsys_24::call_ssx_audio_system_play_multiplier_sfx(
        c,
        screen,
        4,
        0,
        0x3f80_0000,
    )?;
    Ok(())
}

/// `sizeof(tMissionMenuQueueEntry)`.
const MENU_QUEUE_ENTRY_SIZE: u32 = 0xc;

/// The menu-queue entry `event` that `WScriptMan_EventQueuePeek` answered for the queue at
/// `queue`: `(MissionId, Cmd, Being)`. An entry of the ring is read from the typed queue; any
/// other address (a position outside the ring) from its guest words, as the old body read it.
fn menu_queue_entry(c: &mut Cpu, queue: u32, event: u32) -> (u32, u32, u32) {
    let rel = event.wrapping_sub(queue.wrapping_add(MissionMenuQueue::QUEUE));
    let size = MENU_QUEUE_ENTRY_SIZE;
    if rel.is_multiple_of(size) && rel / size < MissionMenuQueue::ENTRIES as u32 {
        let k = (rel / size) as usize;
        read_menu_queue(c, queue, |q| {
            let e = &q.queue[k];
            (e.mission_id, e.cmd as u32, e.being as u32)
        })
    } else {
        (
            rd32(c, event),
            rd32(c, event.wrapping_add(4)),
            rd32(c, event.wrapping_add(8)),
        )
    }
}

/// Event 9: post the entry's mission command (`MissionId`, `Being`) to the manager, then pop the
/// entry if the mission state screen is up, else open the mission overlay.
fn gmu_mission_event(c: &mut Cpu, m_full: u64, mission_id: u32, being: u32) -> R<()> {
    let m = m_full as u32;
    let wscript = c.read_object::<GameModule, _>(m, |g| g.wscript_man);
    ssx3_game_wscript::wscriptman::call_wscript_man_mission_command(
        c, wscript, mission_id, 5, being,
    )?;
    let ui = c
        .read_object::<GameModule, _>(m, |g| g.ui_engine)
        .wrapping_add(0x18);
    let name = ssx3_game_fe::ui_boundaries::call_str_hash_a(c, MISSION_STATE_NAME)?;
    let found = gcall(c, 0x0039_f9d8, [ui, name])? != 0;
    let wscript_global = rd32(c, gp_off(c, GP_WSCRIPT));
    if found {
        ssx3_game_wscript::event_ring::call_event_queue_pop(
            c,
            wscript_global.wrapping_add(WScriptMan::MENU_QUEUE),
        )?;
    } else {
        ssx3_game_fe::menu_ui_support::call_open_screen_adapter(c, 0x1e)?;
        let depth = rd32(c, gp_off(c, GP_STATE_DEPTH)).wrapping_add(1);
        let flags3 = rd32(c, STATE_FLAGS_3);
        wr32(c, gp_off(c, GP_STATE_DEPTH), depth);
        wr32(c, STATE_STACK.wrapping_add(depth.wrapping_shl(2)), 3);
        wr32(c, gp_off(c, GP_STATE_FLAGS), flags3);
        let ui = c.read_object::<GameModule, _>(m, |g| g.ui_engine);
        ssx3_game_fe::menu_ui_support::call_engine_update_adapter(c, ui)?;
    }
    Ok(())
}

fn gmu_pending_overlay(c: &mut Cpu) -> R<()> {
    ssx3_game_fe::menu_ui_support::call_open_screen_adapter(c, 0x22)?;
    let depth = rd32(c, gp_off(c, GP_STATE_DEPTH)).wrapping_add(1);
    let flags12 = rd32(c, STATE_FLAGS_12);
    wr32(c, gp_off(c, GP_STATE_FLAGS), flags12);
    wr32(c, STATE_STACK.wrapping_add(depth.wrapping_shl(2)), 12);
    wr32(c, gp_off(c, GP_PENDING_OVERLAY), u32::MAX);
    wr32(c, gp_off(c, GP_STATE_DEPTH), depth);
    let screen = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    ssx3_game_sound::soundsys_2::call_stop_rider_loops(c, screen)?;
    Ok(())
}

fn gmu_open_pause(c: &mut Cpu, m_full: u64) -> R<()> {
    let m = m_full as u32;
    let pad = rd32(c, gp_off(c, GP_PAD_QUEUE));
    ssx3_game_input::inputparse::call_stop_all_actuators(c, pad)?;
    ssx3_game_fe::festatesmisc_6::call_game_ui_open_pause_menu_a(c)?;
    let depth = rd32(c, gp_off(c, GP_STATE_DEPTH)).wrapping_add(1);
    let flags2 = rd32(c, STATE_FLAGS_2);
    wr32(c, gp_off(c, GP_STATE_DEPTH), depth);
    wr32(c, STATE_STACK.wrapping_add(depth.wrapping_shl(2)), 2);
    wr32(c, gp_off(c, GP_STATE_FLAGS), flags2);
    let ui = c.read_object::<GameModule, _>(m, |g| g.ui_engine);
    let pause_arg = c.read_object::<GameModule, _>(m, |g| g.pause_owner) as u32 & 0xff;
    let ui_state = rd32(c, ui.wrapping_add(0xc));
    gvcall(c, ui_state, 8, 0x160 / 8, &[pause_arg])?;
    let screen = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    ssx3_game_fe::menu_audio_support::call_pause_game_adapter(c, screen)?;
    let screen = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    ssx3_game_sound::soundsys::call_ssx_audio_system_tick_listener(c, screen)?;
    Ok(())
}

fn gmu_update_state(c: &mut Cpu, m_full: u64) -> R<bool> {
    let m = m_full as u32;
    ssx3_game_fe::festatesmisc_6::call_game_ui_update_a(c)?;
    let __a = c.read_object::<GameModule, _>(m, |g| g.menu_sys);
    let menu = ssx3_game_util::menu_state::call_menu_is_active(c, __a)? != 0;
    let mut pending_overlay = rd32(c, gp_off(c, GP_PENDING_OVERLAY));
    if !menu {
        let wscript = c.read_object::<GameModule, _>(m, |g| g.wscript_man);
        let queue = wscript.wrapping_add(WScriptMan::MENU_QUEUE);
        let (head, tail) = read_menu_queue(c, queue, |q| (q.current, q.next));
        if head == tail {
            pending_overlay = rd32(c, gp_off(c, GP_PENDING_OVERLAY));
        } else {
            let event = ssx3_game_wscript::event_ring::call_event_queue_peek(c, queue)?;
            let (mission_id, kind, being) = menu_queue_entry(c, queue, event);
            if kind == 8 {
                gmu_event_overlay(c)?;
                return Ok(false);
            }
            if kind == 9 {
                gmu_mission_event(c, m_full, mission_id, being)?;
                return Ok(false);
            }
            pending_overlay = rd32(c, gp_off(c, GP_PENDING_OVERLAY));
        }
    }
    if pending_overlay != u32::MAX {
        gmu_pending_overlay(c)?;
        return Ok(false);
    }
    let __a = c.read_object::<GameModule, _>(m, |g| g.menu_sys);
    let menu = ssx3_game_util::menu_state::call_menu_is_active(c, __a)? != 0;
    if menu {
        let __a = c.read_object::<GameModule, _>(m, |g| g.ui_engine);
        ssx3_game_fe::menu_ui_support::call_engine_update_adapter(c, __a)?;
        let __a = c.read_object::<GameModule, _>(m, |g| g.menu_sys);
        ssx3_game_util::menu::call_sys_update(c, __a)?;
        return Ok(false);
    }
    let requested = call_full(c, 0x0023_1840, [m_full, 0, 0, 0, 0, 0, 0, 0])? != 0;
    let mut flags = rd32(c, gp_off(c, GP_STATE_FLAGS));
    if requested {
        let race = c.read_object::<GameModule, _>(m, |g| g.replay);
        let race_id = replay_state(c, race) as i32 as i64;
        let in_race = race_id != 0 && race_id < 10;
        flags = rd32(c, gp_off(c, GP_STATE_FLAGS));
        if !in_race {
            let playback = c.read_object::<GameModule, _>(m, |g| g.playback_man);
            let not_playing = (rd32(c, playback.wrapping_add(0x70)) ^ 1) != 0;
            flags = rd32(c, gp_off(c, GP_STATE_FLAGS));
            if not_playing {
                let can_open =
                    ssx3_game_fe::festatesmisc_6::call_game_ui_can_open_pause_menu_a(c)? != 0;
                flags = rd32(c, gp_off(c, GP_STATE_FLAGS));
                if can_open {
                    gmu_open_pause(c, m_full)?;
                    return Ok(false);
                }
            }
        }
    }
    let was_paused = (flags & 1) != 0;
    let __a = c.read_object::<GameModule, _>(m, |g| g.ui_engine);
    ssx3_game_fe::menu_ui_support::call_engine_update_adapter(c, __a)?;
    let stop = ssx3_game_fe::festatesmisc_6::call_game_ui_is_pause_menu_open_a(c)? != 0;
    if stop {
        return Ok(false);
    }
    let playback = c.read_object::<GameModule, _>(m, |g| g.playback_man);
    ssx3_game_replay::playbackman::call_poll_file_load(c, playback)?;
    let __a = c.read_object::<GameModule, _>(m, |g| g.menu_sys);
    let menu = ssx3_game_util::menu_state::call_menu_is_active(c, __a)? != 0;
    if menu {
        return Ok(false);
    }
    if !was_paused {
        return Ok(true);
    }
    Ok((rd32(c, gp_off(c, GP_STATE_FLAGS)) & 1) != 0)
}

fn gmu_update_world(c: &mut Cpu, m_full: u64, input_sync: u32) -> R<()> {
    let m = m_full as u32;
    'tick: {
        let mode: u32 = if input_sync == 0 {
            c.read_object::<GameModule, _>(m, |g| g.current_state_id) as u32
        } else {
            let ready = crate::gamestate_2::call_input_sync_is_ready(c, input_sync)? != 0;
            if !ready {
                break 'tick;
            }
            c.read_object::<GameModule, _>(m, |g| g.current_state_id) as u32
        };
        if mode == 3 {
            call_full(c, 0x0023_0f40, [m_full, 0, 0, 0, 0, 0, 0, 0])?;
            gmu_process_list(c, 0x0035_4c98, 1)?;
        } else {
            call_full(c, 0x0023_0f40, [m_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if (rd32(c, gp_off(c, GP_STATE_FLAGS)) & 1) == 0 {
            let race = c.read_object::<GameModule, _>(m, |g| g.replay);
            ssx3_game_replay::frameptr::call_update(c, race)?;
        }
        let race = c.read_object::<GameModule, _>(m, |g| g.replay);
        let replay_paused = ssx3_game_replay::replaycache::call_is_paused(c, race)? != 0;
        if replay_paused {
            break 'tick;
        }
        if (rd32(c, gp_off(c, GP_STATE_FLAGS)) & 8) != 0 {
            break 'tick;
        }
        let engine = rd32(c, gp_off(c, GP_SCRIPT_ENGINE));
        let vt = rd32(c, engine.wrapping_add(0x2a8));
        let delta = c.lh(vt.wrapping_add(0x28));
        let method = rd32(c, vt.wrapping_add(0x2c));
        gcall(c, method, [engine.wrapping_add(delta as u32)])?;
    }

    let flags = rd32(c, gp_off(c, GP_STATE_FLAGS));
    let paused = (flags & 1) != 0;
    let mut stalled = paused;
    if !paused {
        let race = c.read_object::<GameModule, _>(m, |g| g.replay);
        if ssx3_game_replay::replaycache::call_is_paused(c, race)? != 0 {
            stalled = true;
        }
    }
    let full = if stalled {
        false
    } else {
        let sync = c.read_object::<GameModule, _>(m, |g| g.input_sync);
        let mut missed = false;
        if sync != 0 && crate::gamestate_2::call_inputsync_apply_input(c, sync)? == 0 {
            missed = true;
        }
        if !missed {
            let playback = c.read_object::<GameModule, _>(m, |g| g.playback_man);
            if ssx3_game_replay::playbackman::call_read_input_frame(c, playback)? != 0 {
                missed = true;
            }
        }
        !missed
    };

    if full {
        let sim_flags = rd32(c, gp_off(c, GP_STATE_FLAGS));
        gmu_simulate(c, m_full, sim_flags)?;
    } else {
        gmu_process_list(c, 0x0035_4f98, 5)?;
        if (rd32(c, gp_off(c, GP_STATE_FLAGS)) & 4) == 0 {
            gmu_process_list(c, 0x0035_4f98, 3)?;
        }
    }
    gmu_process_list(c, 0x0035_4f98, 4)?;

    let race = c.read_object::<GameModule, _>(m, |g| g.replay);
    let race_id = replay_state(c, race) as i32 as i64;
    let in_race = race_id != 0 && race_id < 10;
    let cameras = !in_race || (race_id ^ 3) != 0;
    if cameras {
        let view_man = c.read_object::<GameModule, _>(m, |g| g.view_man);
        crate::view_cameras::call_update_cameras(c, view_man)?;
    }

    let frame = c.read_object::<GameModule, _>(m, |g| g.update_tick) as u32;
    let view_man = c.read_object::<GameModule, _>(m, |g| g.view_man);
    c.object::<GameModule>(m).update_tick = frame.wrapping_add(1) as i32;
    // Each view's world sound, with its camera's eye (`camera + 0x20`). The count is read again
    // after each update.
    if view_count(c, view_man) != 0 {
        let mut i: u32 = 0;
        let mut view_base = c.read_object::<GameModule, _>(m, |g| g.view_man);
        loop {
            let world_sound = c.read_object::<GameModule, _>(m, |g| g.world_sound);
            let camera = view_camera(c, view_base, i);
            let eye = camera.wrapping_add(0x20);
            let call_i = i;
            i = i.wrapping_add(1);
            ssx3_game_sound::worldtriggermanager_4::call_c_world_sound_update(
                c,
                world_sound,
                eye,
                call_i,
            )?;
            let view_man = c.read_object::<GameModule, _>(m, |g| g.view_man);
            if sx(i) >= sx(view_count(c, view_man)) {
                break;
            }
            view_base = c.read_object::<GameModule, _>(m, |g| g.view_man);
        }
    }

    let riders = c.read_object::<GameModule, _>(m, |g| g.ai);
    let rider_count = i64::from(c.read_object::<Ai, _>(riders, |a| a.riders_allocated));
    if rider_count > 0 {
        let mut i: i64 = 0;
        loop {
            let riders_base = c.read_object::<GameModule, _>(m, |g| g.ai);
            let entry = ai_rider_entry(c, riders_base, i as u32);
            let vt = rd32(c, entry.wrapping_add(0x6c0));
            let delta = c.lh(vt.wrapping_add(0x98));
            let method = rd32(c, vt.wrapping_add(0x9c));
            gcall(c, method, [entry.wrapping_add(delta as u32)])?;
            i += 1;
            let riders = c.read_object::<GameModule, _>(m, |g| g.ai);
            let count = i64::from(c.read_object::<Ai, _>(riders, |a| a.riders_allocated));
            if !(i < count) {
                break;
            }
        }
    }
    Ok(())
}

fn gmu_simulate(c: &mut Cpu, m_full: u64, flags: u32) -> R<()> {
    let m = m_full as u32;
    if (flags & 2) == 0 {
        gmu_process_list(c, 0x0035_4f98, 1)?;
    }
    gmu_process_list(c, 0x0035_4f98, 5)?;
    gmu_process_list(c, 0x0035_4f98, 6)?;
    if (rd32(c, gp_off(c, GP_STATE_FLAGS)) & 2) == 0 {
        gmu_process_list(c, 0x0035_5028, 1)?;
    }
    let riders = c.read_object::<GameModule, _>(m, |g| g.ai);
    gvcall(c, riders, 0xcc, 0x18 / 8, &[])?;
    let no_list_2 = (rd32(c, gp_off(c, GP_STATE_FLAGS)) & 0x10) != 0;
    if !no_list_2 {
        gmu_process_list(c, 0x0035_4f98, 2)?;
    }
    if (rd32(c, gp_off(c, GP_STATE_FLAGS)) & 4) == 0 {
        gmu_process_list(c, 0x0035_4f98, 3)?;
    }
    let wscript = c.read_object::<GameModule, _>(m, |g| g.wscript_man);
    ssx3_game_wscript::wscriptprocess::call_man_update(c, wscript)?;
    let crowd2d = c.read_object::<GameModule, _>(m, |g| g.crowd_man_2d);
    crate::ssxapp::call_crowd_man2d_update(c, crowd2d)?;
    let crowd3d = c.read_object::<GameModule, _>(m, |g| g.crowd_man_3d);
    ssx3_game_object::debouncenode_2::call_crowd_man3d_update(c, crowd3d)?;
    let particles = c.read_object::<GameModule, _>(m, |g| g.multi_particle_man);
    ssx3_game_object::movenode_3::call_multi_particle_man_update(c, particles)?;
    gmu_process_list(c, 0x0035_4c98, 1)?;
    Ok(())
}

fn gmu_frame(c: &mut Cpu, m_full: u64) -> R<bool> {
    let m = m_full as u32;
    let view_man = c.read_object::<GameModule, _>(m, |g| g.view_man);
    let section_ready = if crate::view_cameras::call_all_views_ready(c, view_man)? == 0 {
        let _ = c.read_object::<GameModule, _>(m, |g| g.world);
        false
    } else {
        let section_man = c.read_object::<GameModule, _>(m, |g| g.section_man);
        let sections = rd32(c, section_man.wrapping_add(0x1d0)) != 0;
        let _ = c.read_object::<GameModule, _>(m, |g| g.world);
        sections
    };
    if !section_ready {
        gmu_hold(c, m_full)?;
        return Ok(rd32(c, gp_off(c, GP_NET_CONN)) != 0);
    }
    gmu_resume(c, m_full)?;
    let sync = c.read_object::<GameModule, _>(m, |g| g.input_sync);
    if sync != 0 {
        crate::gamestate_4::call_input_sync_update(c, sync)?;
    }
    let run = gmu_update_state(c, m_full)?;
    let mut sync = c.read_object::<GameModule, _>(m, |g| g.input_sync);
    if run {
        gmu_update_world(c, m_full, sync)?;
        sync = c.read_object::<GameModule, _>(m, |g| g.input_sync);
    }
    if sync != 0 {
        crate::gamestate_4::call_input_sync_empty_hook(c)?;
    }
    Ok(rd32(c, gp_off(c, GP_NET_CONN)) != 0)
}

/// `void GameModule_Update(GameModule* self)` (0x2306b8): the game module's frame. Sky fog,
/// the network game and the script engine's loads, the fade; then (unless the world is loading)
/// the pause/hold logic, the game UI, the UI state machine (events from the script queue,
/// overlays, the pause menu), the process lists, scripts, crowds, particles, cameras, world
/// sounds and riders; then the network idle, the FE async loader, the message center and the
/// load indicator.
pub fn game_module_update(c: &mut Cpu, m_full: u64) -> R<()> {
    let m = m_full as u32;
    let view_man = c.read_object::<GameModule, _>(m, |g| g.view_man);
    let single_view = view_count(c, view_man) < 2;
    if !single_view {
        let fog = rd32(c, gp_off(c, GP_FOG));
        wr32(c, fog.wrapping_add(0x34), 1);
    } else {
        ssx3_game_visualfx::view_colours::call_sky_box08(c, 6)?;
        let fog_min = FpuF32(rd32(c, gp_off(c, GP_SKY_FOG_MIN)));
        let above = fog_min.lt(FpuF32(c.f[0]));
        let fog = rd32(c, gp_off(c, GP_FOG));
        wr32(c, fog.wrapping_add(0x34), above as u32);
    }
    let game_comm = rd32(c, gp_off(c, GP_GAME_COMM));
    if game_comm != 0 {
        ssx3_game_dirtysock::gamecomm_2::call_update(c, game_comm)?;
    }
    let script_engine = rd32(c, gp_off(c, GP_SCRIPT_ENGINE));
    gcall(c, 0x0027_8918, [script_engine])?;
    call_full(c, 0x0023_1d18, [m_full, 0, 0, 0, 0, 0, 0, 0])?;

    let world = rd32(c, gp_off(c, GP_WORLD));
    let loading = rd32(c, world.wrapping_add(4)) != 0;
    let can_update = if loading {
        wr32(c, m.wrapping_add(APP_EXIT_FLAG), 1);
        false
    } else {
        true
    };
    let net = if can_update {
        gmu_frame(c, m_full)?
    } else {
        rd32(c, gp_off(c, GP_NET_CONN)) != 0
    };

    if net {
        let world = rd32(c, gp_off(c, GP_WORLD));
        let _ = world;
        ssx3_game_dirtysock::lobbyutil_6::call_net_conn_idle(c)?;
    }
    let world = rd32(c, gp_off(c, GP_WORLD));
    let fe_async = rd32(c, world.wrapping_add(0x11c));
    if fe_async != 0 {
        ssx3_game_fe::feasyncfile_3::call_fe_async_manager_update_a(c, fe_async)?;
    }
    ssx3_game_fe::fepopups_4::call_update_a(c)?;
    let indicator = c.read_object::<GameModule, _>(m, |g| g.load_indicator);
    ssx3_game_fe::festates_7::call_load_indicator_update_a(c, indicator)?;
    Ok(())
}

// --- 4. AppModule_Update (0x231cb0). ----------------------------------------------------------

/// `void AppModule_Update(AppModule* self)` (0x231cb0): forwards to `AppModule_UpdateFade`
/// (0x231d18), passing the whole incoming `this` and returning its whole 64-bit `v0`.
pub fn app_module_update(c: &mut Cpu, this_full: u64) -> R<u64> {
    call_full(c, 0x0023_1d18, [this_full, 0, 0, 0, 0, 0, 0, 0])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_game_module_process_state_change(c: &mut Cpu) {
    adapt(c, e_game_module_process_state_change)
}

fn e_game_module_process_state_change(c: &mut Cpu, a: &Args) -> Done {
    game_module_process_state_change(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_app_module_try_exit(c: &mut Cpu) {
    adapt(c, e_app_module_try_exit)
}

fn e_app_module_try_exit(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(app_module_try_exit(c, a.w(0)) as u32))
}

fn a_game_module_update(c: &mut Cpu) {
    adapt(c, e_game_module_update)
}

fn e_game_module_update(c: &mut Cpu, a: &Args) -> Done {
    game_module_update(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_app_module_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = app_module_update(c, arg64(c, 0)) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
/// GameModule_ProcessStateChange called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_module_process_state_change(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00230f40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_game_module_process_state_change)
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
        let ra = c.g[RA][0];
        if game_module_process_state_change(c, x0).is_ok() {
            c.g[RA][0] = ra;
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_0f40,
        a_game_module_process_state_change,
        "GameModule_ProcessStateChange",
    ),
    (0x0023_1cf0, a_app_module_try_exit, "AppModule_TryExit"),
    (0x0023_06b8, a_game_module_update, "GameModule_Update"),
    (0x0023_1cb0, a_app_module_update, "AppModule_Update"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::layout::*;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::difftest::{adopt_stale, hold_live};
    use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::view_man::GameViewMan;
    use ssx3_game_base::world::World;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `gameload_2`).
    const GATE: u32 = DATA + 0x3440;
    const MAGIC: u32 = 0x5e24_0015;

    /// This module's fixture range: `DATA + 0xc0_0000 .. DATA + 0xc4_0000`.
    const F: u32 = DATA + 0xc0_0000;

    #[inline]
    fn gp_at(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    // --- GameModule_ProcessStateChange boundary. ----------------------------------------------

    const PS_M: u32 = F + 0x100;
    const PS_WORLD: u32 = F + 0x1000;
    const PS_G: u32 = F + 0x1200;
    const PS_BE: u32 = F + 0x1400;
    const PS_BE_VT: u32 = F + 0x1500;
    const PS_LOADER_AT: u32 = F + 0x1800;
    const PS_SVT: u32 = F + 0x2000;
    const PS_START: u32 = 0x0023_0f40;

    /// `GameModule_ProcessStateChange` over the hold conditions, the tick (state 3 waiting on
    /// a switch), pending ids 0..17 and next ids 0..17 (17: outside the `switch`), with every
    /// state method a fake and `GameViewMan_UpdateSplitScreen` on its short path.
    ///
    /// Branches reached: both hold exits (run flag clear with hold set, and flag 0x20), tick
    /// skipped when state 3 has a next request and called otherwise, pending id zero /
    /// in-table / out-of-table, enter and update pending (including a stale pending object when
    /// the id is zero), no next request, next id zero and in/out of range, entered id equal /
    /// different, current null / non-null, both valid jump-table cases and the two hold
    /// conditions. Not reached: the fatal branch for a jump-table word that is not a case
    /// label (the fixture writes the real table words).
    #[test]
    fn game_module_process_state_change_boundary() {
        fakes::boundary(a_game_module_process_state_change, 300, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x230f, 6);
            let (m, world, g, be, be_vt, svt, loader) =
                (PS_M, PS_WORLD, PS_G, PS_BE, PS_BE_VT, PS_SVT, PS_LOADER_AT);
            fill(c, &mut r, m, 0x90);
            c.bus.write32(gp_at(-0x848), world);
            c.bus.write32(world + 0x78, r.next_u32());
            c.bus.write32(gp_at(-0x1efc), 0);
            c.bus.write32(0x0053_08a8, be);
            c.bus.write32(be + 4, be_vt);
            c.bus.write16(be_vt + 8, (r.next_u32() & 0x7c) as u16);
            c.bus.write32(be_vt + 0xc, fakes::FAKE + 0x40);
            c.bus.write32(world + 0x84, g);
            let views = r.next_u32();
            c.bus.write32(g + 0x214, views);
            c.bus.write32(m + PS_LOADER, loader);
            c.bus.write32(loader + 0xc, views);
            for off in PS_STATES {
                c.bus.write32(m + off + 0xc, svt);
            }
            for (i, slot) in [VT_ENTER, VT_UPDATE, VT_START, VT_TICK, VT_EXIT]
                .into_iter()
                .enumerate()
            {
                c.bus.write16(svt + slot, (r.next_u32() & 0x3c) as u16);
                c.bus
                    .write32(svt + slot + 4, fakes::FAKE + 0x50 + 0x10 * i as u32);
            }
            for k in 0..16u32 {
                c.bus.write32(PENDING_TABLE + 4 * k, PENDING_CASE0 + 8 * k);
                c.bus.write32(NEXT_TABLE + 4 * k, NEXT_CASE0 + 0xc * k);
            }
            c.bus.write32(0x0053_4b30, (seed % 7 != 0) as u32);
            c.bus
                .write32(m + PS_HOLD, if seed % 2 == 0 { 0 } else { r.next_u32() });
            let flags = r.next_u32() & !0x20;
            c.bus.write32(
                gp_at(-0x6a0),
                if seed % 11 == 3 { flags | 0x20 } else { flags },
            );
            let state = |r: &mut Rng| {
                if r.next_u32() % 4 == 0 {
                    0
                } else {
                    m + PS_STATES[(r.next_u32() % 16) as usize]
                }
            };
            let cur = state(&mut r);
            c.bus.write32(m + PS_CUR, cur);
            let pending = state(&mut r);
            c.bus.write32(m + PS_PENDING, pending);
            let id = |r: &mut Rng| match r.next_u32() % 5 {
                0 => 0,
                1 => 17 + r.next_u32() % 3,
                _ => 1 + r.next_u32() % 16,
            };
            c.bus
                .write32(m + PS_CUR_ID, if seed % 3 == 0 { 3 } else { id(&mut r) });
            c.bus.write32(m + PS_NEXT_ID, id(&mut r));
            c.bus.write32(m + PS_PENDING_ID, id(&mut r));
            c.bus.write32(
                m + PS_ENTERED_ID,
                if seed % 2 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 16
                },
            );
            c.bus.write32(m + PS_NEXT_ARG, r.next_u32());
            c.g[A0][0] = sx(m);
            c.pc = PS_START;
        });
    }

    // --- AppModule_TryExit boundary. -----------------------------------------------------------

    const APP_THIS: u32 = F + 0x100;
    const RESULT: u32 = F + 0x20;

    fn new_app_module_try_exit(c: &mut Cpu) {
        a_app_module_try_exit(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `AppModule_TryExit`: threshold/fade comparisons over four threshold patterns and two
    /// current values (both branches of `threshold <= current`, and the equal/zero/negative
    /// PS2 float orders). The flag at +8 is written 1 on both paths; RESULT holds `v0`.
    #[test]
    fn app_module_try_exit_boundary() {
        fakes::boundary_mapped(
            new_app_module_try_exit,
            300,
            &|c, seed| {
                let mut r = Rng(0x0c11_0009 ^ seed as u64);
                c.g[GP][0] = GAME_GP as u64;
                // Scramble the scratch registers so the function's inputs are not accidentally 0.
                crate::difftest::scramble(c, &mut r);
                c.g[GP][0] = GAME_GP as u64;
                c.g[RA][0] = crate::difftest::RA as u64;
                c.g[A0][0] = sx(APP_THIS);
                let threshold = match seed % 4 {
                    0 => 0x3f80_0000,
                    1 => 0xc000_0000,
                    2 => 0,
                    _ => r.edge_f32(),
                };
                let current = if seed % 2 == 0 {
                    0x3f00_0000
                } else {
                    0x4000_0000
                };
                c.bus.write32(gp_at(-0x51b4), threshold);
                c.bus.write32(APP_THIS + 4, current);
                c.bus.write64(RESULT, 0);
                c.pc = 0x0023_1cf0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameModule_Update boundary. -----------------------------------------------------------

    /// Gate of this test's callee fakes (in the test machine's RAM) and the result code of each
    /// fake (`gmu_fake`).
    const GMU_CTRL: u32 = GATE;
    const GMU_MAGIC: u32 = MAGIC;
    const GMU_SEED: u32 = F + 0x10;
    const GMU_CALLS: u32 = F + 0x14;
    const GMU_UNWIND_AT: u32 = F + 0x18;
    const GMU_CODES: u32 = F + 0x100;

    /// Result codes: 0 / 1, a deterministic bit, the fake's own pointer, or a fixed pointer.
    const GMU_ZERO: u32 = 0;
    const GMU_ONE: u32 = 1;
    const GMU_BIT: u32 = 2;
    const GMU_HASH: u32 = 3;

    /// A deterministic fake answer (independent of stale caller registers and cycles).
    fn gmu_fake(c: &mut Cpu, addr: u32, idx: u32) {
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(GMU_CALLS);
        c.bus.write32(GMU_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(GMU_UNWIND_AT) {
            let marker = 0xdead_0000u32 | (n << 4);
            c.g[V0][0] = sx(marker);
            c.pc = marker;
            return;
        }
        let seed = c.bus.read32(GMU_SEED);
        let h = fakes::mix((n as u64) << 32 ^ addr as u64 ^ ((seed as u64) << 17));
        let v = match c.bus.read32(GMU_CODES.wrapping_add(4 * idx)) {
            GMU_ZERO => 0,
            GMU_ONE => 1,
            GMU_BIT => ((h >> 7) & 1) as u32,
            GMU_HASH => 0x0080_0000u32 + (h & 0x3fff0) as u32,
            p => p,
        };
        c.g[V0][0] = sx(v);
        c.g[V1][0] = fakes::mix(h);
        for (i, r) in [AT, A0, A1, A2, A3, T0, T1, T2, T3, T4, T5, T6, T7, T8, T9]
            .into_iter()
            .enumerate()
        {
            c.g[r][0] = fakes::mix(h + i as u64);
        }
        c.f[0] = fakes::mix(h + 99) as u32;
        c.pc = ra;
    }

    macro_rules! gmu_fakes {
        ($($name:ident $prev:ident $idx:literal $addr:literal $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GMU_CTRL) != GMU_MAGIC {
                        return fall_back(c);
                    }
                    gmu_fake(c, $addr, $idx);
                }
            )*
            fn gmu_install_fakes() {
                $(
                    hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);
                )*
            }
        };
    }

    pub(crate) const GMU_I_VIEWS_READY: u32 = 1;
    pub(crate) const GMU_I_MENU: u32 = 2;
    pub(crate) const GMU_I_PEEK: u32 = 3;
    pub(crate) const GMU_I_FIND_STATE: u32 = 4;
    pub(crate) const GMU_I_CHECK_PAUSE: u32 = 5;
    pub(crate) const GMU_I_CAN_PAUSE: u32 = 6;
    pub(crate) const GMU_I_PAUSE_OPEN: u32 = 7;
    pub(crate) const GMU_I_SYNC_READY: u32 = 8;
    pub(crate) const GMU_I_SYNC_APPLY: u32 = 9;
    pub(crate) const GMU_I_REPLAY_PAUSED: u32 = 10;
    pub(crate) const GMU_I_READ_INPUT: u32 = 11;
    pub(crate) const GMU_I_POP_FRONT: u32 = 12;
    pub(crate) const GMU_I_NEXT_SECTION: u32 = 13;
    pub(crate) const GMU_I_MISSION_2: u32 = 14;

    pub(crate) const GMU_FAKES: u32 = 57;

    gmu_fakes! {
        gmu_f_2ee400 GMU_P_2EE400 0 0x002e_e400 s09 OVERRIDE_002EE400 f_002ee400__generated;
        gmu_f_22e920 GMU_P_22E920 1 0x0022_e920 s05 OVERRIDE_0022E920 f_0022e920__generated;
        gmu_f_2cc098 GMU_P_2CC098 2 0x002c_c098 s09 OVERRIDE_002CC098 f_002cc098__generated;
        gmu_f_30c870 GMU_P_30C870 3 0x0030_c870 s10 OVERRIDE_0030C870 f_0030c870__generated;
        gmu_f_39f9d8 GMU_P_39F9D8 4 0x0039_f9d8 s13 OVERRIDE_0039F9D8 f_0039f9d8__generated;
        gmu_f_231840 GMU_P_231840 5 0x0023_1840 s06 OVERRIDE_00231840 f_00231840__generated;
        gmu_f_20cbe8 GMU_P_20CBE8 6 0x0020_cbe8 s05 OVERRIDE_0020CBE8 f_0020cbe8__generated;
        gmu_f_20cba0 GMU_P_20CBA0 7 0x0020_cba0 s05 OVERRIDE_0020CBA0 f_0020cba0__generated;
        gmu_f_237950 GMU_P_237950 8 0x0023_7950 s06 OVERRIDE_00237950 f_00237950__generated;
        gmu_f_2379c8 GMU_P_2379C8 9 0x0023_79c8 s06 OVERRIDE_002379C8 f_002379c8__generated;
        gmu_f_270280 GMU_P_270280 10 0x0027_0280 s07 OVERRIDE_00270280 f_00270280__generated;
        gmu_f_26ce50 GMU_P_26CE50 11 0x0026_ce50 s07 OVERRIDE_0026CE50 f_0026ce50__generated;
        gmu_f_30b208 GMU_P_30B208 12 0x0030_b208 s10 OVERRIDE_0030B208 f_0030b208__generated;
        gmu_f_22e348 GMU_P_22E348 13 0x0022_e348 s05 OVERRIDE_0022E348 f_0022e348__generated;
        gmu_f_30b8c0 GMU_P_30B8C0 14 0x0030_b8c0 s10 OVERRIDE_0030B8C0 f_0030b8c0__generated;
        gmu_f_1a39f0 GMU_P_1A39F0 15 0x001a_39f0 s03 OVERRIDE_001A39F0 f_001a39f0__generated;
        gmu_f_1e1458 GMU_P_1E1458 16 0x001e_1458 s04 OVERRIDE_001E1458 f_001e1458__generated;
        gmu_f_1f3188 GMU_P_1F3188 17 0x001f_3188 s04 OVERRIDE_001F3188 f_001f3188__generated;
        gmu_f_2294c8 GMU_P_2294C8 18 0x0022_94c8 s05 OVERRIDE_002294C8 f_002294c8__generated;
        gmu_f_22e840 GMU_P_22E840 19 0x0022_e840 s05 OVERRIDE_0022E840 f_0022e840__generated;
        gmu_f_22e8b8 GMU_P_22E8B8 20 0x0022_e8b8 s05 OVERRIDE_0022E8B8 f_0022e8b8__generated;
        gmu_f_230f40 GMU_P_230F40 21 0x0023_0f40 s06 OVERRIDE_00230F40 f_00230f40__generated;
        gmu_f_231d18 GMU_P_231D18 22 0x0023_1d18 s06 OVERRIDE_00231D18 f_00231d18__generated;
        gmu_f_26c5f8 GMU_P_26C5F8 23 0x0026_c5f8 s07 OVERRIDE_0026C5F8 f_0026c5f8__generated;
        gmu_f_26f4a8 GMU_P_26F4A8 24 0x0026_f4a8 s07 OVERRIDE_0026F4A8 f_0026f4a8__generated;
        gmu_f_278918 GMU_P_278918 25 0x0027_8918 s07 OVERRIDE_00278918 f_00278918__generated;
        gmu_f_289b70 GMU_P_289B70 26 0x0028_9b70 s07 OVERRIDE_00289B70 f_00289b70__generated;
        gmu_f_28b180 GMU_P_28B180 27 0x0028_b180 s07 OVERRIDE_0028B180 f_0028b180__generated;
        gmu_f_294f48 GMU_P_294F48 28 0x0029_4f48 s08 OVERRIDE_00294F48 f_00294f48__generated;
        gmu_f_29ed18 GMU_P_29ED18 29 0x0029_ed18 s08 OVERRIDE_0029ED18 f_0029ed18__generated;
        gmu_f_2b7848 GMU_P_2B7848 30 0x002b_7848 s08 OVERRIDE_002B7848 f_002b7848__generated;
        gmu_f_2cc0c0 GMU_P_2CC0C0 31 0x002c_c0c0 s09 OVERRIDE_002CC0C0 f_002cc0c0__generated;
        gmu_f_30c820 GMU_P_30C820 32 0x0030_c820 s10 OVERRIDE_0030C820 f_0030c820__generated;
        gmu_f_317670 GMU_P_317670 33 0x0031_7670 s10 OVERRIDE_00317670 f_00317670__generated;
        gmu_f_3440c8 GMU_P_3440C8 34 0x0034_40c8 s11 OVERRIDE_003440C8 f_003440c8__generated;
        gmu_f_354c98 GMU_P_354C98 35 0x0035_4c98 s11 OVERRIDE_00354C98 f_00354c98__generated;
        gmu_f_354f98 GMU_P_354F98 36 0x0035_4f98 s11 OVERRIDE_00354F98 f_00354f98__generated;
        gmu_f_355028 GMU_P_355028 37 0x0035_5028 s11 OVERRIDE_00355028 f_00355028__generated;
        gmu_f_357bf8 GMU_P_357BF8 38 0x0035_7bf8 s11 OVERRIDE_00357BF8 f_00357bf8__generated;
        gmu_f_398038 GMU_P_398038 39 0x0039_8038 s13 OVERRIDE_00398038 f_00398038__generated;
        gmu_f_3a6928 GMU_P_3A6928 40 0x003a_6928 s13 OVERRIDE_003A6928 f_003a6928__generated;
        gmu_f_39fa88 GMU_P_39FA88 41 0x0039_fa88 s13 OVERRIDE_0039FA88 f_0039fa88__generated;
        gmu_f_309118 GMU_P_309118 42 0x0030_9118 s10 OVERRIDE_00309118 f_00309118__generated;
        gmu_f_30b260 GMU_P_30B260 43 0x0030_b260 s10 OVERRIDE_0030B260 f_0030b260__generated;
        gmu_f_309750 GMU_P_309750 44 0x0030_9750 s10 OVERRIDE_00309750 f_00309750__generated;
        gmu_f_14dc80 GMU_P_14DC80 45 0x0014_dc80 s01 OVERRIDE_0014DC80 f_0014dc80__generated;
        gmu_f_14dd58 GMU_P_14DD58 46 0x0014_dd58 s01 OVERRIDE_0014DD58 f_0014dd58__generated;
        gmu_f_317d70 GMU_P_317D70 47 0x0031_7d70 s10 OVERRIDE_00317D70 f_00317d70__generated;
        gmu_f_39e2a0 GMU_P_39E2A0 48 0x0039_e2a0 s13 OVERRIDE_0039E2A0 f_0039e2a0__generated;
        gmu_f_39f320 GMU_P_39F320 49 0x0039_f320 s13 OVERRIDE_0039F320 f_0039f320__generated;
        gmu_f_1e3c00 GMU_P_1E3C00 50 0x001e_3c00 s04 OVERRIDE_001E3C00 f_001e3c00__generated;
        gmu_f_1f7548 GMU_P_1F7548 51 0x001f_7548 s04 OVERRIDE_001F7548 f_001f7548__generated;
        gmu_f_1f7738 GMU_P_1F7738 52 0x001f_7738 s04 OVERRIDE_001F7738 f_001f7738__generated;
        gmu_f_1fdbf0 GMU_P_1FDBF0 53 0x001f_dbf0 s05 OVERRIDE_001FDBF0 f_001fdbf0__generated;
        gmu_f_1fe968 GMU_P_1FE968 54 0x001f_e968 s05 OVERRIDE_001FE968 f_001fe968__generated;
        gmu_f_2006b8 GMU_P_2006B8 55 0x0020_06b8 s05 OVERRIDE_002006B8 f_002006b8__generated;
        gmu_f_212138 GMU_P_212138 56 0x0021_2138 s05 OVERRIDE_00212138 f_00212138__generated;
    }

    /// Fixture objects, far from the fakes' result pointers (`DATA..DATA+0x40000`).
    const GMU_BASE: u32 = F + 0x2000;
    const GMU_MODULE: u32 = GMU_BASE;
    const GMU_VIEW_MAN: u32 = GMU_BASE + 0x1000;
    const GMU_SECTION_MAN: u32 = GMU_BASE + 0x2000;
    const GMU_WORLD_REF: u32 = GMU_BASE + 0x3000;
    const GMU_WORLD_OBJ: u32 = GMU_BASE + 0x3100;
    const GMU_RACE: u32 = GMU_BASE + 0x4000;
    const GMU_WSCRIPT: u32 = GMU_BASE + 0x5000;
    const GMU_PLAYBACK: u32 = GMU_BASE + 0x6000;
    const GMU_UI: u32 = GMU_BASE + 0x7000;
    const GMU_UI_STATE: u32 = GMU_BASE + 0x7100;
    const GMU_UI_VT: u32 = GMU_BASE + 0x7200;
    const GMU_RIDERS: u32 = GMU_BASE + 0x8000;
    const GMU_RIDER_LIST_VT: u32 = GMU_BASE + 0x8200;
    const GMU_RIDER_VT: u32 = GMU_BASE + 0x8300;
    const GMU_RIDER: u32 = GMU_BASE + 0x8400;
    const GMU_SCRIPT_ENGINE: u32 = GMU_BASE + 0xa000;
    const GMU_SCRIPT_ENGINE_VT: u32 = GMU_BASE + 0xa400;
    const GMU_AUDIO_HOST: u32 = GMU_BASE + 0xb000;
    const GMU_AUDIO_HOST_VT: u32 = GMU_BASE + 0xc100;
    const GMU_WORLD: u32 = GMU_BASE + 0xd000;
    const GMU_FOG: u32 = GMU_BASE + 0xd400;
    const GMU_PAD_QUEUE: u32 = GMU_BASE + 0xe000;
    const GMU_EVENT: u32 = GMU_BASE + 0x11000;
    const GMU_VIEWS: u32 = GMU_BASE + 0x11100;

    fn gmu_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn gmu_gp_w(c: &mut Cpu, off: i32, v: u32) {
        c.bus.write32(GAME_GP.wrapping_add(off as u32), v);
    }

    fn gmu_code(c: &mut Cpu, i: u32, v: u32) {
        c.bus.write32(GMU_CODES + 4 * i, v);
    }

    fn gmu_bool(r: &mut Rng) -> u32 {
        match r.next_u32() % 5 {
            0 | 1 => GMU_ZERO,
            2 => GMU_ONE,
            _ => GMU_BIT,
        }
    }

    fn gmu_slot(c: &mut Cpu, r: &mut Rng, vt: u32, off: u32, method: u32) {
        c.bus.write16(vt + off, (r.next_u32() & 0x3c) as u16);
        c.bus.write32(vt + off + 4, method);
    }

    fn gmu_arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(gmu_install_fakes);
        c.bus.write32(GMU_CTRL, GMU_MAGIC);
    }

    /// `GameModule_Update` against the generated body. Every slot callee is a gated fake with a
    /// chosen result; the callees without a slot run for real on short paths (game UI with no
    /// pending menu result, section manager with nothing queued, script manager with no
    /// processes, empty pad queue and hull cache, idle net). Event 8 (its multiplier sound runs
    /// deep into the audio system) and the network game update (`gp-0x204`) stay off.
    ///
    /// Branches reached: fog single-view and multi-view, the sky-min compare both ways (its
    /// `f0` is the fake's leftover), network game off, fade, world loading / ready, the held
    /// and resumed pause paths, no views / view sound loop, input sync absent / present, state
    /// machine tick and both breaks (replay paused, script flag), pause requested with in-race,
    /// playback and can-open arms, menu open/close, UI stop, was-paused both ways, simulation
    /// flags 0x2 / 0x4 / 0x10 and the non-full list path, cameras both ways, zero / one / three
    /// views and zero / negative / 1..3 riders (with the rider loop), mission-event and
    /// overlay/menu/event-8/event-9 branches through the script queue, pending overlay, pause
    /// open, audio-host prefetch, FE async present/absent, unwind at a gated fake call; half of
    /// the seeds over a live typed view manager. Not reached: unwinds through the vtable slot
    /// fakes.
    #[test]
    fn game_module_update_boundary() {
        fakes::boundary(a_game_module_update, 300, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x2306b8, 40);
            gmu_arm(c);
            gmu_w(c, GMU_SEED, seed);
            gmu_w(c, GMU_CALLS, 0);
            let unwind = c.bus.read32(fakes::LOG_UNWIND_AT);
            gmu_w(c, GMU_UNWIND_AT, unwind);
            for i in 0..GMU_FAKES {
                gmu_w(c, GMU_CODES + 4 * i, GMU_HASH);
            }
            gmu_code(c, GMU_I_VIEWS_READY, gmu_bool(&mut r));
            let menu = match seed % 4 {
                0 | 1 => GMU_ZERO,
                2 => GMU_BIT,
                _ => GMU_ONE,
            };
            gmu_code(c, GMU_I_MENU, menu);
            // Two seeds in five peek an entry of the ring (read from the typed queue),
            // the others an event outside it.
            let event = if seed % 5 < 2 {
                GMU_WSCRIPT + 0x1c4 + 8 + 0xc * (seed / 5 % 16)
            } else {
                GMU_EVENT
            };
            gmu_code(c, GMU_I_PEEK, event);
            gmu_code(c, GMU_I_FIND_STATE, gmu_bool(&mut r));
            gmu_code(c, GMU_I_CHECK_PAUSE, gmu_bool(&mut r));
            gmu_code(c, GMU_I_CAN_PAUSE, gmu_bool(&mut r));
            gmu_code(c, GMU_I_PAUSE_OPEN, gmu_bool(&mut r));
            gmu_code(c, GMU_I_SYNC_READY, gmu_bool(&mut r));
            gmu_code(c, GMU_I_SYNC_APPLY, gmu_bool(&mut r));
            gmu_code(c, GMU_I_REPLAY_PAUSED, gmu_bool(&mut r));
            gmu_code(c, GMU_I_READ_INPUT, gmu_bool(&mut r));
            gmu_code(c, GMU_I_POP_FRONT, GMU_ZERO);
            gmu_code(c, GMU_I_NEXT_SECTION, GMU_ZERO);
            gmu_code(c, GMU_I_MISSION_2, GMU_BIT);

            let m = GMU_MODULE;
            gmu_w(c, m + GM_HALTED, r.next_u32());
            gmu_w(c, m + GM_RIDERS, GMU_RIDERS);
            gmu_w(c, m + GM_WORLD_REF, GMU_WORLD_REF);
            gmu_w(c, m + GM_RACE, GMU_RACE);
            gmu_w(c, m + GM_WSCRIPT, GMU_WSCRIPT);
            gmu_w(c, m + GM_PLAYBACK, GMU_PLAYBACK);
            gmu_w(c, m + GM_CROWD_2D, r.next_u32());
            gmu_w(c, m + GM_CROWD_3D, r.next_u32());
            gmu_w(c, m + GM_PARTICLES, r.next_u32());
            gmu_w(c, m + GM_UI, GMU_UI);
            gmu_w(c, m + GM_WORLD_SOUND, r.next_u32());
            gmu_w(c, m + GM_SECTION_MAN, GMU_SECTION_MAN);
            let sync = if seed % 3 == 0 { 0 } else { GMU_BASE + 0x12000 };
            gmu_w(c, m + GM_INPUT_SYNC, sync);
            gmu_w(c, m + GM_VIEW_MAN, GMU_VIEW_MAN);
            gmu_w(c, m + GM_LOAD_INDICATOR, r.next_u32());
            gmu_w(c, m + GM_WAS_HELD, r.next_u32() & 1);
            gmu_w(c, m + GM_PREFETCH, r.next_u32() & 1);
            gmu_w(c, m + GM_MENU, r.next_u32());
            gmu_w(c, m + GM_FRAME, r.next_u32());
            let mode = if r.next_u32() % 3 == 0 {
                3
            } else {
                r.next_u32() % 8
            };
            gmu_w(c, m + GM_MODE, mode);
            c.bus.write8(m + GM_PAUSE_ARG, r.next_u32() as u8);

            let views = r.next_u32() % 4;
            gmu_w(c, GMU_VIEW_MAN + 0x10, views);
            for i in 0..3 {
                gmu_w(c, GMU_VIEW_MAN + 4 + 4 * i, GMU_VIEWS + 0x100 * i);
            }
            gmu_w(c, GMU_SECTION_MAN + 0x1d0, r.next_u32() & 1);
            gmu_w(c, GMU_WORLD_REF, GMU_WORLD_OBJ);
            hold_live::<World>(c, GMU_WORLD_REF);
            // The reader's throttle, cleared while the game is held.
            gmu_w(c, GMU_WORLD_OBJ + 0x3d4, 7);
            let race = match r.next_u32() % 5 {
                0 => 0,
                1 => 3,
                2 => 1 + r.next_u32() % 9,
                3 => 10 + r.next_u32() % 4,
                _ => r.next_u32() | 0x8000_0000,
            };
            gmu_w(c, GMU_RACE, race);
            if seed % 2 == 0 {
                ssx3_game_base::replay::adopt_replay(c, GMU_RACE);
            }
            let head = r.next_u32() & !3;
            gmu_w(c, GMU_WSCRIPT + 0x1c4, head);
            let queued = seed % 3 != 0;
            gmu_w(
                c,
                GMU_WSCRIPT + 0x1c8,
                if queued { head ^ 0x10 } else { head },
            );
            let kind = if r.next_u32() % 2 == 0 {
                9
            } else {
                r.next_u32() % 8
            };
            let kind = if kind == 8 { 7 } else { kind };
            gmu_w(c, event, r.next_u32());
            gmu_w(c, event + 4, kind);
            gmu_w(c, event + 8, r.next_u32());
            let playing = if r.next_u32() % 2 == 0 {
                1
            } else {
                r.next_u32()
            };
            gmu_w(c, GMU_PLAYBACK + 0x70, playing);
            gmu_w(c, GMU_UI + 0xc, GMU_UI_STATE);
            gmu_w(c, GMU_UI_STATE + 8, GMU_UI_VT);
            gmu_slot(c, &mut r, GMU_UI_VT, 0x160, fakes::FAKE + 0x50);
            let riders = match r.next_u32() % 5 {
                0 => 0,
                1 => r.next_u32() | 0x8000_0000,
                _ => 1 + r.next_u32() % 3,
            };
            gmu_w(c, GMU_RIDERS + 0x78, riders);
            gmu_w(c, GMU_RIDERS + 0xcc, GMU_RIDER_LIST_VT);
            gmu_slot(c, &mut r, GMU_RIDER_LIST_VT, 0x18, fakes::FAKE + 0x30);
            gmu_slot(c, &mut r, GMU_RIDER_VT, 0x98, fakes::FAKE + 0x10);
            for i in 0..3 {
                let rider = GMU_RIDER + 0x800 * i;
                gmu_w(c, GMU_RIDERS + 0x28 + 4 * i, rider);
                gmu_w(c, rider + 0x6c0, GMU_RIDER_VT);
            }
            gmu_gp_w(c, GP_SCRIPT_ENGINE, GMU_SCRIPT_ENGINE);
            gmu_w(c, GMU_SCRIPT_ENGINE + 0x2a8, GMU_SCRIPT_ENGINE_VT);
            gmu_slot(c, &mut r, GMU_SCRIPT_ENGINE_VT, 0x28, fakes::FAKE + 0x20);
            gmu_gp_w(c, GP_AUDIO_HOST, GMU_AUDIO_HOST);
            gmu_w(c, GMU_AUDIO_HOST + 0x10d8, GMU_AUDIO_HOST_VT);
            gmu_slot(c, &mut r, GMU_AUDIO_HOST_VT, 0x98, fakes::FAKE + 0x40);
            gmu_gp_w(c, GP_WORLD, GMU_WORLD);
            gmu_w(
                c,
                GMU_WORLD + 4,
                if seed % 6 == 5 { r.next_u32() | 1 } else { 0 },
            );
            gmu_w(c, GMU_WORLD + 0x84, GMU_MODULE);
            gmu_w(c, GMU_WORLD + 0x78, r.next_u32());
            let fe_async = if r.next_u32() % 2 == 0 {
                0
            } else {
                r.next_u32() | 1
            };
            gmu_w(c, GMU_WORLD + 0x11c, fe_async);
            gmu_gp_w(c, GP_FOG, GMU_FOG);
            gmu_gp_w(c, GP_SKY_FOG_MIN, 0x3f66_6666);
            gmu_gp_w(c, GP_GAME_COMM, 0);
            gmu_gp_w(c, GP_PAD_QUEUE, GMU_PAD_QUEUE);
            gmu_gp_w(c, GP_NET_CONN, r.next_u32() & 1);
            gmu_gp_w(c, 0x1ab0, 0);
            gmu_gp_w(c, -0x9f4, 5 + r.next_u32() % 16);
            gmu_gp_w(c, GP_STATE_DEPTH, r.next_u32() % 6);
            let flags = if seed % 4 == 0 {
                0
            } else {
                r.next_u32() & 0x1f
            };
            gmu_gp_w(c, GP_STATE_FLAGS, flags);
            let pending = if r.next_u32() % 5 == 0 {
                r.next_u32() % 0x30
            } else {
                u32::MAX
            };
            gmu_gp_w(c, GP_PENDING_OVERLAY, pending);
            gmu_gp_w(c, GP_WSCRIPT, r.next_u32());
            gmu_w(c, STATE_FLAGS_2, r.next_u32());
            gmu_w(c, STATE_FLAGS_3, r.next_u32());
            gmu_w(c, STATE_FLAGS_12, r.next_u32());
            gmu_w(c, 0x0053_4b30, 0);
            gmu_w(c, 0x0053_5c10, 0);
            // Half of the seeds over a live typed view manager.
            if r.next_u32() % 2 == 0 {
                adopt_stale::<GameViewMan>(c, GMU_VIEW_MAN);
            }
            // Half of the seeds over a live typed menu queue.
            if r.next_u32() % 2 == 0 {
                adopt_stale::<MissionMenuQueue>(c, GMU_WSCRIPT + WScriptMan::MENU_QUEUE);
            }

            c.g[A0][0] = sx(GMU_MODULE);
            c.pc = 0x0023_06b8;
        });
    }

    // --- AppModule_Update boundary. ------------------------------------------------------------

    const APP2_OBJ: u32 = F + 0x200;

    fn new_app_module_update(c: &mut Cpu) {
        a_app_module_update(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `AppModule_Update` forwards whole 64-bit `this` to `AppModule_UpdateFade` and returns its
    /// whole 64-bit `v0`. Branches: the fade-update both paths (flag at +8 zero and non-zero),
    /// with canonical and noncanonical upper `this` bits, and both PS2 float compare outcomes
    /// inside the real callee.
    #[test]
    fn app_module_update_boundary() {
        fakes::boundary(new_app_module_update, 32, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x231cb0, 0);
            fill(c, &mut r, APP2_OBJ, 8);
            if seed % 2 == 0 {
                c.bus.write32(APP2_OBJ + 8, 0);
            } else {
                c.bus.write32(APP2_OBJ + 8, r.next_u32() | 1);
            }
            c.bus.write32(GAME_GP.wrapping_sub(0x51ac), r.edge_f32());
            c.bus.write32(GAME_GP.wrapping_sub(0x51b0), r.edge_f32());
            let hi = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000,
                2 => 0xffff_ffff_0000_0000,
                _ => (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = hi | APP2_OBJ as u64;
            c.bus.write64(RESULT, 0);
            c.pc = 0x0023_1cb0;
        });
    }
}
