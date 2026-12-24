//! `loadscreens_2` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-loadscreens-2`): the debug-menu background drawing and loading, and the debug
//! menu screen constructor.
//!
//! The background manager, graphics manager, draw-state stack, debug-menu screen, back-end
//! interfaces and the globals they share stay in guest RAM at their original layouts; fields are
//! reached through the named offsets below. Calls into code that is still register-level go
//! through `call_full` by address with whole 64-bit argument lanes (same-unit calls included),
//! and gcc 2.9x vtable slots through `vslot` with `this = obj + delta`.
//!
//! Floats: `DebugMenu_DrawBackground` only moves raw float bit patterns (the full-screen quad's
//! corners, UVs and the six viewport floats handed to the graphics manager's slot 26) through
//! plain `u32` bits and the `f12`..`f17` lanes; no FPU arithmetic. `DebugMenu_ctor` loads the
//! frame-time word from `gp - 0x5b20` and stores its bits through `lwc1`/`swc1` as the old body
//! does.
//!
//! Scratch bridge under Rule 4: `DebugMenu_DrawBackground` keeps its old `0x160`-byte frame as
//! the vertex scratch buffer (`base+0`, four `0x30`-byte vertices) lent to the render-strip
//! call; `sp` is the same lowered value as in the old body.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the accepted `0x160`-byte scratch frame above), stale argument registers for callees that
//! ignore them (the old bodies pass the graphics-manager or vtable pointer in unused lanes),
//! incidental `v0` leftovers of the void draw path, and event delivery at the old loop back
//! edges (the 60 Hz boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `FILE_loadz(name, flags)` (0x3e1908): loads a raw archive file.
const FILE_LOADZ: u32 = 0x003e_1908;
/// `operator_new(size, tag, flags, d)` (0x317e30).
const OPERATOR_NEW: u32 = 0x0031_7e30;
/// `operator_delete(ptr)` / `cMemMan_free(ptr)` (0x317e98).
const OPERATOR_DELETE: u32 = 0x0031_7e98;
/// `SHAPE_unpack(shape)` (0x3b3578).
const SHAPE_UNPACK: u32 = 0x003b_3578;

/// `DebugMenu_InitBackgroundList(bg)` (0x17abc8).
const INIT_BACKGROUND_LIST: u32 = 0x0017_abc8;
/// `DebugMenu_InitWorldList(sub)` (0x17a638).
const INIT_WORLD_LIST: u32 = 0x0017_a638;
/// `DebugMenu_LoadBackgrounds(bg)` (0x17acc8).
const LOAD_BACKGROUNDS: u32 = 0x0017_acc8;
/// `cBE_getBE()` (0x14dc80): no-argument back-end singleton getter.
const BE_INSTANCE: u32 = 0x0014_dc80;
/// `cBE_getInterface(be, kind)` (0x14dd58).
const BE_IFACE: u32 = 0x0014_dd58;
/// `cBENewRaceInterface_setNumberHumans(iface, n)` (0x144aa8).
const SET_NUMBER_HUMANS: u32 = 0x0014_4aa8;
/// `func_00145108(iface, mode)` (0x145108).
const IFACE_SET_MODE_0: u32 = 0x0014_5108;
/// `cBENewRaceInterface_setGameMode(iface, mode)` (0x144df0).
const SET_GAME_MODE: u32 = 0x0014_4df0;
/// `cBENewRaceInterface_setGameEvent(iface, ev)` (0x1451e8).
const SET_GAME_EVENT: u32 = 0x0014_51e8;
const ONLINE_266CD8: u32 = 0x0026_6cd8;
const ONLINE_261008: u32 = 0x0026_1008;
const ONLINE_25B688: u32 = 0x0025_b688;
const ONLINE_255898: u32 = 0x0025_5898;
const ONLINE_255860: u32 = 0x0025_5860;
const ONLINE_255F20: u32 = 0x0025_5f20;
const ONLINE_25B650: u32 = 0x0025_b650;
const ONLINE_260F80: u32 = 0x0026_0f80;
const ONLINE_266CA0: u32 = 0x0026_6ca0;
/// `DebugMenu_NextEnabledItem(sub, idx)` (0x17a028).
const NEXT_ENABLED_ITEM: u32 = 0x0017_a028;
/// `DebugMenu_SetGamePath(self, path)` (0x17d008).
const SET_GAME_PATH: u32 = 0x0017_d008;
/// `cBENewRaceInterface_setDebugLocationFile(iface, name)` (0x144b20).
const SET_DEBUG_LOCATION: u32 = 0x0014_4b20;
/// `cBENewPlayerInterface_setPlayerCtrlID(iface, idx, id)` (0x1472c8).
const PLAYER_SET_CTRL_A: u32 = 0x0014_72c8;
/// `cBENewPlayerInterface_setPlayerCharID(iface, idx, id)` (0x147448).
const PLAYER_SET_CTRL_B: u32 = 0x0014_7448;
/// `cBENewPlayerInterface_getControllerMapping(iface, idx)` (0x147618).
const PLAYER_GET_MAPPING: u32 = 0x0014_7618;
/// `cAudioInterface_bxAudio()` (0x28b180): no-argument audio singleton getter.
const AUDIO_GET: u32 = 0x0028_b180;
/// `cSSXAudio_SelectPlayList(snd, entry)` (0x289520).
const AUDIO_SELECT_PLAYLIST: u32 = 0x0028_9520;

// --- Guest globals, constants and layouts. -----------------------------------------------------

/// `gp - 0x854`: the graphics manager (`D_004A289C`).
const GP_GRAPHICS_MAN: i32 = -0x854;
/// `gp - 0x704`: the `EnableOnline` flag (`D_004A29EC`).
const GP_ENABLE_ONLINE: i32 = -0x704;
/// `gp - 0x848`: the `SSXApp*` (`D_004A28A8`).
const GP_APP: i32 = -0x848;
/// `gp - 0x238`: the network argument object (`D_004A2EB8`).
const GP_NET_ARG: i32 = -0x238;
/// `gp - 0x1f38`: the BAM-location flag (`D_004A11B8`).
const GP_D11B8: i32 = -0x1f38;
/// `gp - 0x5b20`: the frame-time float (`D_0049D5D0`).
const GP_FRAME_TIME: i32 = -0x5b20;

/// `D_0053_4B30`: the network/loader configuration block.
const D_NET: u32 = 0x0053_4b30;
/// `D_0053_5BC8`: the world-state block whose `+0x40` holds the selected kind.
const D_WORLD_STATE: u32 = 0x0053_5bc8;
/// `APP_BE` field: the application's back-end pointer.
const APP_BE: u32 = 0x78;

