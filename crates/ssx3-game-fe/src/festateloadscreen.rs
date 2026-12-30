//! Load-screen and race-state boundaries. Persistent objects retain their shared layout.
//!
//! Candidates remain uninstalled until the n14 argument/continuation audit.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::A0;
use ssx3_ee_rt::cpu::reg::{A1, A3, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio, with_audio};
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameCamera, GameModule, with_rider};
use ssx3_game_base::replay::{is_playback, replay_state};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::read_script_engine;
use ssx3_game_base::section_cache::set_view_in_use;
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::view_man::{read_view_man, view_camera, view_count};
use ssx3_game_base::world::world_cache;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

/// AI_SetRiderOrderMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_set_rider_order_mode_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00128a48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(ai_set_rider_order_mode_adapter)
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
        let (this, mode) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        ai_set_rider_order_mode(c, this, mode);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StopLoadingScreenLoop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_stop_loading_screen_loop_adapter(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028fa98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(ssx_audio_system_stop_loading_screen_loop_adapter)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let return_address = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let fade = ssx3_game_base::ps2f::FpuF32(f0);
        if ssx_audio_system_stop_loading_screen_loop(c, this, fade).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_8a48,
        ai_set_rider_order_mode_adapter,
        "AI_SetRiderOrderMode",
    ),
    (
        0x0023_38c8,
        c_fe_load_screen_enter_adapter,
        "cFELoadScreen_Enter",
    ),
    (
        0x0023_39f8,
        c_fe_load_screen_render_adapter,
        "cFELoadScreen_Render",
    ),
    (
        0x0023_3a70,
        c_fe_load_screen_update_adapter,
        "cFELoadScreen_Update",
    ),
    (
        0x0023_3640,
        c_fe_load_screen_load_pictures_adapter,
        "cFELoadScreen_LoadPictures",
    ),
    (
        0x0023_3aa0,
        game_state_goto_next_adapter,
        "GameState_GotoNext",
    ),
    (
        0x0023_3b60,
        game_state_quit_enter_adapter,
        "GameStateQuit_Enter",
    ),
    (
        0x0023_3c10,
        game_state_finish_ctor_adapter,
        "GameStateFinish_ctor",
    ),
    (
        0x0023_3c50,
        game_state_finish_enter_adapter,
        "GameStateFinish_Enter",
    ),
    (
        0x0023_3cd8,
        game_state_finish_update_adapter,
        "GameStateFinish_Update",
    ),
    (
        0x0023_4008,
        game_state_finish_exit_adapter,
        "GameStateFinish_Exit",
    ),
    (
        0x0023_4120,
        game_state_finish_load_state_adapter,
        "GameStateFinish_LoadState",
    ),
    (
        0x0023_4188,
        game_state_pre_race_load_ctor_adapter,
        "GameStatePreRaceLoad_ctor",
    ),
    (
        0x0023_4a30,
        game_state_pre_race_load_load_state_adapter,
        "GameStatePreRaceLoad_LoadState",
    ),
    (
        0x0028_fa98,
        ssx_audio_system_stop_loading_screen_loop_adapter,
        "SSXAudioSystem_StopLoadingScreenLoop",
    ),
    (
        0x0023_3af0,
        game_state_save_state_adapter,
        "GameState_SaveState",
    ),
    (
        0x0023_4990,
        game_state_pre_race_load_save_state_adapter,
        "GameStatePreRaceLoad_SaveState",
    ),
    (
        0x0023_40b8,
        game_state_finish_save_state_adapter,
        "GameStateFinish_SaveState",
    ),
    (
        0x0023_4910,
        game_state_pre_race_load_check_intro_script_adapter,
        "GameStatePreRaceLoad_CheckIntroScript",
    ),
    (
        0x0023_3b90,
        game_state_quit_save_state_adapter,
        "GameStateQuit_SaveState",
    ),
    (
        0x0023_3bd0,
        game_state_idle_save_state_adapter,
        "GameStateIdle_SaveState",
    ),
    (
        0x0023_41d0,
        game_state_pre_race_load_enter_adapter,
        "GameStatePreRaceLoad_Enter",
    ),
    (
        0x0023_4750,
        game_state_pre_race_load_exit_adapter,
        "GameStatePreRaceLoad_Exit",
    ),
    (
        0x0023_3ad0,
        game_module_request_overlay_state_global_adapter,
        "GameModule_RequestOverlayStateGlobal",
    ),
    (
        0x0023_3b28,
        game_state_load_state_adapter,
        "GameState_LoadState",
    ),
    (
        0x0023_3bb0,
        game_state_quit_load_state_adapter,
        "GameStateQuit_LoadState",
    ),
    (
        0x0023_3bf0,
        game_state_idle_load_state_adapter,
        "GameStateIdle_LoadState",
    ),
    (
        0x0023_3b88,
        game_state_quit_exit_adapter,
        "GameStateQuit_Exit",
    ),
];

mod state {
    pub const NEXT: u32 = 0;
    pub const DELAY: u32 = 4;
    pub const FLAGS: u32 = 8;
    pub const VTABLE: u32 = 0xc;
    pub const PHASE: u32 = 0x10;
    pub const TIMER: u32 = 0x14;
    pub const LOAD_PHASE: u32 = 0x1c;
}

mod screen {
    pub const ENGINE: u32 = 0xc;
}

mod ai {
    pub const VTABLE: u32 = super::Ai::VTABLE;
    #[cfg(test)]
    pub const RIDERS: u32 = 0x28;
    #[cfg(test)]
    pub const COUNT: u32 = 0x78;
    #[cfg(test)]
    pub const HUMANS: u32 = 0x7c;
}

const APP: i32 = -0x848;
const GRAPHICS: i32 = -0x854;
const SCRIPTS: i32 = -0x84c;
const GAME: i32 = -0x488;
const FINISH: i32 = -0x204;
const GRAPHICS_VTABLE: u32 = 0x10d8;
const APP_MODULE: u32 = 0x84;
#[cfg(test)]
const GAME_AI: u32 = 0xc;
#[cfg(test)]
const GAME_REPLAY: u32 = 0x28;
#[cfg(test)]
const GAME_UI: u32 = 0x48;
const APP_MODE_MANAGER: u32 = 0xc0;
#[cfg(test)]
const MODULE_RIDERS: u32 = 0x84;
#[cfg(test)]
const MODULE_HUD: u32 = 0x94;
#[cfg(test)]
const SCRIPT_PHASE: u32 = 0x550;
const MODE: u32 = 0x0053_5c10;
const MULTIPLAYER: u32 = 0x0053_5c11;

const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const REQUEST_STATE: u32 = 0x0023_1250;
const LIST_START: u32 = 0x0027_8f68;
const LIST_STOP: u32 = 0x0027_90a0;
const BASE_SAVE: u32 = 0x0023_3af0;
const BASE_LOAD: u32 = 0x0023_3b28;
const AUDIO: u32 = 0x0028_b180;
const ORDER: u32 = 0x0012_8a48;
const SNAPSHOT_TEXTURES: u32 = 0x0036_9ff8;
const APP_LOAD_MENU: u32 = 0x0022_8238;
const SET_CLEAR_COLOR: u32 = 0x0038_9098;
const START_LOADING_LOOP: u32 = 0x0028_f768;
/// `GameStateFinish_Update` (0x00233cd8) helpers and statics.
const UPDATE: u32 = 0x0023_3cd8;
const RACE_STATE: u32 = 0x0053_5bc8;
const RACE_SKIP_FLAG: u32 = 0x0053_66a8;
const FINISH_WIDGET_NAME: u64 = 0x0047_c010;
const STR_HASH: u32 = 0x0031_7670;
const FIND_STATE: u32 = 0x0039_f9d8;
/// `gp` offsets of the lazily initialised rider-distance limit (the value and its init flag),
/// and of the literal pool entry (277.7778f) that initialises it. Register-level code may read
/// the pair, so it stays in guest RAM.
const LIMIT_VALUE: i32 = 0x1e70;
const LIMIT_INIT: i32 = 0x1e74;
const LIMIT_LITERAL: i32 = -0x5174;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn subobject(object: u64, offset: u32) -> u64 {
    sx(field(object, offset))
}

fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

fn singleton(c: &mut Cpu, offset: i32) -> u64 {
    c.lw(global(c, offset))
}

fn read(c: &mut Cpu, object: u64, offset: u32) -> u64 {
    c.lw(field(object, offset))
}

// Only the genuinely prepared argument prefix is replaced. In particular,
// BELibrary's cached/default returns are not certificates that a2/a3 died.
fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole(arguments))?.v0)
}

fn method(c: &mut Cpu, object: u64, table_offset: u32, slot: u32) -> (u64, u32) {
    let table = read(c, object, table_offset);
    let delta = c.lh(field(table, slot));
    let target = c.lw(field(table, slot + 4)) as u32;
    (subobject(object, delta as u32), target)
}

fn module(c: &mut Cpu) -> u64 {
    let app = singleton(c, APP);
    read(c, app, APP_MODULE)
}

/// A typed `GameModule` read at `module` (a pointer word).
fn gm<R>(c: &mut Cpu, module: u64, f: impl FnOnce(&GameModule) -> R) -> R {
    c.read_object::<GameModule, _>(module as u32, f)
}

fn hud(c: &mut Cpu) -> u64 {
    let module = module(c);
    sx(gm(c, module, |g| g.load_indicator))
}

fn ai_manager(c: &mut Cpu) -> u64 {
    let game = singleton(c, GAME);
    sx(gm(c, game, |g| g.ai))
}

/// The view manager (`GameModule::view_man`, a `GameViewMan`; the `riders` table of the old
/// offsets).
fn view_manager(c: &mut Cpu, module: u64) -> u32 {
    gm(c, module, |g| g.view_man)
}

fn script_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    let engine = singleton(c, SCRIPTS);
    let mut supplied = [0; 8];
    supplied[0] = engine;
    supplied[1..=arguments.len()].copy_from_slice(arguments);
    legacy_call(c, target, &supplied[..arguments.len() + 1])
}

pub fn ai_set_rider_order_mode(c: &mut Cpu, this: u64, mode: u64) {
    let ai = this as u32;
    c.object::<Ai>(ai).race_rank_type = mode as i32;
    let (count, riders) = c.read_object::<Ai, _>(ai, |a| (a.riders_allocated, a.riders));
    if count <= 0 {
        return;
    }
    for (index, &rider) in riders.iter().enumerate().take(count as usize) {
        let order = if mode != 0 { index as i32 } else { 0 };
        with_rider(c, rider, |x| x.race_ranking = order);
    }
    // The old loop walked `riders[index]` unbounded; past the table is a state the game
    // never reaches.
    if count as usize > riders.len() {
        c.fatal(
            ORDER,
            "AI_SetRiderOrderMode: rider count past the rider table",
        );
    }
}

