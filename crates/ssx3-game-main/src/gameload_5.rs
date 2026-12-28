//! `gameload_5` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-gameload-5`): the game module's section-script-table creation, enter hook,
//! unload/purge and overlay-state cancel.
//!
//! The game module, SSXApp, the graphics manager and its vtable, the camera, the world, the
//! script manager and the network-options stat block stay in guest RAM at their real addresses
//! and layouts, reached through the named offsets below. Calls into code that is still
//! register-level stay `gcall` calls by address with whole 64-bit return values where the old
//! body returns them.
//!
//! `GameModule_LoadWorld` (0x0022f6b0, n45): every `cBXString` local of the old 0x110-byte frame
//! (`name`, `dir`, the two temporaries of each `data/worlds/<location>` sum, `path`, and the
//! `|<dir>.cam` pair) is a Rust `u32` text pointer, built and dropped by the owned value
//! operations of `ssx3_game_bx::bxstring` (`bx_string_*_value`: the same `operator_new_named`,
//! `memcpy`, `strlen` and `EA_MemFree` guest calls in the same order, no object cell). The
//! consumers take the text, not a `cBXString*` (`BigFile_Mount` 0x316978 the path text,
//! `World_Load` 0x3a6ae0 the name text, `CameraTriggerMan_EmptyHook` 0x16ca10 the `.cam` text), so
//! no stack cell is lent at all. The section wait is a polling loop of the old body: each round
//! lets time pass (up to a scanline, the next event) and halts after a bound instead of spinning.
//!
//! The unload copies (aligned `ld`/`sd`, unaligned `ldl`/`ldr`/`sdl`/`sdr`) keep the old
//! 32-byte all-loads-before-stores grouping and the 12-byte tail; the opponent-stats aligned
//! branch is statically unreachable because its destination (`0x534f0c`) is not 8-byte aligned.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument lanes for callees that ignore them, and event back-edge timing (native code charges
//! no cycles; the boundary fixtures that set `next_event = 0` exercise the event calls). Kernel
//! services: none.

use crate::abi::arg;
use crate::call::{JOB_RA, Unwound, call_ptr, gcall, typed_vcall};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::fog::{FogParticleMan, adopt_fog_sort_keys, read_fog_man};
use ssx3_game_base::race::{Ai, GameModule, RiderMetrix, SurfPropCache, read_rider};
use ssx3_game_base::section_cache::set_reader_throttled;
use ssx3_game_base::waits::wait_round;
use ssx3_game_base::world::{current_world, world_cache, world_script_cache};
use ssx3_game_base::wscript_state::read_cache_entry;
use ssx3_game_bx::bxstring as bx;
use ssx3_game_world::wscriptcache::read_cache;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// GameModule_CreateSectionScriptTable.
const WSCRIPT_MAN_CREATE_LOCAL_TABLE: u32 = 0x0030_8b58;

// GameModule_Enter.
const FELOCALE_UNLOAD_TABLES: u32 = 0x0019_5d50;
const LOAD_INDICATOR_INIT: u32 = 0x001f_30d8;
const SCRIPT_ENGINE_CLEAR_SKIP_DELAY: u32 = 0x0027_8710;
const GRAPHICS_MAN_SNAPSHOT_TEXTURES: u32 = 0x0036_9ff8;
const WORLD_ON_GAME_ENTER: u32 = 0x003a_67e0;
const WORLD_TRIGGER_MAN_RESET: u32 = 0x002b_68d0;
const SSX_AUDIO_ENTER_GAME: u32 = 0x0028_67e8;

// GameModule_LoadWorld.
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_RACE_RECORD: u32 = 0x0014_4bc0;
const BIG_FILE_OPEN: u32 = 0x0031_6978;
const WORLD_LOAD: u32 = 0x003a_6ae0;
const MEM_ALLOC: u32 = 0x0031_7d70;
const SKY_BOX_CTOR: u32 = 0x0035_3ac0;
const SECTION_MAN_CTOR: u32 = 0x0022_cce8;
const SURF_PROP_CACHE_INIT_DEFAULTS: u32 = 0x002c_2f18;
const WORLD_SOUND_CTOR: u32 = 0x002b_6aa0;
const NASH_CREATE_FWD_DIFF: u32 = 0x0033_4800;
const SECTION_MAN_LOAD_SECTION: u32 = 0x0022_d088;
const SECTION_MAN_IS_LOADED: u32 = 0x0022_d278;
const SECTION_MAN_UPDATE: u32 = 0x0022_d8d8;
const WORLD_UPDATE: u32 = 0x003a_6928;
const EA_THREAD_YIELD: u32 = 0x003e_5398;
const CAMERA_TRIGGER_MAN_EMPTY_HOOK: u32 = 0x0016_ca10;
const FOG_PARTICLE_MAN_CTOR: u32 = 0x002d_bf80;
const LENS_FX_MAN_CONSTRUCT: u32 = 0x002e_c3e0;
const VIEW_QUERIES_CREATE: u32 = 0x002e_d048;

// GameModule_Unload.
const BELIBRARY_SET_PHASE: u32 = 0x0014_de68;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const INPUT_SYNC_DTOR: u32 = 0x0023_70a0;
const OCCLUSION_MAN_DTOR: u32 = 0x0024_2518;
const CAMERA_TRIGGER_MAN_UNLOAD: u32 = 0x0016_c9b0;
const FE_ASYNC_MAN_FREE_ALL: u32 = 0x001a_3c50;
const SCRIPT_ENGINE_STOP_ALL: u32 = 0x0027_8a98;
const UI_ENGINE_DTOR: u32 = 0x0039_7b70;
const CUTSCENE_TRANSITION_MAN_FORCE_OFF: u32 = 0x002e_a820;
const SURF_PROP_CACHE_PURGE: u32 = 0x002c_3fa0;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const PATH_DATA_FREE: u32 = 0x0026_af00;
const NASH_DESTROY_FWD_DIFF: u32 = 0x0033_4850;
const MENU_SYS_DTOR: u32 = 0x002c_c048;
const PROCESS_LIST_MERGE_PENDING: u32 = 0x0035_4c98;
const PROCESS_LIST_SHUTDOWN: u32 = 0x0035_4b38;
const CROWD_MAN_2D_DTOR: u32 = 0x0022_9278;
const CROWD_MAN_3D_DTOR: u32 = 0x0034_3b28;
const MULTI_PARTICLE_MAN_DTOR: u32 = 0x0035_7a00;
const PLAYBACK_MAN_DTOR: u32 = 0x0026_c588;
const INSTANCES_MAN_DTOR: u32 = 0x0035_1120;
const CAMERA_TRIGGER_MAN_PURGE: u32 = 0x0016_cbe0;
const WORLD_PAINTER_FREE_VIEW_QUERIES: u32 = 0x002e_cfa0;
const GAME_VIEW_MAN_DTOR: u32 = 0x0022_e730;
const REPLAY_DTOR: u32 = 0x0026_f088;
const SECTION_MAN_DTOR: u32 = 0x0022_cd18;
const FX_LOADER_DTOR: u32 = 0x002d_bee0;
const WORLD_LIGHT_MAN_DTOR: u32 = 0x002f_5230;
const WORLD_DTOR: u32 = 0x003a_6740;
const BIG_FILE_DTOR: u32 = 0x0031_68e8;
const FONT_DTOR: u32 = 0x0039_16c0;
const GRAPHICS_MAN_FREE_TEXTURES: u32 = 0x0036_a020;
const IRRADIANCE_FREE: u32 = 0x0038_adb0;
const WORLD_SOUND_DTOR: u32 = 0x002b_6ae0;
const SSX_AUDIO_EXIT_GAME: u32 = 0x0028_6a80;
const SSX_AUDIO_UNLOAD_WORLD_BANKS: u32 = 0x0028_6c00;
const SCRIPT_ENGINE_SHUTDOWN: u32 = 0x0027_8590;
const DEFERRED_DELETE_FLUSH_ALL: u32 = 0x0036_a290;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// Game globals reached through `gp` (`GAME_GP = 0x004a30f0`).
const GP_APP: u32 = 0x848; // gp-0x848: SSXApp*
const GP_RENDERER: u32 = 0x854; // gp-0x854: PS2GraphicsMan*
const GP_SCRIPT_ENGINE: u32 = 0x84c; // gp-0x84c
const GP_SSX_AUDIO: u32 = 0x410; // gp+0x410
const GP_ENTER_CLEAR: u32 = 0x9e4; // gp-0x9e4: D_004A270C
const GP_CAMERA: u32 = 0x1158; // gp+0x1158: camera object
const GP_PROCESS_LIST: u32 = 0x2898; // gp+0x2898: GameProcess priority list
const GP_WSCRIPT: u32 = 0xce8; // gp+0xce8: WScriptMan*
const GP_WORLD_TRIGGER_MAN: u32 = 0x21e4; // gp+0x21e4: D_004A52D4
const GP_PAUSE_DEPTH: u32 = 0x69c; // gp-0x69c: D_004A2A54
const GP_TIMER_BLOCK: u32 = 0x2a74; // gp+0x2a74: D_004A5B64
const GP_ENTER_FLAG_12D8: u32 = 0x12d8; // gp+0x12d8: D_004A43C8
const GP_ENTER_FLAG_1234: u32 = 0x1234; // gp+0x1234: D_004A4324
const GP_ENTER_FLAG_14E8: u32 = 0x14e8; // gp+0x14e8: D_004A45D8

/// `GameModule_LoadWorld`: `gp - 0x1f38` selects the race record's location name (`+0x44`, or
/// `+0x34` when zero), the shared empty string is `gp + 0xda0`'s word (`D_004A3E90`).
const GP_LOCATION_FLAG: u32 = 0x1f38;
const GP_EMPTY_STRING: u32 = 0xda0;
/// The C strings the world and camera-trigger paths are built from, and the allocation tags.
const STR_DATA_WORLDS: u32 = 0x0047_b480; // D_0047B480: "data/worlds/"
const STR_BIG_EXT: u32 = 0x004a_2a90; // D_004A2A90: ".big"
const STR_SKY_BOX: u32 = 0x004a_2a98; // D_004A2A98
const STR_CAM_PREFIX: u32 = 0x004a_2aa0; // D_004A2AA0: "|"
const STR_CAM_EXT: u32 = 0x004a_2aa8; // D_004A2AA8: ".cam"
const TAG_SECTION_MAN: u32 = 0x0047_b728; // D_0047B728
const TAG_SURF_PROPS: u32 = 0x0047_b738; // D_0047B738
const TAG_WORLD_SOUND: u32 = 0x0047_b748; // D_0047B748
const TAG_FOG: u32 = 0x0047_b758; // D_0047B758
/// The fog particle manager's vtable word (`D_004882E0`) at `+4`.
const FOG_VTABLE: u32 = 0x0048_82e0;
/// The race record's location-name offsets.
const RECORD_NAME_SHORT: u32 = 0x34;
const RECORD_NAME_LONG: u32 = 0x44;
/// `SectionMan` flag set to 1 once its first section is requested.
const SECTION_MAN_FLAG_1A4: u32 = 0x1a4;