/// `cGraphicsMan` vtable field in the manager and draw-state stack top field.
const GMAN_VTABLE: u32 = 0x10d8;
const GMAN_DRAW_STATE: u32 = 0xe84;
/// A draw-state record (`sRS_AE00`) is `0x14` bytes.
const DRAW_STATE_SIZE: u32 = 0x14;
const RS_FLAGS: u32 = 0x04;
const RS_ALPHA: u32 = 0x08;
const RS_TEXTURE: u32 = 0x10;
const RS_MODE_SHIFT: u32 = 2;
const RS_ALPHA_SHIFT: u32 = 5;
const RS_FUNC_SHIFT: u32 = 12;
const RS_TEST_SHIFT: u32 = 20;
const RS_BLEND_SHIFT: u32 = 23;
const RS_MODE_MASK: u32 = 0x1f << RS_MODE_SHIFT;
const RS_ALPHA_MASK: u32 = 0x1f << RS_ALPHA_SHIFT;
const RS_FUNC_MASK: u32 = 0xff << RS_FUNC_SHIFT;
const RS_TEST_MASK: u32 = 0x3 << RS_TEST_SHIFT;
const RS_BLEND_MASK: u32 = 0x3 << RS_BLEND_SHIFT;
const RS_STATE_MASK: u32 = RS_MODE_MASK | RS_FUNC_MASK | RS_TEST_MASK | RS_BLEND_MASK;
const RS_MODE_5: u32 = 5 << RS_MODE_SHIFT;
const RS_ALPHA_9: u32 = 9 << RS_ALPHA_SHIFT;
const RS_ALPHA_24: u32 = 0x18 << RS_ALPHA_SHIFT;
const RS_FUNC_D: u32 = 0xd << RS_FUNC_SHIFT;
const RS_TEST_3: u32 = 3 << RS_TEST_SHIFT;
const RS_BLEND_1: u32 = 1 << RS_BLEND_SHIFT;

/// Graphics manager vtable byte offsets for the methods `DebugMenu_DrawBackground` uses.
const SLOT_PUSH_VIEWPORT: u32 = 0xa8; // 21 * 8
const SLOT_PUSH_VIEW: u32 = 0xf8; // 31 * 8
const SLOT_VIEWPORT_ORTHO: u32 = 0xd0; // 26 * 8
const SLOT_SET_VIEW1: u32 = 0x110; // 34 * 8
const SLOT_RENDER_STRIP: u32 = 0x238; // 71 * 8
const SLOT_POP_VIEW: u32 = 0x100; // 32 * 8
const SLOT_POP_VIEWPORT: u32 = 0xb0; // 22 * 8
const SLOT_ADD_TEXTURE: u32 = 0x170; // 46 * 8

/// Raw float bits used by the full-screen quad and viewport setup.
const F32_ZERO: u32 = 0x0000_0000;
const F32_ONE: u32 = 0x3f80_0000;
const F32_W640: u32 = 0x4420_0000;
const F32_H480: u32 = 0x43f0_0000;

/// `t4mat_Identity` (`D_004FF1A0`).
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;

/// Background manager (`cBackgroundMan`) fields.
const BGM_IMAGES: u32 = 0x00;
const BGM_COUNT: u32 = 0x04;
const BGM_ACTIVE: u32 = 0x08;

/// `data/textures/backs.ssh` name (`D_0045CE30`) and its load flags.
const BACKS_SSH: u32 = 0x0045_ce30;
const BACKS_LOAD_FLAGS: u64 = 0x100;
/// Tag strings passed to `operator_new` and the texture registration.
const BACK_TID_TAG: u32 = 0x004a_12a0;
const BACK_TAG: u32 = 0x004a_12a8;
/// `D_004A12B0`: the string passed to `func_00255F20` in the online bring-up.
const NET_QUERY_STRING: u32 = 0x004a_12b0;
/// Loaded-background file layout (`sBgFile_17ACC8`).
const BGFILE_COUNT: u32 = 0x08;
const BGFILE_SHAPES: u32 = 0x14;
const BGFILE_SHAPE_ENTRY: u32 = 0x08;