pub fn c_fe_load_screen_enter(c: &mut Cpu) -> Flow {
    let graphics = singleton(c, GRAPHICS);
    legacy_call(c, SNAPSHOT_TEXTURES, &[graphics])?;
    let app = singleton(c, APP);
    legacy_call(c, APP_LOAD_MENU, &[app])?;
    c.sw(global(c, 0x1234), 0);

    let graphics = singleton(c, GRAPHICS);
    let (receiver, target) = method(c, graphics, GRAPHICS_VTABLE, 0x78);
    assert_eq!(
        target, SET_CLEAR_COLOR,
        "cFELoadScreen_Enter: unproved graphics clear-color target"
    );
    crate::menu_lifetime_control_support::ps2_graphics_man_set_clear_color_value(
        c,
        receiver as u32,
        [FpuF32(0); 3],
    );

    // GetThis reads no arguments. StartLoadingScreenLoop overwrites a1/a2/a3
    // before its first outgoing call, so none carries the discarded Vec3 pointer.
    let audio = crate::call::gcall(c, AUDIO, [])?;
    crate::call::gcall(c, START_LOADING_LOOP, [audio])?;
    Ok(())
}

pub fn c_fe_load_screen_render(c: &mut Cpu, this: u64) -> Result<u32, Unwound> {
    let graphics = singleton(c, GRAPHICS);
    let (receiver, target) = method(c, graphics, GRAPHICS_VTABLE, 0x88);
    if legacy_call(c, target, &[receiver, graphics])? == 0 {
        return Ok(0);
    }
    let faded = legacy_call(c, 0x0023_1d60, &[this])?;
    let mut graphics = singleton(c, GRAPHICS);
    if faded == 0 {
        let engine = read(c, this, screen::ENGINE);
        legacy_call(c, 0x0039_7df8, &[engine])?;
        graphics = singleton(c, GRAPHICS);
    }
    let (receiver, target) = method(c, graphics, GRAPHICS_VTABLE, 0xa0);
    legacy_call(c, target, &[receiver, graphics])?;
    Ok(1)
}

pub fn c_fe_load_screen_update(c: &mut Cpu, this: u64) -> Flow {
    let engine = read(c, this, screen::ENGINE);
    legacy_call(c, 0x0039_8038, &[engine])?;
    legacy_call(c, 0x0023_1cb0, &[this])?;
    Ok(())
}

pub fn game_state_goto_next(c: &mut Cpu, this: u64) -> Flow {
    let next = read(c, this, state::NEXT);
    if next != 0 {
        let delay = read(c, this, state::DELAY);
        let game = singleton(c, GAME);
        legacy_call(c, REQUEST_STATE, &[game, next, delay, 0])?;
    }
    Ok(())
}

pub fn game_state_quit_enter(c: &mut Cpu) -> Flow {
    let game = singleton(c, GAME);
    legacy_call(c, REQUEST_STATE, &[game, 10, 0, 0])?;
    Ok(())
}

pub fn game_state_finish_ctor(c: &mut Cpu, this: u64) -> u64 {
    c.sw(field(this, state::NEXT), 0);
    c.sw(field(this, state::VTABLE), 0x0047_d6e8);
    c.sw(global(c, GAME), 0);
    c.sw(field(this, state::VTABLE), 0x0047_d5e0);
    c.sw(field(this, state::NEXT), 7);
    c.sw(field(this, state::PHASE), 2);
    c.sw(field(this, state::DELAY), 0);
    c.sw(field(this, state::TIMER), 0);
    this
}

pub fn game_state_finish_enter(c: &mut Cpu, this: u64) -> Flow {
    let game = singleton(c, GAME);
    let replay = sx(gm(c, game, |g| g.replay));
    legacy_call(c, 0x0026_fa50, &[replay])?;
    let game = singleton(c, GAME);
    let ui = sx(gm(c, game, |g| g.ui_engine));
    legacy_call(c, 0x0039_f840, &[subobject(ui, 0x18)])?;
    script_call(c, LIST_STOP, &[0])?;
    let ticks = ssx3_game_base::tick::ticks_from_frames60(c, 180);
    c.sw(field(this, state::PHASE), 0);
    c.sw(field(this, state::TIMER), u64::from(ticks));
    let hud = hud(c);
    legacy_call(c, 0x001f_36c0, &[hud, 4])?;
    let finish = singleton(c, FINISH);
    if finish != 0 {
        legacy_call(c, 0x0024_4880, &[finish])?;
        c.sw(field(finish, 0x90), 1);
    }
    Ok(())
}

/// `cFEVObj` (finish-line widget) `v24(enable, 0)`: look the widget up by name hash in the UI
/// engine and call its virtual slot. The old caller assigned `a1 = enable` and `a3 = widget`
/// even when the lookup found nothing, and the next call (`LoadIndicator` 0x1f36d8) is not
/// certified to ignore them, so both stay written on the null path.
fn finish_widget(c: &mut Cpu, enable: u64) -> Flow {
    let module = module(c);
    let ui = sx(gm(c, module, |g| g.ui_engine));
    let hash = legacy_call(c, STR_HASH, &[FINISH_WIDGET_NAME])?;
    let widget = legacy_call(c, FIND_STATE, &[subobject(ui, 0x18), hash])?;
    c.g[A1][0] = enable;
    c.g[A3][0] = widget;
    if widget != 0 {
        let (receiver, target) = method(c, widget, 8, 0xc0);
        legacy_call(c, target, &[receiver, enable, 0, widget])?;
    }
    Ok(())
}