/// Global objects passed by address.
const CAMERA_TRIGGER_MAN: u32 = 0x004c_5830; // D_004C5830
const PATH_DATA: u32 = 0x004d_33a0; // D_004D33A0 (0x4d0000 + 0x33a0)
const IRRADIANCE_DATABASE: u32 = 0x0050_47f8; // D_005047F8

/// Network options / rider-stat exchange block (`D_00534B30`).
const NETWORK_OPT: u32 = 0x0053_4b30;
const NETWORK_OPT_ACTIVE: u32 = 0x00;
const NETWORK_OPT_F4: u32 = 0x04;
const NETWORK_OPT_CHAN: u32 = 0x08;
const NETWORK_OPT_MY_STATS: u32 = 0x330;
const NETWORK_OPT_OPP_STATS: u32 = 0x3dc;
const METRIX_STATS: u32 = 0xfc;
const METRIX_STATS_END: u32 = 0x19c;

#[cfg(test)]
const SCRIPT_CACHE_SECTION_ENTRIES: u32 = 4;
#[cfg(test)]
const SCRIPT_ENTRY_SIZE: u32 = 0x0c;
/// An entry of the script cache: its loaded script image (`mpScriptHeader`).
#[cfg(test)]
const SCRIPT_ENTRY_COUNT: u32 = 8;

/// `SSXApp` fields.
const APP_BE: u32 = 0x78;
const APP_GAME: u32 = 0x84;
const APP_FELOCALE: u32 = 0x8c;
const APP_FE_ASYNC_MAN: u32 = 0x11c;

/// Camera fields and vtable slots (`{i16 delta; i16; u32 fn}` byte offsets).
const CAMERA_VTABLE: u32 = 0x04;
const CAMERA_SLOT_88: u32 = 0x88;
const CAMERA_SLOT_20: u32 = 0x20;

/// GameModule fields.
#[cfg(test)]
const GM_AI: u32 = 0x0c;
#[cfg(test)]
const GM_WORLD: u32 = 0x10;
#[cfg(test)]
const GM_SKYBOX: u32 = 0x14;
#[cfg(test)]
const GM_FOG: u32 = 0x18;
#[cfg(test)]
const GM_LENS: u32 = 0x1c;
#[cfg(test)]
const GM_NASH: u32 = 0x20;
#[cfg(test)]
const GM_DEBUG_FONT: u32 = 0x24;
#[cfg(test)]
const GM_REPLAY: u32 = 0x28;
#[cfg(test)]
const GM_FX_LOADER: u32 = 0x2c;
#[cfg(test)]
const GM_SCRIPT_MAN: u32 = 0x30;
#[cfg(test)]
const GM_PLAYBACK: u32 = 0x34;
#[cfg(test)]
const GM_CROWD_2D: u32 = 0x38;
#[cfg(test)]
const GM_CROWD_3D: u32 = 0x3c;
#[cfg(test)]
const GM_MULTI_PARTICLE: u32 = 0x40;
#[cfg(test)]
const GM_SURF_PROPS: u32 = 0x44;
#[cfg(test)]
const GM_UI: u32 = 0x48;
#[cfg(test)]
const GM_WORLD_SOUND: u32 = 0x4c;
#[cfg(test)]
const GM_CUTSCENE_TRANSITION: u32 = 0x64;
#[cfg(test)]
const GM_SECTION_MAN: u32 = 0x78;
#[cfg(test)]
const GM_INPUT_SYNC: u32 = 0x7c;
#[cfg(test)]
const GM_VIEW_MAN: u32 = 0x84;
#[cfg(test)]
const GM_INSTANCES: u32 = 0x88;
#[cfg(test)]
const GM_OCCLUSION: u32 = 0x8c;
#[cfg(test)]
const GM_LIGHTS: u32 = 0x90;
#[cfg(test)]
const GM_LOAD_INDICATOR: u32 = 0x94;
#[cfg(test)]
const GM_STREAM_PAUSE: u32 = 0x98;
#[cfg(test)]
const GM_MENU_SYS: u32 = 0xa4;
#[cfg(test)]
const GM_BIG_FILE: u32 = 0xa8;
#[cfg(test)]
const GM_MENU_FONT: u32 = 0x220;

/// `GameModule` overlay-state fields.
#[cfg(test)]
const GM_OVERLAY_STATE: u32 = 0x204;
#[cfg(test)]
const GM_PENDING_OVERLAY: u32 = 0x208;
#[cfg(test)]
const GM_OVERLAY_ID: u32 = 0x20c;

/// `AI` rider array.
#[cfg(test)]
const AI_RIDERS: u32 = 0x28;

