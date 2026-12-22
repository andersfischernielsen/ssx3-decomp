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
//! Held: `GameModule_LoadWorld` (0x0022f6b0), Rule 4. Its old 0x110-byte frame carries seven
//! 16-byte `cBXString` temporaries at `frame+0x00..frame+0x6f` (`name`, `a`/`path`/`dir`, `b` at
//! `+0x20` or `+0x30`, `a`/`b` at `+0x40`/`+0x50`, and `path` at `+0x60`). Legacy
//! `cBXString_ctor_cstr` (0x3182d8), `cBXString_OpPlusCStrStr` (0x3186d0),
//! `cBXString_OpPlusStrCStr` (0x318630) and `cBXString_assign` (0x318448) write them, the body
//! reads the first word back (`lw(sp+0x10)`) and passes the stack objects across calls to
//! `BigFile_Mount` (0x316978), `World_Load` (0x3a6ae0), `CameraTriggerMan_EmptyHook` (0x16ca10)
//! and `cBXString_dtor` (0x318260). Frontier: `frame+0x00..frame+0x6f`.
//!
//! n43 status: still held. The producers are not owned-result yet: `cBXString_OpPlusCStrStr`
//! (0x3186d0) and `cBXString_OpPlusStrCStr` (0x318630) are themselves held in `bxstring.rs`
//! (Rule 4: their `ConcatCopy` temporary lives in their own frame) and have no typed port or
//! owned-text core; `cBXString_ctor_cstr`/`assign`/`dtor` are typed but only as guest-object
//! operations (text pointer in the object, refcounted buffer in the guest heap), and the callees
//! (`BigFile_Mount`, `World_Load`, `CameraTriggerMan_EmptyHook`) take the `cBXString` by guest
//! pointer. Needed first: owned `OpPlusCStrStr`/`OpPlusStrCStr` cores in `bxstring.rs`
//! (concatenation of a C string and a string to a Rust value, with the guest buffer built only
//! when lent) and a pointer-lending form for the three consumers.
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
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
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
const GP_WORLD: u32 = 0x16c8; // gp+0x16c8: World*
const GP_PROCESS_LIST: u32 = 0x2898; // gp+0x2898: GameProcess priority list
const GP_WSCRIPT: u32 = 0xce8; // gp+0xce8: WScriptMan*
const GP_WORLD_TRIGGER_MAN: u32 = 0x21e4; // gp+0x21e4: D_004A52D4
const GP_PAUSE_DEPTH: u32 = 0x69c; // gp-0x69c: D_004A2A54
const GP_TIMER_BLOCK: u32 = 0x2a74; // gp+0x2a74: D_004A5B64
const GP_ENTER_FLAG_12D8: u32 = 0x12d8; // gp+0x12d8: D_004A43C8
const GP_ENTER_FLAG_1234: u32 = 0x1234; // gp+0x1234: D_004A4324
const GP_ENTER_FLAG_14E8: u32 = 0x14e8; // gp+0x14e8: D_004A45D8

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
const RIDER_METRIX: u32 = 0x790;
const METRIX_STATS: u32 = 0xfc;
const METRIX_STATS_END: u32 = 0x19c;