/// A quadword read (`lqc2`) as four VU lanes.
fn read_lanes(c: &mut Cpu, address: u32) -> [VuF32; 4] {
    let q = c.bus.read128(address);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// The old inline VU0 length: `vmul`, `adda.x` (x+y), `madda.x` and `madd.x` with
/// `vf6.x = 1` (+z, +w), then `sqrt`.
fn lane_length(v: [VuF32; 4]) -> VuF32 {
    let p = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::sqrt(VuF32::madd(acc, VuF32::ONE, p[3]))
}

/// `GameStateFinish_Update` (0x00233cd8).
pub fn game_state_finish_update(c: &mut Cpu, this: u64) -> Flow {
    let be = legacy_call(c, GET_BE, &[])?;
    legacy_call(c, GET_INTERFACE, &[be, 0])?;
    let timer = c.lw(field(this, state::TIMER)) as u32;
    if timer != 0 {
        let timer = timer.wrapping_sub(1);
        c.sw(field(this, state::TIMER), u64::from(timer));
        if timer == 0 {
            let module = module(c);
            let replay = sx(gm(c, module, |g| g.replay));
            let first = replay_state(c, replay as u32) as i32;
            if !is_playback(first as u32) {
                // The old body leaves the replay word in a0 (and 0 in a1) for the callee.
                legacy_call(c, 0x0020_cc60, &[first as i64 as u64, 0])?;
                if read(c, this, state::PHASE) != 2 {
                    finish_widget(c, 0)?;
                }
            }
        }
    }
    match c.lw(field(this, state::PHASE)) as i32 {
        0 => {
            let app = singleton(c, APP);
            let module = read(c, app, APP_MODULE);
            let mode_manager = read(c, app, APP_MODE_MANAGER) as u32;
            let ai = sx(gm(c, module, |g| g.ai));
            let count = c.read_object::<Ai, _>(ai as u32, |a| a.players_allocated);
            if c.lw(RACE_SKIP_FLAG) == 0 && count > 0 {
                // The old body loaded the limit into f20 once, before the loop: the first
                // pass after boot compares against the value from before the initialisation.
                let literal = c.lw(global(c, LIMIT_LITERAL)) as u32;
                let limit = FpuF32(c.lw(global(c, LIMIT_VALUE)) as u32);
                for index in 0..count as usize {
                    if c.lw(global(c, LIMIT_INIT)) == 0 {
                        c.sw(global(c, LIMIT_VALUE), u64::from(literal));
                        c.sw(global(c, LIMIT_INIT), 1);
                    }
                    // The old loop walked `players[index]` unbounded; past the table is a
                    // state the game never reaches.
                    let Some(player) =
                        c.read_object::<Ai, _>(ai as u32, |a| a.players.get(index).copied())
                    else {
                        c.fatal(
                            UPDATE,
                            "GameStateFinish_Update: player count past the table",
                        );
                        return Ok(());
                    };
                    // The player's `_vb$6cRider` (`+0x18`).
                    let rider = sx(vbase(c, player.wrapping_add(0x18)));
                    let object = subobject(rider, 0x6c0);
                    let (receiver, target) = method(c, object, 0, 0x10);
                    // The old body leaves the slot's receiver delta in a1.
                    let table = read(c, object, 0);
                    let delta = c.lh(field(table, 0x10));
                    let velocity = legacy_call(c, target, &[receiver, delta])?;
                    // The getter answers a pointer into the rider.
                    let velocity = velocity as u32;
                    let lanes = c.peek_at(&[velocity], |c| read_lanes(c, velocity));
                    let length = lane_length(lanes);
                    if limit.lt(FpuF32(length.0)) {
                        return Ok(());
                    }
                }
            }
            let mode = c.lb(RACE_STATE + 0x48);
            let (last_heat, locked) =
                read_game_mode_man(c, mode_manager, |m| (m.is_last_heat, m.are_results_locked));
            let skip = mode != 4 && last_heat != 0 && locked == 0;
            if skip {
                return Ok(());
            }
            script_call(c, LIST_STOP, &[0])?;
            let scripts = singleton(c, SCRIPTS);
            legacy_call(c, 0x0027_ac60, &[scripts])?;
            script_call(c, 0x0027_8f38, &[0])?;
            if (script_call(c, 0x0027_9248, &[0])? as i64) > 0 {
                c.sw(field(this, state::NEXT), 0xc);
            }
            if c.lb(RACE_STATE + 0x48) == 0 {
                let aggression = legacy_call(c, 0x0015_5a50, &[])?;
                legacy_call(c, 0x0015_5e58, &[aggression])?;
            }
            c.sw(field(this, state::PHASE), 1);
        }
        1 => {
            if script_call(c, 0x0027_91d8, &[0])? == 1 {
                return Ok(());
            }
            finish_widget(c, 1)?;
            let hud = hud(c);
            legacy_call(c, 0x001f_36d8, &[hud, 4])?;
            c.sw(field(this, state::PHASE), 2);
        }
        2 if c.lb(RACE_STATE + 0x49) == 0 && c.lb(RACE_STATE + 0x48) == 4 => {
            game_state_goto_next(c, this)?;
        }
        _ => {}
    }
    Ok(())
}

pub fn game_state_finish_exit(c: &mut Cpu, this: u64) -> Flow {
    let module = module(c);
    let views = view_manager(c, module);
    // `m_uiNumView`, read once (signed).
    let count = view_count(c, views) as i32 as i64;
    let mut index = 0i64;
    while index < count {
        let module = self::module(c);
        let views = view_manager(c, module);
        // `PlayerCamera[index]` (a view past the two cameras reads the neighbouring word).
        let camera = view_camera(c, views, index as u32);
        let camera = sx(c.read_object::<GameCamera, _>(camera, |g| g.chase_controller));
        legacy_call(c, 0x0016_2290, &[camera])?;
        index = index.wrapping_add(1);
    }
    // Both stores stay on their original sides of the script callbacks.
    c.sw(field(this, state::PHASE), 2);
    script_call(c, LIST_START, &[0, 1, 0])?;
    script_call(c, 0x0027_8de8, &[1])?;
    c.sw(field(this, state::NEXT), 7);
    Ok(())
}

fn stream_fields(c: &mut Cpu, this: u64, stream: u64, load: bool, fields: &[u32]) -> Flow {
    legacy_call(c, if load { BASE_LOAD } else { BASE_SAVE }, &[this, stream])?;
    for &offset in fields {
        let (receiver, target) = method(c, stream, 0, if load { 0x10 } else { 8 });
        legacy_call(c, target, &[receiver, subobject(this, offset), 4])?;
    }
    Ok(())
}

pub fn game_state_finish_load_state(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    stream_fields(c, this, stream, true, &[state::PHASE, state::TIMER])
}

pub fn game_state_pre_race_load_ctor(c: &mut Cpu, this: u64) -> u64 {
    c.sw(field(this, state::NEXT), 0);
    c.sw(field(this, state::VTABLE), 0x0047_d6e8);
    c.sw(global(c, GAME), 0);
    c.sw(field(this, state::VTABLE), 0x0047_d530);
    c.sw(field(this, state::NEXT), 2);
    c.sw(field(this, state::LOAD_PHASE), 4);
    c.sw(field(this, state::DELAY), 0);
    c.sw(field(this, state::PHASE), 0);
    c.sw(field(this, state::TIMER), 0);
    c.sw(field(this, state::FLAGS), 0);
    this
}

pub fn game_state_pre_race_load_load_state(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    stream_fields(
        c,
        this,
        stream,
        true,
        &[state::PHASE, state::TIMER, state::LOAD_PHASE, state::FLAGS],
    )
}

pub fn ssx_audio_system_stop_loading_screen_loop(c: &mut Cpu, this: u64, fade: FpuF32) -> Flow {
    let instance = read_audio(c, this as u32, |a| sx(a.loading_loop_handle as u32));
    if instance as i64 >= 0 {
        // `cMusicSys::_vb$10cStreamSys`, then the stream system's `_vb$12cBankManager`.
        let streams = audio_vbase(c, this as u32, SsxAudio::MUSIC_SYS_VBASE);
        let bank = sx(vbase(c, streams));
        c.f[12] = fade.0;
        legacy_call(c, 0x002a_d5f0, &[subobject(bank, 0x1d8), instance, 1])?;
        with_audio(c, this as u32, |a| a.loading_loop_handle = -1);
    }
    Ok(())
}

pub fn game_state_save_state(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    let (receiver, target) = method(c, stream, 0, 8);
    legacy_call(c, target, &[receiver, this, 4, stream])?;
    Ok(())
}

pub fn game_state_pre_race_load_save_state(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    stream_fields(
        c,
        this,
        stream,
        false,
        &[state::PHASE, state::TIMER, state::LOAD_PHASE, state::FLAGS],
    )
}

pub fn game_state_finish_save_state(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    stream_fields(c, this, stream, false, &[state::PHASE, state::TIMER])
}

/// The script engine's `mPlayingNISList` (the engine word read at each use: a list start can
/// change it).
fn playing_nis_list(c: &mut Cpu) -> (u64, i32) {
    let engine = singleton(c, SCRIPTS);
    let list = read_script_engine(c, engine as u32, |e| e.playing_nis_list);
    (engine, list)
}

pub fn game_state_pre_race_load_check_intro_script(c: &mut Cpu, this: u64) -> Flow {
    let (engine, list) = playing_nis_list(c);
    if list == 2 {
        legacy_call(c, LIST_START, &[engine, 1, 1, 1])?;
    }
    let (engine, list) = playing_nis_list(c);
    if list == 2 {
        legacy_call(c, LIST_START, &[engine, 0, 1, 1])?;
    }
    c.sw(field(this, state::TIMER), 0);
    if playing_nis_list(c).1 == 1 {
        c.sw(field(this, state::TIMER), 1);
    }
    Ok(())
}

pub fn game_state_quit_save_state(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    legacy_call(c, BASE_SAVE, &[this, stream])?;
    Ok(())
}

pub fn game_state_idle_save_state(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    legacy_call(c, BASE_SAVE, &[this, stream])?;
    Ok(())
}

pub fn game_state_pre_race_load_enter(c: &mut Cpu, this: u64, mode: u64) -> Flow {
    let be = legacy_call(c, GET_BE, &[])?;
    let race = legacy_call(c, GET_INTERFACE, &[be, 0])?;
    let be = legacy_call(c, GET_BE, &[])?;
    let player = legacy_call(c, GET_INTERFACE, &[be, 1])?;
    let ai = ai_manager(c);
    legacy_call(c, 0x0011_3b10, &[ai, 3])?;
    let hud = hud(c);
    legacy_call(c, 0x001f_36d8, &[hud, 0])?;
    legacy_call(c, 0x0014_de68, &[0])?;
    let game = singleton(c, GAME);
    let replay = sx(gm(c, game, |g| g.replay));
    let app = singleton(c, APP);
    let mode_manager = read(c, app, APP_MODE_MANAGER) as u32;
    legacy_call(c, 0x0026_f228, &[replay])?;
    let game = singleton(c, GAME);
    // `iNumberAI - iSimAI`: the computer riders that race.
    let (total, humans) = read_game_mode_man(c, mode_manager, |m| (m.number_ai, m.sim_ai));
    let count = sx((total as u32).wrapping_sub(humans as u32));
    let ai = sx(gm(c, game, |g| g.ai));
    let base = sx(c.read_object::<Ai, _>(ai as u32, |a| a.players_allocated as u32));
    legacy_call(c, 0x0014_4d98, &[race, count, game])?;
    let (receiver, target) = method(c, race, 0xc, 8);
    legacy_call(c, target, &[receiver])?;
    let mut index = 0i64;
    while index < count as i64 {
        let rider = (base as u32).wrapping_add(index as u32);
        let slot = sx(rider);
        // `iCharacters[rider]` and `iCheatCharacters[rider]`, read at the old points (each
        // before its call).
        let character = heat_word(c, mode_manager, rider, false);
        legacy_call(c, 0x0014_7338, &[player, slot, character])?;
        let board = heat_word(c, mode_manager, rider, true);
        legacy_call(c, 0x0014_73d0, &[player, slot, board])?;
        index = index.wrapping_add(1);
    }
    let (receiver, target) = method(c, player, 0xc, 8);
    legacy_call(c, target, &[receiver])?;
    if mode == 2 || (mode == 1 && c.lb(MODE) != 4) {
        script_call(c, LIST_STOP, &[0])?;
        script_call(c, 0x0027_aaf8, &[u64::from(mode == 2)])?;
        script_call(c, 0x0027_8f38, &[0])?;
    }
    c.sw(field(this, state::LOAD_PHASE), 0);
    Ok(())
}

/// A rider's character (`iCharacters`, `cheat` false) or cheat character (`iCheatCharacters`)
/// of the game-mode manager at `manager`, sign-extended as the `lw` it replaces. A rider past the
/// ten of a heat (never reached: the computer riders follow the players) reads the guest word.
fn heat_word(c: &mut Cpu, manager: u32, rider: u32, cheat: bool) -> u64 {
    let word = read_game_mode_man(c, manager, |m| {
        let row = if cheat {
            &m.cheat_characters
        } else {
            &m.characters
        };
        row.get(rider as usize).copied()
    });
    match word {
        Some(word) => sx(word as u32),
        None => {
            let row = if cheat { 0x40u32 } else { 0x18 };
            c.lw(manager
                .wrapping_add(row)
                .wrapping_add(rider.wrapping_mul(4)))
        }
    }
}

pub fn game_state_pre_race_load_exit(c: &mut Cpu, this: u64) -> Flow {
    script_call(c, LIST_STOP, &[1])?;
    let be = legacy_call(c, GET_BE, &[])?;
    legacy_call(c, GET_INTERFACE, &[be, 0])?;
    let mode = c.lb(MODE);
    if mode == 0 {
        let ai = ai_manager(c);
        legacy_call(c, 0x0012_8958, &[ai])?;
        let ai = ai_manager(c);
        legacy_call(c, 0x0012_89f0, &[ai])?;
    } else {
        let ai = ai_manager(c);
        legacy_call(c, 0x0012_8a10, &[ai])?;
        let game = singleton(c, GAME);
        let replay = sx(gm(c, game, |g| g.replay));
        legacy_call(c, 0x0026_f7b8, &[replay])?;
    }
    if mode != 4 {
        let ai = ai_manager(c);
        let (receiver, target) = method(c, ai, ai::VTABLE, 0x28);
        legacy_call(c, target, &[receiver, 3, ai])?;
        let ai = ai_manager(c);
        c.object::<Ai>(ai as u32).computers_active = 1;
    }
    let ai = ai_manager(c);
    legacy_call(c, ORDER, &[ai, 0])?;
    if mode == 0 || mode == 5 {
        let ai = ai_manager(c);
        legacy_call(c, ORDER, &[ai, 1])?;
    } else if mode != 4 {
        let ai = ai_manager(c);
        legacy_call(c, ORDER, &[ai, 2])?;
    }
    let manager = singleton(c, 0xce8);
    legacy_call(c, 0x0030_8f38, &[manager])?;
    let manager = singleton(c, 0xce8);
    legacy_call(c, 0x0030_8c60, &[manager])?;
    let ai = ai_manager(c);
    c.object::<Ai>(ai as u32).computer_actors_active = 0;
    legacy_call(c, 0x0011_3b10, &[ai, 3])?;
    legacy_call(c, 0x0014_de68, &[1])?;
    let ai = ai_manager(c);
    legacy_call(c, 0x0012_9160, &[ai])?;
    if c.lb(MULTIPLAYER) != 0 {
        let aggression = legacy_call(c, 0x0015_5a50, &[])?;
        legacy_call(c, 0x0015_5e58, &[aggression])?;
    }
    c.sw(field(this, state::TIMER), 0);
    let module = module(c);
    let views = view_manager(c, module);
    let (count, camera) = read_view_man(c, views, |v| (v.num_view, v.cameras[0]));
    if count == 1 {
        let world = gm(c, module, |g| g.world);
        let focus = c.read_object::<GameCamera, _>(camera, |g| g.stream_focus_id);
        let side = u32::from(focus == 0);
        let cache = world_cache(c, world);
        set_view_in_use(c, cache, side, false);
    }
    Ok(())
}

// --- cFELoadScreen_LoadPictures (0x00233640) ---------------------------------------------------
//
// The picture file names are formatted into an owned `Vec<u8>` (`sprintf_guest_format`, no length
// cap: the old 0x70-byte buffer is not reproduced) and lent, NUL-terminated in a `lend`
// buffer of their own size, to `FILE_loadpackz`, which only reads it. The transient `cBigFile` is
// a 0x10-byte `lend` cell lent to its register-level ctor/dtor. Not reproduced on purpose:
// event delivery at the two-player loop back edge.

const BIG_FILE_CTOR: u32 = 0x0031_68b0;
const BIG_FILE_DTOR: u32 = 0x0031_68e8;
const FILE_LOAD_PACKZ: u32 = 0x003e_2190;
const MEM_FREE: u32 = 0x0031_7e98;
const FRONT_CHAR_ID: u32 = 0x0014_7398;
const PLAYER_CHAR_ID: u32 = 0x0014_7488;
const RIDER_INDEX: u32 = 0x0014_6e98;
const PICTURE_BIG_FILE: u64 = 0x0047_bd78;
const PICTURE_NAME_FORMAT: u32 = 0x0047_bd90;
const PICTURE_TEXTURE_SET: u64 = 0x0047_bda0;
const CHAR_NAME_TABLE: u32 = 0x0044_2928;
const LOAD_OPTIONS: u32 = 0x0053_4b30;
const LOAD_OPTIONS_ALTERNATE: u32 = 0x0053_4b38;
const FIRST_SUFFIX: i32 = -0x5b8;
const PAIR_SUFFIX: i32 = -0x5b4;
const APP_INTERFACE_OWNER: u32 = 0x78;
const BIG_FILE_BYTES: u32 = 0x10;
const PACK_FLAGS: u64 = 0x0300_0100;
const SLOT_LOAD_TEXTURE: u32 = 0x170;
const PICTURE_SLOT: u32 = 0x10;

/// `|<rider name><suffix>.ssh` for character id `id` (the entry of the name table).
fn picture_name(c: &mut Cpu, id: u64, suffix: u32) -> Vec<u8> {
    let entry = c.lw(CHAR_NAME_TABLE.wrapping_add((id as u32).wrapping_shl(2))) as u32;
    sprintf_guest_format(
        c,
        PICTURE_NAME_FORMAT,
        &[Arg::GuestStr(entry), Arg::GuestStr(suffix)],
    )
}

/// Load the picture file `name`, make its texture from the file's data (`data + *(data+0x14)`,
/// read even for a null `data`), store the handle in `slot` and free the data.
fn load_picture(c: &mut Cpu, name: &[u8], slot: u32) -> Result<(), Unwound> {
    let bytes = (name.len() as u32 + 1 + 15) & !15;
    let data = lend(c, bytes, |c, buffer| {
        for (i, &byte) in name.iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), u64::from(byte));
        }
        c.sb(buffer.wrapping_add(name.len() as u32), 0);
        // `EAFile_LoadDecompressed(path, tag)` reads only a0/a1 (its adapter takes two arguments):
        // a2/a3 are zeroed so no stale lane is passed on.
        legacy_call(c, FILE_LOAD_PACKZ, &[sx(buffer), PACK_FLAGS, 0, 0])
    })?;
    let header = c.lw(field(data, 0x14));
    let graphics = singleton(c, GRAPHICS);
    let (receiver, target) = method(c, graphics, GRAPHICS_VTABLE, SLOT_LOAD_TEXTURE);
    let texture = legacy_call(
        c,
        target,
        &[
            receiver,
            sx(field(data, header as u32)),
            PICTURE_TEXTURE_SET,
            0,
            1,
            u64::MAX,
        ],
    )?;
    c.sw(slot, texture);
    if data != 0 {
        legacy_call(c, MEM_FREE, &[data])?;
    }
    Ok(())
}