/// `PS2GraphicsMan` vtable and slots.
const RENDERER_VTABLE: u32 = 0x10d8;
const RENDERER_SLOT_98: u32 = 0x98;
const RENDERER_SLOT_190: u32 = 0x190;
const RENDERER_SLOT_388: u32 = 0x388;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn lw(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp_at(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// Call `target` with whole 64-bit register arguments and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// An aligned 64-bit load (`ld`).
#[inline]
fn ld(c: &mut Cpu, a: u32) -> u64 {
    c.ld(a)
}

/// An aligned 64-bit store (`sd`).
#[inline]
fn sd(c: &mut Cpu, a: u32, v: u64) {
    c.sd(a, v);
}

/// The 8 little-endian bytes at an unaligned address (the result of the old `ldl`/`ldr` pair).
fn read_unaligned64(c: &mut Cpu, addr: u32) -> u64 {
    let mut b = [0u8; 8];
    for (i, byte) in b.iter_mut().enumerate() {
        *byte = c.bus.read8(addr.wrapping_add(i as u32));
    }
    u64::from_le_bytes(b)
}

/// Write 8 little-endian bytes at an unaligned address (the old `sdl`/`sdr` pair).
fn write_unaligned64(c: &mut Cpu, addr: u32, v: u64) {
    let b = v.to_le_bytes();
    for (i, byte) in b.into_iter().enumerate() {
        c.bus.write8(addr.wrapping_add(i as u32), byte);
    }
}

/// The old unaligned 32-byte copy loop (four `ldl`/`ldr` pairs, then four `sdl`/`sdr` pairs),
/// with its event delivery at the back edge.
fn copy_unaligned_block(c: &mut Cpu, src: &mut u32, dst: &mut u32, end: u32, head: u32) {
    loop {
        let s = *src;
        let d = *dst;
        let w0 = read_unaligned64(c, s);
        let w1 = read_unaligned64(c, s.wrapping_add(8));
        let w2 = read_unaligned64(c, s.wrapping_add(0x10));
        let w3 = read_unaligned64(c, s.wrapping_add(0x18));
        write_unaligned64(c, d, w0);
        write_unaligned64(c, d.wrapping_add(8), w1);
        write_unaligned64(c, d.wrapping_add(0x10), w2);
        write_unaligned64(c, d.wrapping_add(0x18), w3);
        *src = s.wrapping_add(0x20);
        *dst = d.wrapping_add(0x20);
        if *src != end {
            if event_due(c) {
                deliver_event_here(c, head);
            }
            continue;
        }
        break;
    }
}

/// The old aligned 32-byte copy loop (four `ld`, then four `sd`), with its event delivery at
/// the back edge.
fn copy_aligned_block(c: &mut Cpu, src: &mut u32, dst: &mut u32, end: u32, head: u32) {
    loop {
        let s = *src;
        let d = *dst;
        let w0 = ld(c, s);
        let w1 = ld(c, s.wrapping_add(8));
        let w2 = ld(c, s.wrapping_add(0x10));
        let w3 = ld(c, s.wrapping_add(0x18));
        sd(c, d, w0);
        sd(c, d.wrapping_add(8), w1);
        sd(c, d.wrapping_add(0x10), w2);
        sd(c, d.wrapping_add(0x18), w3);
        *src = s.wrapping_add(0x20);
        *dst = d.wrapping_add(0x20);
        if *src != end {
            if event_due(c) {
                deliver_event_here(c, head);
            }
            continue;
        }
        break;
    }
}

/// The old 12-byte tail: an unaligned 8-byte copy plus the word at `+8`, all reads before the
/// stores.
fn copy_tail12(c: &mut Cpu, src: u32, dst: u32) {
    let w8 = read_unaligned64(c, src);
    let w4 = c.lw(src.wrapping_add(8));
    write_unaligned64(c, dst, w8);
    c.sw(dst.wrapping_add(8), w4);
}

/// The virtual deleting call of an object at `obj`, vtable pointer at `obj + vt_at`: slot 8
/// delta and slot 0xc function, with the delete flag 3 in `a1` (the caller's continuation).
fn vdelete(c: &mut Cpu, obj: u32, vt_at: u32) -> R<()> {
    let vt = lw(c, obj.wrapping_add(vt_at));
    let delta = c.lh(vt.wrapping_add(8)) as u32;
    let target = lw(c, vt.wrapping_add(0x0c));
    gcall(c, target, [obj.wrapping_add(delta), 3])?;
    Ok(())
}

/// A graphics-manager virtual call on `gp-0x854` at slot byte offset `slot`.
fn renderer_call(c: &mut Cpu, slot: u32, extra: &[u32]) -> R<()> {
    let renderer = lw(c, gp_minus(c, GP_RENDERER));
    let vt = lw(c, renderer.wrapping_add(RENDERER_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let target = lw(c, vt.wrapping_add(slot + 4));
    let mut args = [0u32; 2];
    args[0] = renderer.wrapping_add(delta);
    if let Some(&v) = extra.first() {
        args[1] = v;
    }
    gcall(c, target, &args[..1 + extra.len()])?;
    Ok(())
}

// --- GameModule_CreateSectionScriptTable (0x00230430). -----------------------------------------

/// `void GameModule_CreateSectionScriptTable(GameModule* self, int sectionId)` (0x230430; the
/// section id is `a1`, `a0` is overwritten): when the section's script-cache entry
/// (`cWScriptCacheEntry`, typed) is at least loaded (`mState >= 2`) and has its script image,
/// create the section's local script table. Returns the old body's live `v0` (1 for a state
/// below 2, the zero image word, or the callee's answer).
pub fn game_module_create_section_script_table(c: &mut Cpu, section_id: u64) -> R<u64> {
    let world = current_world(c);
    let script_cache = world_script_cache(c, world);
    let entry = read_cache(c, script_cache).entry_addr(section_id as u32);
    let (state, header) = read_cache_entry(c, entry, |e| (e.state, e.script_header));
    if state < 2 {
        return Ok(1);
    }
    if header == 0 {
        return Ok(0);
    }
    let wscript = c.lw(gp_at(c, GP_WSCRIPT));
    call_full(
        c,
        WSCRIPT_MAN_CREATE_LOCAL_TABLE,
        [wscript, section_id, 0, 0, 0, 0, 0, 0],
    )
}

// --- GameModule_Enter (0x00230050). ------------------------------------------------------------

/// `void GameModule_Enter(GameModule* self)` (0x230050): reset the front-end locale, load
/// indicator, script engine and camera slots, reset the world managers and audio, then set the
/// three entered flags to 1. Returns the old body's live `v0` (1).
pub fn game_module_enter(c: &mut Cpu, this: u32) -> R<u64> {
    let app = lw(c, gp_minus(c, GP_APP));
    let locale = lw(c, app.wrapping_add(APP_FELOCALE));
    gcall(c, FELOCALE_UNLOAD_TABLES, [locale])?;

    let load_indicator = c.read_object::<GameModule, _>(this, |g| g.load_indicator);
    wr32(c, gp_minus(c, GP_ENTER_CLEAR), 0);
    gcall(c, LOAD_INDICATOR_INIT, [load_indicator])?;

    let script_engine = lw(c, gp_minus(c, GP_SCRIPT_ENGINE));
    gcall(c, SCRIPT_ENGINE_CLEAR_SKIP_DELAY, [script_engine])?;

    // Camera slot 0x88 (re-reads the camera and its vtable after every call).
    let camera = lw(c, gp_at(c, GP_CAMERA));
    let vt = lw(c, camera.wrapping_add(CAMERA_VTABLE));
    let delta = c.lh(vt.wrapping_add(CAMERA_SLOT_88)) as u32;
    let target = lw(c, vt.wrapping_add(CAMERA_SLOT_88 + 4));
    gcall(c, target, [camera.wrapping_add(delta)])?;

    // Camera slot 0x20.
    let camera = lw(c, gp_at(c, GP_CAMERA));
    let vt = lw(c, camera.wrapping_add(CAMERA_VTABLE));
    let delta = c.lh(vt.wrapping_add(CAMERA_SLOT_20)) as u32;
    let target = lw(c, vt.wrapping_add(CAMERA_SLOT_20 + 4));
    gcall(c, target, [camera.wrapping_add(delta)])?;

    let graphics = lw(c, gp_minus(c, GP_RENDERER));
    gcall(c, GRAPHICS_MAN_SNAPSHOT_TEXTURES, [graphics])?;
    let world = c.read_object::<GameModule, _>(this, |g| g.world);
    gcall(c, WORLD_ON_GAME_ENTER, [world])?;
    let trigger_man = lw(c, gp_at(c, GP_WORLD_TRIGGER_MAN));
    gcall(c, WORLD_TRIGGER_MAN_RESET, [trigger_man])?;
    let audio = lw(c, gp_at(c, GP_SSX_AUDIO));
    gcall(c, SSX_AUDIO_ENTER_GAME, [audio])?;

    wr32(c, gp_at(c, GP_ENTER_FLAG_12D8), 1);
    wr32(c, gp_at(c, GP_ENTER_FLAG_1234), 1);
    wr32(c, gp_at(c, GP_ENTER_FLAG_14E8), 1);
    Ok(1)
}

// --- GameModule_Unload (0x0022fa98). -----------------------------------------------------------

/// `void GameModule_Unload(GameModule* self)` (0x22fa98, `cGame_purge`): tear the race down.
/// Resets the back end, copies the two riders' `RiderMetrix` stats blocks into the network
/// block and calls the interface's slot-1 virtual when the network block is active, then purges
/// the managers and renderers, deletes every owned object, clears `SSXApp->Game` and the global
/// purge state. Returns the old body's live `v0` (the timer-block pointer word).
pub fn game_module_unload(c: &mut Cpu, this: u32) -> R<u64> {
    let process_list = gp_at(c, GP_PROCESS_LIST);

    gcall(c, BELIBRARY_SET_PHASE, [0])?;
    let app = lw(c, gp_minus(c, GP_APP));
    let be = lw(c, app.wrapping_add(APP_BE));
    let iface = gcall(c, BELIBRARY_GET_INTERFACE, [be, 7])?;

    if c.lw(NETWORK_OPT.wrapping_add(NETWORK_OPT_ACTIVE)) != 0
        && c.lw(NETWORK_OPT.wrapping_add(NETWORK_OPT_F4)) != 0
    {
        let chan = c.lw(NETWORK_OPT.wrapping_add(NETWORK_OPT_CHAN));
        let side = chan != 0;
        let side_offset = if side { 4u32 } else { 0 };
        // The old `chan < 1` unsigned compare selects the other slot when chan is zero.
        let mine_offset = if chan < 1 { 4u32 } else { 0 };

        // My stats: METRIX_STATS..METRIX_STATS_END from the selected rider's metrix.
        let app = lw(c, gp_minus(c, GP_APP));
        let game = lw(c, app.wrapping_add(APP_GAME));
        let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
        let rider = c.read_object::<Ai, _>(ai, |a| a.riders[(mine_offset / 4) as usize]);
        let metrix = read_rider(c, rider, |r| r.metrix);
        let mut src = metrix.wrapping_add(METRIX_STATS);
        let end = metrix.wrapping_add(METRIX_STATS_END);
        let mut dst = NETWORK_OPT.wrapping_add(NETWORK_OPT_MY_STATS);
        c.peek_span(metrix, RiderMetrix::SIZE, |c| {
            if (src | dst) & 7 == 0 {
                copy_aligned_block(c, &mut src, &mut dst, end, 0x0022_fba4);
            } else {
                copy_unaligned_block(c, &mut src, &mut dst, end, 0x0022_fb48);
            }
            copy_tail12(c, src, dst);
        });

        // Opponent stats: the other rider's block at NETWORK_OPT + 0x3dc.
        let app = lw(c, gp_minus(c, GP_APP));
        let game = lw(c, app.wrapping_add(APP_GAME));
        let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
        let rider = c.read_object::<Ai, _>(ai, |a| a.riders[(side_offset / 4) as usize]);
        let metrix = read_rider(c, rider, |r| r.metrix);
        let mut src = metrix.wrapping_add(METRIX_STATS);
        let end = metrix.wrapping_add(METRIX_STATS_END);
        let mut dst = NETWORK_OPT.wrapping_add(NETWORK_OPT_OPP_STATS);
        // The destination word is not 8-byte aligned, so the old aligned arm is unreachable.
        c.peek_span(metrix, RiderMetrix::SIZE, |c| {
            if (src | dst) & 7 == 0 {
                copy_aligned_block(c, &mut src, &mut dst, end, 0x0022_fc70);
            } else {
                copy_unaligned_block(c, &mut src, &mut dst, end, 0x0022_fc1c);
            }
            copy_tail12(c, src, dst);
        });

        // Interface vtable slot 1 (delta at +8, function at +0xc).
        let vt = lw(c, iface.wrapping_add(0x0c));
        let delta = c.lh(vt.wrapping_add(8)) as u32;
        let target = lw(c, vt.wrapping_add(0x0c));
        gcall(c, target, [iface.wrapping_add(delta)])?;
    }

    gcall(c, CAMERA_TRIGGER_MAN_UNLOAD, [CAMERA_TRIGGER_MAN])?;
    renderer_call(c, RENDERER_SLOT_98, &[])?;
    let app = lw(c, gp_minus(c, GP_APP));
    let async_man = lw(c, app.wrapping_add(APP_FE_ASYNC_MAN));
    gcall(c, FE_ASYNC_MAN_FREE_ALL, [async_man])?;
    let script_engine = lw(c, gp_minus(c, GP_SCRIPT_ENGINE));
    gcall(c, SCRIPT_ENGINE_STOP_ALL, [script_engine])?;

    let ui = c.read_object::<GameModule, _>(this, |g| g.ui_engine);
    if ui != 0 {
        gcall(c, UI_ENGINE_DTOR, [ui, 3])?;
    }
    let input_sync = c.read_object::<GameModule, _>(this, |g| g.input_sync);
    if input_sync != 0 {
        gcall(c, INPUT_SYNC_DTOR, [input_sync, 3])?;
    }

    let cutscene = c.read_object::<GameModule, _>(this, |g| g.cut_scene_transition_man);
    gcall(c, CUTSCENE_TRANSITION_MAN_FORCE_OFF, [cutscene])?;
    let surf_props = c.read_object::<GameModule, _>(this, |g| g.surf_prop_cache);
    gcall(c, SURF_PROP_CACHE_PURGE, [surf_props])?;
    let surf_props = c.read_object::<GameModule, _>(this, |g| g.surf_prop_cache);
    gcall(c, BUILTIN_DELETE, [surf_props])?;

    let skybox = c.read_object::<GameModule, _>(this, |g| g.sky_box);
    if skybox != 0 {
        vdelete(c, skybox, 0x0c)?;
    }
    let fog = c.read_object::<GameModule, _>(this, |g| g.fog_man);
    if fog != 0 {
        let vt = read_fog_man(c, fog, |m| m.vptr);
        typed_vcall(c, fog, vt, 1, &[3])?;
    }
    let lens = c.read_object::<GameModule, _>(this, |g| g.lens_fx_man);
    if lens != 0 {
        let vt = ssx3_game_base::lens::lens_vptr(c, lens);
        typed_vcall(c, lens, vt, 1, &[3])?;
    }

    gcall(c, PATH_DATA_FREE, [PATH_DATA])?;
    let nash = c.read_object::<GameModule, _>(this, |g| g.nash);
    gcall(c, NASH_DESTROY_FWD_DIFF, [nash])?;
    let menu = c.read_object::<GameModule, _>(this, |g| g.menu_sys);
    if menu != 0 {
        gcall(c, MENU_SYS_DTOR, [menu, 3])?;
    }

    gcall(c, PROCESS_LIST_MERGE_PENDING, [process_list, 1])?;
    gcall(c, PROCESS_LIST_SHUTDOWN, [process_list])?;

    let script_man = c.read_object::<GameModule, _>(this, |g| g.wscript_man);
    if script_man != 0 {
        vdelete(c, script_man, 0x494)?;
    }
    let crowd_2d = c.read_object::<GameModule, _>(this, |g| g.crowd_man_2d);
    if crowd_2d != 0 {
        gcall(c, CROWD_MAN_2D_DTOR, [crowd_2d, 3])?;
    }
    let crowd_3d = c.read_object::<GameModule, _>(this, |g| g.crowd_man_3d);
    if crowd_3d != 0 {
        gcall(c, CROWD_MAN_3D_DTOR, [crowd_3d, 3])?;
    }
    let multi_particle = c.read_object::<GameModule, _>(this, |g| g.multi_particle_man);
    if multi_particle != 0 {
        gcall(c, MULTI_PARTICLE_MAN_DTOR, [multi_particle, 3])?;
    }
    let playback = c.read_object::<GameModule, _>(this, |g| g.playback_man);
    if playback != 0 {
        gcall(c, PLAYBACK_MAN_DTOR, [playback, 3])?;
    }
    let instances = c.read_object::<GameModule, _>(this, |g| g.instance_man);
    if instances != 0 {
        gcall(c, INSTANCES_MAN_DTOR, [instances, 3])?;
    }

    gcall(c, CAMERA_TRIGGER_MAN_PURGE, [CAMERA_TRIGGER_MAN])?;
    gcall(c, WORLD_PAINTER_FREE_VIEW_QUERIES, [])?;
    let view_man = c.read_object::<GameModule, _>(this, |g| g.view_man);
    if view_man != 0 {
        gcall(c, GAME_VIEW_MAN_DTOR, [view_man, 3])?;
    }
    let ai = c.read_object::<GameModule, _>(this, |g| g.ai);
    if ai != 0 {
        vdelete(c, ai, 0xcc)?;
    }
    let replay = c.read_object::<GameModule, _>(this, |g| g.replay);
    if replay != 0 {
        gcall(c, REPLAY_DTOR, [replay, 3])?;
    }
    let stream_pause = c.read_object::<GameModule, _>(this, |g| g.stream_pause);
    if stream_pause != 0 {
        vdelete(c, stream_pause, 0x00)?;
    }

    let section_man = c.read_object::<GameModule, _>(this, |g| g.section_man);
    if section_man != 0 {
        gcall(c, SECTION_MAN_DTOR, [section_man, 3])?;
    }
    let fx_loader = c.read_object::<GameModule, _>(this, |g| g.fx_loader);
    if fx_loader != 0 {
        gcall(c, FX_LOADER_DTOR, [fx_loader, 3])?;
    }
    let lights = c.read_object::<GameModule, _>(this, |g| g.world_light_man);
    if lights != 0 {
        gcall(c, WORLD_LIGHT_MAN_DTOR, [lights, 3])?;
    }
    let world = c.read_object::<GameModule, _>(this, |g| g.world);
    if world != 0 {
        gcall(c, WORLD_DTOR, [world, 3])?;
    }
    let occlusion = c.read_object::<GameModule, _>(this, |g| g.occlusion_man);
    if occlusion != 0 {
        gcall(c, OCCLUSION_MAN_DTOR, [occlusion, 3])?;
    }
    let big_file = c.read_object::<GameModule, _>(this, |g| g.track_big_file);
    if big_file != 0 {
        gcall(c, BIG_FILE_DTOR, [big_file, 3])?;
    }

    let load_indicator = c.read_object::<GameModule, _>(this, |g| g.load_indicator);
    gcall(c, BUILTIN_DELETE, [load_indicator])?;
    let font = c.read_object::<GameModule, _>(this, |g| g.debug_font);
    if font != 0 {
        gcall(c, FONT_DTOR, [font, 3])?;
    }
    let nash = c.read_object::<GameModule, _>(this, |g| g.nash);
    if nash != 0 {
        // The old empty destructor loop over the 8 Nash entries (address compare only).
        let mut v = nash.wrapping_add(0xa0);
        let done = nash == v;
        v = v.wrapping_sub(0x14);
        if !done {
            loop {
                let more = nash != v;
                v = v.wrapping_sub(0x14);
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x0022_ff78);
                    }
                    continue;
                }
                break;
            }
        }
        gcall(c, BUILTIN_DELETE, [nash])?;
    }

    renderer_call(c, RENDERER_SLOT_388, &[])?;
    let menu_font = c.read_object::<GameModule, _>(this, |g| g.box_texture_id) as u32;
    renderer_call(c, RENDERER_SLOT_190, &[menu_font])?;
    let graphics = lw(c, gp_minus(c, GP_RENDERER));
    gcall(c, GRAPHICS_MAN_FREE_TEXTURES, [graphics])?;
    gcall(c, IRRADIANCE_FREE, [IRRADIANCE_DATABASE])?;

    let app = lw(c, gp_minus(c, GP_APP));
    wr32(c, app.wrapping_add(APP_GAME), 0);
    let sound = c.read_object::<GameModule, _>(this, |g| g.world_sound);
    if sound != 0 {
        gcall(c, WORLD_SOUND_DTOR, [sound, 3])?;
    }

    let trigger_man = lw(c, gp_at(c, GP_WORLD_TRIGGER_MAN));
    gcall(c, WORLD_TRIGGER_MAN_RESET, [trigger_man])?;
    let audio = lw(c, gp_at(c, GP_SSX_AUDIO));
    gcall(c, SSX_AUDIO_EXIT_GAME, [audio])?;
    let audio = lw(c, gp_at(c, GP_SSX_AUDIO));
    gcall(c, SSX_AUDIO_UNLOAD_WORLD_BANKS, [audio])?;
    let script_engine = lw(c, gp_minus(c, GP_SCRIPT_ENGINE));
    gcall(c, SCRIPT_ENGINE_SHUTDOWN, [script_engine])?;
    gcall(c, DEFERRED_DELETE_FLUSH_ALL, [])?;

    let timer = c.lw(gp_at(c, GP_TIMER_BLOCK));
    wr32(c, gp_minus(c, GP_PAUSE_DEPTH), 0);
    c.sw((timer as u32).wrapping_add(0x34), 0);
    Ok(timer)
}

// --- GameModule_CancelOverlayState (0x00231280). -----------------------------------------------

/// `void GameModule_CancelOverlayState(GameModule* game)` (0x231280): clear the pending overlay
/// flag at `+0x208`; when an overlay id at `+0x20c` is set, call the overlay state's vtable slot
/// 4 (`+0x20` delta, `+0x24` function) on `*(game+0x204)` and clear `+0x204` and `+0x20c`.
/// Returns the old body's live `v0` (0 when there was no overlay to cancel, else the callee's
/// whole 64-bit answer).
pub fn game_module_cancel_overlay_state(c: &mut Cpu, game: u32) -> R<u64> {
    let pending = c.read_object::<GameModule, _>(game, |g| g.pending_preload_state_id) as u32;
    if pending != 0 {
        c.object::<GameModule>(game).pending_preload_state_id = 0;
    }
    let overlay_id = c.read_object::<GameModule, _>(game, |g| g.preload_state_id) as u32;
    if overlay_id == 0 {
        return Ok(0);
    }
    let obj = c.read_object::<GameModule, _>(game, |g| g.preloading_state);
    let vt = lw(c, obj.wrapping_add(0x0c));
    let delta = c.lh(vt.wrapping_add(0x20)) as u32;
    let target = lw(c, vt.wrapping_add(0x24));
    let ret = call_full(
        c,
        target,
        [sx(obj.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.object::<GameModule>(game).preloading_state = 0;
    c.object::<GameModule>(game).preload_state_id = 0;
    Ok(ret)
}

// --- GameModule_LoadWorld (0x0022f6b0). ---------------------------------------------------------

/// The loop head of the section wait.
const SECTION_WAIT_HEAD: u32 = 0x0022_f978;

/// `operator new(size, tag, 0, 0)` (`cMemMan_alloc`).
fn alloc(c: &mut Cpu, size: u32, tag: u32) -> R<u32> {
    gcall(c, MEM_ALLOC, [size, tag, 0, 0])
}

/// `target = "data/worlds/" + cBXString(record(iface) + offset)`: the location-name temporary and
/// the sum are dropped again. Answers the text `target` has afterwards.
fn assign_world_path(c: &mut Cpu, iface: u32, offset: u32, target: u32) -> R<u32> {
    let record = gcall(c, BE_RACE_RECORD, [iface])?;
    let location = bx::bx_string_ctor_cstr_value(c, sx(record.wrapping_add(offset)))?;
    let sum = bx::bx_string_op_plus_cstr_str_value(c, sx(STR_DATA_WORLDS), location)?;
    let target = bx::bx_string_assign_value(c, target, sum)?;
    bx::bx_string_dtor_value(c, sum)?;
    bx::bx_string_dtor_value(c, location)?;
    Ok(target)
}

/// `void GameModule_LoadWorld(GameModule* self)` (0x22f6b0, C++ `cGame_loadTrack`): load the race
/// track's world. Builds the world name `data/worlds/<location>` from the race interface's record
/// (`+0x44`, or `+0x34` when `gp - 0x1f38` is zero), mounts `<name>.big` in the game's big file,
/// loads the world, then creates the sky box (+0x14), the section manager (+0x78), the
/// surface-property cache (+0x44), the world sound (+0x4c) and the forward-diff cache, requests the
/// race's first section and runs `SectionMan_Update` / `World_Update` / `EAThread_Yield(0)` until
/// it is loaded, loads the camera triggers (`<dir>` as `|<dir>.cam`), creates the fog particle
/// manager (+0x18, 0x3010 bytes), the lens effects (+0x1c) and the view queries. The old body's
/// `v0` is the last `cBXString_dtor` call's (nothing reads it).
pub fn game_module_load_world(c: &mut Cpu, this: u32) -> R<()> {
    let be = gcall(c, BE_GET_BE, [])?;
    let iface = gcall(c, BELIBRARY_GET_INTERFACE, [be, 0])?;
    let mut name = lw(c, gp_at(c, GP_EMPTY_STRING));
    let flag = lw(c, gp_minus(c, GP_LOCATION_FLAG));
    let offset = if flag == 0 {
        RECORD_NAME_SHORT
    } else {
        RECORD_NAME_LONG
    };
    name = assign_world_path(c, iface, offset, name)?;

    // Mount `<name>.big`.
    let path = bx::bx_string_op_plus_str_cstr_value(c, name, sx(STR_BIG_EXT))?;
    let big_file = c.read_object::<GameModule, _>(this, |g| g.track_big_file);
    gcall(c, BIG_FILE_OPEN, [big_file, path, 0])?;
    bx::bx_string_dtor_value(c, path)?;

    // The world, sky box, section manager, surface-property cache, world sound, forward-diff.
    let world = c.read_object::<GameModule, _>(this, |g| g.world);
    let nash = c.read_object::<GameModule, _>(this, |g| g.nash);
    gcall(c, WORLD_LOAD, [world, name, nash])?;
    let sky = alloc(c, 0x18, STR_SKY_BOX)?;
    let sky = gcall(c, SKY_BOX_CTOR, [sky])?;
    c.object::<GameModule>(this).sky_box = sky;
    let section_man = alloc(c, 0x1d4, TAG_SECTION_MAN)?;
    let section_man = gcall(c, SECTION_MAN_CTOR, [section_man, this])?;
    c.object::<GameModule>(this).section_man = section_man;
    let surf_props = alloc(c, 0xd10, TAG_SURF_PROPS)?;
    c.object::<GameModule>(this).surf_prop_cache = surf_props;
    let surf_props = c.read_object::<GameModule, _>(this, |g| g.surf_prop_cache);
    // The surface settings are a typed object from here on.
    c.object::<SurfPropCache>(surf_props);
    gcall(c, SURF_PROP_CACHE_INIT_DEFAULTS, [surf_props])?;
    let world_sound = alloc(c, 0x250, TAG_WORLD_SOUND)?;
    let world_sound = gcall(c, WORLD_SOUND_CTOR, [world_sound, 0])?;
    c.object::<GameModule>(this).world_sound = world_sound;
    let nash = c.read_object::<GameModule, _>(this, |g| g.nash);
    gcall(c, NASH_CREATE_FWD_DIFF, [nash])?;

    // `dir` = "data/worlds/<location>" again (the section loads from it); the world is flagged
    // as loading while it is.
    let mut dir = lw(c, gp_at(c, GP_EMPTY_STRING));
    let world = c.read_object::<GameModule, _>(this, |g| g.world);
    let cache = world_cache(c, world);
    set_reader_throttled(c, cache, false);
    dir = assign_world_path(c, iface, RECORD_NAME_SHORT, dir)?;

    // Request the race's first section and wait for it.
    let record = gcall(c, BE_RACE_RECORD, [iface])?;
    let section_id = lw(c, record);
    let section_man = c.read_object::<GameModule, _>(this, |g| g.section_man);
    gcall(c, SECTION_MAN_LOAD_SECTION, [section_man, section_id, 0])?;
    let section_man = c.read_object::<GameModule, _>(this, |g| g.section_man);
    wr32(c, section_man.wrapping_add(SECTION_MAN_FLAG_1A4), 1);
    let mut round = 0u32;
    loop {
        let section_man = c.read_object::<GameModule, _>(this, |g| g.section_man);
        let loaded = call_full(
            c,
            SECTION_MAN_IS_LOADED,
            [sx(section_man), sx(section_id), 0, 0, 0, 0, 0, 0],
        )?;
        if loaded != 0 {
            break;
        }
        let section_man = c.read_object::<GameModule, _>(this, |g| g.section_man);
        gcall(c, SECTION_MAN_UPDATE, [section_man])?;
        let world = c.read_object::<GameModule, _>(this, |g| g.world);
        gcall(c, WORLD_UPDATE, [world])?;
        gcall(c, EA_THREAD_YIELD, [0])?;
        let stuck = "GameModule_LoadWorld: the first section never loaded";
        if !wait_round(c, &mut round, SECTION_WAIT_HEAD, stuck) {
            return Err(Unwound);
        }
    }
    let world = c.read_object::<GameModule, _>(this, |g| g.world);
    let cache = world_cache(c, world);
    set_reader_throttled(c, cache, true);

    // The camera triggers: `|<dir>` + ".cam".
    let prefixed = bx::bx_string_op_plus_cstr_str_value(c, sx(STR_CAM_PREFIX), dir)?;
    let cam_path = bx::bx_string_op_plus_str_cstr_value(c, prefixed, sx(STR_CAM_EXT))?;
    gcall(
        c,
        CAMERA_TRIGGER_MAN_EMPTY_HOOK,
        [CAMERA_TRIGGER_MAN, cam_path],
    )?;
    bx::bx_string_dtor_value(c, cam_path)?;
    bx::bx_string_dtor_value(c, prefixed)?;

    // The fog particle manager, lens effects and view queries.
    let fog = alloc(c, 0x3010, TAG_FOG)?;
    c.object::<FogParticleMan>(fog);
    adopt_fog_sort_keys(c);
    gcall(c, FOG_PARTICLE_MAN_CTOR, [fog])?;
    c.object::<FogParticleMan>(fog).vptr = FOG_VTABLE;
    c.object::<GameModule>(this).fog_man = fog;
    let lens = gcall(c, LENS_FX_MAN_CONSTRUCT, [])?;
    c.object::<GameModule>(this).lens_fx_man = lens;
    gcall(c, VIEW_QUERIES_CREATE, [])?;
    bx::bx_string_dtor_value(c, dir)?;
    bx::bx_string_dtor_value(c, name)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_game_module_load_world(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_load_world(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_game_module_create_section_script_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_create_section_script_table(c, crate::abi::arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_game_module_enter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_enter(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_game_module_unload(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_unload(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_game_module_cancel_overlay_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_cancel_overlay_state(c, arg(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_0430,
        a_game_module_create_section_script_table,
        "GameModule_CreateSectionScriptTable",
    ),
    (0x0023_0050, a_game_module_enter, "GameModule_Enter"),
    (0x0022_fa98, a_game_module_unload, "GameModule_Unload"),
    (
        0x0022_f6b0,
        a_game_module_load_world,
        "GameModule_LoadWorld",
    ),
    (
        0x0023_1280,
        a_game_module_cancel_overlay_state,
        "GameModule_CancelOverlayState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::difftest::{adopt_stale, hold_live};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::funcs::{FnEntry, register_functions};
    use ssx3_game_base::race::{Rider, RiderMetrix};
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::WScriptCacheEntry;
    use std::ptr::addr_of_mut;

    const GP_WORLD: u32 = 0x16c8;

    const WORLD_SCRIPT_CACHE: u32 = 4;

    // The offsets of typed fields, to fill the block.
    const RIDER_METRIX: u32 = 0x790;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `gameload_5`).
    const GATE: u32 = DATA + 0x34c0;
    const MAGIC: u32 = 0x5e24_001d;

    /// This module's private fixture range: `DATA + 0xe0_0000 .. DATA + 0xe4_0000`.
    const F: u32 = DATA + 0xe0_0000;

    const ENTRY_CREATE: u32 = 0x0023_0430;
    const ENTRY_ENTER: u32 = 0x0023_0050;
    const ENTRY_UNLOAD: u32 = 0x0022_fa98;
    const ENTRY_CANCEL: u32 = 0x0023_1280;

    const RESULT: u32 = F + 0x40;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn delta_for(seed: u32, salt: u32, r: &mut Rng) -> i16 {
        match (seed.wrapping_add(salt)) % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, f: u32) {
        put16(c, vt.wrapping_add(off), delta as u16);
        put32(c, vt.wrapping_add(off + 4), f);
    }

    fn bit(seed: u32, i: u32) -> bool {
        let mut x = (seed as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ (i as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
        x ^= x >> 29;
        x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x ^= x >> 32;
        x & 1 != 0
    }

    fn in_child(test: &str, env: &str) {
        let name = format!(
            "{}::{}",
            module_path!().split_once("::").map_or("", |p| p.1),
            test
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(env, "1")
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

    // --- GameModule_CreateSectionScriptTable boundary. ---------------------------------------

    static EMPTY_TABLE: [FnEntry; 0] = [];

    const CREATE_ROOT: u32 = F + 0x100;
    const CREATE_CACHE: u32 = F + 0x200;
    const CREATE_ENTRIES: u32 = F + 0x1000 + SCRIPT_ENTRY_SIZE;

    fn setup_create(c: &mut Cpu, seed: u32) {
        register_functions(&EMPTY_TABLE);
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_CREATE as u64, 0);
        c.pc = ENTRY_CREATE;
        put64(c, RESULT, 0);
        put32(c, GAME_GP.wrapping_add(GP_WORLD), CREATE_ROOT);
        put32(c, CREATE_ROOT + WORLD_SCRIPT_CACHE, CREATE_CACHE);
        hold_live::<World>(c, CREATE_ROOT);
        put32(
            c,
            CREATE_CACHE + SCRIPT_CACHE_SECTION_ENTRIES,
            CREATE_ENTRIES,
        );
        put32(
            c,
            GAME_GP.wrapping_add(GP_WSCRIPT),
            F + 0x2000 + 4 * (seed % 4),
        );

        let ids = [0u32, 1, 2, 3, 4, 5, u32::MAX];
        let kinds = [0i16, 1, 2, 5, -1, i16::MIN, 3, 4];
        let counts = [0u32, 1, u32::MAX, 0x8000_0000];
        let id = ids[(seed % 7) as usize];
        let kind = kinds[((seed / 7) % 8) as usize];
        let count = counts[((seed / 56) % 4) as usize];
        let entry = CREATE_ENTRIES.wrapping_add(id.wrapping_mul(SCRIPT_ENTRY_SIZE));
        put16(c, entry, kind as u16);
        put32(c, entry.wrapping_add(SCRIPT_ENTRY_COUNT), count);
        // Half of the seeds over a live typed cache entry.
        if r.next_u32() % 2 == 0 {
            adopt_stale::<WScriptCacheEntry>(c, entry);
        }

        let high = match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => r.next_u32() as u64 & 0xffff_ffff_0000_0000,
        };
        c.g[A0][0] = r.next_u32() as u64;
        c.g[A1][0] = high | id as u64;
    }

    fn old_create(c: &mut Cpu) {
        ssx3_ee::s06::f_00230430__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_create(c: &mut Cpu) {
        a_game_module_create_section_script_table(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches: kind < 2 (0, 1, -1, i16::MIN) skips the count read and returns 1; kind >= 2
    /// (2, 3, 4, 5) reads the count word, zero returns 0, nonzero (1, 0xffffffff, 0x80000000)
    /// creates the local table and forwards the whole 64-bit section id; section ids 0..5 and
    /// -1 (12-byte wraparound index); high bits on the forwarded a1. Not reached: callee
    /// unwinds (the deterministic boundary fake never unwinds).
    #[test]
    fn game_module_create_section_script_table_boundary() {
        const CHILD_ENV: &str = "SSX3_MAIN_GAMELOAD_5_CREATE_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary(old_create, new_create, 224, &|c, seed| {
                setup_create(c, seed)
            });
            return;
        }
        in_child(
            "game_module_create_section_script_table_boundary",
            CHILD_ENV,
        );
    }

    // --- GameModule_Enter boundary. ----------------------------------------------------------

    const ENTER_SELF: u32 = F + 0x100;
    const ENTER_APP: u32 = F + 0x300;
    const ENTER_CAMERA: u32 = F + 0x400;
    const ENTER_VT: u32 = F + 0x500;

    fn setup_enter(c: &mut Cpu, seed: u32) {
        register_functions(&EMPTY_TABLE);
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_ENTER as u64, 0);
        c.pc = ENTRY_ENTER;
        put64(c, RESULT, 0);
        fill(c, &mut r, ENTER_SELF, 0x200 / 4);
        fill(c, &mut r, ENTER_APP, 0x120 / 4);
        put32(c, ENTER_SELF + GM_LOAD_INDICATOR, r.next_u32());
        put32(c, ENTER_SELF + GM_WORLD, r.next_u32());
        put32(c, ENTER_APP + APP_FELOCALE, r.next_u32());

        put32(c, GAME_GP.wrapping_sub(GP_APP), ENTER_APP);
        put32(c, GAME_GP.wrapping_sub(GP_ENTER_CLEAR), r.next_u32());
        put32(c, GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), r.next_u32());
        put32(c, GAME_GP.wrapping_sub(GP_RENDERER), r.next_u32());
        put32(c, GAME_GP.wrapping_add(GP_WORLD_TRIGGER_MAN), r.next_u32());
        put32(c, GAME_GP.wrapping_add(GP_SSX_AUDIO), r.next_u32());
        put32(c, GAME_GP.wrapping_add(GP_CAMERA), ENTER_CAMERA);
        put32(c, ENTER_CAMERA + CAMERA_VTABLE, ENTER_VT);
        slot(
            c,
            ENTER_VT,
            CAMERA_SLOT_88,
            delta_for(seed, 0, &mut r),
            fakes::FAKE + 0x10,
        );
        slot(
            c,
            ENTER_VT,
            CAMERA_SLOT_20,
            delta_for(seed, 1, &mut r),
            fakes::FAKE + 0x20,
        );
        put32(
            c,
            GAME_GP.wrapping_add(GP_ENTER_FLAG_12D8),
            r.next_u32() | 1,
        );
        put32(
            c,
            GAME_GP.wrapping_add(GP_ENTER_FLAG_1234),
            r.next_u32() | 1,
        );
        put32(
            c,
            GAME_GP.wrapping_add(GP_ENTER_FLAG_14E8),
            r.next_u32() | 1,
        );
        c.g[A0][0] = sx(ENTER_SELF);
    }

    fn old_enter(c: &mut Cpu) {
        ssx3_ee::s06::f_00230050__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_enter(c: &mut Cpu) {
        a_game_module_enter(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Straight-line 9-call hook; branches: the two camera vtable deltas (0, +4, -4, 0x7ffc,
    /// i16::MIN, random), the cleared gp-0x9e4 word and the three flags overwritten to 1. Not
    /// reached: callee unwinds (the deterministic boundary fake never unwinds).
    #[test]
    fn game_module_enter_boundary() {
        const CHILD_ENV: &str = "SSX3_MAIN_GAMELOAD_5_ENTER_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary(old_enter, new_enter, 64, &|c, seed| setup_enter(c, seed));
            return;
        }
        in_child("game_module_enter_boundary", CHILD_ENV);
    }

    // --- GameModule_Unload boundary. ---------------------------------------------------------

    static UNLOAD_TABLE: [FnEntry; 2] = [
        FnEntry {
            start: 0x0023_70a0,
            end: 0x0023_7140,
            f: ssx3_ee::s06::f_002370a0,
        },
        FnEntry {
            start: 0x0024_2518,
            end: 0x0024_253c,
            f: ssx3_ee::s06::f_00242518,
        },
    ];

    const U_SELF: u32 = F + 0x0100;
    const U_APP: u32 = F + 0x0500;
    const U_GRMAN: u32 = F + 0x0800;
    const U_GRMAN_VT: u32 = F + 0x1c00;
    const U_IFACE: u32 = F + 0x2000;
    const U_IFACE_VT: u32 = F + 0x2100;
    const U_GAME: u32 = F + 0x2200;
    const U_AI: u32 = F + 0x2300;
    const U_RIDER0: u32 = F + 0x9000;
    const U_RIDER1: u32 = F + 0xa000;
    const U_METRIX0: u32 = F + 0xb000;
    const U_METRIX1: u32 = F + 0xb204;

    const U_SKY: u32 = F + 0x4000;
    const U_FOG: u32 = F + 0x34000;
    const U_WS: u32 = F + 0x4200;
    const U_CROWD2D: u32 = F + 0x4300;
    const U_CROWD3D: u32 = F + 0x4400;
    const U_MULTI: u32 = F + 0x4500;
    const U_PLAYBACK: u32 = F + 0x4600;
    const U_INST: u32 = F + 0x4700;
    const U_VIEW: u32 = F + 0x4800;
    const U_AI_OBJ: u32 = F + 0x4900;
    const U_REPLAY: u32 = F + 0x4a00;
    const U_STREAM: u32 = F + 0x4b00;
    const U_SECTION: u32 = F + 0x4c00;
    const U_FX: u32 = F + 0x4d00;
    const U_LIGHT: u32 = F + 0x4e00;
    const U_WORLD: u32 = F + 0x4f00;
    const U_OCC: u32 = F + 0x5000;
    const U_BIG: u32 = F + 0x5100;
    const U_FONT: u32 = F + 0x5200;
    const U_NASH: u32 = F + 0x5300;
    const U_MENU: u32 = F + 0x5500;
    const U_SOUND: u32 = F + 0x5600;
    const U_UI: u32 = F + 0x5700;
    const U_INPUT: u32 = F + 0x5800;
    const U_SURF: u32 = F + 0x5900;
    const U_CUT: u32 = F + 0x5a00;
    const U_LOAD: u32 = F + 0x5b00;
    const U_LENS: u32 = F + 0x20000;
    const U_TIMER: u32 = F + 0x30000;

    const U_VT_SKY: u32 = F + 0x10000;
    const U_VT_FOG: u32 = F + 0x10040;
    const U_VT_WS: u32 = F + 0x10080;
    const U_VT_AI: u32 = F + 0x100c0;
    const U_VT_STREAM: u32 = F + 0x10100;
    const U_VT_LENS: u32 = F + 0x10140;

    fn fake_input_sync_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_input_sync_dtor),
                ssx3_ee::s06::f_002370a0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_occlusion_man_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_occlusion_man_dtor),
                ssx3_ee::s06::f_00242518__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002370A0),
                fake_input_sync_dtor,
                prev_cell(fake_input_sync_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00242518),
                fake_occlusion_man_dtor,
                prev_cell(fake_occlusion_man_dtor),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn unload_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0014_dd58 => Map::AsWith(*r, U_IFACE as u64),
            _ => Map::Keep,
        }
    }

    fn setup_unload(c: &mut Cpu, seed: u32) {
        register_functions(&UNLOAD_TABLE);
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_UNLOAD as u64, 0);
        c.pc = ENTRY_UNLOAD;
        put64(c, RESULT, 0);
        arm(c);

        fill(c, &mut r, U_SELF, 0x240 / 4);
        fill(c, &mut r, U_APP, 0x140 / 4);
        fill(c, &mut r, U_GRMAN, 0x1100 / 4);
        fill(c, &mut r, U_GRMAN_VT, 0x400 / 4);
        fill(c, &mut r, U_IFACE, 0x40 / 4);
        fill(c, &mut r, U_IFACE_VT, 0x40 / 4);
        fill(c, &mut r, U_GAME, 0x40 / 4);
        fill(c, &mut r, U_AI, 0x40 / 4);
        fill(c, &mut r, U_RIDER0, 0x800 / 4);
        fill(c, &mut r, U_RIDER1, 0x800 / 4);
        fill(c, &mut r, U_METRIX0, 0x200 / 4);
        fill(c, &mut r, U_METRIX1, 0x200 / 4);
        fill(c, &mut r, NETWORK_OPT, 0x500 / 4);
        fill(c, &mut r, U_TIMER, 0x40 / 4);

        put32(c, GAME_GP.wrapping_add(GP_TIMER_BLOCK), U_TIMER);
        put32(c, GAME_GP.wrapping_sub(GP_PAUSE_DEPTH), r.next_u32() | 1);
        put32(c, GAME_GP.wrapping_sub(GP_APP), U_APP);
        put32(c, GAME_GP.wrapping_sub(GP_RENDERER), U_GRMAN);
        put32(c, GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), F + 0x31000);
        put32(c, GAME_GP.wrapping_add(GP_SSX_AUDIO), F + 0x31100);
        put32(c, GAME_GP.wrapping_add(GP_WORLD_TRIGGER_MAN), F + 0x31200);

        put32(c, U_APP + APP_BE, F + 0x31300);
        put32(c, U_APP + APP_GAME, U_GAME);
        put32(c, U_APP + APP_FE_ASYNC_MAN, F + 0x31400);
        put32(c, U_GRMAN + RENDERER_VTABLE, U_GRMAN_VT);
        for (i, off) in [RENDERER_SLOT_98, RENDERER_SLOT_190, RENDERER_SLOT_388]
            .into_iter()
            .enumerate()
        {
            slot(
                c,
                U_GRMAN_VT,
                off,
                delta_for(seed, 7 + i as u32, &mut r),
                fakes::FAKE + 0x100 + 0x10 * i as u32,
            );
        }
        slot(
            c,
            U_IFACE_VT,
            8,
            delta_for(seed, 6, &mut r),
            fakes::FAKE + 0x1c0,
        );

        put32(c, U_GAME + GM_AI, U_AI);
        put32(c, U_AI + AI_RIDERS, U_RIDER0);
        put32(c, U_AI + AI_RIDERS + 4, U_RIDER1);
        put32(c, U_RIDER0 + RIDER_METRIX, U_METRIX0);
        put32(c, U_RIDER1 + RIDER_METRIX, U_METRIX1);
        for (rider, metrix) in [(U_RIDER0, U_METRIX0), (U_RIDER1, U_METRIX1)] {
            hold_live::<Rider>(c, rider);
            hold_live::<RiderMetrix>(c, metrix);
        }

        // Network mode: inactive, active with f4 clear, and active with chan 0/1/negative.
        let (active, f4, chan) = match seed % 6 {
            0 => (0u32, 1u32, 0u32),
            1 => (1, 0, 2),
            2 => (1, 1, 0),
            3 => (1, 1, 1),
            4 => (1, 1, u32::MAX),
            _ => (1, 1, 0x8000_0000),
        };
        put32(c, NETWORK_OPT + NETWORK_OPT_ACTIVE, active);
        put32(c, NETWORK_OPT + NETWORK_OPT_F4, f4);
        put32(c, NETWORK_OPT + NETWORK_OPT_CHAN, chan);

        // Always-called pointers.
        put32(c, U_SELF + GM_SURF_PROPS, U_SURF);
        put32(c, U_SELF + GM_CUTSCENE_TRANSITION, U_CUT);
        put32(c, U_SELF + GM_LOAD_INDICATOR, U_LOAD);
        let box_id = if seed % 3 == 0 { 0 } else { r.next_u32() };
        put32(c, U_SELF + GM_MENU_FONT, box_id);

        // Optional owned fields: each toggled by a deterministic seed bit.
        let fields: [(u32, u32, u32); 25] = [
            (0, GM_SKYBOX, U_SKY),
            (1, GM_FOG, U_FOG),
            (2, GM_LENS, U_LENS),
            (3, GM_SCRIPT_MAN, U_WS),
            (4, GM_CROWD_2D, U_CROWD2D),
            (5, GM_CROWD_3D, U_CROWD3D),
            (6, GM_MULTI_PARTICLE, U_MULTI),
            (7, GM_PLAYBACK, U_PLAYBACK),
            (8, GM_INSTANCES, U_INST),
            (9, GM_VIEW_MAN, U_VIEW),
            (10, GM_AI, U_AI_OBJ),
            (11, GM_REPLAY, U_REPLAY),
            (12, GM_STREAM_PAUSE, U_STREAM),
            (13, GM_SECTION_MAN, U_SECTION),
            (14, GM_FX_LOADER, U_FX),
            (15, GM_LIGHTS, U_LIGHT),
            (16, GM_WORLD, U_WORLD),
            (17, GM_OCCLUSION, U_OCC),
            (18, GM_BIG_FILE, U_BIG),
            (19, GM_DEBUG_FONT, U_FONT),
            (20, GM_NASH, U_NASH),
            (21, GM_MENU_SYS, U_MENU),
            (22, GM_WORLD_SOUND, U_SOUND),
            (23, GM_UI, U_UI),
            (24, GM_INPUT_SYNC, U_INPUT),
        ];
        for &(i, off, obj) in &fields {
            put32(c, U_SELF + off, if bit(seed, i) { obj } else { 0 });
        }
        // The virtual-delete objects' vtable pointers.
        put32(c, U_SKY + 0x0c, U_VT_SKY);
        put32(c, U_FOG + 0x04, U_VT_FOG);
        put32(c, U_LENS + 0x649c, U_VT_LENS);
        put32(c, U_WS + 0x494, U_VT_WS);
        put32(c, U_AI_OBJ + 0xcc, U_VT_AI);
        put32(c, U_STREAM + 0x00, U_VT_STREAM);
        slot(
            c,
            U_VT_SKY,
            8,
            delta_for(seed, 0, &mut r),
            fakes::FAKE + 0x40,
        );
        slot(
            c,
            U_VT_FOG,
            8,
            delta_for(seed, 1, &mut r),
            fakes::FAKE + 0x50,
        );
        slot(
            c,
            U_VT_LENS,
            8,
            delta_for(seed, 2, &mut r),
            fakes::FAKE + 0x60,
        );
        slot(
            c,
            U_VT_WS,
            8,
            delta_for(seed, 3, &mut r),
            fakes::FAKE + 0x70,
        );
        slot(
            c,
            U_VT_AI,
            8,
            delta_for(seed, 4, &mut r),
            fakes::FAKE + 0x80,
        );
        slot(
            c,
            U_VT_STREAM,
            8,
            delta_for(seed, 5, &mut r),
            fakes::FAKE + 0x90,
        );
        put32(c, U_IFACE + 0x0c, U_IFACE_VT);
        // About half the seeds adopt the fog manager (after every raw write): its vtable word
        // is then read from the typed object.
        if seed & 0x10 != 0 {
            c.note_block(U_FOG, 0x3010);
            c.object::<FogParticleMan>(U_FOG);
        }
        // And about half adopt the lens manager's views, whose last word is its vtable pointer.
        if seed & 0x20 != 0 {
            use ssx3_game_base::lens::LensViews;
            c.object::<LensViews>(LensViews::at(U_LENS));
        }
        c.g[A0][0] = sx(U_SELF);
        c.next_event = if seed & 8 != 0 { 0 } else { c.next_event };
    }

    fn old_unload(c: &mut Cpu) {
        ssx3_ee::s06::f_0022fa98__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_unload(c: &mut Cpu) {
        a_game_module_unload(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches: network inactive, active with f4 clear, active with chan 0/1/negative (both
    /// my-stats alignment arms: metrix0 unaligned, metrix1 aligned) plus the 12-byte tails and
    /// the interface vtable call; every optional owned-object null/non-null branch; the Nash
    /// 8-entry destructor loop; the six virtual-delete and three renderer slot deltas; the
    /// cleared `SSXApp->Game`, pause depth and timer word; event checks with `next_event = 0`.
    /// Not reached: the opponent-stats aligned arm (its destination `NETWORK_OPT + 0x3dc`
    /// = 0x534f0c is not 8-byte aligned, so `(src | dst) & 7 == 0` is never true) and callee
    /// unwinds (the deterministic boundary fake never unwinds).
    #[test]
    fn game_module_unload_boundary() {
        const CHILD_ENV: &str = "SSX3_MAIN_GAMELOAD_5_UNLOAD_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary_mapped(
                old_unload,
                new_unload,
                64,
                &|c, seed| setup_unload(c, seed),
                unload_map,
                &[],
            );
            return;
        }
        in_child("game_module_unload_boundary", CHILD_ENV);
    }

    // --- GameModule_CancelOverlayState boundary. ---------------------------------------------

    const C_GAME: u32 = F + 0x100;
    const C_OBJ: u32 = F + 0x400;
    const C_VT: u32 = F + 0x500;

    fn setup_cancel(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_CANCEL as u64, 0);
        c.pc = ENTRY_CANCEL;
        put64(c, RESULT, 0);
        fill(c, &mut r, C_GAME, 0x240 / 4);
        put32(
            c,
            C_GAME + GM_PENDING_OVERLAY,
            if seed & 1 != 0 { 0 } else { r.next_u32() | 1 },
        );
        put32(
            c,
            C_GAME + GM_OVERLAY_ID,
            if seed & 2 != 0 { 0 } else { r.next_u32() | 1 },
        );
        put32(c, C_GAME + GM_OVERLAY_STATE, C_OBJ);
        put32(c, C_OBJ + 0x0c, C_VT);
        slot(
            c,
            C_VT,
            0x20,
            delta_for(seed, 0, &mut r),
            fakes::FAKE + 0x10,
        );
        c.g[A0][0] = sx(C_GAME);
    }

    fn old_cancel(c: &mut Cpu) {
        ssx3_ee::s06::f_00231280__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_cancel(c: &mut Cpu) {
        a_game_module_cancel_overlay_state(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches: pending overlay flag zero vs nonzero (only the nonzero case writes 0); overlay
    /// id zero vs nonzero (skips vs calls the virtual slot and clears both words); vtable deltas
    /// 0, +4, -4, 0x7ffc, i16::MIN and random. Not reached: callee unwinds (the deterministic
    /// boundary fake never unwinds).
    #[test]
    fn game_module_cancel_overlay_state_boundary() {
        const CHILD_ENV: &str = "SSX3_MAIN_GAMELOAD_5_CANCEL_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary(old_cancel, new_cancel, 64, &|c, seed| setup_cancel(c, seed));
            return;
        }
        in_child("game_module_cancel_overlay_state_boundary", CHILD_ENV);
    }

    // --- GameModule_LoadWorld boundary. ------------------------------------------------------
    // The old body runs for real together with the generated `cBXString` family (so its strings
    // are real); the allocation, free, `memcpy` and `strlen` leaves, the race-record getter and
    // the section-loaded query answer from here, every other callee answers from the call index
    // (`fake_det`). The typed side keeps the strings as Rust values, so the map drops the records
    // of the `cBXString` entry points and of what they call among themselves; what those wrote
    // stays in the whole-RAM diff, and the leaf calls are compared in order.

    const ENTRY_LOAD: u32 = 0x0022_f6b0;
    const L_NEXT: u32 = F + 0x20;
    const L_CNT: u32 = F + 0x24;
    const L_LIMIT: u32 = F + 0x28;
    const L_SELF: u32 = F + 0x100;
    const L_HOLD: u32 = F + 0x400;
    const L_WORLD: u32 = F + 0x500;
    const L_BIG: u32 = F + 0x1000;
    const L_REC: u32 = F + 0x1100;
    const L_ALT: u32 = F + 0x1400;
    const L_HEAP: u32 = F + 0x8000;
    const EMPTY_STRING: u32 = 0x0048_dcd4;

    fn fake_alloc_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc_named),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let p = c.bus.read32(L_NEXT);
        c.bus.write32(L_NEXT, p.wrapping_add(0x80));
        c.g[V0][0] = p as u64;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_free), ssx3_ee::s10::f_00317e98__generated);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s15::f_0041605c__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = u32::min(c.g[A2][0] as u32, 0x400);
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strlen),
                ssx3_ee::s15::f_00416810__generated,
            );
        }
        let ptr = c.g[A0][0] as u32;
        let mut n = 0u32;
        while n < 0x400 && c.bus.read8(ptr.wrapping_add(n)) != 0 {
            n += 1;
        }
        c.g[V0][0] = n as u64;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    /// `func_00144BC0(iface)`: the race record.
    fn fake_race_record(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_race_record),
                ssx3_ee::s01::f_00144bc0__generated,
            );
        }
        c.g[V0][0] = L_REC as u64;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    /// `func_0022D278(sectionMan, id)`: not loaded for the first `L_LIMIT` queries.
    fn fake_section_loaded(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_section_loaded),
                ssx3_ee::s05::f_0022d278__generated,
            );
        }
        let n = c.bus.read32(L_CNT);
        c.bus.write32(L_CNT, n.wrapping_add(1));
        c.g[V0][0] = (n >= c.bus.read32(L_LIMIT)) as u64;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn arm_load(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_alloc_named,
                prev_cell(fake_alloc_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_free,
                prev_cell(fake_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144BC0),
                fake_race_record,
                prev_cell(fake_race_record),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022D278),
                fake_section_loaded,
                prev_cell(fake_section_loaded),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    /// The functions that run real code in this test: the `cBXString` family and the leaves and
    /// queries above (everything else is a fake callee).
    fn load_table() -> &'static [FnEntry] {
        static TABLE: std::sync::OnceLock<Vec<FnEntry>> = std::sync::OnceLock::new();
        TABLE
            .get_or_init(|| {
                const REAL: [u32; 20] = [
                    0x0014_4bc0,
                    0x0022_d278,
                    0x0031_7e30,
                    0x0031_7e98,
                    0x0031_7fe8,
                    0x0031_8040,
                    0x0031_80b8,
                    0x0031_8120,
                    0x0031_8188,
                    0x0031_81e8,
                    0x0031_8260,
                    0x0031_82d8,
                    0x0031_83d8,
                    0x0031_8448,
                    0x0031_84e8,
                    0x0031_8540,
                    0x0031_8630,
                    0x0031_86d0,
                    0x0041_605c,
                    0x0041_6810,
                ];
                ssx3_ee::FUNCTIONS
                    .iter()
                    .filter(|e| REAL.contains(&e.start))
                    .copied()
                    .collect()
            })
            .as_slice()
    }

    fn put_text(c: &mut Cpu, a: u32, text: &[u8]) {
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(a.wrapping_add(i as u32), *b);
        }
        c.bus.write8(a.wrapping_add(text.len() as u32), 0);
    }

    /// A static string: negative count, length and capacity words, the characters.
    fn put_static_string(c: &mut Cpu, text_at: u32, text: &[u8]) {
        put32(c, text_at.wrapping_sub(0xc), 0xffff_ffff);
        put32(c, text_at.wrapping_sub(8), text.len() as u32);
        put32(c, text_at.wrapping_sub(4), text.len() as u32);
        put_text(c, text_at, text);
    }

    fn load_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            // The cBXString entry points (ctor_cstr, OpPlus x2, assign, dtor) and what they call
            // among themselves (ctor_copy, AllocBuffer, Release, AllocBeforeWrite, AllocCopy,
            // AssignCopy, AssignCStr, ConcatCopy, CopyBeforeWrite).
            0x0031_7fe8 | 0x0031_8040 | 0x0031_80b8 | 0x0031_8120 | 0x0031_8188 | 0x0031_81e8
            | 0x0031_8260 | 0x0031_82d8 | 0x0031_83d8 | 0x0031_8448 | 0x0031_84e8 | 0x0031_8540
            | 0x0031_8630 | 0x0031_86d0 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    /// 36 seeds: `gp - 0x1f38` zero or not (the record's `+0x34` or `+0x44` name; the second
    /// location name is always `+0x34`), 0..2 section-wait rounds, the shared empty string as
    /// `gp + 0xda0`'s word or a static string of its own (an empty location name then yields that
    /// string, and `assign` takes the `AssignCopy` branch), and three pairs of names (both empty,
    /// short, 11 characters).
    fn setup_load(c: &mut Cpu, seed: u32) {
        register_functions(load_table());
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_LOAD as u64, 0);
        c.pc = ENTRY_LOAD;
        arm_load(c);

        fill(c, &mut r, L_SELF, 0x240 / 4);
        put32(c, L_SELF + GM_BIG_FILE, L_BIG);
        put32(c, L_SELF + GM_WORLD, L_HOLD);
        put32(c, L_HOLD, L_WORLD);
        hold_live::<World>(c, L_HOLD);
        fill(c, &mut r, L_WORLD, 0x400 / 4);

        put32(c, L_NEXT, L_HEAP);
        put32(c, L_CNT, 0);
        put32(c, L_LIMIT, (seed >> 1) % 3);

        // The shared empty string and the literals the world paths are built from.
        put_static_string(c, EMPTY_STRING, b"");
        put_text(c, STR_DATA_WORLDS, b"data/worlds/");
        put_text(c, STR_BIG_EXT, b".big");
        put_text(c, STR_CAM_PREFIX, b"|");
        put_text(c, STR_CAM_EXT, b".cam");
        put_static_string(c, L_ALT, b"alt");
        let empty = if (seed >> 3) & 1 != 0 {
            L_ALT
        } else {
            EMPTY_STRING
        };
        put32(c, GAME_GP.wrapping_add(GP_EMPTY_STRING), empty);
        put32(c, GAME_GP.wrapping_sub(GP_LOCATION_FLAG), seed & 1);

        // The race record: id, the short (+0x34) and long (+0x44) location names.
        put32(c, L_REC, 0x1234_0000 | seed);
        let (short, long): (&[u8], &[u8]) = match (seed >> 4) % 3 {
            0 => (b"", b""),
            1 => (b"ab", b"alaska"),
            _ => (b"mesablanca1", b"peak3"),
        };
        put_text(c, L_REC + RECORD_NAME_SHORT, short);
        put_text(c, L_REC + RECORD_NAME_LONG, long);
        c.g[A0][0] = sx(L_SELF);
    }

    fn old_load(c: &mut Cpu) {
        ssx3_ee::s06::f_0022f6b0__generated(c);
    }

    fn new_load(c: &mut Cpu) {
        a_game_module_load_world(c);
    }

    /// Branches: both location-name offsets, empty and non-empty names, `gp + 0xda0` as the
    /// shared empty string and as a static string (`ctor_cstr` of an empty name answers it,
    /// `dtor` frees its block, `assign` copies), 0..2 rounds of the section wait (the update,
    /// world update and yield calls, the first pass skipping them). Not reached: an empty `OpPlus`
    /// sum (the literals are never empty), the wait bound.
    #[test]
    fn game_module_load_world_boundary() {
        const CHILD_ENV: &str = "SSX3_MAIN_GAMELOAD_5_LOAD_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary_mapped(
                old_load,
                new_load,
                36,
                &|c, seed| setup_load(c, seed),
                load_map,
                &[],
            );
            // And with each call in turn not coming back, those inside the strings too.
            fakes::boundary_mapped_unwinding(
                old_load,
                new_load,
                1164,
                97,
                &|c, seed| setup_load(c, seed),
                load_map,
                &[],
            );
            // The two rounds of seed 4 are time, not charges.
            let mut c = crate::difftest::fresh();
            setup_load(&mut c, 4);
            let start = c.now();
            c.start_clock();
            c.next_event = u64::MAX;
            new_load(&mut c);
            assert_eq!(
                (c.now() - start).cycles(),
                2 * ssx3_game_base::waits::testing::LINE
            );
            return;
        }
        in_child("game_module_load_world_boundary", CHILD_ENV);
    }

    fakes::child_callees! { no_callees: }

    /// The nine calls, two of them virtual; each one unwinds.
    #[test]
    fn game_module_enter_unwinds() {
        fakes::in_child(module_path!(), "game_module_enter_unwinds", || {
            fakes::boundary_unwinding(old_enter, new_enter, 100, &|c, seed| {
                c.pc = 0x0023_0050;
                let mut r = fakes::machine(c, seed, 0x23_0050, 9);
                no_callees();
                const BASE: u32 = DATA + 0x4_0000;
                let (this, app, camera, vt) =
                    (BASE + 0x100, BASE + 0x200, BASE + 0x300, BASE + 0x400);
                c.g[A0][0] = this as u64;
                for off in [0x10u32, 0x94] {
                    put32(c, this + off, r.next_u32());
                }
                put32(c, GAME_GP - GP_APP, app);
                put32(c, app + 0x8c, r.next_u32());
                for off in [GP_SCRIPT_ENGINE, GP_RENDERER] {
                    put32(c, GAME_GP - off, r.next_u32());
                }
                for off in [GP_WORLD_TRIGGER_MAN, GP_SSX_AUDIO] {
                    put32(c, GAME_GP + off, r.next_u32());
                }
                put32(c, GAME_GP + GP_CAMERA, camera);
                put32(c, camera + CAMERA_VTABLE, vt);
                for (off, target) in [(0x88, fakes::FAKE), (0x20, fakes::FAKE + 0x10)] {
                    put16(c, vt + off, (r.next_u32() & 0xfffc) as u16);
                    put32(c, vt + off + 4, target);
                }
            });
        });
    }
}
