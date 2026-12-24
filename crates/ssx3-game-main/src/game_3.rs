//! `game_3` (main): the section manager's sky/event/location flow and the frame's UI pass.
//!
//! The `SectionMan`, `GameModule`, graphics manager, view manager, camera, sky box, font, render
//! state and race-interface objects stay in guest RAM at their original layouts and are reached
//! through the named offsets below. The section tables (`cSectionMan_mSectionMap` at
//! `0x0044216c`, the location/group table at `0x00442488` and the location-mode table at
//! `0x00442820`) and the gp-relative game singletons are read at their real addresses.
//!
//! Calls into code that is still register-level (the section load/unload/queue helpers, game
//! state and back-end flows, the graphics manager's virtual slots, the menu, audio and world
//! trigger updates, same-unit included) stay `call_full` calls by address with whole 64-bit
//! argument lanes and, for the virtual graphics slots, the real slot implementations' ABI, so
//! the call logs match the generated bodies'. The `GameModule_RenderUI` frame is opened at its
//! original `0xe0` size for the one stack-lent clear-colour vector (the accepted typed-scratch
//! bridge); the other scratch vectors are written directly to the font object.
//!
//! Floats: `GameModule_RenderUI` converts the screen size with the PS2 unsigned/signed
//! `cvt.s.w` forms and multiplies the font scale and the frame delta with [`FpuF32`] (the PS2
//! FPU model); the clear colour and the identity-matrix argument are plain bit patterns.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the `0xe0` frame kept for the stack pointer the clear-colour call receives), the old FPU
//! register leftovers and saved float-restore moves, stale argument registers for callees that
//! ignore them, incidental void `v0` leftovers on early returns and the old table-read dispatch
//! (the native switch implements the real table mapping). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::{Ai, GameCamera, GameModule};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SECTION_MAN_REQUEST_UNLOAD: u32 = 0x0022_d598;
const SECTION_MAN_REQUEST_LOAD: u32 = 0x0022_d3d8;
const SECTION_MAN_START_EVENT_SWITCH: u32 = 0x0022_d640;
const SECTION_MAN_QUEUE_SECTION: u32 = 0x0022_e298;
const SECTION_MAN_LOAD_EVENT: u32 = 0x0022_d088;

const SKYBOX_RESET: u32 = 0x0035_3d98;
const SKYBOX_SET_SECTION: u32 = 0x0035_3cf0;

const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_SET_STATE: u32 = 0x0014_de68;
const AI_RESET_STAT_TOTALS: u32 = 0x0012_b180;
const BENEWRACE_SET_GAME_MODE: u32 = 0x0014_4df0;
const BENEWRACE_SET_GAME_EVENT: u32 = 0x0014_51e8;
const GAMEMODE_MAN_INIT: u32 = 0x0023_8160;
const GAME_SET_STATE: u32 = 0x0023_1250;
const GAME_IS_PRELOADED_READY: u32 = 0x0023_12d8;

const BUCKET_MAN_RENDER: u32 = 0x0035_50a0;
const SCRIPT_ENGINE_RENDER: u32 = 0x0027_89c0;
const UI_ENGINE_RENDER_2D: u32 = 0x0039_7df8;
const LOAD_INDICATOR_RENDER: u32 = 0x001f_31e0;
const MENU_SYS_IS_ACTIVE: u32 = 0x002c_c098;
const MENU_SYS_RENDER: u32 = 0x002c_c350;
const SSX_AUDIO_UPDATE: u32 = 0x0028_5bf8;
const WORLD_TRIGGER_UPDATE: u32 = 0x002b_5d78;

// --- Guest data, tables and constants. ---------------------------------------------------------

/// `cSectionMan` fields.
const SM_SKY_ENABLED: u32 = 0x1a4;
const SM_SKY_CHANGE_PENDING: u32 = 0x1a8;
const SM_PENDING_SKY_ID: u32 = 0x1ac;
const SM_OWNER: u32 = 0x1b0;
const SM_EVENT_SWITCH_PHASE: u32 = 0x1b4;
const SM_EVENT_SWITCH_ARG: u32 = 0x1b8;
const SM_LOCATION: u32 = 0x1bc;
const SM_EVENT_LOADED: u32 = 0x1c0;
const SM_RESTART_PENDING: u32 = 0x1cc;

/// `cSectionMan_mSectionMap`: 50 entries of `{ iWorldSectionID @ +0; State @ +4; ... }`, 0x10
/// bytes each.
const SECTION_MAP: u32 = 0x0044_216c;
const SECTION_MAP_ENTRY: u32 = 0x10;

/// `cSectionMan_mLocationMap_CEA8`: 0x28-byte entries `{ LocationID @ +0; iNumSection @ +4;
/// iBESkySectionID @ +8; iBETransportSectionID @ +0xc; iBESectionID[6] @ +0x10 }`.
const LOCATION_GROUP_MAP: u32 = 0x0044_2488;
const LOCATION_GROUP_ENTRY: u32 = 0x28;
const GROUP_COUNT: u32 = 0x04;
const GROUP_SKY: u32 = 0x08;
const GROUP_TRANSPORT: u32 = 0x0c;
const GROUP_IDS: u32 = 0x10;

/// `cSectionMan_mLocationModeMap`: 0x8-byte entries `{ LocationID @ +0; Mode @ +4 }`.
const LOCATION_MODE_MAP: u32 = 0x0044_2820;
const LOCATION_MODE_ENTRY: u32 = 0x08;
const LOCATION_MODE_OFF: u32 = 0x04;

/// `cSectionMan` sky-swap loop head (event back edge).
const APPLY_SKY_LOOP_HEAD: u32 = 0x0022_dec8;
const REQUEST_EVENT_OUTER_HEAD: u32 = 0x0022_cf40;
const REQUEST_EVENT_INNER_HEAD: u32 = 0x0022_cf50;
const REQUEST_EVENT_LOAD_HEAD: u32 = 0x0022_cfe8;

/// `SkyBox` fields and `GameModule` fields.
const SKYBOX_SECTION: u32 = 0x10;
#[cfg(all(test, feature = "ee-reference"))]
const GM_AI: u32 = 0x0c;
#[cfg(all(test, feature = "ee-reference"))]
const GM_SKY_BOX: u32 = 0x14;
#[cfg(all(test, feature = "ee-reference"))]
const GM_DEBUG_FONT: u32 = 0x24;
#[cfg(all(test, feature = "ee-reference"))]
const GM_UI: u32 = 0x48;
#[cfg(all(test, feature = "ee-reference"))]
const GM_SECTION_MAN: u32 = 0x78;
#[cfg(all(test, feature = "ee-reference"))]
const GM_VIEW_MAN: u32 = 0x84;
#[cfg(all(test, feature = "ee-reference"))]
const GM_LOAD_INDICATOR: u32 = 0x94;
#[cfg(all(test, feature = "ee-reference"))]
const GM_MENU_SYS: u32 = 0xa4;
#[cfg(all(test, feature = "ee-reference"))]
const GM_FRAME_TICKS: u32 = 0xac;
#[cfg(all(test, feature = "ee-reference"))]
const GM_CUR_STATE: u32 = 0x214;

/// `AI` field zeroed by `SectionMan_OnEventTrigger`.
#[cfg(all(test, feature = "ee-reference"))]
const AI_EVENT_TIMER_TICK: u32 = 0x0c;

/// `cSSXApp` fields.
const APP_GAME: u32 = 0x84;
const APP_GAME_MODE_MAN: u32 = 0xc0;

/// `GameViewMan` fields (`+4` cameras, `+0x10` count, `+0x14` current view, `+0x18` view rects).
const VIEWMAN_CAMS: u32 = 0x04;
const VIEWMAN_COUNT: u32 = 0x10;
const VIEWMAN_CUR: u32 = 0x14;
const VIEWMAN_VIEW_OFF: u32 = 0x18;
const VIEWMAN_VIEW_STRIDE: u32 = 0x10;
#[cfg(all(test, feature = "ee-reference"))]
const CAMERA_VIEW: u32 = 0x00;
#[cfg(all(test, feature = "ee-reference"))]
const CAMERA_NEAR: u32 = 0x04;
#[cfg(all(test, feature = "ee-reference"))]
const CAMERA_FAR: u32 = 0x08;
const CAMERA_MATRIX: u32 = 0x40;

/// `PS2GraphicsMan` (reachable through `gp - 0x854`).
const GFX_VTABLE: u32 = 0x10d8;
const GFX_CUR_STATE: u32 = 0xe84;
const GFX_LAYER_INDEX: u32 = 0x24;
const GFX_LAYER_ARRAY: u32 = 0xf50;

/// Graphics-manager v-table slots used by `GameModule_RenderUI`.
const GFX_SLOT_GET_WIDTH: u32 = 0x50;
const GFX_SLOT_GET_HEIGHT: u32 = 0x58;
const GFX_SLOT_SET_CLEAR_COLOUR: u32 = 0x78;
const GFX_SLOT_END_FRAME: u32 = 0xa0;
const GFX_SLOT_SET_VIEWPORT: u32 = 0xb8;
const GFX_SLOT_SET_VIEWPORT_RECT: u32 = 0xc0;
const GFX_SLOT_SET_PERSPECTIVE: u32 = 0xc8;
const GFX_SLOT_SET_ORTHO: u32 = 0xd0;
const GFX_SLOT_LOAD_MATRIX: u32 = 0x110;
/// `PS2GraphicsMan_LoadMatrix`, the typed implementation of the load-matrix slot.
const LOAD_MATRIX: u32 = 0x0039_5c38;

/// `RenderState` fields in `PS2GraphicsMan::curState`.
const RENDER_STATE_BITS0: u32 = 0x00;
const RENDER_STATE_BITS1: u32 = 0x04;
const RENDER_STATE_BITS2: u32 = 0x08;
const RENDER_STATE_TEXID: u32 = 0x12;