/// `void cFELoadScreen_LoadPictures(cFELoadScreen* self, int type)` (0x00233640): with the
/// `0x47bd78` big file open, type 1 loads the picture of the options' rider (or the local
/// player's) into `self+0x10`; type 2 with two players loads one per player into `self+0x10` and
/// `self+0x14`.
pub fn c_fe_load_screen_load_pictures(c: &mut Cpu, this: u64, kind: u64) -> Flow {
    let be = legacy_call(c, GET_BE, &[])?;
    let players = legacy_call(c, GET_INTERFACE, &[be, 1])?;
    let be = legacy_call(c, GET_BE, &[])?;
    legacy_call(c, GET_INTERFACE, &[be, 0])?;
    lend(c, BIG_FILE_BYTES, |c, big_file| -> Flow {
        legacy_call(c, BIG_FILE_CTOR, &[sx(big_file), PICTURE_BIG_FILE, 0x100])?;
        if kind == 1 {
            let app = singleton(c, APP);
            let owner = read(c, app, APP_INTERFACE_OWNER);
            legacy_call(c, GET_INTERFACE, &[owner, 7])?;
            let options = c.lw(LOAD_OPTIONS);
            let id = if options != 0 {
                let alternate = c.lw(LOAD_OPTIONS_ALTERNATE);
                legacy_call(c, FRONT_CHAR_ID, &[players, u64::from(alternate == 0)])?
            } else {
                let rider = legacy_call(c, RIDER_INDEX, &[players, 0])?;
                legacy_call(c, FRONT_CHAR_ID, &[players, rider])?
            };
            let suffix = c.lw(global(c, FIRST_SUFFIX)) as u32;
            let name = picture_name(c, id, suffix);
            load_picture(c, &name, field(this, PICTURE_SLOT))?;
        } else if kind == 2 && c.lb(MULTIPLAYER) == 2 {
            for player in 0..2u32 {
                let id = legacy_call(c, PLAYER_CHAR_ID, &[players, u64::from(player)])?;
                let suffix = c.lw(global(c, PAIR_SUFFIX)) as u32;
                let name = picture_name(c, id, suffix);
                load_picture(c, &name, field(this, PICTURE_SLOT + 4 * player))?;
            }
        }
        legacy_call(c, BIG_FILE_DTOR, &[sx(big_file), 2])?;
        Ok(())
    })
}

pub fn game_module_request_overlay_state_global(c: &mut Cpu, requested: u64) -> Flow {
    let game = singleton(c, GAME);
    legacy_call(c, 0x0023_1278, &[game, requested])?;
    Ok(())
}

pub fn game_state_load_state(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    let (receiver, target) = method(c, stream, 0, 0x10);
    legacy_call(c, target, &[receiver, this, 4, stream])?;
    Ok(())
}

pub fn game_state_quit_load_state(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    legacy_call(c, BASE_LOAD, &[this, stream])?;
    Ok(())
}

pub fn game_state_idle_load_state(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    legacy_call(c, BASE_LOAD, &[this, stream])?;
    Ok(())
}

pub fn game_state_quit_exit() {}

pub fn ai_set_rider_order_mode_adapter(c: &mut Cpu) {
    let (this, mode) = (abi::arg64(c, 0), abi::arg64(c, 1));
    ai_set_rider_order_mode(c, this, mode);
    abi::ret(c);
}

pub fn game_state_finish_ctor_adapter(c: &mut Cpu) {
    adapt(c, game_state_finish_ctor_adapter_entry)
}

fn game_state_finish_ctor_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(game_state_finish_ctor(c, this)))
}

pub fn game_state_pre_race_load_ctor_adapter(c: &mut Cpu) {
    adapt(c, game_state_pre_race_load_ctor_adapter_entry)
}

fn game_state_pre_race_load_ctor_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(game_state_pre_race_load_ctor(c, this)))
}

pub fn c_fe_load_screen_render_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let this = abi::arg64(c, 0);
    if let Ok(result) = c_fe_load_screen_render(c, this) {
        c.g[V0][0] = u64::from(result);
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

pub fn c_fe_load_screen_enter_adapter(c: &mut Cpu) {
    adapt(c, c_fe_load_screen_enter_adapter_entry)
}

fn c_fe_load_screen_enter_adapter_entry(c: &mut Cpu, _: &Args) -> Done {
    let _arguments = ();
    c_fe_load_screen_enter(c)?;
    Ok(Out::VOID)
}

pub fn c_fe_load_screen_update_adapter(c: &mut Cpu) {
    adapt(c, c_fe_load_screen_update_adapter_entry)
}

fn c_fe_load_screen_update_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0),);
    c_fe_load_screen_update(c, _arguments.0)?;
    Ok(Out::VOID)
}

pub fn game_state_goto_next_adapter(c: &mut Cpu) {
    adapt(c, game_state_goto_next_adapter_entry)
}

fn game_state_goto_next_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0),);
    game_state_goto_next(c, _arguments.0)?;
    Ok(Out::VOID)
}

pub fn c_fe_load_screen_load_pictures_adapter(c: &mut Cpu) {
    adapt(c, c_fe_load_screen_load_pictures_adapter_entry)
}

fn c_fe_load_screen_load_pictures_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    c_fe_load_screen_load_pictures(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_quit_enter_adapter(c: &mut Cpu) {
    adapt(c, game_state_quit_enter_adapter_entry)
}

fn game_state_quit_enter_adapter_entry(c: &mut Cpu, _: &Args) -> Done {
    let _arguments = ();
    game_state_quit_enter(c)?;
    Ok(Out::VOID)
}

pub fn game_state_finish_enter_adapter(c: &mut Cpu) {
    adapt(c, game_state_finish_enter_adapter_entry)
}

fn game_state_finish_enter_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0),);
    game_state_finish_enter(c, _arguments.0)?;
    Ok(Out::VOID)
}

pub fn game_state_finish_update_adapter(c: &mut Cpu) {
    adapt(c, game_state_finish_update_adapter_entry)
}

fn game_state_finish_update_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0),);
    game_state_finish_update(c, _arguments.0)?;
    Ok(Out::VOID)
}

pub fn game_state_finish_exit_adapter(c: &mut Cpu) {
    adapt(c, game_state_finish_exit_adapter_entry)
}

fn game_state_finish_exit_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0),);
    game_state_finish_exit(c, _arguments.0)?;
    Ok(Out::VOID)
}

pub fn game_state_finish_load_state_adapter(c: &mut Cpu) {
    adapt(c, game_state_finish_load_state_adapter_entry)
}