/// `World` / `cWScriptCache` fields for the section-script table.
const WORLD_SCRIPT_CACHE: u32 = 4;
#[cfg(all(test, feature = "ee-reference"))]
const SCRIPT_CACHE_SECTION_ENTRIES: u32 = 4;
#[cfg(all(test, feature = "ee-reference"))]
const SCRIPT_ENTRY_SIZE: u32 = 0x0c;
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
const GM_AI: u32 = 0x0c;
const GM_WORLD: u32 = 0x10;
const GM_SKYBOX: u32 = 0x14;
const GM_FOG: u32 = 0x18;
const GM_LENS: u32 = 0x1c;
const GM_NASH: u32 = 0x20;
const GM_DEBUG_FONT: u32 = 0x24;
const GM_REPLAY: u32 = 0x28;
const GM_FX_LOADER: u32 = 0x2c;
const GM_SCRIPT_MAN: u32 = 0x30;
const GM_PLAYBACK: u32 = 0x34;
const GM_CROWD_2D: u32 = 0x38;
const GM_CROWD_3D: u32 = 0x3c;
const GM_MULTI_PARTICLE: u32 = 0x40;
const GM_SURF_PROPS: u32 = 0x44;
const GM_UI: u32 = 0x48;
const GM_WORLD_SOUND: u32 = 0x4c;
const GM_CUTSCENE_TRANSITION: u32 = 0x64;
const GM_SECTION_MAN: u32 = 0x78;
const GM_INPUT_SYNC: u32 = 0x7c;
const GM_VIEW_MAN: u32 = 0x84;
const GM_INSTANCES: u32 = 0x88;
const GM_OCCLUSION: u32 = 0x8c;
const GM_LIGHTS: u32 = 0x90;
const GM_LOAD_INDICATOR: u32 = 0x94;
const GM_STREAM_PAUSE: u32 = 0x98;
const GM_MENU_SYS: u32 = 0xa4;
const GM_BIG_FILE: u32 = 0xa8;
const GM_MENU_FONT: u32 = 0x220;

/// `GameModule` overlay-state fields.
const GM_OVERLAY_STATE: u32 = 0x204;
const GM_PENDING_OVERLAY: u32 = 0x208;
const GM_OVERLAY_ID: u32 = 0x20c;