/// `DebugFont` fields.
const FONT_SCALE_X: u32 = 0x30;
const FONT_SCALE_Y: u32 = 0x34;
const FONT_SCALE_OUT_X: u32 = 0x38;
const FONT_SCALE_OUT_Y: u32 = 0x3c;
const FONT_STYLE_VEC: u32 = 0x28;
const FONT_COLOUR_VEC: u32 = 0x40;

/// `t4mat_Identity`.
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;

/// `gp`-relative globals read by `GameModule_RenderUI` and `SectionMan_OnEventTrigger`.
const GP_GFX_MAN: u32 = 0x854;
const GP_SCRIPT_ENGINE: u32 = 0x84c;
const GP_SSX_AUDIO: u32 = 0x410;
const GP_WORLD_TRIGGER: u32 = 0x21e4;
const GP_DEPTH_FOG_ENABLE: u32 = 0x1234;
const GP_FONT_SCALE: u32 = 0x51dc;
const GP_FRAME_DT: u32 = 0x51d8;
const GP_APP: u32 = 0x848;
const GP_BUCKET_MAN: u32 = 0x2898;

/// Global status bytes read by `SectionMan_OnEventTrigger`.
const BENEWRACE_FLAGS: u32 = 0x0053_5c10;
const BENEWRACE_GAME_PATH: u32 = 0x0053_5c11;
const BENEWRACE_GAME_EVENT: u32 = 0x0053_5c12;

/// `GameModule_RenderUI` loop head (event back edge).
const RENDER_UI_LOOP_HEAD: u32 = 0x0022_c8a8;
const RENDER_UI_FRAME_BYTES: u32 = 0xe0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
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

/// The PS2 `lwc1` + `cvt.s.w` (signed or the unsigned halve/add sequence) result of a `v0`
/// whole-register value.
fn raw_to_fpu(v: u64) -> FpuF32 {
    if (v as i64) < 0 {
        let w = v as u32;
        let half = FpuF32::from_i32(((w >> 1) | (w & 1)) as i32);
        half + half
    } else {
        FpuF32::from_i32(v as u32 as i32)
    }
}

/// Write the debug font scale and colour vectors as the old inlined `SetScale` and assignments
/// did.
fn write_font_style(c: &mut Cpu, me: u32, scale: FpuF32, two: FpuF32, one: FpuF32, zero: FpuF32) {
    let font = sx(c.read_object::<GameModule, _>(me, |g| g.debug_font));
    let f0 = FpuF32(c.bus.read32((font as u32).wrapping_add(FONT_SCALE_X))) * scale;
    let f1 = FpuF32(c.bus.read32((font as u32).wrapping_add(FONT_SCALE_Y))) * scale;
    c.bus
        .write32((font as u32).wrapping_add(FONT_SCALE_OUT_X), f0.0);
    c.bus
        .write32((font as u32).wrapping_add(FONT_SCALE_OUT_Y), f1.0);
    let font = c.read_object::<GameModule, _>(me, |g| g.debug_font);
    c.bus.write32(font.wrapping_add(FONT_STYLE_VEC), two.0);
    c.bus.write32(font.wrapping_add(FONT_STYLE_VEC + 4), two.0);
    let font = c.read_object::<GameModule, _>(me, |g| g.debug_font);
    c.bus.write32(font.wrapping_add(FONT_COLOUR_VEC), one.0);
    c.bus
        .write32(font.wrapping_add(FONT_COLOUR_VEC + 4), scale.0);
    c.bus
        .write32(font.wrapping_add(FONT_COLOUR_VEC + 8), scale.0);
    c.bus
        .write32(font.wrapping_add(FONT_COLOUR_VEC + 0xc), zero.0);
}

// --- SectionMan_ApplySky (0x22de98). -----------------------------------------------------------