/// `cDebugMenuScreen` layout and constants.
const DEBUG_MENU_VTABLE: u32 = 0x0046_d798;
const BG_OFF: u32 = 0x8c10;
const SUB_OFF: u32 = 0x04;
const ARR_OFF: u32 = 0x8c38;
const SUB_LOADED_OFF: u32 = 0x8c0c;
const SUB_STATE_OFF: u32 = 0x8000;
/// Entries begin at `self + 8` with stride `0x8c`: name `0x00..0x7f`, kind `0x80`,
/// `bIsBAM` `0x84`, active `0x88`.
const ENTRY_BASE: u32 = 0x08;
const ENTRY_STRIDE: u32 = 0x8c;
const ENTRY_KIND: u32 = 0x80;
const ENTRY_BISBAM: u32 = 0x84;
const ENTRY_ACTIVE: u32 = 0x88;
const IFACE_VTABLE: u32 = 0x0c;
const IFACE_SLOT1: u32 = 0x08;
const KIND_DEBUG_LOCATION: u32 = 0x16;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_at(c: &Cpu, off: i32) -> u32 {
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

/// Read a gcc 2.9x vtable slot at `slot` of `obj`'s vtable (field `vtable_field`, read `lh`
/// delta then `lw` function pointer) and return the adjusted `this = sx(obj + delta)` and the
/// function pointer.
fn vslot(c: &mut Cpu, obj: u32, vtable_field: u32, slot: u32) -> (u64, u32) {
    let vt = c.lw(obj.wrapping_add(vtable_field)) as u32;
    let at = vt.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let func = c.lw(at.wrapping_add(4)) as u32;
    (sx(obj.wrapping_add(delta)), func)
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- DebugMenu_DrawBackground (0x17ae00). ------------------------------------------------------

const VERTEX_SIZE: u32 = 0x30;
const VERTEX_U: u32 = 0x00;
const VERTEX_V: u32 = 0x04;
const VERTEX_Q: u32 = 0x08;
const VERTEX_R: u32 = 0x10;
const VERTEX_G: u32 = 0x14;
const VERTEX_B: u32 = 0x18;
const VERTEX_A: u32 = 0x1c;
const VERTEX_POS: u32 = 0x20;
const VERTEX_COLOUR: u32 = 0x80;
const VERTEX_COUNT: u32 = 4;

/// `void DebugMenu_DrawBackground(BackgroundMan* self)` (0x17ae00): draw the active background
/// image as a full-screen (640x480) textured quad through the graphics manager. Returns at once
/// when the active index (+8) is negative or not below the image count (+4); otherwise pushes
/// the viewport and view, advances the draw-state stack with a copy of the previous record,
/// sets the render bits, sets the orthographic viewport and identity matrix, submits four grey
/// vertices through the render-strip slot, then pops the draw state, view and viewport.
pub fn debug_menu_draw_background(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    with_stack(c, 0x160, |c, base| {
        let cur = c.lw(this.wrapping_add(BGM_ACTIVE)) as i64;
        if cur < 0 {
            return Ok(());
        }
        let count = c.lw(this.wrapping_add(BGM_COUNT)) as i64;
        if cur >= count {
            return Ok(());
        }

        // PushViewport (slot 21).
        let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
        let (this_v, func) = vslot(c, gm, GMAN_VTABLE, SLOT_PUSH_VIEWPORT);
        call_full(c, func, [this_v, 0, 0, 0, 0, 0, 0, 0])?;

        // PushView (slot 31).
        let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
        let (this_v, func) = vslot(c, gm, GMAN_VTABLE, SLOT_PUSH_VIEW);
        call_full(c, func, [this_v, 0, 0, 0, 0, 0, 0, 0])?;

        // Copy the current draw-state record to the next stack slot and advance the top.
        let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
        let top = c.lw(gm.wrapping_add(GMAN_DRAW_STATE)) as u32;
        let next_top = top.wrapping_add(DRAW_STATE_SIZE);
        let q0 = Addr(top).read_u64_unaligned(c);
        let q1 = Addr(top.wrapping_add(8)).read_u64_unaligned(c);
        let w = c.bus.read32(top.wrapping_add(0x10));
        Addr(next_top).write_u64_unaligned(c, q0);
        Addr(next_top.wrapping_add(8)).write_u64_unaligned(c, q1);
        c.sw(next_top.wrapping_add(0x10), w as u64);
        c.sw(gm.wrapping_add(GMAN_DRAW_STATE), next_top as u64);

        set_render_state(c, next_top);

        // SetViewportOrthographic(0.0, 0.0, 640.0, 480.0, 0.0, 1.0, 0, 0), slot 26.
        c.f[12] = F32_ZERO;
        c.f[13] = F32_ZERO;
        c.f[14] = F32_W640;
        c.f[15] = F32_H480;
        c.f[16] = F32_ZERO;
        c.f[17] = F32_ONE;
        let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
        let (this_v, func) = vslot(c, gm, GMAN_VTABLE, SLOT_VIEWPORT_ORTHO);
        call_full(c, func, [this_v, 0, 0, 0, 0, 0, 0, 0])?;

        // SetView1(t4mat_Identity), slot 34.
        let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
        let (this_v, func) = vslot(c, gm, GMAN_VTABLE, SLOT_SET_VIEW1);
        call_full(c, func, [this_v, sx(IDENTITY_MATRIX), 0, 0, 0, 0, 0, 0])?;

        // Second state update on the current draw state.
        let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
        let top = c.lw(gm.wrapping_add(GMAN_DRAW_STATE)) as u32;
        set_render_state(c, top);

        // Four grey vertices covering (0,0)-(640,480) with the quad's UV corners.
        for i in 0..VERTEX_COUNT {
            let v = base.wrapping_add(i * VERTEX_SIZE);
            c.sw(v.wrapping_add(VERTEX_R), VERTEX_COLOUR as u64);
            c.sw(v.wrapping_add(VERTEX_G), VERTEX_COLOUR as u64);
            c.sw(v.wrapping_add(VERTEX_B), VERTEX_COLOUR as u64);
            c.sw(v.wrapping_add(VERTEX_A), VERTEX_COLOUR as u64);
            c.sw(v.wrapping_add(VERTEX_Q), F32_ONE as u64);
        }
        let corners = [
            (F32_ZERO, F32_ZERO, F32_ZERO, F32_ONE),
            (F32_W640, F32_ZERO, F32_ZERO, F32_ONE),
            (F32_ZERO, F32_H480, F32_ZERO, F32_ONE),
            (F32_W640, F32_H480, F32_ZERO, F32_ONE),
        ];
        let uvs = [
            (F32_ZERO, F32_ZERO),
            (F32_ONE, F32_ZERO),
            (F32_ZERO, F32_ONE),
            (F32_ONE, F32_ONE),
        ];
        for i in 0..VERTEX_COUNT as usize {
            let v = base.wrapping_add(i as u32 * VERTEX_SIZE);
            let (x, y, z, w) = corners[i];
            c.sw(v.wrapping_add(VERTEX_POS), x as u64);
            c.sw(v.wrapping_add(VERTEX_POS + 4), y as u64);
            c.sw(v.wrapping_add(VERTEX_POS + 8), z as u64);
            c.sw(v.wrapping_add(VERTEX_POS + 12), w as u64);
            let (u, vv) = uvs[i];
            c.sw(v.wrapping_add(VERTEX_U), u as u64);
            c.sw(v.wrapping_add(VERTEX_V), vv as u64);
        }

        // Select the active image's texture id as the short at state + 0x10.
        let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
        let top = c.lw(gm.wrapping_add(GMAN_DRAW_STATE)) as u32;
        let alpha = c.lw(top.wrapping_add(RS_ALPHA)) as u32;
        let alpha = (alpha & !RS_ALPHA_MASK) | RS_ALPHA_24;
        c.sw(top.wrapping_add(RS_ALPHA), alpha as u64);
        let cur = c.lw(this.wrapping_add(BGM_ACTIVE)) as u32;
        let images = c.lw(this.wrapping_add(BGM_IMAGES)) as u32;
        let slot = cur.wrapping_shl(2);
        let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
        let top = c.lw(gm.wrapping_add(GMAN_DRAW_STATE)) as u32;
        let image_id = c.lw(images.wrapping_add(slot)) as u32;
        c.sh(top.wrapping_add(RS_TEXTURE), image_id as u64);

        // RenderTriStrip(4, verts, 0), slot 71.
        let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
        let (this_v, func) = vslot(c, gm, GMAN_VTABLE, SLOT_RENDER_STRIP);
        call_full(
            c,
            func,
            [this_v, VERTEX_COUNT as u64, base as u64, 0, 0, 0, 0, 0],
        )?;

        // Pop the draw state and the view, then the viewport.
        let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
        let vt = c.lw(gm.wrapping_add(GMAN_VTABLE)) as u32;
        let top = c.lw(gm.wrapping_add(GMAN_DRAW_STATE)) as u32;
        c.sw(
            gm.wrapping_add(GMAN_DRAW_STATE),
            top.wrapping_sub(DRAW_STATE_SIZE) as u64,
        );
        let at = vt.wrapping_add(SLOT_POP_VIEW);
        let delta = c.lh(at) as u32;
        let func = c.lw(at.wrapping_add(4)) as u32;
        call_full(c, func, [sx(gm.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0])?;

        let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
        let (this_v, func) = vslot(c, gm, GMAN_VTABLE, SLOT_POP_VIEWPORT);
        call_full(c, func, [this_v, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

/// Set the render-state bits on `top`: alpha 9 (at `+8`), blend 1, test 3, func 0xD and mode 5
/// (packed in the word at `+4`).
fn set_render_state(c: &mut Cpu, top: u32) {
    let alpha = c.lw(top.wrapping_add(RS_ALPHA)) as u32;
    let alpha = (alpha & !RS_ALPHA_MASK) | RS_ALPHA_9;
    c.sw(top.wrapping_add(RS_ALPHA), alpha as u64);
    let flags = c.lw(top.wrapping_add(RS_FLAGS)) as u32;
    let flags = (flags & !RS_STATE_MASK) | RS_MODE_5 | RS_FUNC_D | RS_TEST_3 | RS_BLEND_1;
    c.sw(top.wrapping_add(RS_FLAGS), flags as u64);
}

// --- DebugMenu_LoadBackgrounds (0x17acc8). -----------------------------------------------------

/// `int DebugMenu_LoadBackgrounds(BackgroundMan* self)` (0x17acc8): load `backs.ssh`, allocate
/// the image-id array with `self->count` entries, unpack each shape, register it through the
/// graphics manager's `AddTexture` slot (0x170), free the unpacked image when it is neither the
/// packed shape nor null, free the file, and return 1. Returns 0 when the file is missing.
pub fn debug_menu_load_backgrounds(c: &mut Cpu, self_full: u64) -> R<u64> {
    let this = self_full as u32;
    let file_full = call_full(
        c,
        FILE_LOADZ,
        [sx(BACKS_SSH), BACKS_LOAD_FLAGS, 0, 0, 0, 0, 0, 0],
    )?;
    if file_full == 0 {
        return Ok(0);
    }
    let file = file_full as u32;
    let count = c.lw(file.wrapping_add(BGFILE_COUNT)) as u32;
    c.sw(this.wrapping_add(BGM_COUNT), count as u64);
    let size = sx(count.wrapping_shl(2));
    let images = call_full(c, OPERATOR_NEW, [size, sx(BACK_TID_TAG), 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(BGM_IMAGES), images);

    let initial_count = c.lw(this.wrapping_add(BGM_COUNT)) as i64;
    if initial_count > 0 {
        let mut i: i32 = 0;
        loop {
            let shapes_at = file
                .wrapping_add(BGFILE_SHAPES)
                .wrapping_add((i as u32).wrapping_mul(BGFILE_SHAPE_ENTRY));
            let shape_offset = c.lw(shapes_at) as u32;
            let shape = file.wrapping_add(shape_offset);
            let img = call_full(c, SHAPE_UNPACK, [sx(shape), 0, 0, 0, 0, 0, 0, 0])?;

            let gm = c.lw(gp_at(c, GP_GRAPHICS_MAN)) as u32;
            let (this_v, func) = vslot(c, gm, GMAN_VTABLE, SLOT_ADD_TEXTURE);
            let tex = call_full(c, func, [this_v, img, sx(BACK_TAG), 0, 1, u64::MAX, 0, 0])?;
            let images_ptr = c.lw(this.wrapping_add(BGM_IMAGES)) as u32;
            let slot = (i as u32).wrapping_shl(2);
            c.sw(images_ptr.wrapping_add(slot), tex);
            if img != sx(shape) && img != 0 {
                call_full(c, OPERATOR_DELETE, [img, 0, 0, 0, 0, 0, 0, 0])?;
            }

            let current_count = c.lw(this.wrapping_add(BGM_COUNT)) as i64;
            let next = i.wrapping_add(1);
            i = next;
            if (next as i64) < current_count {
                continue;
            }
            break;
        }
    }
    if file_full != 0 {
        call_full(c, OPERATOR_DELETE, [file_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(1)
}

// --- DebugMenu_ctor (0x17b1b0). ----------------------------------------------------------------

/// `DebugMenu* DebugMenu_ctor(DebugMenu* self)` (0x17b1b0): install the vtable, initialise and
/// load the background and world lists, configure the back-end interfaces (humans, game
/// path/mode/event, player controller ids and mapping, audio playlist), optionally run the
/// online bring-up, pick the first enabled location, update the world-state globals, set the
/// frame time and clear the menu state, then return `self` whole.
pub fn debug_menu_ctor(c: &mut Cpu, self_full: u64) -> R<u64> {
    let this = self_full as u32;
    c.sw(this, DEBUG_MENU_VTABLE as u64);
    let bg = this.wrapping_add(BG_OFF);
    call_full(c, INIT_BACKGROUND_LIST, [sx(bg), 0, 0, 0, 0, 0, 0, 0])?;
    let sub = this.wrapping_add(SUB_OFF);
    call_full(c, INIT_WORLD_LIST, [sx(sub), 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, LOAD_BACKGROUNDS, [sx(bg), 0, 0, 0, 0, 0, 0, 0])?;

    let be_full = call_full(c, BE_INSTANCE, [0; 8])?;
    let iface0_full = call_full(c, BE_IFACE, [be_full, 0, 0, 0, 0, 0, 0, 0])?;
    let iface0 = iface0_full as u32;
    let app = c.lw(gp_at(c, GP_APP)) as u32;
    let app_be_full = c.lw(app.wrapping_add(APP_BE));
    let iface7_full = call_full(c, BE_IFACE, [app_be_full, 7, 0, 0, 0, 0, 0, 0])?;
    let iface7 = iface7_full as u32;

    let state = this.wrapping_add(SUB_STATE_OFF);
    c.sw(state.wrapping_add(0xc24), 0);
    let be2 = call_full(c, BE_INSTANCE, [0; 8])? as u32;
    let f8c24 = c.lw(state.wrapping_add(0xc24)) as u32;
    c.sw(be2, f8c24 as u64);
    c.sw(state.wrapping_add(0xc24), 0);
    call_full(c, SET_NUMBER_HUMANS, [iface0_full, 1, 0, 0, 0, 0, 0, 0])?;

    for i in 0..3u32 {
        c.sw(this.wrapping_add(ARR_OFF).wrapping_add(4 * i), 4);
    }
    call_full(c, IFACE_SET_MODE_0, [iface0_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SET_GAME_MODE, [iface0_full, 4, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SET_GAME_EVENT, [iface0_full, 0xc, 0, 0, 0, 0, 0, 0])?;
    c.sw(state.wrapping_add(0xc20), 0);
    let online = c.lw(gp_at(c, GP_ENABLE_ONLINE));
    c.sw(D_NET, 0);
    if online != 0 {
        call_full(c, ONLINE_266CD8, [0; 8])?;
        call_full(c, ONLINE_261008, [0; 8])?;
        call_full(c, ONLINE_25B688, [0; 8])?;
        call_full(c, ONLINE_255898, [0; 8])?;
        call_full(c, ONLINE_255860, [0; 8])?;
        let net_arg = c.lw(gp_at(c, GP_NET_ARG)) as u32;
        call_full(
            c,
            ONLINE_255F20,
            [sx(net_arg), sx(NET_QUERY_STRING), 0, 0, 0, 0, 0, 0],
        )?;
        call_full(c, ONLINE_25B650, [0; 8])?;
        call_full(c, ONLINE_260F80, [0; 8])?;
        call_full(c, ONLINE_266CA0, [0; 8])?;
    }

    let loaded = c.lw(this.wrapping_add(SUB_LOADED_OFF)) as u32;
    if loaded != 0 {
        let idx = c.lw(state.wrapping_add(0xc20)) as u32;
        let entry = this
            .wrapping_add(ENTRY_BASE)
            .wrapping_add(idx.wrapping_mul(ENTRY_STRIDE));
        let active = c.lw(entry.wrapping_add(ENTRY_ACTIVE)) as u32;
        if active == 0 {
            let new_idx =
                call_full(c, NEXT_ENABLED_ITEM, [sx(sub), sx(idx), 0, 0, 0, 0, 0, 0])? as u32;
            c.sw(state.wrapping_add(0xc20), new_idx as u64);
        }
    } else {
        call_full(c, SET_GAME_PATH, [self_full, 1, 0, 0, 0, 0, 0, 0])?;
    }

    let idx = c.lw(state.wrapping_add(0xc20)) as u32;
    let entry = this
        .wrapping_add(ENTRY_BASE)
        .wrapping_add(idx.wrapping_mul(ENTRY_STRIDE));
    let kind = c.lw(entry.wrapping_add(ENTRY_KIND)) as u32;
    c.sw(gp_at(c, GP_D11B8), 1);
    c.sw(D_WORLD_STATE.wrapping_add(0x40), kind as u64);
    let idx2 = c.lw(state.wrapping_add(0xc20)) as u32;
    let entry2 = this
        .wrapping_add(ENTRY_BASE)
        .wrapping_add(idx2.wrapping_mul(ENTRY_STRIDE));
    let is_bam = c.lw(entry2.wrapping_add(ENTRY_BISBAM)) as u32;
    if is_bam == 0 {
        c.sw(gp_at(c, GP_D11B8), 0);
    }
    if kind == KIND_DEBUG_LOCATION {
        let name = sub
            .wrapping_add(4)
            .wrapping_add(idx2.wrapping_mul(ENTRY_STRIDE));
        call_full(
            c,
            SET_DEBUG_LOCATION,
            [iface0_full, sx(name), 0, 0, 0, 0, 0, 0],
        )?;
    }

    c.lwc1(0, gp_at(c, GP_FRAME_TIME));
    c.sw(state.wrapping_add(0xc1c), 4);
    c.swc1(0, D_NET.wrapping_add(0x10));
    c.sw(D_NET.wrapping_add(0xc), 0xe4a);
    c.sw(D_NET.wrapping_add(0x8), 0);

    let vt7 = c.lw(iface7.wrapping_add(IFACE_VTABLE)) as u32;
    let delta7 = c.lh(vt7.wrapping_add(IFACE_SLOT1)) as u32;
    let fn7 = c.lw(vt7.wrapping_add(IFACE_SLOT1 + 4)) as u32;
    call_full(
        c,
        fn7,
        [sx(iface7.wrapping_add(delta7)), 0, 0, 0, 0, 0, 0, 0],
    )?;

    c.sw(state.wrapping_add(0xc44), 0);
    c.sw(state.wrapping_add(0xc34), 0);
    c.sw(state.wrapping_add(0xc30), 0xffff_ffff);

    let be3_full = call_full(c, BE_INSTANCE, [0; 8])?;
    let iface1_full = call_full(c, BE_IFACE, [be3_full, 1, 0, 0, 0, 0, 0, 0])?;
    let iface1 = iface1_full as u32;
    call_full(c, PLAYER_SET_CTRL_A, [iface1_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, PLAYER_SET_CTRL_A, [iface1_full, 1, 1, 0, 0, 0, 0, 0])?;
    c.sw(state.wrapping_add(0xc28), 2);
    call_full(c, PLAYER_SET_CTRL_B, [iface1_full, 0, 2, 0, 0, 0, 0, 0])?;
    let mapping = call_full(c, PLAYER_GET_MAPPING, [iface1_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
    c.sw(state.wrapping_add(0xc2c), mapping as u64);
    let audio1 = call_full(c, AUDIO_GET, [0; 8])?;
    let audio2 = call_full(c, AUDIO_GET, [0; 8])?;
    let f8c34 = c.lw(state.wrapping_add(0xc34)) as u32;
    let playlist = sx((audio2 as u32)
        .wrapping_add(0x60a4)
        .wrapping_add(f8c34.wrapping_mul(0x14)));
    call_full(
        c,
        AUDIO_SELECT_PLAYLIST,
        [audio1, playlist, 0, 0, 0, 0, 0, 0],
    )?;
    iface_slot1(c, iface1)?;
    iface_slot1(c, iface0)?;
    Ok(self_full)
}

/// Call the interface object's `vt[1]` method (`vt = lw(iface + 0xc)`, delta at `vt+8`, function
/// at `vt+0xc`, `this = iface + delta`).
fn iface_slot1(c: &mut Cpu, iface: u32) -> R<()> {
    let (this_v, func) = vslot(c, iface, IFACE_VTABLE, IFACE_SLOT1);
    call_full(c, func, [this_v, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_debug_menu_draw_background(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debug_menu_draw_background(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_debug_menu_load_backgrounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debug_menu_load_backgrounds(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_debug_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debug_menu_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_ae00,
        a_debug_menu_draw_background,
        "DebugMenu_DrawBackground",
    ),
    (
        0x0017_acc8,
        a_debug_menu_load_backgrounds,
        "DebugMenu_LoadBackgrounds",
    ),
    (0x0017_b1b0, a_debug_menu_ctor, "DebugMenu_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row
    /// `loadscreens_2`).
    const GATE: u32 = DATA + 0x3570;
    const MAGIC: u32 = 0x5e24_0028;

    // This module's fixture range: DATA + 0x10c_0000 .. DATA + 0x110_0000.
    const F: u32 = DATA + 0x10c_0000;
    const RESULT: u32 = F;
    const JOURNAL: u32 = F + 0x100;
    const SELF: u32 = F + 0x1000;
    const IMAGES: u32 = F + 0xa000;
    const BGFILE: u32 = F + 0xa400;
    const GRMAN: u32 = F + 0xa800;
    const GRVT: u32 = F + 0xa900;
    const TOP: u32 = F + 0xac00;
    const CTRL: u32 = F + 0xb000;
    const SHAPE_IMG: u32 = F + 0xb100;
    const APP: u32 = F + 0xb400;
    const BE: u32 = F + 0xb600;
    const BE2: u32 = F + 0xb700;
    const IFACE0: u32 = F + 0xb800;
    const IFACE7: u32 = F + 0xb900;
    const IFACE1: u32 = F + 0xba00;
    const VT0: u32 = F + 0xbb00;
    const VT7: u32 = F + 0xbc00;
    const VT1: u32 = F + 0xbd00;
    const AUDIO: u32 = F + 0xbe00;

    // Fake-answer control words at CTRL.
    const CTRL_FILE: u32 = 0x00;
    const CTRL_IMAGES: u32 = 0x04;
    const CTRL_UNPACK: u32 = 0x08;
    const CTRL_IMG: u32 = 0x0c;
    const CTRL_NEW_IDX: u32 = 0x10;
    const CTRL_MAPPING: u32 = 0x14;
    const CTRL_AUDIO: u32 = 0x18;
    const CTRL_BE: u32 = 0x1c;
    const CTRL_FILE_HI: u32 = 0x20;
    const CTRL_IMG_HI: u32 = 0x24;
    const CTRL_BE_HI: u32 = 0x28;
    const CTRL_IFACE_HI: u32 = 0x2c;

    /// Journal the extra lanes the oracle does not compare (`f14`..`f17` of the orthographic
    /// viewport call, `t0`/`t1` of `AddTexture`) into fixture RAM, then log and answer the call.
    fn miss_draw(c: &mut Cpu, target: u32) {
        if target == fakes::FAKE + SLOT_VIEWPORT_ORTHO {
            for i in 0..4u32 {
                c.bus.write32(JOURNAL + 4 * i, c.f[14 + i as usize]);
            }
        }
        fakes::fake_call(c, target);
    }

    fn miss_load(c: &mut Cpu, target: u32) {
        if target == fakes::FAKE + SLOT_ADD_TEXTURE {
            c.bus.write64(JOURNAL, c.g[T0][0]);
            c.bus.write64(JOURNAL + 8, c.g[T1][0]);
        }
        fakes::fake_call(c, target);
    }

    fn answer(c: &mut Cpu, addr: u32, v: u64) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc == ra {
            c.g[V0][0] = v;
        }
    }

    macro_rules! fake {
        ($name:ident, $modu:ident, $gen:ident, $addr:expr, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$modu::$gen);
                }
                $body
            }
        };
    }

    // LoadBackgrounds callees.
    fake!(
        fake_file_load,
        s14,
        f_003e1908__generated,
        FILE_LOADZ,
        |c| {
            let p = c.bus.read32(CTRL + CTRL_FILE);
            let hi = c.bus.read32(CTRL + CTRL_FILE_HI) as u64;
            let v = if p == 0 { 0 } else { (hi << 32) | p as u64 };
            answer(c, FILE_LOADZ, v);
        }
    );
    fake!(
        fake_operator_new,
        s10,
        f_00317e30__generated,
        OPERATOR_NEW,
        |c| {
            let p = c.bus.read32(CTRL + CTRL_IMAGES);
            answer(c, OPERATOR_NEW, sx(p));
        }
    );
    fake!(
        fake_operator_delete,
        s10,
        f_00317e98__generated,
        OPERATOR_DELETE,
        |c| {
            answer(c, OPERATOR_DELETE, 0);
        }
    );
    fake!(
        fake_shape_unpack,
        s13,
        f_003b3578__generated,
        SHAPE_UNPACK,
        |c| {
            let mode = c.bus.read32(CTRL + CTRL_UNPACK);
            let v = match mode {
                0 => 0,
                1 => c.g[A0][0],
                _ => {
                    let hi = c.bus.read32(CTRL + CTRL_IMG_HI) as u64;
                    let img = c.bus.read32(CTRL + CTRL_IMG) as u64;
                    (hi << 32) | img
                }
            };
            answer(c, SHAPE_UNPACK, v);
        }
    );

    // Ctor callees.
    fake!(
        fake_init_bg,
        s02,
        f_0017abc8__generated,
        INIT_BACKGROUND_LIST,
        |c| {
            answer(c, INIT_BACKGROUND_LIST, 0);
        }
    );
    fake!(
        fake_init_world,
        s02,
        f_0017a638__generated,
        INIT_WORLD_LIST,
        |c| {
            answer(c, INIT_WORLD_LIST, 0);
        }
    );
    fake!(
        fake_load_bg,
        s02,
        f_0017acc8__generated,
        LOAD_BACKGROUNDS,
        |c| {
            answer(c, LOAD_BACKGROUNDS, 0);
        }
    );
    fake!(
        fake_be_instance,
        s01,
        f_0014dc80__generated,
        BE_INSTANCE,
        |c| {
            let be = c.bus.read32(CTRL + CTRL_BE) as u64;
            let hi = c.bus.read32(CTRL + CTRL_BE_HI) as u64;
            answer(c, BE_INSTANCE, (hi << 32) | be);
        }
    );
    fake!(fake_be_iface, s01, f_0014dd58__generated, BE_IFACE, |c| {
        let kind = c.g[A1][0] as u32;
        let iface = match kind {
            0 => IFACE0,
            7 => IFACE7,
            1 => IFACE1,
            _ => IFACE0,
        } as u64;
        let hi = c.bus.read32(CTRL + CTRL_IFACE_HI) as u64;
        answer(c, BE_IFACE, (hi << 32) | iface);
    });
    fake!(
        fake_set_humans,
        s01,
        f_00144aa8__generated,
        SET_NUMBER_HUMANS,
        |c| {
            answer(c, SET_NUMBER_HUMANS, 0);
        }
    );
    fake!(
        fake_iface_mode0,
        s01,
        f_00145108__generated,
        IFACE_SET_MODE_0,
        |c| {
            answer(c, IFACE_SET_MODE_0, 0);
        }
    );
    fake!(
        fake_set_game_mode,
        s01,
        f_00144df0__generated,
        SET_GAME_MODE,
        |c| {
            answer(c, SET_GAME_MODE, 0);
        }
    );
    fake!(
        fake_set_game_event,
        s01,
        f_001451e8__generated,
        SET_GAME_EVENT,
        |c| {
            answer(c, SET_GAME_EVENT, 0);
        }
    );
    fake!(
        fake_online_cd8,
        s07,
        f_00266cd8__generated,
        ONLINE_266CD8,
        |c| {
            answer(c, ONLINE_266CD8, 0);
        }
    );
    fake!(
        fake_online_1008,
        s06,
        f_00261008__generated,
        ONLINE_261008,
        |c| {
            answer(c, ONLINE_261008, 0);
        }
    );
    fake!(
        fake_online_b688,
        s06,
        f_0025b688__generated,
        ONLINE_25B688,
        |c| {
            answer(c, ONLINE_25B688, 0);
        }
    );
    fake!(
        fake_online_5898,
        s06,
        f_00255898__generated,
        ONLINE_255898,
        |c| {
            answer(c, ONLINE_255898, 0);
        }
    );
    fake!(
        fake_online_5860,
        s06,
        f_00255860__generated,
        ONLINE_255860,
        |c| {
            answer(c, ONLINE_255860, 0);
        }
    );
    fake!(
        fake_online_5f20,
        s06,
        f_00255f20__generated,
        ONLINE_255F20,
        |c| {
            answer(c, ONLINE_255F20, 0);
        }
    );
    fake!(
        fake_online_b650,
        s06,
        f_0025b650__generated,
        ONLINE_25B650,
        |c| {
            answer(c, ONLINE_25B650, 0);
        }
    );
    fake!(
        fake_online_0f80,
        s06,
        f_00260f80__generated,
        ONLINE_260F80,
        |c| {
            answer(c, ONLINE_260F80, 0);
        }
    );
    fake!(
        fake_online_6ca0,
        s07,
        f_00266ca0__generated,
        ONLINE_266CA0,
        |c| {
            answer(c, ONLINE_266CA0, 0);
        }
    );
    fake!(
        fake_next_item,
        s02,
        f_0017a028__generated,
        NEXT_ENABLED_ITEM,
        |c| {
            let idx = c.bus.read32(CTRL + CTRL_NEW_IDX);
            answer(c, NEXT_ENABLED_ITEM, sx(idx));
        }
    );
    fake!(
        fake_set_path,
        s02,
        f_0017d008__generated,
        SET_GAME_PATH,
        |c| {
            answer(c, SET_GAME_PATH, 0);
        }
    );
    fake!(
        fake_set_debug_loc,
        s01,
        f_00144b20__generated,
        SET_DEBUG_LOCATION,
        |c| {
            answer(c, SET_DEBUG_LOCATION, 0);
        }
    );
    fake!(
        fake_player_ctrl_a,
        s01,
        f_001472c8__generated,
        PLAYER_SET_CTRL_A,
        |c| {
            answer(c, PLAYER_SET_CTRL_A, 0);
        }
    );
    fake!(
        fake_player_ctrl_b,
        s01,
        f_00147448__generated,
        PLAYER_SET_CTRL_B,
        |c| {
            answer(c, PLAYER_SET_CTRL_B, 0);
        }
    );
    fake!(
        fake_player_mapping,
        s01,
        f_00147618__generated,
        PLAYER_GET_MAPPING,
        |c| {
            let v = c.bus.read32(CTRL + CTRL_MAPPING);
            answer(c, PLAYER_GET_MAPPING, sx(v));
        }
    );
    fake!(fake_audio_get, s07, f_0028b180__generated, AUDIO_GET, |c| {
        let a = c.bus.read32(CTRL + CTRL_AUDIO);
        answer(c, AUDIO_GET, sx(a));
    });
    fake!(
        fake_audio_playlist,
        s07,
        f_00289520__generated,
        AUDIO_SELECT_PLAYLIST,
        |c| {
            answer(c, AUDIO_SELECT_PLAYLIST, 0);
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E1908),
                fake_file_load,
                prev_cell(fake_file_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B3578),
                fake_shape_unpack,
                prev_cell(fake_shape_unpack),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017ABC8),
                fake_init_bg,
                prev_cell(fake_init_bg),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017A638),
                fake_init_world,
                prev_cell(fake_init_world),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017ACC8),
                fake_load_bg,
                prev_cell(fake_load_bg),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_instance,
                prev_cell(fake_be_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_iface,
                prev_cell(fake_be_iface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144AA8),
                fake_set_humans,
                prev_cell(fake_set_humans),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145108),
                fake_iface_mode0,
                prev_cell(fake_iface_mode0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144DF0),
                fake_set_game_mode,
                prev_cell(fake_set_game_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001451E8),
                fake_set_game_event,
                prev_cell(fake_set_game_event),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00266CD8),
                fake_online_cd8,
                prev_cell(fake_online_cd8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00261008),
                fake_online_1008,
                prev_cell(fake_online_1008),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025B688),
                fake_online_b688,
                prev_cell(fake_online_b688),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255898),
                fake_online_5898,
                prev_cell(fake_online_5898),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255860),
                fake_online_5860,
                prev_cell(fake_online_5860),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255F20),
                fake_online_5f20,
                prev_cell(fake_online_5f20),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025B650),
                fake_online_b650,
                prev_cell(fake_online_b650),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00260F80),
                fake_online_0f80,
                prev_cell(fake_online_0f80),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00266CA0),
                fake_online_6ca0,
                prev_cell(fake_online_6ca0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017A028),
                fake_next_item,
                prev_cell(fake_next_item),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017D008),
                fake_set_path,
                prev_cell(fake_set_path),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144B20),
                fake_set_debug_loc,
                prev_cell(fake_set_debug_loc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001472C8),
                fake_player_ctrl_a,
                prev_cell(fake_player_ctrl_a),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147448),
                fake_player_ctrl_b,
                prev_cell(fake_player_ctrl_b),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147618),
                fake_player_mapping,
                prev_cell(fake_player_mapping),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_audio_get,
                prev_cell(fake_audio_get),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00289520),
                fake_audio_playlist,
                prev_cell(fake_audio_playlist),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x40u32 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        arm(c);
        r
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    // --- DebugMenu_DrawBackground (0x0017ae00). -----------------------------------------------
    // Branches: active index negative (early return), active index >= count (early return with
    // index == count and beyond), and a valid index; on the valid path both sign variants of
    // every vtable delta and the draw-state copy/bitfield updates. `f14`..`f17` of the
    // SetViewportOrthographic call (not compared by the oracle) are journalled into RAM. Not
    // reached: an unwinding virtual callee (the boundary fake never unwinds).

    fn setup_draw(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0017_ae00);
        c.hooks.miss = miss_draw;
        c.bus.write32(SELF, IMAGES);
        c.bus.write32(SELF + 4, 3);
        let cur = [-1i32, 0, 1, 2, 3, 5][(seed % 6) as usize] as u32;
        c.bus.write32(SELF + 8, cur);
        for i in 0..4u32 {
            c.bus.write32(IMAGES + 4 * i, r.next_u32());
        }
        c.bus.write32(GAME_GP.wrapping_sub(0x854), GRMAN);
        c.bus.write32(GRMAN + 0x10d8, GRVT);
        c.bus.write32(GRMAN + 0xe84, TOP);
        for off in [
            SLOT_PUSH_VIEWPORT,
            SLOT_PUSH_VIEW,
            SLOT_VIEWPORT_ORTHO,
            SLOT_SET_VIEW1,
            SLOT_RENDER_STRIP,
            SLOT_POP_VIEW,
            SLOT_POP_VIEWPORT,
        ] {
            let d = 0x10 + (off & 0x70);
            let delta: i16 = if (seed / 6) % 2 == 0 {
                d as i16
            } else {
                -(d as i16)
            };
            c.bus.write16(GRVT + off, delta as u16);
            c.bus.write32(GRVT + off + 4, fakes::FAKE + off);
        }
        for i in 0..0x20u32 {
            c.bus.write32(TOP + 4 * i, r.next_u32());
        }
        c.g[A0][0] = sx(SELF);
    }

    fn old_draw(c: &mut Cpu) {
        ssx3_ee::s02::f_0017ae00__generated(c);
    }

    fn new_draw(c: &mut Cpu) {
        a_debug_menu_draw_background(c);
    }

    #[test]
    fn debug_menu_draw_background_boundary() {
        fakes::boundary(old_draw, new_draw, 48, &|c, seed| setup_draw(c, seed));
    }

    // --- DebugMenu_LoadBackgrounds (0x0017acc8). ----------------------------------------------
    // Branches: missing file (early return 0), file with count 0 and negative count (no loop,
    // free and return 1), positive counts 1..3 with the unpack answer returning null, the
    // shape itself (no free) or another pointer (free each iteration), including the loop back
    // edge. `t0`/`t1` of AddTexture (not compared by the oracle) are journalled into RAM. Not
    // reached: the old twin's redundant final `file != 0` null branch (the early return proves
    // the file non-null) and an unwinding callee.

    fn setup_load(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0017_acc8);
        c.hooks.miss = miss_load;
        let missing = seed % 6 == 0;
        let file = if missing { 0 } else { BGFILE };
        c.bus.write32(CTRL + CTRL_FILE, file);
        c.bus.write32(CTRL + CTRL_IMAGES, IMAGES);
        let q = seed / 6;
        let count: i32 = [0, -1, 1, 2, 3][(q % 5) as usize];
        let unpack = ((q / 5) % 3) as u32;
        c.bus.write32(CTRL + CTRL_UNPACK, unpack);
        c.bus.write32(CTRL + CTRL_IMG, SHAPE_IMG);
        let file_hi = if !missing && q % 4 == 3 {
            0xdead_beef
        } else {
            0
        };
        let img_hi = if unpack == 2 && (q / 3) % 2 == 1 {
            0xffff_ffff
        } else {
            0
        };
        c.bus.write32(CTRL + CTRL_FILE_HI, file_hi);
        c.bus.write32(CTRL + CTRL_IMG_HI, img_hi);
        if !missing {
            for i in 0..0x80u32 {
                c.bus.write32(BGFILE + 4 * i, r.next_u32());
            }
            c.bus.write32(BGFILE + BGFILE_COUNT, count as u32);
            for i in 0..8u32 {
                c.bus
                    .write32(BGFILE + BGFILE_SHAPES + 8 * i, 0x200 + 0x40 * i);
            }
        }
        for i in 0..8u32 {
            c.bus.write32(IMAGES + 4 * i, r.next_u32());
        }
        c.bus.write32(GAME_GP.wrapping_sub(0x854), GRMAN);
        c.bus.write32(GRMAN + 0x10d8, GRVT);
        c.bus.write16(GRVT + SLOT_ADD_TEXTURE, 0x20);
        c.bus
            .write32(GRVT + SLOT_ADD_TEXTURE + 4, fakes::FAKE + SLOT_ADD_TEXTURE);
        fill(c, &mut r, SELF, 8);
        c.g[A0][0] = sx(SELF);
    }

    fn old_load(c: &mut Cpu) {
        ssx3_ee::s02::f_0017acc8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_load(c: &mut Cpu) {
        a_debug_menu_load_backgrounds(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn debug_menu_load_backgrounds_boundary() {
        fakes::boundary(old_load, new_load, 180, &|c, seed| setup_load(c, seed));
    }

    // --- DebugMenu_ctor (0x0017b1b0). ----------------------------------------------------------
    // Branches: online flag off vs on (the nine online calls), sub list not loaded (calls
    // SetGamePath) vs loaded, selected entry's active flag clear (calls NextEnabledItem and
    // uses its returned index for the following kind/f84 reads) vs set; selected kind == 0x16
    // (calls setDebugLocationFile with the entry name) vs other; bIsBAM clear (clears
    // D_004A11B8) vs set; all three initial/returned index combinations; noncanonical upper
    // words in the incoming `this` are preserved in the returned v0. Not reached: an unwinding
    // callee and event delivery at the fixed three-word array loop.

    fn setup_ctor(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0017_b1b0);
        let online = seed % 2 == 1;
        let loaded = (seed / 2) % 2 == 1;
        let active = (seed / 4) % 2 == 1;
        let kind16 = (seed / 8) % 2 == 1;
        let f84on = (seed / 16) % 2 == 1;
        let q = seed / 32;
        let initial_idx = q % 3;
        let new_idx = (q / 3) % 3;

        fill(c, &mut r, SELF, 0x8c50 / 4);
        c.bus.write32(APP + APP_BE, BE2);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), APP);
        c.bus.write32(GAME_GP.wrapping_sub(0x704), online as u32);
        c.bus.write32(GAME_GP.wrapping_sub(0x238), F + 0x8000);
        c.bus.write32(GAME_GP.wrapping_sub(0x5b20), 0x3c88_8889);
        c.bus.write32(GAME_GP.wrapping_sub(0x1f38), r.next_u32());
        for i in 0..0x20u32 {
            c.bus.write32(D_NET + 4 * i, r.next_u32());
            c.bus.write32(D_WORLD_STATE + 4 * i, r.next_u32());
        }
        c.bus.write32(BE, r.next_u32());
        c.bus.write32(CTRL + CTRL_BE, BE);
        c.bus.write32(
            CTRL + CTRL_BE_HI,
            if seed % 4 == 1 { 0xdead_beef } else { 0 },
        );
        c.bus.write32(
            CTRL + CTRL_IFACE_HI,
            if seed % 4 == 2 { 0xffff_ffff } else { 0 },
        );
        c.bus.write32(CTRL + CTRL_NEW_IDX, new_idx);
        c.bus.write32(CTRL + CTRL_MAPPING, 0x100 + seed * 4);
        c.bus.write32(CTRL + CTRL_AUDIO, AUDIO);

        c.bus.write32(SELF + SUB_LOADED_OFF, loaded as u32);
        c.bus.write32(SELF + 0x8c20, initial_idx);
        let selected = if loaded && !active {
            new_idx
        } else {
            initial_idx
        };
        for i in 0..3u32 {
            let entry = SELF + ENTRY_BASE + i * ENTRY_STRIDE;
            let kind = if i == selected && kind16 {
                KIND_DEBUG_LOCATION
            } else {
                0x10 + i
            };
            c.bus.write32(entry + ENTRY_KIND, kind);
            let bam = if i == selected {
                f84on as u32
            } else {
                r.next_u32()
            };
            c.bus.write32(entry + ENTRY_BISBAM, bam);
            let act = if i == initial_idx { active as u32 } else { 0 };
            c.bus.write32(entry + ENTRY_ACTIVE, act);
        }
        c.bus.write32(IFACE0 + IFACE_VTABLE, VT0);
        c.bus.write16(VT0 + IFACE_SLOT1, 0x10);
        c.bus.write32(VT0 + IFACE_SLOT1 + 4, fakes::FAKE + 0x20);
        c.bus.write32(IFACE7 + IFACE_VTABLE, VT7);
        c.bus.write16(VT7 + IFACE_SLOT1, 0x20);
        c.bus.write32(VT7 + IFACE_SLOT1 + 4, fakes::FAKE + 0x30);
        c.bus.write32(IFACE1 + IFACE_VTABLE, VT1);
        c.bus.write16(VT1 + IFACE_SLOT1, (-0x10i16) as u16);
        c.bus.write32(VT1 + IFACE_SLOT1 + 4, fakes::FAKE + 0x40);
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
    }

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s02::f_0017b1b0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ctor(c: &mut Cpu) {
        a_debug_menu_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn debug_menu_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 288, &|c, seed| setup_ctor(c, seed));
    }
}