/// `AI` rider array.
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
/// section id is `a1`, `a0` is overwritten): when the section's 12-byte script-cache entry has
/// kind >= 2 and a nonzero count, create the section's local script table. Returns the old
/// body's live `v0` (1 for kind < 2, the count word when it is zero, or the callee's answer).
pub fn game_module_create_section_script_table(c: &mut Cpu, section_id: u64) -> R<u64> {
    let world = lw(c, gp_at(c, GP_WORLD));
    let script_cache = lw(c, world.wrapping_add(WORLD_SCRIPT_CACHE));
    let entry = read_cache(c, script_cache).entry_addr(section_id as u32);
    let kind = c.lh(entry);
    if (kind as i64) < 2 {
        return Ok(1);
    }
    let count = c.lw(entry.wrapping_add(SCRIPT_ENTRY_COUNT));
    if count == 0 {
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

    let load_indicator = lw(c, this.wrapping_add(GM_LOAD_INDICATOR));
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
    let world = lw(c, this.wrapping_add(GM_WORLD));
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
        let ai = lw(c, game.wrapping_add(GM_AI));
        let rider = lw(c, ai.wrapping_add(AI_RIDERS + mine_offset));
        let metrix = lw(c, rider.wrapping_add(RIDER_METRIX));
        let mut src = metrix.wrapping_add(METRIX_STATS);
        let end = metrix.wrapping_add(METRIX_STATS_END);
        let mut dst = NETWORK_OPT.wrapping_add(NETWORK_OPT_MY_STATS);
        if (src | dst) & 7 == 0 {
            copy_aligned_block(c, &mut src, &mut dst, end, 0x0022_fba4);
        } else {
            copy_unaligned_block(c, &mut src, &mut dst, end, 0x0022_fb48);
        }
        copy_tail12(c, src, dst);

        // Opponent stats: the other rider's block at NETWORK_OPT + 0x3dc.
        let app = lw(c, gp_minus(c, GP_APP));
        let game = lw(c, app.wrapping_add(APP_GAME));
        let ai = lw(c, game.wrapping_add(GM_AI));
        let rider = lw(c, ai.wrapping_add(AI_RIDERS + side_offset));
        let metrix = lw(c, rider.wrapping_add(RIDER_METRIX));
        let mut src = metrix.wrapping_add(METRIX_STATS);
        let end = metrix.wrapping_add(METRIX_STATS_END);
        let mut dst = NETWORK_OPT.wrapping_add(NETWORK_OPT_OPP_STATS);
        // The destination word is not 8-byte aligned, so the old aligned arm is unreachable.
        if (src | dst) & 7 == 0 {
            copy_aligned_block(c, &mut src, &mut dst, end, 0x0022_fc70);
        } else {
            copy_unaligned_block(c, &mut src, &mut dst, end, 0x0022_fc1c);
        }
        copy_tail12(c, src, dst);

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

    let ui = lw(c, this.wrapping_add(GM_UI));
    if ui != 0 {
        gcall(c, UI_ENGINE_DTOR, [ui, 3])?;
    }
    let input_sync = lw(c, this.wrapping_add(GM_INPUT_SYNC));
    if input_sync != 0 {
        gcall(c, INPUT_SYNC_DTOR, [input_sync, 3])?;
    }

    let cutscene = lw(c, this.wrapping_add(GM_CUTSCENE_TRANSITION));
    gcall(c, CUTSCENE_TRANSITION_MAN_FORCE_OFF, [cutscene])?;
    let surf_props = lw(c, this.wrapping_add(GM_SURF_PROPS));
    gcall(c, SURF_PROP_CACHE_PURGE, [surf_props])?;
    let surf_props = lw(c, this.wrapping_add(GM_SURF_PROPS));
    gcall(c, BUILTIN_DELETE, [surf_props])?;

    let skybox = lw(c, this.wrapping_add(GM_SKYBOX));
    if skybox != 0 {
        vdelete(c, skybox, 0x0c)?;
    }
    let fog = lw(c, this.wrapping_add(GM_FOG));
    if fog != 0 {
        vdelete(c, fog, 0x04)?;
    }
    let lens = lw(c, this.wrapping_add(GM_LENS));
    if lens != 0 {
        vdelete(c, lens, 0x649c)?;
    }

    gcall(c, PATH_DATA_FREE, [PATH_DATA])?;
    let nash = lw(c, this.wrapping_add(GM_NASH));
    gcall(c, NASH_DESTROY_FWD_DIFF, [nash])?;
    let menu = lw(c, this.wrapping_add(GM_MENU_SYS));
    if menu != 0 {
        gcall(c, MENU_SYS_DTOR, [menu, 3])?;
    }

    gcall(c, PROCESS_LIST_MERGE_PENDING, [process_list, 1])?;
    gcall(c, PROCESS_LIST_SHUTDOWN, [process_list])?;

    let script_man = lw(c, this.wrapping_add(GM_SCRIPT_MAN));
    if script_man != 0 {
        vdelete(c, script_man, 0x494)?;
    }
    let crowd_2d = lw(c, this.wrapping_add(GM_CROWD_2D));
    if crowd_2d != 0 {
        gcall(c, CROWD_MAN_2D_DTOR, [crowd_2d, 3])?;
    }
    let crowd_3d = lw(c, this.wrapping_add(GM_CROWD_3D));
    if crowd_3d != 0 {
        gcall(c, CROWD_MAN_3D_DTOR, [crowd_3d, 3])?;
    }
    let multi_particle = lw(c, this.wrapping_add(GM_MULTI_PARTICLE));
    if multi_particle != 0 {
        gcall(c, MULTI_PARTICLE_MAN_DTOR, [multi_particle, 3])?;
    }
    let playback = lw(c, this.wrapping_add(GM_PLAYBACK));
    if playback != 0 {
        gcall(c, PLAYBACK_MAN_DTOR, [playback, 3])?;
    }
    let instances = lw(c, this.wrapping_add(GM_INSTANCES));
    if instances != 0 {
        gcall(c, INSTANCES_MAN_DTOR, [instances, 3])?;
    }

    gcall(c, CAMERA_TRIGGER_MAN_PURGE, [CAMERA_TRIGGER_MAN])?;
    gcall(c, WORLD_PAINTER_FREE_VIEW_QUERIES, [])?;
    let view_man = lw(c, this.wrapping_add(GM_VIEW_MAN));
    if view_man != 0 {
        gcall(c, GAME_VIEW_MAN_DTOR, [view_man, 3])?;
    }
    let ai = lw(c, this.wrapping_add(GM_AI));
    if ai != 0 {
        vdelete(c, ai, 0xcc)?;
    }
    let replay = lw(c, this.wrapping_add(GM_REPLAY));
    if replay != 0 {
        gcall(c, REPLAY_DTOR, [replay, 3])?;
    }
    let stream_pause = lw(c, this.wrapping_add(GM_STREAM_PAUSE));
    if stream_pause != 0 {
        vdelete(c, stream_pause, 0x00)?;
    }

    let section_man = lw(c, this.wrapping_add(GM_SECTION_MAN));
    if section_man != 0 {
        gcall(c, SECTION_MAN_DTOR, [section_man, 3])?;
    }
    let fx_loader = lw(c, this.wrapping_add(GM_FX_LOADER));
    if fx_loader != 0 {
        gcall(c, FX_LOADER_DTOR, [fx_loader, 3])?;
    }
    let lights = lw(c, this.wrapping_add(GM_LIGHTS));
    if lights != 0 {
        gcall(c, WORLD_LIGHT_MAN_DTOR, [lights, 3])?;
    }
    let world = lw(c, this.wrapping_add(GM_WORLD));
    if world != 0 {
        gcall(c, WORLD_DTOR, [world, 3])?;
    }
    let occlusion = lw(c, this.wrapping_add(GM_OCCLUSION));
    if occlusion != 0 {
        gcall(c, OCCLUSION_MAN_DTOR, [occlusion, 3])?;
    }
    let big_file = lw(c, this.wrapping_add(GM_BIG_FILE));
    if big_file != 0 {
        gcall(c, BIG_FILE_DTOR, [big_file, 3])?;
    }

    let load_indicator = lw(c, this.wrapping_add(GM_LOAD_INDICATOR));
    gcall(c, BUILTIN_DELETE, [load_indicator])?;
    let font = lw(c, this.wrapping_add(GM_DEBUG_FONT));
    if font != 0 {
        gcall(c, FONT_DTOR, [font, 3])?;
    }
    let nash = lw(c, this.wrapping_add(GM_NASH));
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
    let menu_font = lw(c, this.wrapping_add(GM_MENU_FONT));
    renderer_call(c, RENDERER_SLOT_190, &[menu_font])?;
    let graphics = lw(c, gp_minus(c, GP_RENDERER));
    gcall(c, GRAPHICS_MAN_FREE_TEXTURES, [graphics])?;
    gcall(c, IRRADIANCE_FREE, [IRRADIANCE_DATABASE])?;

    let app = lw(c, gp_minus(c, GP_APP));
    wr32(c, app.wrapping_add(APP_GAME), 0);
    let sound = lw(c, this.wrapping_add(GM_WORLD_SOUND));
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
    let pending = lw(c, game.wrapping_add(GM_PENDING_OVERLAY));
    if pending != 0 {
        wr32(c, game.wrapping_add(GM_PENDING_OVERLAY), 0);
    }
    let overlay_id = lw(c, game.wrapping_add(GM_OVERLAY_ID));
    if overlay_id == 0 {
        return Ok(0);
    }
    let obj = lw(c, game.wrapping_add(GM_OVERLAY_STATE));
    let vt = lw(c, obj.wrapping_add(0x0c));
    let delta = c.lh(vt.wrapping_add(0x20)) as u32;
    let target = lw(c, vt.wrapping_add(0x24));
    let ret = call_full(
        c,
        target,
        [sx(obj.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, game.wrapping_add(GM_OVERLAY_STATE), 0);
    wr32(c, game.wrapping_add(GM_OVERLAY_ID), 0);
    Ok(ret)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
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
        0x0023_1280,
        a_game_module_cancel_overlay_state,
        "GameModule_CancelOverlayState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::funcs::{register_functions, FnEntry};
    use std::ptr::addr_of_mut;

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
    const U_RIDER0: u32 = F + 0x2400;
    const U_RIDER1: u32 = F + 0x2c00;
    const U_METRIX0: u32 = F + 0x3400;
    const U_METRIX1: u32 = F + 0x3604;

    const U_SKY: u32 = F + 0x4000;
    const U_FOG: u32 = F + 0x4100;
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
}