fn game_state_finish_load_state_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    game_state_finish_load_state(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_pre_race_load_load_state_adapter(c: &mut Cpu) {
    adapt(c, game_state_pre_race_load_load_state_adapter_entry)
}

fn game_state_pre_race_load_load_state_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    game_state_pre_race_load_load_state(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_save_state_adapter(c: &mut Cpu) {
    adapt(c, game_state_save_state_adapter_entry)
}

fn game_state_save_state_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    game_state_save_state(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_pre_race_load_save_state_adapter(c: &mut Cpu) {
    adapt(c, game_state_pre_race_load_save_state_adapter_entry)
}

fn game_state_pre_race_load_save_state_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    game_state_pre_race_load_save_state(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_finish_save_state_adapter(c: &mut Cpu) {
    adapt(c, game_state_finish_save_state_adapter_entry)
}

fn game_state_finish_save_state_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    game_state_finish_save_state(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_pre_race_load_check_intro_script_adapter(c: &mut Cpu) {
    adapt(c, game_state_pre_race_load_check_intro_script_adapter_entry)
}

fn game_state_pre_race_load_check_intro_script_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0),);
    game_state_pre_race_load_check_intro_script(c, _arguments.0)?;
    Ok(Out::VOID)
}

pub fn game_state_quit_save_state_adapter(c: &mut Cpu) {
    adapt(c, game_state_quit_save_state_adapter_entry)
}

fn game_state_quit_save_state_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    game_state_quit_save_state(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_idle_save_state_adapter(c: &mut Cpu) {
    adapt(c, game_state_idle_save_state_adapter_entry)
}

fn game_state_idle_save_state_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    game_state_idle_save_state(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_pre_race_load_enter_adapter(c: &mut Cpu) {
    adapt(c, game_state_pre_race_load_enter_adapter_entry)
}

fn game_state_pre_race_load_enter_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    game_state_pre_race_load_enter(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_pre_race_load_exit_adapter(c: &mut Cpu) {
    adapt(c, game_state_pre_race_load_exit_adapter_entry)
}

fn game_state_pre_race_load_exit_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0),);
    game_state_pre_race_load_exit(c, _arguments.0)?;
    Ok(Out::VOID)
}

pub fn game_state_load_state_adapter(c: &mut Cpu) {
    adapt(c, game_state_load_state_adapter_entry)
}

fn game_state_load_state_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    game_state_load_state(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_quit_load_state_adapter(c: &mut Cpu) {
    adapt(c, game_state_quit_load_state_adapter_entry)
}

fn game_state_quit_load_state_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    game_state_quit_load_state(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_idle_load_state_adapter(c: &mut Cpu) {
    adapt(c, game_state_idle_load_state_adapter_entry)
}

fn game_state_idle_load_state_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let _arguments = (a.d(0), a.d(1));
    game_state_idle_load_state(c, _arguments.0, _arguments.1)?;
    Ok(Out::VOID)
}

pub fn game_state_quit_exit_adapter(c: &mut Cpu) {
    game_state_quit_exit();
    abi::ret(c);
}

pub fn game_module_request_overlay_state_global_adapter(c: &mut Cpu) {
    adapt(c, game_module_request_overlay_state_global_adapter_entry)
}

fn game_module_request_overlay_state_global_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let requested = a.d(1);
    game_module_request_overlay_state_global(c, requested)?;
    Ok(Out::VOID)
}

pub fn ssx_audio_system_stop_loading_screen_loop_adapter(c: &mut Cpu) {
    adapt(c, ssx_audio_system_stop_loading_screen_loop_adapter_entry)
}

fn ssx_audio_system_stop_loading_screen_loop_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let fade = a.f(0);
    ssx_audio_system_stop_loading_screen_loop(c, this, fade)?;
    Ok(Out::VOID)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::hold_live;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, SP, T0, T1};
    use ssx3_game_base::difftest::{self, fakes};
    use ssx3_game_base::gamemode::GameModeMan;
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::replay::adopt_replay;
    use ssx3_game_base::script_engine::ScriptEngine;
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::view_man::GameViewMan;
    use ssx3_game_base::world::World;

    const DATA: u32 = 0x0108_0000;
    /// The replay (its state word is read): its own part, clear of the other fixture objects.
    const REPLAY: u32 = DATA + 0x3d000;
    const GATE: u32 = DATA + 0xf000;
    const MAGIC: u32 = 0x4e31_3404;
    const THIS: u32 = DATA + 0x10000;
    const STREAM: u32 = DATA + 0x10100;
    const AI: u32 = DATA + 0x11000;
    const RIDER: u32 = DATA + 0x12000;
    const MODULE: u32 = DATA + 0x14000;
    const APP_A: u32 = DATA + 0x15000;
    const APP_B: u32 = DATA + 0x15400;
    const GAME_A: u32 = DATA + 0x15800;
    const GAME_B: u32 = DATA + 0x15c00;
    const MANAGER: u32 = DATA + 0x16000;
    const HUD: u32 = DATA + 0x16400;
    const UI: u32 = DATA + 0x16800;
    const RIDERS: u32 = DATA + 0x16c00;
    const OPTIONAL: u32 = DATA + 0x17000;
    const GRAPHICS_A: u32 = DATA + 0x18000;
    const GRAPHICS_B: u32 = DATA + 0x20000;
    const RACE: u32 = DATA + 0x29000;
    const PLAYER: u32 = DATA + 0x29100;
    const ENGINE: u32 = DATA + 0x2a000;
    const AUDIO_OBJECT: u32 = DATA + 0x2b000;
    const BANK_POINTER: u32 = DATA + 0x31800;
    const SCRIPTS_A: u32 = DATA + 0x31c00;
    const SCRIPTS_B: u32 = DATA + 0x32400;
    const CONTROL: u32 = DATA + 0x32c00;
    const CASE: u32 = CONTROL;
    const CALL_COUNT: u32 = CONTROL + 4;
    const UNWIND_AT: u32 = CONTROL + 8;
    const ENTRY: u32 = CONTROL + 0xc;
    const RESULT: u32 = CONTROL + 0x10;
    const BE: u32 = CONTROL + 0x40;
    const JOURNAL: u32 = DATA + 0x34000;
    // GameStateFinish_Update fixture objects.
    const WIDGET: u32 = DATA + 0x38000;
    const WIDGET_TABLE: u32 = DATA + 0x38100;
    const PLAYER_OBJECT: u32 = DATA + 0x38200;
    const POSITION_TABLE: u32 = DATA + 0x38300;
    /// The position (a row of its matrix) and the velocity of a rider.
    const RIDER_POSITION: u32 = 0x1d0;
    const RIDER_VELOCITY: u32 = 0x1e0;
    const RIDER_OBJECT: u32 = DATA + 0x40000;
    const WIDGET_SLOT: u32 = 0x0030_8f38;
    const POSITION_SLOT: u32 = 0x0016_2290;
    const TEXTURE_CREATE: u32 = 0x0037_c8c0;
    const PICTURE_DATA: u32 = DATA + 0x3a000;
    const STREAM_TABLE_A: u32 = DATA + 0x3c000;
    const STREAM_TABLE_B: u32 = DATA + 0x3c100;
    const AI_TABLE: u32 = DATA + 0x3c200;
    const RACE_TABLE: u32 = DATA + 0x3c300;
    const PLAYER_TABLE: u32 = DATA + 0x3c400;
    const GRAPHICS_TABLE: u32 = DATA + 0x3c600;
    const STREAM_WRITE: u32 = 8;
    const STREAM_READ: u32 = 0x10;
    const INTERFACE_COMMIT: u32 = 8;
    const WRITE_WORDS: u32 = 0x0026_e9d0;
    const READ_WORDS: u32 = 0x0026_ea20;

    /// Pseudo-random fixture bits of a seed (the update test varies many independent branches).
    fn mix(seed: u32) -> u32 {
        seed.wrapping_mul(0x9e37_79b1).rotate_left(11) ^ seed.wrapping_mul(0x85eb_ca6b)
    }

    macro_rules! fake_callees {
        ($($name:ident: $address:expr => $segment:ident::$slot:ident, $old:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(
                            c);
                    }
                    fake(c, $address);
                }
            )*

            fn install() {
                $(
                    fakes::hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$segment::$slot)),
                        $name);
                )*
            }
        };
    }

    fake_callees! {
        f00113b10: 0x00113b10 => s00::OVERRIDE_00113B10, f_00113b10__generated;
        f00128958: 0x00128958 => s00::OVERRIDE_00128958, f_00128958__generated;
        f001289f0: 0x001289f0 => s00::OVERRIDE_001289F0, f_001289f0__generated;
        f00128a10: 0x00128a10 => s00::OVERRIDE_00128A10, f_00128a10__generated;
        f00128a48: 0x00128a48 => s00::OVERRIDE_00128A48, f_00128a48__generated;
        f00129160: 0x00129160 => s00::OVERRIDE_00129160, f_00129160__generated;
        f00129768: 0x00129768 => s00::OVERRIDE_00129768, f_00129768__generated;
        f00144928: 0x00144928 => s01::OVERRIDE_00144928, f_00144928__generated;
        f00144d98: 0x00144d98 => s01::OVERRIDE_00144D98, f_00144d98__generated;
        f001459b8: 0x001459b8 => s01::OVERRIDE_001459B8, f_001459b8__generated;
        f00147338: 0x00147338 => s01::OVERRIDE_00147338, f_00147338__generated;
        f001473d0: 0x001473d0 => s01::OVERRIDE_001473D0, f_001473d0__generated;
        f0014dc80: 0x0014dc80 => s01::OVERRIDE_0014DC80, f_0014dc80__generated;
        f0014dd58: 0x0014dd58 => s01::OVERRIDE_0014DD58, f_0014dd58__generated;
        f0014de68: 0x0014de68 => s01::OVERRIDE_0014DE68, f_0014de68__generated;
        f00155a50: 0x00155a50 => s01::OVERRIDE_00155A50, f_00155a50__generated;
        f00155e58: 0x00155e58 => s01::OVERRIDE_00155E58, f_00155e58__generated;
        f00162290: 0x00162290 => s01::OVERRIDE_00162290, f_00162290__generated;
        f001f36c0: 0x001f36c0 => s04::OVERRIDE_001F36C0, f_001f36c0__generated;
        f001f36d8: 0x001f36d8 => s04::OVERRIDE_001F36D8, f_001f36d8__generated;
        f0020cc60: 0x0020cc60 => s05::OVERRIDE_0020CC60, f_0020cc60__generated;
        f00317670: 0x00317670 => s10::OVERRIDE_00317670, f_00317670__generated;
        f0039f9d8: 0x0039f9d8 => s13::OVERRIDE_0039F9D8, f_0039f9d8__generated;
        f0027ac60: 0x0027ac60 => s07::OVERRIDE_0027AC60, f_0027ac60__generated;
        f00279248: 0x00279248 => s07::OVERRIDE_00279248, f_00279248__generated;
        f002791d8: 0x002791d8 => s07::OVERRIDE_002791D8, f_002791d8__generated;
        f00228238: 0x00228238 => s05::OVERRIDE_00228238, f_00228238__generated;
        f00231250: 0x00231250 => s06::OVERRIDE_00231250, f_00231250__generated;
        f00231278: 0x00231278 => s06::OVERRIDE_00231278, f_00231278__generated;
        f00231cb0: 0x00231cb0 => s06::OVERRIDE_00231CB0, f_00231cb0__generated;
        f00231d60: 0x00231d60 => s06::OVERRIDE_00231D60, f_00231d60__generated;
        f00233af0: 0x00233af0 => s06::OVERRIDE_00233AF0, f_00233af0__generated;
        f00233b28: 0x00233b28 => s06::OVERRIDE_00233B28, f_00233b28__generated;
        f00244880: 0x00244880 => s06::OVERRIDE_00244880, f_00244880__generated;
        f0026e9d0: 0x0026e9d0 => s07::OVERRIDE_0026E9D0, f_0026e9d0__generated;
        f0026ea20: 0x0026ea20 => s07::OVERRIDE_0026EA20, f_0026ea20__generated;
        f0026f228: 0x0026f228 => s07::OVERRIDE_0026F228, f_0026f228__generated;
        f0026f7b8: 0x0026f7b8 => s07::OVERRIDE_0026F7B8, f_0026f7b8__generated;
        f0026fa50: 0x0026fa50 => s07::OVERRIDE_0026FA50, f_0026fa50__generated;
        f00278de8: 0x00278de8 => s07::OVERRIDE_00278DE8, f_00278de8__generated;
        f00278f38: 0x00278f38 => s07::OVERRIDE_00278F38, f_00278f38__generated;
        f00278f68: 0x00278f68 => s07::OVERRIDE_00278F68, f_00278f68__generated;
        f002790a0: 0x002790a0 => s07::OVERRIDE_002790A0, f_002790a0__generated;
        f0027aaf8: 0x0027aaf8 => s07::OVERRIDE_0027AAF8, f_0027aaf8__generated;
        f0028b180: 0x0028b180 => s07::OVERRIDE_0028B180, f_0028b180__generated;
        f0028f768: 0x0028f768 => s07::OVERRIDE_0028F768, f_0028f768__generated;
        f002ad5f0: 0x002ad5f0 => s08::OVERRIDE_002AD5F0, f_002ad5f0__generated;
        f00308c60: 0x00308c60 => s10::OVERRIDE_00308C60, f_00308c60__generated;
        f00308f38: 0x00308f38 => s10::OVERRIDE_00308F38, f_00308f38__generated;
        f00369ff8: 0x00369ff8 => s12::OVERRIDE_00369FF8, f_00369ff8__generated;
        f00377a10: 0x00377a10 => s12::OVERRIDE_00377A10, f_00377a10__generated;
        f00395f60: 0x00395f60 => s13::OVERRIDE_00395F60, f_00395f60__generated;
        f00397df8: 0x00397df8 => s13::OVERRIDE_00397DF8, f_00397df8__generated;
        f00398038: 0x00398038 => s13::OVERRIDE_00398038, f_00398038__generated;
        f0039f840: 0x0039f840 => s13::OVERRIDE_0039F840, f_0039f840__generated;
        f00146e98: 0x00146e98 => s01::OVERRIDE_00146E98, f_00146e98__generated;
        f00147398: 0x00147398 => s01::OVERRIDE_00147398, f_00147398__generated;
        f00147488: 0x00147488 => s01::OVERRIDE_00147488, f_00147488__generated;
        f003168b0: 0x003168b0 => s10::OVERRIDE_003168B0, f_003168b0__generated;
        f003168e8: 0x003168e8 => s10::OVERRIDE_003168E8, f_003168e8__generated;
        f00317e98: 0x00317e98 => s10::OVERRIDE_00317E98, f_00317e98__generated;
        f0037c8c0: 0x0037c8c0 => s12::OVERRIDE_0037C8C0, f_0037c8c0__generated;
        f003e2190: 0x003e2190 => s14::OVERRIDE_003E2190, f_003e2190__generated;
        f00417828: 0x00417828 => s15::OVERRIDE_00417828, f_00417828__generated;
    }

    // Supplemental whole-word journals for established callee inputs. The raw
    // log is retained except for the caller-local, proved no-read pairs below.
    fn consumed(target: u32) -> &'static [usize] {
        match target {
            0x0014_7338 | 0x0014_73d0 => &[A1, A2],
            0x0014_dd58 | 0x0014_4d98 | 0x0027_aaf8 | BIG_FILE_DTOR => &[A1],
            // The stack buffers (a0 of the big file and file calls, the data/texture receiver
            // lanes) differ between the two sides; the file name is journalled by `fake`.
            BIG_FILE_CTOR => &[A1, A2],
            FRONT_CHAR_ID | PLAYER_CHAR_ID | RIDER_INDEX => &[A0, A1],
            FILE_LOAD_PACKZ => &[A1],
            MEM_FREE => &[A0],
            TEXTURE_CREATE => &[A1, A2, A3, T0, T1],
            0x0023_1278 | BASE_SAVE | BASE_LOAD | 0x0012_8a48 | 0x0012_9768 | 0x001f_36c0
            | 0x001f_36d8 | LIST_STOP | 0x0011_3b10 | 0x0027_8de8 | 0x0027_8f38 => &[A0, A1],
            LIST_START | REQUEST_STATE => &[A0, A1, A2, A3],
            0x0026_e9d0 | 0x0026_ea20 | 0x002a_d5f0 => &[A0, A1, A2],
            0x0039_7df8 | 0x0039_8038 | 0x0023_1cb0 | 0x0023_1d60 | 0x0039_5f60 | 0x0039_f840
            | 0x0024_4880 | 0x0016_2290 | 0x0026_fa50 | 0x0026_f228 | 0x0026_f7b8 | 0x0014_de68
            | 0x0037_7a10 | 0x0012_8958 | 0x0012_89f0 | 0x0012_8a10 | 0x0012_9160 | 0x0030_8c60
            | 0x0030_8f38 | SNAPSHOT_TEXTURES | APP_LOAD_MENU | START_LOADING_LOOP => &[A0],
            _ => &[],
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        // The typed picture loader formats the file name natively: the old side runs the real
        // `sprintf` folded away (its effect is the name bytes, journalled at the file load).
        if target == 0x0041_7828 {
            return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
        let case = c.bus.read32(CASE);
        let update = c.bus.read32(ENTRY) == UPDATE;
        let h = mix(case);
        let index = c.bus.read32(CALL_COUNT);
        assert!(index < 128, "unbounded loading-screen fixture");
        let record = JOURNAL + index * 0x80;
        c.bus.write32(CALL_COUNT, index + 1);
        c.bus.write32(record, target);
        let registers: &[usize] = if update {
            match target {
                WIDGET_SLOT | 0x001f_36d8 => &[A0, A1, A2, A3],
                FIND_STATE | LIST_STOP | 0x0027_8f38 | 0x0027_9248 | 0x0027_91d8 => &[A0, A1],
                STR_HASH | 0x0027_ac60 | 0x0015_5e58 | POSITION_SLOT => &[A0],
                _ => &[],
            }
        } else {
            consumed(target)
        };
        for &register in registers {
            c.bus
                .write64(record + 8 + (register - A0) as u32 * 8, c.g[register][0]);
        }
        if target == 0x002a_d5f0 {
            c.bus.write32(record + 0x50, c.f[12]);
        }
        if c.bus.read32(ENTRY) == 0x0023_38c8
            && matches!(
                target,
                SNAPSHOT_TEXTURES | APP_LOAD_MENU | AUDIO | START_LOADING_LOOP
            )
        {
            let flag = c.bus.read32(global(c, 0x1234));
            let first_color = c.bus.read32(GRAPHICS_A + 0x6ae0);
            let second_color = c.bus.read32(GRAPHICS_B + 0x6ae0);
            c.bus.write32(record + 0x60, flag);
            c.bus.write32(record + 0x64, first_color);
            c.bus.write32(record + 0x68, second_color);
        }

        if target == FILE_LOAD_PACKZ {
            // Journal the file name the loader was given (a stack buffer).
            let name = c.g[A0][0] as u32;
            for i in 0..0x30u32 {
                let byte = c.bus.read8(name.wrapping_add(i));
                c.bus.write8(record + 0x40 + i, byte);
                if byte == 0 {
                    break;
                }
            }
        }
        let result = match target {
            FRONT_CHAR_ID | PLAYER_CHAR_ID => u64::from((h >> 3 ^ index) % 6),
            RIDER_INDEX => u64::from((h >> 5) & 1),
            FILE_LOAD_PACKZ => {
                if h & 0x30 == 0 {
                    0
                } else {
                    u64::from(PICTURE_DATA + 0x100 * (index & 1))
                }
            }
            TEXTURE_CREATE => u64::from(0xa000 + index),
            GET_BE => u64::from(BE),
            GET_INTERFACE => u64::from(if c.g[A1][0] == 0 { RACE } else { PLAYER }),
            AUDIO => u64::from(AUDIO_OBJECT),
            0x0039_5f60 => u64::from(case % 3 != 0),
            0x0023_1d60 => u64::from(case & 1 != 0),
            STR_HASH if update => 0x1234_5678,
            FIND_STATE if update => u64::from(if h & 1 != 0 { WIDGET } else { 0 }),
            0x0027_91d8 if update => u64::from(h >> 1 & 1),
            0x0027_9248 if update => [0, 1, u64::MAX, 5][(h >> 2 & 3) as usize],
            0x0015_5a50 if update => 0x1357,
            POSITION_SLOT if update => {
                u64::from(RIDER_OBJECT + 0x1000 * ((c.g[A0][0] as u32 >> 12) & 1) + RIDER_VELOCITY)
            }
            _ => 0,
        };

        if case & 0x10 != 0 {
            match target {
                SNAPSHOT_TEXTURES => c.sw(global(c, APP), u64::from(APP_B)),
                APP_LOAD_MENU => c.sw(global(c, GRAPHICS), u64::from(GRAPHICS_B)),
                0x0023_1d60 => {
                    c.sw(global(c, GRAPHICS), u64::from(GRAPHICS_B));
                }
                LIST_START => {
                    c.sw(global(c, SCRIPTS), u64::from(SCRIPTS_B));
                    difftest::store32(c, SCRIPTS_A + SCRIPT_PHASE, 1);
                }
                BASE_SAVE | BASE_LOAD => c.sw(STREAM, u64::from(STREAM_TABLE_B)),
                _ => {}
            }
        }
        if target == 0x0026_ea20 {
            let destination = c.g[A1][0] as u32;
            let value = if destination == STREAM {
                if case & 1 == 0 {
                    STREAM_TABLE_A
                } else {
                    STREAM_TABLE_B
                }
            } else {
                case.wrapping_mul(0x10201) ^ index
            };
            c.bus.write32(destination, value);
        }
        fakes::fake_call(c, target);
        c.g[V0][0] = result;
        if c.bus.read32(UNWIND_AT) == index + 1 {
            c.pc = 0xdead_0000 | ((index + 1) << 4);
        }
    }

    /// The method tables of the fixture's objects. A slot holds what is added to the object and
    /// the function; the added offsets differ, so that a method of the wrong table shows.
    fn method_tables(c: &mut Cpu) {
        for (table, slot, delta, function) in [
            (STREAM_TABLE_A, STREAM_WRITE, 0x18, WRITE_WORDS),
            (STREAM_TABLE_A, STREAM_READ, -0x10, READ_WORDS),
            (STREAM_TABLE_B, STREAM_WRITE, -0x20, WRITE_WORDS),
            (STREAM_TABLE_B, STREAM_READ, 0x28, READ_WORDS),
            (AI_TABLE, 0x28, 8, 0x0012_9768),
            (RACE_TABLE, INTERFACE_COMMIT, 0x10, 0x0014_4928),
            (PLAYER_TABLE, INTERFACE_COMMIT, -8, 0x0014_59b8),
            (GRAPHICS_TABLE, 0x78, 0, SET_CLEAR_COLOR),
            (GRAPHICS_TABLE, 0x88, 0x30, 0x0039_5f60),
            (GRAPHICS_TABLE, 0xa0, -0x18, 0x0037_7a10),
            (GRAPHICS_TABLE, SLOT_LOAD_TEXTURE, 0x20, TEXTURE_CREATE),
        ] {
            c.sh(table + slot, sx(delta as u32));
            c.sw(table + slot + 4, u64::from(function));
        }
    }

    fn setup(c: &mut Cpu, case: u32, entry: u32) {
        install();
        difftest::elf_image(c);
        method_tables(c);
        c.g[GP][0] = u64::from(difftest::GAME_GP);
        c.g[SP][0] = u64::from(difftest::SP);
        c.g[RA][0] = u64::from(difftest::RA);
        c.g[A0][0] = u64::from(THIS) | (u64::from(case & 1) << 40);
        c.g[A1][0] = u64::from(STREAM);
        c.g[A2][0] = 0x1234_5678_89ab_cdef;
        c.g[A3][0] = 0xfedc_ba98_7654_3210;
        c.f[12] = [0, 0x3f80_0000, 0x3f00_0000, 0x8000_0000][case as usize % 4];
        c.f[13] = 0x3e80_0000;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CASE, case);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(ENTRY, entry);
        c.bus
            .write32(UNWIND_AT, if case & 0x20 != 0 { case % 11 + 1 } else { 0 });
        c.sw(THIS, 7);
        c.sw(THIS + state::DELAY, 0xffff_fffd);
        c.sw(THIS + state::PHASE, u64::from(case % 4));
        c.sw(THIS + state::TIMER, u64::from(case % 3));
        c.sw(THIS + state::LOAD_PHASE, u64::from(case % 6));
        if matches!(entry, 0x0023_39f8 | 0x0023_3a70) {
            c.sw(
                THIS + screen::ENGINE,
                u64::from(if case % 4 == 0 { 0 } else { ENGINE }),
            );
        }
        c.sw(
            STREAM,
            u64::from(if case & 1 == 0 {
                STREAM_TABLE_A
            } else {
                STREAM_TABLE_B
            }),
        );

        c.sw(global(c, APP), u64::from(APP_A));
        c.sw(global(c, GAME), u64::from(GAME_A));
        c.sw(global(c, GRAPHICS), u64::from(GRAPHICS_A));
        c.sw(global(c, SCRIPTS), u64::from(SCRIPTS_A));
        c.sw(
            global(c, FINISH),
            u64::from(if case & 1 == 0 { 0 } else { OPTIONAL }),
        );
        c.sw(global(c, 0xce8), u64::from(MANAGER));
        c.sb(MODE, u64::from(case % 7));
        c.sb(MULTIPLAYER, u64::from((case >> 1) & 1));
        for app in [APP_A, APP_B] {
            c.sw(app + APP_MODULE, u64::from(MODULE));
            c.sw(app + APP_MODE_MANAGER, u64::from(MANAGER));
        }
        for game in [GAME_A, GAME_B, MODULE] {
            c.sw(game + GAME_AI, u64::from(AI));
            c.sw(game + GAME_REPLAY, u64::from(REPLAY));
            c.sw(game + GAME_UI, u64::from(UI));
        }
        c.sw(MODULE + MODULE_RIDERS, u64::from(RIDERS));
        c.sw(MODULE + MODULE_HUD, u64::from(HUD));
        c.sw(MODULE + 0x10, u64::from(CONTROL + 0x84));
        c.sw(CONTROL + 0x84, u64::from(OPTIONAL + 0x100));
        hold_live::<World>(c, CONTROL + 0x84);
        c.sw(MANAGER + 0x10, 3);
        c.sw(MANAGER + 0x14, 1);
        for index in 0..4 {
            c.sw(
                MANAGER + 0x18 + index * 4,
                u64::from(0x8000_0000u32.wrapping_add(index)),
            );
            c.sw(MANAGER + 0x40 + index * 4, u64::from(10 + index));
            c.sw(
                AI + ai::RIDERS + index * 4,
                u64::from(RIDER + index * 0x100),
            );
            c.sw(RIDERS + 4 + index * 4, u64::from(RIDER + index * 0x100));
            c.sw(RIDER + index * 0x100 + 0xa8, u64::from(MANAGER));
            c.sw(RIDER + index * 0x100 + 0xb0, u64::from(case & 1));
        }
        c.sw(
            RIDERS + 0x10,
            if case & 8 == 0 {
                u64::from(case % 4)
            } else {
                u64::MAX
            },
        );
        c.sw(AI + ai::COUNT, u64::from(case % 4));
        c.sw(AI + ai::HUMANS, u64::from(case % 3));
        c.sw(AI + ai::VTABLE, u64::from(AI_TABLE));
        for graphics in [GRAPHICS_A, GRAPHICS_B] {
            c.sw(graphics + GRAPHICS_VTABLE, u64::from(GRAPHICS_TABLE));
        }
        c.sw(RACE + 0xc, u64::from(RACE_TABLE));
        c.sw(PLAYER + 0xc, u64::from(PLAYER_TABLE));
        for scripts in [SCRIPTS_A, SCRIPTS_B] {
            c.sw(scripts + SCRIPT_PHASE, u64::from(case % 3));
        }
        if case & 0x10 != 0 {
            c.sw(SCRIPTS_B + SCRIPT_PHASE, 1);
        }
        c.sw(
            AUDIO_OBJECT + 0x62a8,
            if case % 3 == 0 {
                u64::MAX
            } else {
                u64::from(case)
            },
        );
        c.sw(AUDIO_OBJECT + 0x118, u64::from(BANK_POINTER));
        c.sw(BANK_POINTER, u64::from(BANK_POINTER + 0x10));
        if case & 8 != 0
            && matches!(
                entry,
                0x0023_3af0
                    | 0x0023_3b28
                    | 0x0023_3b90
                    | 0x0023_3bb0
                    | 0x0023_3bd0
                    | 0x0023_3bf0
                    | 0x0023_40b8
                    | 0x0023_4120
                    | 0x0023_4990
                    | 0x0023_4a30
            )
        {
            c.g[A0][0] = u64::from(STREAM) | (u64::from(case & 1) << 40);
        }
        c.pc = entry;
    }

    fn boundary_log(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let ignored: &[usize] = match (c.bus.read32(ENTRY), call[0] as u32) {
            // Both the installed ui.rs owner and generated 00397df8 overwrite
            // a1 with the graphics singleton before reading it. Render then
            // reloads graphics and explicitly supplies the next call's a1.
            (0x0023_39f8, 0x0039_7df8) => &[2],
            // camera_5::chase_cam_controller_restore_default_algorithm loads
            // the stored algorithm before its first edge. The next iteration
            // replaces the index scratch; the final ListStart supplies a1.
            (0x0023_4008, 0x0016_2290) => &[2],
            _ => return fakes::Map::Keep,
        };
        let mut record = *call;
        for &index in ignored {
            record[index] = 0;
        }
        // Change only the comparison record. In particular, a preserving fake
        // must return each side's own lanes to its real caller continuation.
        fakes::Map::As(record)
    }

    fn boundary(typed: GuestFn, entry: u32, setup_extra: impl Fn(&mut Cpu, u32)) {
        std::thread_local! {
            static CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        }
        fn map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
            CALLS.with(|count| count.set(count.get() + 1));
            boundary_log(c, call)
        }
        CALLS.with(|count| count.set(0));
        fakes::boundary_mapped(
            typed,
            64,
            &|c, seed| {
                setup(c, seed, entry);
                setup_extra(c, seed);
            },
            map,
            &[],
        );
        // Preserve boundary()'s minimum-call assertion (both sides are counted).
        CALLS.with(|count| assert!(count.get() >= 32, "fake calls {}", count.get()));
    }

    macro_rules! call_boundary {
        ($test:ident, $entry:expr, $old:ident, $typed:ident) => {
            #[test]
            fn $test() {
                boundary($typed, $entry, |_, _| {});
            }
        };
    }

    #[test]
    fn boundary_ai_set_rider_order_mode() {
        fakes::boundary_mapped(
            ai_set_rider_order_mode_adapter,
            24,
            &|c, seed| {
                setup(c, seed, 0x0012_8a48);
                c.g[A0][0] = u64::from(AI) | (u64::from(seed & 1) << 40);
                c.g[A1][0] = [0, 1, 0x8000_0000_0000_0000][seed as usize % 3];
                c.sw(
                    AI + ai::COUNT,
                    match seed % 4 {
                        0 => u64::MAX,
                        1 => 0,
                        2 => 1,
                        _ => 3,
                    },
                );
                // The old fixture aliased rider 0's order word onto the count word
                // (`seed & 4`); a typed `Ai` owns its count, so the alias is not a state any
                // more. Seeds with that bit now give rider 0 the same address as rider 1.
                if seed & 4 != 0 {
                    let rider1 = c.lw(AI + ai::RIDERS + 4);
                    c.sw(AI + ai::RIDERS, rider1);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `cFELoadScreen_LoadPictures`: type 1 (options on/off, alternate on/off, with and without
    /// the picture data), type 2 with one and two players, another type; unwinding callees.
    /// Not reached: a name past the old 0x70-byte buffer (the names are a few bytes).
    #[test]
    fn boundary_c_fe_load_screen_load_pictures() {
        boundary(
            c_fe_load_screen_load_pictures_adapter,
            0x0023_3640,
            |c, seed| {
                let suffix = DATA + 0x3b000;
                difftest::put_c_str(c, PICTURE_NAME_FORMAT, "|%s%s.pic");
                for id in 0..6 {
                    let name = suffix + 0x10 * (id + 1);
                    c.bus.write32(CHAR_NAME_TABLE + 4 * id, name);
                    difftest::put_c_str(c, name, &format!("rider{id}"));
                }
                difftest::put_c_str(c, suffix, "sfx");
                difftest::put_c_str(c, suffix + 8, "pair");
                c.sw(global(c, FIRST_SUFFIX), u64::from(suffix));
                c.sw(global(c, PAIR_SUFFIX), u64::from(suffix + 8));
                c.sw(LOAD_OPTIONS, u64::from(seed & 1));
                c.sw(LOAD_OPTIONS_ALTERNATE, u64::from(seed >> 1 & 1));
                c.sb(
                    MULTIPLAYER,
                    if seed & 4 != 0 {
                        2
                    } else {
                        u64::from(seed & 1)
                    },
                );
                c.g[A1][0] = [1, 1, 2, 2, 3, 1][(seed % 6) as usize];
            },
        );
    }

    macro_rules! constructor_boundary {
        ($test:ident, $entry:expr, $old:ident, $typed:ident) => {
            #[test]
            fn $test() {
                fn typed(c: &mut Cpu) {
                    $typed(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(
                    typed,
                    12,
                    &|c, seed| {
                        setup(c, seed, $entry);
                        if seed & 2 != 0 {
                            c.g[A0][0] = u64::from(global(c, GAME).wrapping_sub(0xc))
                                | (u64::from(seed & 1) << 40);
                        }
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    constructor_boundary!(
        boundary_game_state_finish_ctor,
        0x0023_3c10,
        f_00233c10__generated,
        game_state_finish_ctor_adapter
    );
    constructor_boundary!(
        boundary_game_state_pre_race_load_ctor,
        0x0023_4188,
        f_00234188__generated,
        game_state_pre_race_load_ctor_adapter
    );

    #[test]
    fn boundary_c_fe_load_screen_enter() {
        std::thread_local! {
            static PRODUCED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }

        fn clear_color_producer(c: &mut Cpu) {
            if c.bus.read32(GATE) != MAGIC || c.bus.read32(ENTRY) != 0x0023_38c8 {
                return fakes::fall_back(c);
            }
            let graphics = abi::arg(c, 0);
            let color = abi::arg(c, 1);
            assert_eq!(c.bus.read32(graphics + GRAPHICS_VTABLE), GRAPHICS_TABLE);
            for offset in [0, 4, 8] {
                assert_eq!(c.bus.read32(color + offset), 0);
            }
            fakes::fake_call(c, SET_CLEAR_COLOR);
            crate::menu_lifetime_control_support::ps2_graphics_man_set_clear_color(
                c, graphics, color,
            );
            PRODUCED.with(|count| count.set(count.get() + 1));
        }

        fn map(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
            if call[0] == u64::from(SET_CLEAR_COLOR) {
                fakes::Map::Drop(0)
            } else {
                fakes::Map::Keep
            }
        }

        PRODUCED.with(|count| count.set(0));
        fakes::hook(0x0038_9098, clear_color_producer);
        fakes::boundary_mapped(
            c_fe_load_screen_enter_adapter,
            64,
            &|c, seed| {
                setup(c, seed, 0x0023_38c8);
                c.sw(global(c, 0x1234), 0xfedc_ba98);
                c.sw(GRAPHICS_A + 0x6ae0, 0x1234_5678);
                c.sw(GRAPHICS_B + 0x6ae0, 0x89ab_cdef);
            },
            map,
            &[],
        );
        // Only the old side calls through the slot.
    }

    call_boundary!(
        boundary_c_fe_load_screen_update,
        0x0023_3a70,
        f_00233a70__generated,
        c_fe_load_screen_update_adapter
    );
    call_boundary!(
        boundary_game_state_quit_enter,
        0x0023_3b60,
        f_00233b60__generated,
        game_state_quit_enter_adapter
    );
    call_boundary!(
        boundary_game_state_finish_enter,
        0x0023_3c50,
        f_00233c50__generated,
        game_state_finish_enter_adapter
    );
    /// The view count of the shared setup (0..3, or -1); half of the seeds read a live typed
    /// view manager (stale guest bytes).
    #[test]
    fn boundary_game_state_finish_exit() {
        boundary(game_state_finish_exit_adapter, 0x0023_4008, |c, seed| {
            if mix(seed) & 1 == 1 {
                difftest::adopt_stale::<GameViewMan>(c, RIDERS);
            }
        });
    }
    call_boundary!(
        boundary_game_state_finish_load_state,
        0x0023_4120,
        f_00234120__generated,
        game_state_finish_load_state_adapter
    );
    call_boundary!(
        boundary_game_state_pre_race_load_load_state,
        0x0023_4a30,
        f_00234a30__generated,
        game_state_pre_race_load_load_state_adapter
    );
    call_boundary!(
        boundary_game_state_save_state,
        0x0023_3af0,
        f_00233af0__generated,
        game_state_save_state_adapter
    );
    call_boundary!(
        boundary_game_state_pre_race_load_save_state,
        0x0023_4990,
        f_00234990__generated,
        game_state_pre_race_load_save_state_adapter
    );
    call_boundary!(
        boundary_game_state_finish_save_state,
        0x0023_40b8,
        f_002340b8__generated,
        game_state_finish_save_state_adapter
    );
    /// Half of the seeds read a live typed engine A (stale guest bytes). Engine B stays guest
    /// bytes: its extent would reach the control words and the live world behind them.
    #[test]
    fn boundary_game_state_pre_race_load_check_intro_script() {
        boundary(
            game_state_pre_race_load_check_intro_script_adapter,
            0x0023_4910,
            |c, seed| {
                if mix(seed) & 1 == 1 {
                    difftest::adopt_stale::<ScriptEngine>(c, SCRIPTS_A);
                }
            },
        );
    }
    call_boundary!(
        boundary_game_state_quit_save_state,
        0x0023_3b90,
        f_00233b90__generated,
        game_state_quit_save_state_adapter
    );
    call_boundary!(
        boundary_game_state_idle_save_state,
        0x0023_3bd0,
        f_00233bd0__generated,
        game_state_idle_save_state_adapter
    );
    call_boundary!(
        boundary_game_state_load_state,
        0x0023_3b28,
        f_00233b28__generated,
        game_state_load_state_adapter
    );
    call_boundary!(
        boundary_game_state_quit_load_state,
        0x0023_3bb0,
        f_00233bb0__generated,
        game_state_quit_load_state_adapter
    );
    call_boundary!(
        boundary_game_state_idle_load_state,
        0x0023_3bf0,
        f_00233bf0__generated,
        game_state_idle_load_state_adapter
    );

    #[test]
    fn boundary_game_module_request_overlay_state_global() {
        boundary(
            game_module_request_overlay_state_global_adapter,
            0x0023_3ad0,
            |c, seed| {
                c.g[A1][0] = [0, 7, u64::MAX, 0x1234_5678_89ab_cdef][seed as usize % 4];
            },
        );
    }

    #[test]
    fn boundary_game_state_goto_next() {
        boundary(game_state_goto_next_adapter, 0x0023_3aa0, |c, seed| {
            c.sw(
                THIS,
                [0, 7, 0x8000_0000, u64::from(THIS)][seed as usize % 4],
            );
        });
    }

    #[test]
    fn boundary_c_fe_load_screen_render() {
        fn typed(c: &mut Cpu) {
            c_fe_load_screen_render_adapter(c);
            if c.pc == difftest::RA {
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        }
        boundary(typed, 0x0023_39f8, |_, _| {});
    }

    #[test]
    fn boundary_ssx_audio_system_stop_loading_screen_loop() {
        boundary(
            ssx_audio_system_stop_loading_screen_loop_adapter,
            0x0028_fa98,
            |c, seed| {
                c.g[A0][0] = u64::from(AUDIO_OBJECT) | (u64::from(seed & 1) << 40);
                // Half of the seeds hold the two vbase words typed (stale guest bytes).
                if mix(seed) & 1 == 1 {
                    difftest::adopt_stale::<VbPtr>(c, AUDIO_OBJECT + 0x118);
                    difftest::adopt_stale::<VbPtr>(c, BANK_POINTER);
                }
            },
        );
    }

    #[test]
    fn boundary_game_state_finish_update() {
        // Varies, from independent bits of the seed: the countdown, the replay word, the
        // widget lookup (found or null), the script results, the skip flags, the lazily
        // initialised limit (set, or stale 0 / 10.0 as the old body loaded it once before the
        // loop), the rider distances and the race mode bytes. Rider count is 0..=2 (the
        // typed table); a count past it is a state the game never reaches and is not tested.
        fn fixture(c: &mut Cpu, seed: u32) {
            let h = mix(seed);
            c.sw(REPLAY, [0, 5, 10, 12][(h >> 13 & 3) as usize]);
            c.sw(MANAGER + 0x98, u64::from(h >> 11 & 1));
            c.sw(MANAGER + 0x9c, u64::from(h >> 12 & 1));
            c.sb(RACE_STATE + 0x48, [0, 4, 1, 0xfe][(h >> 8 & 3) as usize]);
            c.sb(RACE_STATE + 0x49, u64::from(h >> 10 & 1));
            c.sw(RACE_SKIP_FLAG, u64::from(h >> 4 & 1));
            if h >> 5 & 1 != 0 {
                let literal = c.lw(global(c, LIMIT_LITERAL));
                c.sw(global(c, LIMIT_VALUE), literal);
                c.sw(global(c, LIMIT_INIT), 1);
            } else {
                c.sw(
                    global(c, LIMIT_VALUE),
                    if h >> 6 & 1 != 0 { 0x4120_0000 } else { 0 },
                );
                c.sw(global(c, LIMIT_INIT), 0);
            }
            c.sw(WIDGET + 8, u64::from(WIDGET_TABLE));
            c.sh(WIDGET_TABLE + 0xc0, 0x10);
            c.sw(WIDGET_TABLE + 0xc4, u64::from(WIDGET_SLOT));
            c.sh(POSITION_TABLE + 0x10, 0x20);
            c.sw(POSITION_TABLE + 0x14, u64::from(POSITION_SLOT));
            for index in 0..2u32 {
                let rider = RIDER_OBJECT + index * 0x1000;
                c.sw(
                    AI + 0x40 + index * 4,
                    u64::from(PLAYER_OBJECT + index * 0x40),
                );
                c.sw(PLAYER_OBJECT + index * 0x40 + 0x18, u64::from(rider));
                c.sw(rider + 0x6c0, u64::from(POSITION_TABLE));
                let big = h >> (7 + index * 2) & 1 != 0;
                let lanes: [f32; 4] = if big {
                    [300.0, 0.0, 0.0, 0.0]
                } else {
                    [1.0, 2.0, 2.0, (h >> 20 & 1) as f32]
                };
                for (lane, value) in lanes.iter().enumerate() {
                    c.sw(
                        rider + RIDER_VELOCITY + lane as u32 * 4,
                        u64::from(value.to_bits()),
                    );
                }
                // Its position has the opposite length.
                c.sw(rider + RIDER_POSITION, if big { 0 } else { 0x4396_0000 });
                for lane in 1..4 {
                    c.sw(rider + RIDER_POSITION + lane * 4, 0);
                }
                hold_live::<Rider>(c, rider);
                // The block says the opposite of the rider: slow when it is fast.
                let stale = if big { 1.0f32 } else { 300.0 };
                for (lane, value) in [stale, 0.0, 0.0, 0.0].into_iter().enumerate() {
                    c.sw(
                        rider + RIDER_VELOCITY + lane as u32 * 4,
                        u64::from(value.to_bits()),
                    );
                }
            }
        }
        fakes::boundary_mapped(
            game_state_finish_update_adapter,
            192,
            &|c, seed| {
                setup(c, seed, UPDATE);
                fixture(c, seed);
                // Half of the seeds hold the replay as a live typed object (its state is read).
                if seed % 2 == 0 {
                    adopt_replay(c, REPLAY);
                }
                // Half of the seeds read the game-mode manager and the players' rider vbases
                // as live typed objects (stale guest bytes).
                if mix(seed) >> 21 & 1 == 1 {
                    difftest::adopt_stale::<GameModeMan>(c, MANAGER);
                    for index in 0..2u32 {
                        difftest::adopt_stale::<VbPtr>(c, PLAYER_OBJECT + index * 0x40 + 0x18);
                    }
                }
            },
            // `GameState_GotoNext` is a typed function the typed side calls directly: its entry
            // leaves the comparison, its `RequestState` call and RAM effects stay compared.
            |_, call| {
                if call[0] as u32 == 0x0023_3aa0 {
                    fakes::Map::Drop(0)
                } else {
                    fakes::Map::Keep
                }
            },
            &[],
        );
    }

    #[test]
    fn boundary_game_state_pre_race_load_enter() {
        boundary(
            game_state_pre_race_load_enter_adapter,
            0x0023_41d0,
            |c, seed| {
                c.g[A1][0] = [0, 1, 2, 0x100_0000_0001][seed as usize % 4];
                c.sw(MANAGER + 0x10, u64::from(seed % 4));
                c.sw(MANAGER + 0x14, u64::from((seed >> 2) % 3));
                // Half of the seeds read a live typed game-mode manager (stale guest bytes).
                if mix(seed) & 1 == 1 {
                    difftest::adopt_stale::<GameModeMan>(c, MANAGER);
                }
            },
        );
    }

    /// The race manager has the method the exit calls. One view or another number of them, the
    /// camera following the first player or the second, both of the streamer's views in use before.
    #[test]
    fn boundary_game_state_pre_race_load_exit() {
        const METHODS: u32 = OPTIONAL + 0x800;
        const CACHE: u32 = OPTIONAL + 0x100;
        boundary(
            game_state_pre_race_load_exit_adapter,
            0x0023_4750,
            |c, seed| {
                c.sw(AI + ai::VTABLE, u64::from(METHODS));
                c.sw(METHODS + 0x28, 0);
                c.sw(METHODS + 0x2c, 0x0012_8a48);
                c.sw(RIDERS + 0x10, [1, 1, 2, 0][(seed >> 1) as usize % 4]);
                c.sw(RIDER + 0xb0, u64::from(seed & 1));
                c.sw(CACHE + 0x250, 7);
                c.sw(CACHE + 0x2a0, 7);
                if mix(seed) & 1 == 1 {
                    difftest::adopt_stale::<GameViewMan>(c, RIDERS);
                }
            },
        );
    }

    #[test]
    fn boundary_game_state_quit_exit() {
        fakes::boundary_mapped(
            game_state_quit_exit_adapter,
            8,
            &|c, seed| setup(c, seed, 0x0023_3b88),
            fakes::kernel_map,
            &[],
        );
    }
}