/// `void SectionMan_ApplySky(SectionMan* self)` (0x22de98): when a sky swap is enabled and
/// pending, unload every sky section 0x2c..0x30 except the pending one, then switch the sky
/// box to the pending sky's world section unless it is already there. Leaves `v0` 0 on the two
/// early exits and -1 after the swap.
pub fn section_man_apply_sky(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    if c.lw(me.wrapping_add(SM_SKY_CHANGE_PENDING)) == 0 {
        return Ok(0);
    }
    if c.lw(me.wrapping_add(SM_SKY_ENABLED)) == 0 {
        return Ok(0);
    }

    let mut current = c.lw(me.wrapping_add(SM_PENDING_SKY_ID));
    let mut sky = 0x2cu32;
    while sky < 49 {
        if sx(sky) != current {
            call_full(
                c,
                SECTION_MAN_REQUEST_UNLOAD,
                [this, sx(sky), 0, 0, 0, 0, 0, 0],
            )?;
        }
        sky = sky.wrapping_add(1);
        if sky < 49 {
            current = c.lw(me.wrapping_add(SM_PENDING_SKY_ID));
            if event_due(c) {
                deliver_event_here(c, APPLY_SKY_LOOP_HEAD);
            }
        }
    }

    let current = c.lw(me.wrapping_add(SM_PENDING_SKY_ID)) as u32;
    let owner = c.lw(me.wrapping_add(SM_OWNER));
    let sky_box = sx(c.read_object::<GameModule, _>(owner as u32, |g| g.sky_box));
    let id = c.lw(SECTION_MAP.wrapping_add(current.wrapping_mul(SECTION_MAP_ENTRY)));
    if c.lw((sky_box as u32).wrapping_add(SKYBOX_SECTION)) != id {
        call_full(c, SKYBOX_RESET, [sky_box, 0, 0, 0, 0, 0, 0, 0])?;
        let owner = c.lw(me.wrapping_add(SM_OWNER));
        let sky_box = sx(c.read_object::<GameModule, _>(owner as u32, |g| g.sky_box));
        call_full(c, SKYBOX_SET_SECTION, [sky_box, id, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(me.wrapping_add(SM_SKY_ENABLED), 0);
    c.sw(me.wrapping_add(SM_PENDING_SKY_ID), u64::MAX);
    c.sw(me.wrapping_add(SM_SKY_CHANGE_PENDING), 0);
    Ok(u64::MAX)
}

// --- SectionMan_AdvanceEventSwitchSync (0x22d668). ---------------------------------------------

/// `void SectionMan_AdvanceEventSwitchSync(SectionMan* self, int arg)` (0x22d668): the event
/// switch state machine: with a nonzero whole-register `arg` and phase 0..4, phase 0 stores
/// `arg` and enters phase 3, phase 1 enters phase 3, phase 2 enters phase 4, phases 3 and 4
/// stay.
pub fn oc436_section_man_advance_event_switch_sync(c: &mut Cpu, this: u32, arg: u64) {
    if arg == 0 {
        return;
    }
    let state = c.lw(this.wrapping_add(SM_EVENT_SWITCH_PHASE));
    if state >= 5 {
        return;
    }
    match state as u32 {
        0 => {
            wr32(c, this.wrapping_add(SM_EVENT_SWITCH_ARG), arg as u32);
            wr32(c, this.wrapping_add(SM_EVENT_SWITCH_PHASE), 3);
        }
        1 => wr32(c, this.wrapping_add(SM_EVENT_SWITCH_PHASE), 3),
        2 => wr32(c, this.wrapping_add(SM_EVENT_SWITCH_PHASE), 4),
        _ => {}
    }
}

// --- GameModule_RenderUI (0x22c830). -----------------------------------------------------------

/// `void GameModule_RenderUI(GameModule* self)` (0x22c830): per-view graphics setup and bucket
/// rendering, the full-screen 2D pass (viewport, debug font, script engine, UI, load indicator,
/// and the menu when active), the screen clear and frame draw with depth fog disabled, then the
/// audio and world-trigger updates and the frame-tick reset.
pub fn game_module_render_ui(c: &mut Cpu, this_full: u64) -> R<()> {
    let me = this_full as u32;
    with_frame(c, RENDER_UI_FRAME_BYTES, |c, frame| -> R<()> {
        let gp = c.g[GP][0] as u32;
        let viewman0 = sx(c.read_object::<GameModule, _>(me, |g| g.view_man));
        let count = c.lw((viewman0 as u32).wrapping_add(VIEWMAN_COUNT));
        if count != 0 {
            let mut viewman_for_cur = viewman0;
            let mut i: u32 = 0;
            let mut view_off = VIEWMAN_VIEW_OFF;
            loop {
                let gr_loop = c.lw(gp.wrapping_sub(GP_GFX_MAN));
                let vm_for_cur = viewman_for_cur as u32;
                c.sw(vm_for_cur.wrapping_add(VIEWMAN_CUR), sx(i));
                i = i.wrapping_add(1);
                let vm = sx(c.read_object::<GameModule, _>(me, |g| g.view_man));
                let vt = c.lw((gr_loop as u32).wrapping_add(GFX_VTABLE));
                let cur = c.lw((vm as u32).wrapping_add(VIEWMAN_CUR));
                let view_ptr = sx((vm as u32).wrapping_add(view_off));
                let delta = c.lh((vt as u32).wrapping_add(GFX_SLOT_SET_VIEWPORT_RECT));
                view_off = view_off.wrapping_add(VIEWMAN_VIEW_STRIDE);
                let cur_off = sx((cur as u32) << 2);
                let fnptr = c.lw((vt as u32).wrapping_add(GFX_SLOT_SET_VIEWPORT_RECT + 4));
                let cam_slot = sx((vm as u32).wrapping_add(cur_off as u32));
                let this_vp = sx((gr_loop as u32).wrapping_add(delta as u32));
                let cam = c.lw((cam_slot as u32).wrapping_add(VIEWMAN_CAMS));
                call_full(c, fnptr as u32, [this_vp, view_ptr, 1, 0, 0, 0, 0, 0])?;

                let gr = c.lw(gp.wrapping_sub(GP_GFX_MAN));
                let cam_addr = cam as u32;
                c.f[12] = c.read_object::<GameCamera, _>(cam_addr, |k| k.fov);
                let vt = c.lw((gr as u32).wrapping_add(GFX_VTABLE));
                c.f[13] = c.read_object::<GameCamera, _>(cam_addr, |k| k.near);
                let delta = c.lh((vt as u32).wrapping_add(GFX_SLOT_SET_PERSPECTIVE));
                let fnptr = c.lw((vt as u32).wrapping_add(GFX_SLOT_SET_PERSPECTIVE + 4));
                c.f[14] = c.read_object::<GameCamera, _>(cam_addr, |k| k.far);
                let this_persp = sx((gr as u32).wrapping_add(delta as u32));
                call_full(c, fnptr as u32, [this_persp, 0, 0, 0, 0, 0, 0, 0])?;

                let gr = c.lw(gp.wrapping_sub(GP_GFX_MAN));
                let cam_mat = sx((cam as u32).wrapping_add(CAMERA_MATRIX));
                let vt = c.lw((gr as u32).wrapping_add(GFX_VTABLE));
                let delta = c.lh((vt as u32).wrapping_add(GFX_SLOT_LOAD_MATRIX));
                let fnptr = c.lw((vt as u32).wrapping_add(GFX_SLOT_LOAD_MATRIX + 4));
                let this_mat = sx((gr as u32).wrapping_add(delta as u32));
                if fnptr as u32 == LOAD_MATRIX {
                    // The typed loader takes the camera's view matrix by value.
                    let rows = c.read_object::<GameCamera, _>(cam as u32, |k| {
                        std::array::from_fn(|r| {
                            std::array::from_fn(|i| VuF32(k.view_matrix[r * 4 + i]))
                        })
                    });
                    ssx3_game_render::font::load_matrix_rows(c, this_mat as u32, rows);
                } else {
                    // Any other loader reads the view matrix from guest RAM.
                    c.release_object(cam as u32);
                    call_full(c, fnptr as u32, [this_mat, cam_mat, 0, 0, 0, 0, 0, 0])?;
                }

                let gr = c.lw(gp.wrapping_sub(GP_GFX_MAN));
                let index = c.lw((gr as u32).wrapping_add(GFX_LAYER_INDEX));
                let state_top = c.lw((gr as u32).wrapping_add(GFX_CUR_STATE));
                let bucket = sx(gp.wrapping_add(GP_BUCKET_MAN));
                let layer_addr = (gr as u32).wrapping_add((index as u32) << 2);
                let layer = c.lw(layer_addr.wrapping_add(GFX_LAYER_ARRAY));
                c.sh((state_top as u32).wrapping_add(RENDER_STATE_TEXID), layer);

                let t0 = c.lw(gp.wrapping_sub(GP_GFX_MAN));
                let st = c.lw((t0 as u32).wrapping_add(GFX_CUR_STATE));
                let v = ((rd32(c, (st as u32).wrapping_add(RENDER_STATE_BITS1)) & !0xf80) | 0x380)
                    as u64;
                c.sw((st as u32).wrapping_add(RENDER_STATE_BITS1), v);
                let st = c.lw((t0 as u32).wrapping_add(GFX_CUR_STATE));
                let v =
                    ((rd32(c, (st as u32).wrapping_add(RENDER_STATE_BITS0)) & !0x30) | 0x30) as u64;
                c.sw((st as u32).wrapping_add(RENDER_STATE_BITS0), v);
                let st = c.lw((t0 as u32).wrapping_add(GFX_CUR_STATE));
                let v = ((rd32(c, (st as u32).wrapping_add(RENDER_STATE_BITS1)) & !0x0180_0000)
                    | 0x0080_0000) as u64;
                c.sw((st as u32).wrapping_add(RENDER_STATE_BITS1), v);
                let st = c.lw((t0 as u32).wrapping_add(GFX_CUR_STATE));
                let v = ((rd32(c, (st as u32).wrapping_add(RENDER_STATE_BITS1)) & !0x0030_0000)
                    | 0x0030_0000) as u64;
                c.sw((st as u32).wrapping_add(RENDER_STATE_BITS1), v);
                let st = c.lw((t0 as u32).wrapping_add(GFX_CUR_STATE));
                let v = ((rd32(c, (st as u32).wrapping_add(RENDER_STATE_BITS1)) & !0x000f_f000)
                    | 0x0000_d000) as u64;
                c.sw((st as u32).wrapping_add(RENDER_STATE_BITS1), v);
                let st = c.lw((t0 as u32).wrapping_add(GFX_CUR_STATE));
                let v = ((rd32(c, (st as u32).wrapping_add(RENDER_STATE_BITS2)) & !0x3e0) | 0x80)
                    as u64;
                c.sw((st as u32).wrapping_add(RENDER_STATE_BITS2), v);

                call_full(c, BUCKET_MAN_RENDER, [bucket, 3, 0, 0, 0, 0, 0, 0])?;

                let vm2 = sx(c.read_object::<GameModule, _>(me, |g| g.view_man));
                let count = c.lw((vm2 as u32).wrapping_add(VIEWMAN_COUNT));
                if sx(i) < count {
                    viewman_for_cur = sx(c.read_object::<GameModule, _>(me, |g| g.view_man));
                    if event_due(c) {
                        deliver_event_here(c, RENDER_UI_LOOP_HEAD);
                    }
                    continue;
                }
                break;
            }
        }

        // The full-screen viewport call: the slot-23 function address is the one captured from
        // the original v-table before the screen-size queries, and its adjusted `this` is cached.
        let gr = c.lw(gp.wrapping_sub(GP_GFX_MAN));
        let vt = c.lw((gr as u32).wrapping_add(GFX_VTABLE));
        let delta23 = c.lh((vt as u32).wrapping_add(GFX_SLOT_SET_VIEWPORT));
        let slot23_fn_addr = sx((vt as u32).wrapping_add(GFX_SLOT_SET_VIEWPORT + 4));
        let delta10 = c.lh((vt as u32).wrapping_add(GFX_SLOT_GET_WIDTH));
        let this23 = sx((gr as u32).wrapping_add(delta23 as u32));
        let fn10 = c.lw((vt as u32).wrapping_add(GFX_SLOT_GET_WIDTH + 4));
        let this10 = sx((gr as u32).wrapping_add(delta10 as u32));
        let width_raw = call_full(c, fn10 as u32, [this10, 0, 0, 0, 0, 0, 0, 0])?;
        let width = raw_to_fpu(width_raw);

        let gr = c.lw(gp.wrapping_sub(GP_GFX_MAN));
        let vt = c.lw((gr as u32).wrapping_add(GFX_VTABLE));
        let delta11 = c.lh((vt as u32).wrapping_add(GFX_SLOT_GET_HEIGHT));
        let fn11 = c.lw((vt as u32).wrapping_add(GFX_SLOT_GET_HEIGHT + 4));
        let this11 = sx((gr as u32).wrapping_add(delta11 as u32));
        let height_raw = call_full(c, fn11 as u32, [this11, 0, 0, 0, 0, 0, 0, 0])?;
        let height = raw_to_fpu(height_raw);

        let fn23 = c.lw(slot23_fn_addr as u32);
        c.f[12] = 0;
        c.f[13] = 0;
        c.f[14] = width.0;
        c.f[15] = height.0;
        call_full(c, fn23 as u32, [this23, 1, 0, 0, 0, 0, 0, 0])?;

        let scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_FONT_SCALE)));
        let gr = c.lw(gp.wrapping_sub(GP_GFX_MAN));
        let vt = c.lw((gr as u32).wrapping_add(GFX_VTABLE));
        let delta26 = c.lh((vt as u32).wrapping_add(GFX_SLOT_SET_ORTHO));
        let fn26 = c.lw((vt as u32).wrapping_add(GFX_SLOT_SET_ORTHO + 4));
        let this26 = sx((gr as u32).wrapping_add(delta26 as u32));
        c.f[12] = 0;
        c.f[13] = 0;
        c.f[14] = 0x4420_0000;
        c.f[15] = 0x43f0_0000;
        c.f[16] = 0;
        c.f[17] = 0x3f80_0000;
        call_full(c, fn26 as u32, [this26, 0, 0, 0, 0, 0, 0, 0])?;

        let gr = c.lw(gp.wrapping_sub(GP_GFX_MAN));
        let vt = c.lw((gr as u32).wrapping_add(GFX_VTABLE));
        let delta34 = c.lh((vt as u32).wrapping_add(GFX_SLOT_LOAD_MATRIX));
        let fn34 = c.lw((vt as u32).wrapping_add(GFX_SLOT_LOAD_MATRIX + 4));
        let this34 = sx((gr as u32).wrapping_add(delta34 as u32));
        call_full(
            c,
            fn34 as u32,
            [this34, sx(IDENTITY_MATRIX), 0, 0, 0, 0, 0, 0],
        )?;

        let gr = c.lw(gp.wrapping_sub(GP_GFX_MAN));
        let st = c.lw((gr as u32).wrapping_add(GFX_CUR_STATE));
        let v = ((rd32(c, (st as u32).wrapping_add(RENDER_STATE_BITS2)) & !0x3e0) | 0x300) as u64;
        c.sw((st as u32).wrapping_add(RENDER_STATE_BITS2), v);
        let st = c.lw((gr as u32).wrapping_add(GFX_CUR_STATE));
        let v = ((rd32(c, (st as u32).wrapping_add(RENDER_STATE_BITS1)) & !0x7c) | 0x14) as u64;
        c.sw((st as u32).wrapping_add(RENDER_STATE_BITS1), v);

        let two = FpuF32(0x4000_0000);
        let one = FpuF32(0x3f80_0000);
        let zero = FpuF32(0);
        write_font_style(c, me, scale, two, one, zero);

        let script = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
        call_full(c, SCRIPT_ENGINE_RENDER, [script, 0, 0, 0, 0, 0, 0, 0])?;
        let ui = sx(c.read_object::<GameModule, _>(me, |g| g.ui_engine));
        call_full(c, UI_ENGINE_RENDER_2D, [ui, 0, 0, 0, 0, 0, 0, 0])?;
        let indicator = sx(c.read_object::<GameModule, _>(me, |g| g.load_indicator));
        call_full(c, LOAD_INDICATOR_RENDER, [indicator, 0, 0, 0, 0, 0, 0, 0])?;
        let menu = sx(c.read_object::<GameModule, _>(me, |g| g.menu_sys));
        let active = call_full(c, MENU_SYS_IS_ACTIVE, [menu, 0, 0, 0, 0, 0, 0, 0])?;
        let mut gr = c.lw(gp.wrapping_sub(GP_GFX_MAN));
        if active != 0 {
            let menu = sx(c.read_object::<GameModule, _>(me, |g| g.menu_sys));
            call_full(c, MENU_SYS_RENDER, [menu, 0, 0, 0, 0, 0, 0, 0])?;
            write_font_style(c, me, scale, two, one, zero);
            gr = c.lw(gp.wrapping_sub(GP_GFX_MAN));
        }

        let vt = c.lw((gr as u32).wrapping_add(GFX_VTABLE));
        let delta15 = c.lh((vt as u32).wrapping_add(GFX_SLOT_SET_CLEAR_COLOUR));
        let fn15 = c.lw((vt as u32).wrapping_add(GFX_SLOT_SET_CLEAR_COLOUR + 4));
        wr32(c, frame.wrapping_add(8), 0);
        wr32(c, frame, 0);
        wr32(c, frame.wrapping_add(4), 0);
        let this15 = sx((gr as u32).wrapping_add(delta15 as u32));
        let frame_arg = c.g[SP][0];
        call_full(c, fn15 as u32, [this15, frame_arg, 0, 0, 0, 0, 0, 0])?;

        let saved = c.lw(gp.wrapping_add(GP_DEPTH_FOG_ENABLE));
        c.sw(gp.wrapping_add(GP_DEPTH_FOG_ENABLE), 0);
        let gr = c.lw(gp.wrapping_sub(GP_GFX_MAN));
        let vt = c.lw((gr as u32).wrapping_add(GFX_VTABLE));
        let delta20 = c.lh((vt as u32).wrapping_add(GFX_SLOT_END_FRAME));
        let fn20 = c.lw((vt as u32).wrapping_add(GFX_SLOT_END_FRAME + 4));
        let this20 = sx((gr as u32).wrapping_add(delta20 as u32));
        call_full(c, fn20 as u32, [this20, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(gp.wrapping_add(GP_DEPTH_FOG_ENABLE), saved);

        let dt = FpuF32(c.bus.read32(gp.wrapping_sub(GP_FRAME_DT)));
        let ticks = FpuF32::from_i32(c.read_object::<GameModule, _>(me, |g| g.update_tick));
        c.f[12] = (ticks * dt).0;
        let audio = c.lw(gp.wrapping_add(GP_SSX_AUDIO));
        call_full(c, SSX_AUDIO_UPDATE, [audio, 1, 0, 0, 0, 0, 0, 0])?;

        let triggers = c.lw(gp.wrapping_add(GP_WORLD_TRIGGER));
        call_full(c, WORLD_TRIGGER_UPDATE, [triggers, 0, 0, 0, 0, 0, 0, 0])?;
        c.object::<GameModule>(me).update_tick = 0;
        Ok(())
    })
}

// --- SectionMan_IsEventSwitchOverlayDone (0x22dfd0). ------------------------------------------

/// `int SectionMan_IsEventSwitchOverlayDone(SectionMan* self)` (0x22dfd0): forwards
/// `self->owner` (+0x1b0) to the game's preloaded-state query and returns its whole `v0`.
pub fn section_man_is_event_switch_overlay_done(c: &mut Cpu, this: u32) -> R<u64> {
    let owner = c.lw(this.wrapping_add(SM_OWNER));
    call_full(c, GAME_IS_PRELOADED_READY, [owner, 0, 0, 0, 0, 0, 0, 0])
}

// --- SectionMan_ReloadEventAndRestart (0x22e118, gotoLocation). -------------------------------

/// `void SectionMan_ReloadEventAndRestart(SectionMan* self, int location)` (0x22e118): fetch the
/// back-end interface, and unless the new-race game path is set, reload the event through
/// `SectionMan_LoadEvent(self, location, 1)` and mark `self+0x1cc` for a restart. Leaves the
/// queried byte in `v0` on the early return and 1 after the reload call.
pub fn section_man_reload_event_and_restart(
    c: &mut Cpu,
    this_full: u64,
    location_full: u64,
) -> R<u64> {
    let be = call_full(c, BE_GET_BE, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let path = c.lb(BENEWRACE_GAME_PATH);
    if path == 0 {
        call_full(
            c,
            SECTION_MAN_LOAD_EVENT,
            [this_full, location_full, 1, 0, 0, 0, 0, 0],
        )?;
        c.sw((this_full as u32).wrapping_add(SM_RESTART_PENDING), 1);
        Ok(1)
    } else {
        Ok(path)
    }
}

// --- SectionMan_RequestEvent (0x22cea8). ------------------------------------------------------

/// `void SectionMan_RequestEvent(SectionMan* self, int idx, int mode)` (0x22cea8): unload every
/// BE section not used by the location group, load the group's ids, its sky section (unless
/// sentinel 0x31) and transport section, then start the event switch with the resolved mode
/// (mode 7 maps through the location-mode table).
pub fn oc681_section_man_request_event(c: &mut Cpu, this_full: u64, idx: u32, mode: u64) -> R<()> {
    let me = this_full as u32;
    let resolved_mode = if mode != 7 {
        mode
    } else {
        c.lw(LOCATION_MODE_MAP
            .wrapping_add(idx.wrapping_mul(LOCATION_MODE_ENTRY))
            .wrapping_add(LOCATION_MODE_OFF))
    };
    let group_base = LOCATION_GROUP_MAP.wrapping_add(idx.wrapping_mul(LOCATION_GROUP_ENTRY));
    let sky_field = c.lw(group_base.wrapping_add(GROUP_SKY));
    let sky = if (sky_field as i64) < 0 {
        0x31u64
    } else {
        sky_field
    };

    let mut i: u32 = 0;
    loop {
        let i_reg = sx(i);
        let mut found = true;
        let mut j: u32 = 0;
        loop {
            let count = c.lw(group_base.wrapping_add(GROUP_COUNT));
            if (sx(j) as i64) >= (count as i64) {
                break;
            }
            let id = c.lw(group_base
                .wrapping_add(GROUP_IDS)
                .wrapping_add(j.wrapping_mul(4)));
            if i_reg != id {
                j = j.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, REQUEST_EVENT_INNER_HEAD);
                }
                continue;
            }
            found = false;
            break;
        }
        let t0 = sx(i.wrapping_sub(0x2c));
        if !(4u64 < t0) {
            found = false;
        }
        if (i ^ 0x2b) == 0 {
            found = false;
        }
        let next_i = i.wrapping_add(1);
        if found {
            call_full(
                c,
                SECTION_MAN_REQUEST_UNLOAD,
                [this_full, sx(i), 0, 0, 0, 0, 0, 0],
            )?;
        }
        let next_reg = sx(next_i);
        if (next_reg as i64) < 50 {
            if event_due(c) {
                deliver_event_here(c, REQUEST_EVENT_OUTER_HEAD);
            }
            i = next_i;
            continue;
        }
        break;
    }

    c.sw(me.wrapping_add(SM_LOCATION), idx as u64);
    c.sw(me.wrapping_add(SM_EVENT_LOADED), 0);
    let count = c.lw(group_base.wrapping_add(GROUP_COUNT));
    let mut k: u32 = 0;
    if (count as i64) > 0 {
        let mut id_ptr = group_base.wrapping_add(GROUP_IDS);
        let mut id = c.lw(id_ptr);
        loop {
            k = k.wrapping_add(1);
            id_ptr = id_ptr.wrapping_add(4);
            call_full(
                c,
                SECTION_MAN_REQUEST_LOAD,
                [this_full, id, 0, 0, 0, 0, 0, 0],
            )?;
            let count = c.lw(group_base.wrapping_add(GROUP_COUNT));
            if (sx(k) as i64) < (count as i64) {
                id = c.lw(id_ptr);
                if event_due(c) {
                    deliver_event_here(c, REQUEST_EVENT_LOAD_HEAD);
                }
                continue;
            }
            break;
        }
    }

    if sky != 0x31 {
        c.sw(me.wrapping_add(SM_SKY_ENABLED), 0);
        call_full(
            c,
            SECTION_MAN_REQUEST_LOAD,
            [this_full, sky, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let transport = c.lw(group_base.wrapping_add(GROUP_TRANSPORT));
    if (transport as i64) >= 0 {
        call_full(
            c,
            SECTION_MAN_REQUEST_LOAD,
            [this_full, transport, 0, 0, 0, 0, 0, 0],
        )?;
    }
    call_full(
        c,
        SECTION_MAN_START_EVENT_SWITCH,
        [this_full, resolved_mode, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- SectionMan_RequestLoad (0x22d3d8). --------------------------------------------------------

/// `void SectionMan_RequestLoad(SectionMan* self, int idx)` (0x22d3d8): if the section maps to
/// a world section, change its map state: 0/7 -> 3, 5 -> 1 (other states unchanged), and queue
/// it through `SectionMan_QueueSection(self, idx)` when it changed.
pub fn section_man_request_load(c: &mut Cpu, this_full: u64, idx_full: u64) -> R<()> {
    let idx = idx_full as u32;
    let entry = 0x0044_2168u32.wrapping_add(idx.wrapping_mul(SECTION_MAP_ENTRY));
    if (c.lw(entry.wrapping_add(4)) as i64) < 0 {
        return Ok(());
    }
    let state = c.lw(entry.wrapping_add(8));
    let mut changed = false;
    if state < 9 {
        match state as u32 {
            0 | 7 => {
                wr32(c, entry.wrapping_add(8), 3);
                changed = true;
            }
            5 => {
                wr32(c, entry.wrapping_add(8), 1);
                changed = true;
            }
            _ => {}
        }
    }
    if changed {
        call_full(
            c,
            SECTION_MAN_QUEUE_SECTION,
            [this_full, idx_full, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- SectionMan_OnEventTrigger (0x22d6c8). -----------------------------------------------------

/// `void SectionMan_OnEventTrigger(SectionMan* self, int mode)` (0x22d6c8): when offline in
/// free ride, riding, and outside locations 14..16, switch the back-end race interface to the
/// event mode, submit it, initialise the game mode with the event setting, and enter the
/// EventStart game state.
pub fn section_man_on_event_trigger_2(c: &mut Cpu, this: u32, mode: u64) -> R<()> {
    let be = call_full(c, BE_GET_BE, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let race = call_full(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;

    let loc = c.lw(this.wrapping_add(SM_LOCATION));
    let skip = c.lb(BENEWRACE_GAME_PATH) != 0
        || (c.lb(BENEWRACE_FLAGS) ^ 4) != 0
        || (sx((loc as u32).wrapping_sub(0xe)) < 3)
        || mode == 1;
    if skip {
        return Ok(());
    }

    call_full(c, BE_SET_STATE, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let app = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_APP));
    let game = c.lw((app as u32).wrapping_add(APP_GAME));
    let state = c.read_object::<GameModule, _>(game as u32, |g| g.current_state_id);
    if state != 4 {
        return Ok(());
    }

    let ai = sx(c.read_object::<GameModule, _>(game as u32, |g| g.ai));
    call_full(c, AI_RESET_STAT_TOTALS, [ai, 0, 0, 0, 0, 0, 0, 0])?;
    let app = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_APP));
    let game = c.lw((app as u32).wrapping_add(APP_GAME));
    let ai = sx(c.read_object::<GameModule, _>(game as u32, |g| g.ai));
    c.object::<Ai>(ai as u32).event_timer_tick = 0;
    let game = c.lw((app as u32).wrapping_add(APP_GAME));
    let section = sx(c.read_object::<GameModule, _>(game as u32, |g| g.section_man));
    let loc = c.lw((section as u32).wrapping_add(SM_LOCATION));
    let special = sx((loc as u32).wrapping_sub(0xe)) < 3;

    if special {
        call_full(c, BENEWRACE_SET_GAME_MODE, [race, 4, 0, 0, 0, 0, 0, 0])?;
        call_full(c, BENEWRACE_SET_GAME_EVENT, [race, 0xc, 0, 0, 0, 0, 0, 0])?;
    } else if mode < 7 {
        match mode as u32 {
            2 => {
                call_full(c, BENEWRACE_SET_GAME_MODE, [race, 0, 0, 0, 0, 0, 0, 0])?;
                call_full(c, BENEWRACE_SET_GAME_EVENT, [race, 0, 0, 0, 0, 0, 0, 0])?;
            }
            3 => {
                call_full(c, BENEWRACE_SET_GAME_MODE, [race, 1, 0, 0, 0, 0, 0, 0])?;
                call_full(c, BENEWRACE_SET_GAME_EVENT, [race, 1, 0, 0, 0, 0, 0, 0])?;
            }
            4 => {
                call_full(c, BENEWRACE_SET_GAME_MODE, [race, 2, 0, 0, 0, 0, 0, 0])?;
                call_full(c, BENEWRACE_SET_GAME_EVENT, [race, 3, 0, 0, 0, 0, 0, 0])?;
            }
            5 => {
                call_full(c, BENEWRACE_SET_GAME_MODE, [race, 3, 0, 0, 0, 0, 0, 0])?;
                call_full(c, BENEWRACE_SET_GAME_EVENT, [race, 2, 0, 0, 0, 0, 0, 0])?;
            }
            6 => {
                call_full(c, BENEWRACE_SET_GAME_MODE, [race, 5, 0, 0, 0, 0, 0, 0])?;
                call_full(c, BENEWRACE_SET_GAME_EVENT, [race, 4, 0, 0, 0, 0, 0, 0])?;
            }
            _ => {}
        }
    }

    let race_lo = race as u32;
    let vt = c.lw(race_lo.wrapping_add(0xc));
    let delta = c.lh((vt as u32).wrapping_add(0x8));
    let submit = c.lw((vt as u32).wrapping_add(0xc));
    let this_submit = sx(race_lo.wrapping_add(delta as u32));
    call_full(c, submit as u32, [this_submit, 0, 0, 0, 0, 0, 0, 0])?;

    let app = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_APP));
    let event = c.lb(BENEWRACE_GAME_EVENT);
    let gm_man = c.lw((app as u32).wrapping_add(APP_GAME_MODE_MAN));
    call_full(c, GAMEMODE_MAN_INIT, [gm_man, event, 0, 0, 0, 0, 0, 0])?;
    let owner = c.lw(this.wrapping_add(SM_OWNER));
    call_full(c, GAME_SET_STATE, [owner, 1, 1, 0, 0, 0, 0, 0])?;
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

fn a_section_man_apply_sky(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_apply_sky(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_oc436_section_man_advance_event_switch_sync(c: &mut Cpu) {
    let ra = c.g[RA][0];
    oc436_section_man_advance_event_switch_sync(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, Ok(()));
}

fn a_game_module_render_ui(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_module_render_ui(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_section_man_is_event_switch_overlay_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_is_event_switch_overlay_done(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_section_man_reload_event_and_restart(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_reload_event_and_restart(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_oc681_section_man_request_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = oc681_section_man_request_event(c, arg64(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_section_man_request_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_request_load(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_section_man_on_event_trigger_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_on_event_trigger_2(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0022_de98, a_section_man_apply_sky, "SectionMan_ApplySky"),
    (
        0x0022_d668,
        a_oc436_section_man_advance_event_switch_sync,
        "SectionMan_AdvanceEventSwitchSync",
    ),
    (0x0022_c830, a_game_module_render_ui, "GameModule_RenderUI"),
    (
        0x0022_dfd0,
        a_section_man_is_event_switch_overlay_done,
        "SectionMan_IsEventSwitchOverlayDone",
    ),
    (
        0x0022_e118,
        a_section_man_reload_event_and_restart,
        "SectionMan_ReloadEventAndRestart",
    ),
    (
        0x0022_cea8,
        a_oc681_section_man_request_event,
        "SectionMan_RequestEvent",
    ),
    (
        0x0022_d3d8,
        a_section_man_request_load,
        "SectionMan_RequestLoad",
    ),
    (
        0x0022_d6c8,
        a_section_man_on_event_trigger_2,
        "SectionMan_OnEventTrigger",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, put_words, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, RA, T0, T1, T2, T3, V0, V1};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `game_3`).
    const GATE: u32 = DATA + 0x3420;
    const MAGIC: u32 = 0x5e24_0013;

    // Fixture range: DATA + 0xb8_0000 .. DATA + 0xbc_0000.
    const F: u32 = DATA + 0xb8_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const JOURNAL: u32 = F + 0x1000;

    // CFG words.
    const CFG_CALLS: u32 = 0x00;
    const CFG_UNWIND_AT: u32 = 0x04;
    const CFG_BE: u32 = 0x08;
    const CFG_IFACE: u32 = 0x10;
    const CFG_WIDTH: u32 = 0x18;
    const CFG_HEIGHT: u32 = 0x20;
    const CFG_MENU_ACTIVE: u32 = 0x28;
    const CFG_PRELOADED: u32 = 0x30;
    const CFG_PERSP_N: u32 = 0x38;
    const CFG_MUT_ADDR: u32 = 0x3c;
    const CFG_MUT_VAL: u32 = 0x40;
    const CFG_MUT_ADDR2: u32 = 0x48;
    const CFG_MUT_VAL2: u32 = 0x4c;

    // JOURNAL records for the arguments the oracle does not log (f14.. and pointer contents).
    const J_PERSP: u32 = 0x000;
    const J_ORTHO: u32 = 0x040;
    const J_VIEWPORT: u32 = 0x060;
    const J_CLEAR: u32 = 0x080;

    /// `cBENewRaceInterface::submit()` (slot 1).
    const BENEWRACE_SUBMIT: u32 = 0x0014_4928;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0x0000_0001_0000_0000,
            2 => 0xdead_beef_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn reset_fixture(c: &mut Cpu) {
        for i in 0..(0x80u32 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..(0x400u32 / 4) {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        c.bus.write32(CFG + CFG_UNWIND_AT, u32::MAX);
        c.bus.write32(CFG + CFG_PERSP_N, 0);
        c.bus.write64(RESULT, 0);
    }

    fn mutate(c: &mut Cpu, addr_off: u32, val_off: u32) {
        let addr = c.bus.read32(CFG + addr_off);
        if addr != 0 {
            let val = c.bus.read32(CFG + val_off);
            c.bus.write32(addr, val);
        }
    }

    /// Finish a fake call: count it, unwind when the fixture asks, otherwise return the answer
    /// to `ra` and clobber the caller-saved GPRs.
    fn answer(c: &mut Cpu, v: u64) {
        let n = c.bus.read32(CFG + CFG_CALLS);
        c.bus.write32(CFG + CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG + CFG_UNWIND_AT) {
            let marker = 0xdead_0000u64 | ((n as u64) << 4);
            c.g[V0][0] = marker;
            c.pc = marker as u32;
            return;
        }
        c.g[V0][0] = v;
        for r in [AT, A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// Gated fake callees. With the gate off the generated body runs, so other tests in the
    /// crate are unaffected.
    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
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
        fake_request_unload s05 OVERRIDE_0022D598 f_0022d598__generated |c| {
            mutate(c, CFG_MUT_ADDR, CFG_MUT_VAL);
            answer(c, 0);
        };
        fake_skybox_reset s11 OVERRIDE_00353D98 f_00353d98__generated |c| {
            mutate(c, CFG_MUT_ADDR2, CFG_MUT_VAL2);
            answer(c, 0);
        };
        fake_skybox_set_section s11 OVERRIDE_00353CF0 f_00353cf0__generated |c| {
            answer(c, 0);
        };
        fake_set_viewport_rect s13 OVERRIDE_00395370 f_00395370__generated |c| {
            answer(c, 0);
        };
        fake_set_perspective s12 OVERRIDE_00376C58 f_00376c58__generated |c| {
            let n = c.bus.read32(CFG + CFG_PERSP_N);
            c.bus.write32(CFG + CFG_PERSP_N, n.wrapping_add(1));
            if n < 8 {
                let f14 = c.f[14];
                c.bus.write32(JOURNAL + J_PERSP + 4 * n, f14);
            }
            answer(c, 0);
        };
        fake_load_matrix s13 OVERRIDE_00395C38 f_00395c38__generated |c| {
            // The real loader, uncounted: the typed side loads the camera matrix by value without
            // a call (`load_matrix_rows`), so the matrix is compared through RAM and this call
            // (dropped by `render_ui_map`) neither counts nor unwinds.
            ssx3_ee::s13::f_00395c38__generated(c);
        };
        fake_end_frame s12 OVERRIDE_00377A10 f_00377a10__generated |c| {
            answer(c, 0);
        };
        fake_get_width s13 OVERRIDE_00395330 f_00395330__generated |c| {
            let v = c.bus.read64(CFG + CFG_WIDTH);
            answer(c, v);
        };
        fake_get_height s13 OVERRIDE_00395350 f_00395350__generated |c| {
            let v = c.bus.read64(CFG + CFG_HEIGHT);
            answer(c, v);
        };
        fake_set_viewport s12 OVERRIDE_00376A70 f_00376a70__generated |c| {
            let f14 = c.f[14];
            let f15 = c.f[15];
            c.bus.write32(JOURNAL + J_VIEWPORT, f14);
            c.bus.write32(JOURNAL + J_VIEWPORT + 4, f15);
            answer(c, 0);
        };
        fake_set_ortho s12 OVERRIDE_00377458 f_00377458__generated |c| {
            let f14 = c.f[14];
            let f15 = c.f[15];
            let f16 = c.f[16];
            let f17 = c.f[17];
            for (i, v) in [f14, f15, f16, f17].into_iter().enumerate() {
                c.bus
                    .write32(JOURNAL + J_ORTHO + 4 * i as u32, v);
            }
            let a2 = c.g[A2][0] as u32;
            c.bus.write32(JOURNAL + J_ORTHO + 0x10, a2);
            answer(c, 0);
        };
        fake_set_clear_colour s12 OVERRIDE_00389098 f_00389098__generated |c| {
            let p = c.g[A1][0] as u32;
            for i in 0..3 {
                let word = c.bus.read32(p.wrapping_add(4 * i));
                c.bus.write32(JOURNAL + J_CLEAR + 4 * i, word);
            }
            answer(c, 0);
        };
        fake_script_render s07 OVERRIDE_002789C0 f_002789c0__generated |c| {
            answer(c, 0);
        };
        fake_ui_render s13 OVERRIDE_00397DF8 f_00397df8__generated |c| {
            answer(c, 0);
        };
        fake_load_indicator s04 OVERRIDE_001F31E0 f_001f31e0__generated |c| {
            answer(c, 0);
        };
        fake_menu_active s09 OVERRIDE_002CC098 f_002cc098__generated |c| {
            let v = c.bus.read64(CFG + CFG_MENU_ACTIVE);
            answer(c, v);
        };
        fake_menu_render s09 OVERRIDE_002CC350 f_002cc350__generated |c| {
            answer(c, 0);
        };
        fake_audio_update s07 OVERRIDE_00285BF8 f_00285bf8__generated |c| {
            answer(c, 0);
        };
        fake_world_trigger s08 OVERRIDE_002B5D78 f_002b5d78__generated |c| {
            answer(c, 0);
        };
        fake_bucket_render s11 OVERRIDE_003550A0 f_003550a0__generated |c| {
            answer(c, 0);
        };
        fake_preloaded_ready s06 OVERRIDE_002312D8 f_002312d8__generated |c| {
            let v = c.bus.read64(CFG + CFG_PRELOADED);
            answer(c, v);
        };
        fake_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read64(CFG + CFG_BE);
            answer(c, v);
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let v = c.bus.read64(CFG + CFG_IFACE);
            answer(c, v);
        };
        fake_set_state s01 OVERRIDE_0014DE68 f_0014de68__generated |c| {
            answer(c, 0);
        };
        fake_load_event s05 OVERRIDE_0022D088 f_0022d088__generated |c| {
            answer(c, 0);
        };
        fake_request_load s05 OVERRIDE_0022D3D8 f_0022d3d8__generated |c| {
            answer(c, 0);
        };
        fake_start_event_switch s05 OVERRIDE_0022D640 f_0022d640__generated |c| {
            answer(c, 0);
        };
        fake_queue_section s05 OVERRIDE_0022E298 f_0022e298__generated |c| {
            answer(c, 0);
        };
        fake_reset_stat_totals s00 OVERRIDE_0012B180 f_0012b180__generated |c| {
            answer(c, 0);
        };
        fake_set_game_mode s01 OVERRIDE_00144DF0 f_00144df0__generated |c| {
            answer(c, 0);
        };
        fake_set_game_event s01 OVERRIDE_001451E8 f_001451e8__generated |c| {
            answer(c, 0);
        };
        fake_submit s01 OVERRIDE_00144928 f_00144928__generated |c| {
            answer(c, 0);
        };
        fake_init_game_mode s06 OVERRIDE_00238160 f_00238160__generated |c| {
            answer(c, 0);
        };
        fake_game_set_state s06 OVERRIDE_00231250 f_00231250__generated |c| {
            answer(c, 0);
        };
    }

    macro_rules! pair {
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

    macro_rules! pair_nov0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    fn probe(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        reset_fixture(c);
        arm(c);
        r
    }

    // --- SectionMan_ApplySky. -----------------------------------------------------------------
    // Branches: 0x1a8 clear and 0x1a4 clear (early returns); loop 0x2c..0x30 with the pending sky
    // in range (one skipped unload) and out of range (all five unloads), plus a mutation of
    // 0x1ac between unloads; sky box already on the id (no calls) and different (reset + set
    // section, with the sky box pointer mutated by the reset fake and re-read); whole incoming
    // `this` forwarded; unwinds at call indices from the fakes.

    pair!(
        old_apply_sky,
        new_apply_sky,
        ssx3_ee::s05::f_0022de98__generated,
        a_section_man_apply_sky
    );

    #[test]
    fn section_man_apply_sky_boundary() {
        fakes::boundary(old_apply_sky, new_apply_sky, 160, &|c, seed| {
            let mut r = probe(c, seed, 0x0022_de98);
            let this = F + 0x4000;
            let owner = F + 0x5000;
            let sky1 = F + 0x6000;
            let sky2 = F + 0x7000;
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.bus
                .write32(this + SM_SKY_CHANGE_PENDING, (seed % 5 != 0) as u32);
            c.bus.write32(this + SM_SKY_ENABLED, (seed % 7 != 0) as u32);
            let current = [0x2c, 0x2e, 0x30, 5, 0xffff_ffff, 0x2d][(seed / 3) as usize % 6];
            c.bus.write32(this + SM_PENDING_SKY_ID, current);
            c.bus.write32(this + SM_OWNER, owner);
            c.bus.write32(owner + GM_SKY_BOX, sky1);
            let id = r.next_u32() & 0xff;
            c.bus.write32(
                sky1 + SKYBOX_SECTION,
                if seed % 2 == 0 { id } else { id ^ 1 },
            );
            c.bus.write32(sky2 + SKYBOX_SECTION, r.next_u32());
            let table = SECTION_MAP.wrapping_add(current.wrapping_mul(SECTION_MAP_ENTRY));
            c.bus.write32(table, id);
            if seed % 9 == 0 {
                c.bus.write32(CFG + CFG_MUT_ADDR, this + SM_PENDING_SKY_ID);
                c.bus.write32(CFG + CFG_MUT_VAL, 0x2c);
            }
            if seed % 6 == 0 {
                c.bus.write32(CFG + CFG_MUT_ADDR2, owner + GM_SKY_BOX);
                c.bus.write32(CFG + CFG_MUT_VAL2, sky2);
            }
            if seed % 8 == 7 {
                c.bus.write32(CFG + CFG_UNWIND_AT, ((seed / 8) % 8) as u32);
            }
        });
    }

    // --- SectionMan_AdvanceEventSwitchSync. ---------------------------------------------------
    // Leaf (boundary_mapped with the kernel map and no skipped ranges). Branches: arg zero and
    // nonzero with both low and high words set, states 0..4 (every jump-table case), 5+, negative
    // and large out-of-range states. The real jump table words are written into the fixture so
    // the generated twin dispatches.

    pair_nov0!(
        old_advance_switch,
        new_advance_switch,
        ssx3_ee::s05::f_0022d668__generated,
        a_oc436_section_man_advance_event_switch_sync
    );

    #[test]
    fn oc436_section_man_advance_event_switch_sync_boundary() {
        fakes::boundary_mapped(
            old_advance_switch,
            new_advance_switch,
            80,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x22d668, 0);
                c.pc = 0x0022_d668;
                let this = F + 0x4000;
                put_words(
                    c,
                    0x0047_b430,
                    &[
                        0x0022_d698,
                        0x0022_d6a8,
                        0x0022_d6b4,
                        0x0022_d6bc,
                        0x0022_d6bc,
                    ],
                );
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                let arg = match seed % 8 {
                    0 => 0u64,
                    1 => 0x0000_0001_0000_0000u64,
                    2 => 0xffff_ffff_0000_0000u64,
                    _ => (r.next_u32() as u64) | 1,
                };
                c.g[A1][0] = arg;
                let state = match seed % 10 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    6 => 6,
                    7 => 0x8000_0000 | seed,
                    _ => r.next_u32() % 3,
                };
                c.bus.write32(this + SM_EVENT_SWITCH_PHASE, state);
                c.bus.write32(this + SM_EVENT_SWITCH_ARG, r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GameModule_RenderUI. -----------------------------------------------------------------
    // Branches: 0..3 views (the per-view viewport, perspective, matrix, state bits and bucket
    // calls; the view count is re-read after each call); screen width and height answers in the
    // signed and unsigned conversion paths (0, positive, low-word sign bit, whole-negative,
    // high-word-only); menu active 0, 1 and high-word-only (non-0 whole 64-bit); unwinds at call
    // indices. The real graphics v-table slot implementations are the fake targets; f14..f17,
    // the SetOrtho `a2`, and the clear-colour vector contents are journaled in RAM.

    pair!(
        old_render_ui,
        new_render_ui,
        ssx3_ee::s05::f_0022c830__generated,
        a_game_module_render_ui
    );

    #[test]
    fn game_module_render_ui_boundary() {
        fakes::boundary_mapped(
            old_render_ui,
            new_render_ui,
            160,
            &|c, seed| {
                let mut r = probe(c, seed, 0x0022_c830);
                let me = F + 0x8000;
                let viewman = F + 0x9000;
                let cams = [F + 0xa000, F + 0xb000, F + 0xc000];
                let gr = F + 0xd000;
                let state_top = F + 0xe000;
                let vt = F + 0xf000;
                let font = F + 0x10000;
                let ui = F + 0x10100;
                let indicator = F + 0x10200;
                let menu = F + 0x10300;
                let script = F + 0x10400;

                c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
                c.bus.write32(GAME_GP.wrapping_sub(GP_GFX_MAN), gr);
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), script);
                c.bus
                    .write32(GAME_GP.wrapping_add(GP_SSX_AUDIO), F + 0x10500);
                c.bus
                    .write32(GAME_GP.wrapping_add(GP_WORLD_TRIGGER), F + 0x10600);
                c.bus
                    .write32(GAME_GP.wrapping_add(GP_DEPTH_FOG_ENABLE), r.next_u32());
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_FRAME_DT), r.edge_f32());
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_FONT_SCALE), r.edge_f32());

                c.bus.write32(gr + GFX_VTABLE, vt);
                c.bus.write32(gr + GFX_CUR_STATE, state_top);
                c.bus.write32(gr + GFX_LAYER_INDEX, r.next_u32() % 4);
                fill(c, &mut r, gr + GFX_LAYER_ARRAY, 16);
                fill(c, &mut r, state_top, 8);

                let slots = [
                    (GFX_SLOT_SET_VIEWPORT_RECT, 0x0039_5370u32),
                    (GFX_SLOT_SET_PERSPECTIVE, 0x0037_6c58),
                    (GFX_SLOT_LOAD_MATRIX, 0x0039_5c38),
                    (GFX_SLOT_GET_WIDTH, 0x0039_5330),
                    (GFX_SLOT_GET_HEIGHT, 0x0039_5350),
                    (GFX_SLOT_SET_VIEWPORT, 0x0037_6a70),
                    (GFX_SLOT_SET_ORTHO, 0x0037_7458),
                    (GFX_SLOT_END_FRAME, 0x0037_7a10),
                    (GFX_SLOT_SET_CLEAR_COLOUR, 0x0038_9098),
                ];
                for (off, addr) in slots {
                    let delta = (r.next_u32() as i16) & !3i16;
                    c.bus.write16(vt + off, delta as u16);
                    c.bus.write32(vt + off + 4, addr);
                }

                let count = seed % 4;
                c.bus.write32(me + GM_VIEW_MAN, viewman);
                c.bus.write32(viewman + VIEWMAN_COUNT, count);
                c.bus.write32(viewman + VIEWMAN_CUR, r.next_u32() % 4);
                for i in 0..3u32 {
                    c.bus
                        .write32(viewman + VIEWMAN_CAMS + 4 * i, cams[i as usize]);
                    let cam = cams[i as usize];
                    c.bus.write32(cam + CAMERA_VIEW, r.next_u32());
                    c.bus.write32(cam + CAMERA_NEAR, r.next_u32());
                    c.bus.write32(cam + CAMERA_FAR, r.next_u32());
                    fill(c, &mut r, cam + CAMERA_MATRIX, 16);
                    let view = viewman + VIEWMAN_VIEW_OFF + VIEWMAN_VIEW_STRIDE * i;
                    for k in 0..4u32 {
                        c.bus.write32(view + 4 * k, r.next_u32());
                    }
                }

                c.bus.write32(gr + 0x24, r.next_u32() % 4);
                c.bus.write32(me + GM_DEBUG_FONT, font);
                fill(c, &mut r, font, 0x60 / 4);
                c.bus.write32(me + GM_UI, ui);
                c.bus.write32(me + GM_LOAD_INDICATOR, indicator);
                c.bus.write32(me + GM_MENU_SYS, menu);
                c.bus.write32(me + GM_FRAME_TICKS, r.next_u32() % 1000);

                let width = match (seed / 4) % 8 {
                    0 => 0u64,
                    1 => 512u64,
                    2 => 0x0000_0000_8000_0000u64,
                    3 => 0xffff_ffff_8000_0000u64,
                    4 => 0xffff_ffff_ffff_ffffu64,
                    5 => 0x0000_0001_0000_0000u64,
                    6 => 0xffff_ffff_0000_0001u64,
                    _ => 0x0000_0000_7fff_ffffu64,
                };
                let height = match (seed / 20) % 8 {
                    0 => 0u64,
                    1 => 448u64,
                    2 => 0x0000_0000_8000_0001u64,
                    3 => 0xffff_ffff_8000_0001u64,
                    4 => 0x0000_0001_0000_0000u64,
                    5 => 0xffff_ffff_ffff_ffffu64,
                    6 => 0xffff_ffff_0000_0000u64,
                    _ => 0x0000_0000_00ff_ffffu64,
                };
                c.bus.write64(CFG + CFG_WIDTH, width);
                c.bus.write64(CFG + CFG_HEIGHT, height);
                let menu_active = match (seed / 40) % 4 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 0x0000_0001_0000_0000u64,
                    _ => 0xffff_ffff_ffff_ffffu64,
                };
                c.bus.write64(CFG + CFG_MENU_ACTIVE, menu_active);
                if seed % 13 == 12 {
                    c.bus
                        .write32(CFG + CFG_UNWIND_AT, ((seed / 13) % 10) as u32);
                }
            },
            render_ui_map,
            &[],
        );
    }

    /// The typed side loads the camera's view matrix by value (no call): drop the old body's
    /// `LoadMatrix` call that lends `camera + CAMERA_MATRIX` (its effect is in the RAM compare).
    fn render_ui_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let cams = [F + 0xa000, F + 0xb000, F + 0xc000];
        if r[0] as u32 == 0x0039_5c38
            && cams
                .iter()
                .any(|cam| r[2] as u32 == cam.wrapping_add(CAMERA_MATRIX))
        {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    // --- SectionMan_IsEventSwitchOverlayDone. -------------------------------------------------
    // One call: the owner pointer (+0x1b0) is sign-extended from a negative word and forwarded
    // whole; the callee returns a noncanonical 64-bit answer, which the adapter leaves in v0.

    pair!(
        old_is_overlay_done,
        new_is_overlay_done,
        ssx3_ee::s05::f_0022dfd0__generated,
        a_section_man_is_event_switch_overlay_done
    );

    #[test]
    fn section_man_is_event_switch_overlay_done_boundary() {
        fakes::boundary(old_is_overlay_done, new_is_overlay_done, 48, &|c, seed| {
            let mut r = probe(c, seed, 0x0022_dfd0);
            let this = F + 0x4000;
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            let owner = 0x8123_4567u32.wrapping_add(seed & 0xff);
            c.bus.write32(this + SM_OWNER, owner);
            let ready = match seed % 5 {
                0 => 0u64,
                1 => 1u64,
                2 => 0xffff_ffff_ffff_ffffu64,
                3 => 0x0000_0001_0000_0000u64,
                _ => full64(&mut r),
            };
            c.bus.write64(CFG + CFG_PRELOADED, ready);
            if seed % 6 == 5 {
                c.bus.write32(CFG + CFG_UNWIND_AT, 0);
            }
        });
    }

    // --- SectionMan_ReloadEventAndRestart. ----------------------------------------------------
    // Branches: the byte at 0x535c11 nonzero (early return with the sign-extended byte in v0)
    // and zero (load event with whole this/location and a2=1, then self+0x1cc = 1 and v0 = 1);
    // whole-register `be` forwarded to the interface call; unwinds at the three calls.

    pair!(
        old_reload_event,
        new_reload_event,
        ssx3_ee::s05::f_0022e118__generated,
        a_section_man_reload_event_and_restart
    );

    #[test]
    fn section_man_reload_event_and_restart_boundary() {
        fakes::boundary(old_reload_event, new_reload_event, 96, &|c, seed| {
            let mut r = probe(c, seed, 0x0022_e118);
            let this = F + 0x4000;
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | (F + 0x5000) as u64;
            let path = [0u8, 1, 0x7f, 0x80, 0xff][(seed % 5) as usize];
            c.bus.write8(BENEWRACE_GAME_PATH, path);
            c.bus.write64(CFG + CFG_BE, full64(&mut r));
            c.bus.write64(CFG + CFG_IFACE, full64(&mut r));
            if seed % 5 == 4 {
                c.bus.write32(CFG + CFG_UNWIND_AT, ((seed / 5) % 3) as u32);
            }
        });
    }

    // --- SectionMan_RequestEvent. -------------------------------------------------------------
    // Branches: mode 7 through the location-mode table and other modes (including a noncanonical
    // whole-register value passed through); location groups with 0, 1, 2, 4 and 6 ids, duplicate
    // ids, negative and positive sky/transport fields; the unload loop's kept ranges 43..48; the
    // load loop; sky sentinel 0x31 skipped vs loaded; transport negative skipped vs loaded;
    // whole incoming `this` forwarded to every call; unwinds in the calls.

    pair_nov0!(
        old_request_event,
        new_request_event,
        ssx3_ee::s05::f_0022cea8__generated,
        a_oc681_section_man_request_event
    );

    #[test]
    fn oc681_section_man_request_event_boundary() {
        fakes::boundary(old_request_event, new_request_event, 140, &|c, seed| {
            let mut r = probe(c, seed, 0x0022_cea8);
            let this = F + 0x4000;
            let idx = seed % 50;
            let idx_full = high_bits(&mut r, seed) | idx as u64;
            c.g[A0][0] = high_bits(&mut r, seed / 2) | this as u64;
            c.g[A1][0] = idx_full;
            let mode = match seed % 8 {
                0 => 7u64,
                1 => 2u64,
                2 => 2u64 | 0x1234_0000_0000u64,
                3 => 0xa5a5_0000_0000_0007u64,
                _ => ((seed / 8) % 8) as u64,
            };
            c.g[A2][0] = mode;
            c.bus.write32(this + SM_SKY_ENABLED, r.next_u32());
            c.bus.write32(this + SM_LOCATION, r.next_u32());

            let group = LOCATION_GROUP_MAP.wrapping_add(idx.wrapping_mul(LOCATION_GROUP_ENTRY));
            let count = match seed % 7 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 4,
                4 => 6,
                5 => 6,
                _ => 3,
            };
            let sky = match (seed / 3) % 6 {
                0 => 0xffff_ffffu32,
                1 => 0x8000_0000,
                2 => 0,
                3 => 48,
                4 => 49,
                _ => r.next_u32() % 50,
            };
            let transport = match (seed / 5) % 4 {
                0 => 0xffff_ffffu32,
                1 => 0,
                2 => 50,
                _ => r.next_u32() % 51,
            };
            c.bus.write32(group + GROUP_COUNT, count);
            c.bus.write32(group + GROUP_SKY, sky);
            c.bus.write32(group + GROUP_TRANSPORT, transport);
            for i in 0..6u32 {
                let id = if i < count && seed % 5 == 0 && i == 1 {
                    c.bus.read32(group + GROUP_IDS)
                } else {
                    r.next_u32() % 50
                };
                c.bus.write32(group + GROUP_IDS + 4 * i, id);
            }
            let mode_entry = LOCATION_MODE_MAP
                .wrapping_add((idx as u32).wrapping_mul(LOCATION_MODE_ENTRY))
                .wrapping_add(LOCATION_MODE_OFF);
            c.bus.write32(mode_entry, (seed / 7 % 8) as u32);
            if seed % 19 == 18 {
                c.bus
                    .write32(CFG + CFG_UNWIND_AT, ((seed / 19) % 10) as u32);
            }
        });
    }

    // --- SectionMan_RequestLoad. --------------------------------------------------------------
    // Branches: world section negative (early return) and nonnegative; states 0 and 7 -> 3,
    // 5 -> 1, unchanged states 1/2/3/4/6/8, and out-of-range 9/negative; QueueSection called with
    // whole incoming `this` and `idx`; the real state jump table is written into the fixture.

    pair_nov0!(
        old_request_load,
        new_request_load,
        ssx3_ee::s05::f_0022d3d8__generated,
        a_section_man_request_load
    );

    #[test]
    fn section_man_request_load_boundary() {
        fakes::boundary(old_request_load, new_request_load, 96, &|c, seed| {
            let mut r = probe(c, seed, 0x0022_d3d8);
            let this = F + 0x4000;
            let idx = seed % 50;
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
            put_words(
                c,
                0x0047_b3a0,
                &[
                    0x0022_d444,
                    0x0022_d45c,
                    0x0022_d45c,
                    0x0022_d45c,
                    0x0022_d45c,
                    0x0022_d430,
                    0x0022_d45c,
                    0x0022_d444,
                    0x0022_d45c,
                ],
            );
            let world = match seed % 11 {
                0 => -1i32,
                1 => 0x8000_0000u32 as i32,
                _ => (seed as i32) % 50,
            };
            let state = match seed % 10 {
                0..=2 => 0u32,
                3..=4 => 7,
                5..=6 => 5,
                7 => [1u32, 2, 3, 4, 6, 8][((seed / 10) % 6) as usize],
                8 => 9,
                _ => 0xffff_ffff,
            };
            let entry = 0x0044_2168u32.wrapping_add(idx.wrapping_mul(0x10));
            c.bus.write32(entry.wrapping_add(4), world as u32);
            c.bus.write32(entry.wrapping_add(8), state);
            if seed % 7 == 0 {
                c.bus.write32(CFG + CFG_UNWIND_AT, 0);
            }
        });
    }

    // --- SectionMan_OnEventTrigger. -----------------------------------------------------------
    // Branches: the game-path byte at 0x535c11, the free-ride byte at 0x535c10, locations 14..16
    // (skip), mode == 1 (whole-register compare, including a high-word-only match), game state
    // != 4, the special-location arm, the mode switch cases 0..6 and >= 7, the submit virtual
    // call, the re-read app/game fields, and unwinds at the calls. The real submit implementation
    // address and the real mode jump table are used.

    pair_nov0!(
        old_on_event_trigger,
        new_on_event_trigger,
        ssx3_ee::s05::f_0022d6c8__generated,
        a_section_man_on_event_trigger_2
    );

    #[test]
    fn section_man_on_event_trigger_2_boundary() {
        fakes::boundary(
            old_on_event_trigger,
            new_on_event_trigger,
            192,
            &|c, seed| {
                let mut r = probe(c, seed, 0x0022_d6c8);
                let this = F + 0x4000;
                let app = F + 0x5000;
                let game = F + 0x6000;
                let ai = F + 0x7000;
                let gm_man = F + 0x8000;
                let race = F + 0x9000;
                let vt = F + 0xa000;
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;

                let mut game_path = 0u8;
                let mut flags = 4u8;
                let mut loc = 5u32;
                let mut state = 4u32;
                let mut mode = 6u64;
                match seed % 16 {
                    0 => game_path = [1u8, 0x80, 0xff][((seed / 16) % 3) as usize],
                    1 => flags = [0u8, 1, 5, 0xff][((seed / 16) % 4) as usize],
                    2 => loc = 14 + ((seed / 16) % 3),
                    3 => mode = 1,
                    4 => state = [0u32, 3, 5, 0xffff_ffff][((seed / 16) % 4) as usize],
                    5 => {}
                    6 => mode = 0,
                    7 => mode = 2,
                    8 => mode = 3,
                    9 => mode = 4,
                    10 => mode = 5,
                    11 => mode = 6,
                    12 => mode = 7,
                    13 => mode = 2 | 0x0000_0100_0000_0000,
                    14 => mode = 1 | 0x0000_0100_0000_0000,
                    _ => mode = 0xffff_ffff_ffff_ffff,
                }
                c.g[A1][0] = mode;
                c.bus.write8(BENEWRACE_GAME_PATH, game_path);
                c.bus.write8(BENEWRACE_FLAGS, flags);
                c.bus.write8(
                    BENEWRACE_GAME_EVENT,
                    [0u8, 1, 2, 0x80][((seed / 3) % 4) as usize],
                );

                c.bus.write32(GAME_GP.wrapping_sub(GP_APP), app);
                let game_section = F + 0x4400;
                let game_loc = if seed % 16 == 5 {
                    14 + ((seed / 16) % 3)
                } else {
                    5
                };
                c.bus.write32(app + APP_GAME, game);
                c.bus.write32(app + APP_GAME_MODE_MAN, gm_man);
                c.bus.write32(game + GM_CUR_STATE, state);
                c.bus.write32(game + GM_SECTION_MAN, game_section);
                c.bus.write32(game + GM_AI, ai);
                c.bus.write32(this + SM_LOCATION, loc);
                c.bus.write32(this + SM_OWNER, game);
                c.bus.write32(game_section + SM_LOCATION, game_loc);
                c.bus.write32(ai + AI_EVENT_TIMER_TICK, r.next_u32());

                let race_ptr = high_bits(&mut r, seed / 3) | race as u64;
                c.bus.write64(CFG + CFG_BE, full64(&mut r));
                c.bus.write64(CFG + CFG_IFACE, race_ptr);
                c.bus.write32(race + 0xc, vt);
                let delta = (r.next_u32() as i16) & !3i16;
                c.bus.write16(vt + 8, delta as u16);
                c.bus.write32(vt + 0xc, BENEWRACE_SUBMIT);
                put_words(
                    c,
                    0x0047_b450,
                    &[
                        0x0022_d87c,
                        0x0022_d87c,
                        0x0022_d7e4,
                        0x0022_d804,
                        0x0022_d824,
                        0x0022_d844,
                        0x0022_d864,
                    ],
                );
                if seed % 19 == 18 {
                    c.bus.write32(CFG + CFG_UNWIND_AT, ((seed / 19) % 9) as u32);
                }
            },
        );
    }
}
