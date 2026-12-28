//! `ssxapp_7` (main): `GameModule_Render` (`cGame::render`, 0x0022b008), native (cluster n45,
//! list E).
//!
//! One game frame: the graphics-ready check, the view prefetch and loader step, the fade/UI
//! early outs, then per view the camera and render state, the view box from the inverted
//! world-to-clip matrix, the visible-set gather and the model, fog, flare and bezier-patch
//! passes; then the screen-space HUD and menu overlay, the UI/script renderers, the frame end
//! and the audio/world-trigger tick.
//!
//! The camera matrix is an owned value (graphics vtable slot 43 through
//! `ssxapp_2::world_to_clip_matrix`, over the graphics area's
//! `model_view::world_to_clip_matrix_value`), and so is its inverse
//! (`ssx3_game_bx::matrix_math::mat4_inverse_value`); the eight view-box corners and the
//! box are Rust values. The visible set (`sWorld`, 0x81d0 bytes) and the view box stay a
//! scratch buffer this function lends for the view loop (box at `+0`, world at `+0x20`): the
//! box is read by the gather and passed on to the occlusion builder; the world is filled by
//! `Nash_GatherVisible` and its cull/collect callees (which write it through the pointer) and
//! read by the four render passes, whose fog and flare passes hand list pointers inside it to
//! register-level managers. The pass signatures are unchanged (guest world pointer). The
//! view manager is typed (`ssx3_game_base::view_man`; each view's rect goes to the viewport
//! setter by pointer). The graphics, renderer and packet objects stay in guest RAM at their real
//! layouts (named offsets below); every callee is called by address (`call_full`, whole 64-bit
//! lanes), virtual calls through `VSlot`.
//!
//! Floats: the per-view projection arguments are copied raw from the camera (`fov`, `near`,
//! `far`) with `1.0` as the first aspect; the corners use VU0 add/sub/mul semantics (`VuF32`) and
//! the box min/max the FPU `c.lt.s` order (`FpuF32::lt`); the screen width and height are
//! converted from unsigned integers as the old `cvt.s.w` (halve-and-double for values with the
//! top bit set); the HUD size scaling and the audio tick use FPU multiplies. `f12`/`f13` are
//! set where the old body set them and otherwise left as they are (the following callees see
//! what the earlier ones left, as before).
//!
//! Not reproduced on purpose: cycle charges, the `0x83e0`-byte guest frame and its saved
//! registers (the callee-saved `f20..f23` used as temporaries), the stack copies of the view
//! matrix and its inverse, the VU0/FPU leftovers of the corner math (VF3/VF4/VF5, ACC, MAC and
//! status, `f0`/`f1`), stale argument registers for callees that ignore them, and event
//! back-edge delivery (native code charges no cycles). Kernel services: none.

use crate::abi::{addu, arg64};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use crate::ssxapp_2::{GFX_VTABLE, GP_GRAPHICS, world_to_clip_matrix};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::lens::with_lens_views;
use ssx3_game_base::race::{Ai, GameCamera, GameModule};
use ssx3_game_base::script_engine::{ScriptEngine, read_vid_engine};
use ssx3_game_base::view_man::{RECT_STRIDE, VIEW_RECT, current_camera, view_count, with_view_man};
use ssx3_game_bx::matrix_math::mat4_inverse_value;

type R<T> = Result<T, Unwound>;
type Row = [u32; 4];

// --- Callees (by address). ---------------------------------------------------------------------

const GAME_VIEW_MAN_PREFETCH_VIEWS: u32 = 0x0022_e8b8;
const GAME_VIEW_MAN_ALL_VIEWS_READY: u32 = 0x0022_e920;
const APP_MODULE_RENDER_FADE: u32 = 0x0023_1d60;
const GAME_MODULE_RENDER_UI: u32 = 0x0022_c830;
const DEFERRED_DELETE_ADVANCE_FRAME: u32 = 0x0036_a1e8;
const NASH_GATHER_VISIBLE: u32 = 0x0022_add8;
const GAME_MODULE_RENDER_PROCESS_LISTS: u32 = 0x0023_0640;
const CROWD_MAN_2D_RENDER_SPRITES: u32 = 0x0022_9ba8;
const CROWD_MAN_3D_RENDER: u32 = 0x0034_4138;
const EMITTER_MAN_RENDER_ALL: u32 = 0x0035_7c50;
const GAME_MODULE_RENDER_MODELS: u32 = 0x0022_c078;
const GAME_MODULE_RENDER_FOG_PARTICLES: u32 = 0x0022_c708;
const GAME_MODULE_RENDER_LENS_FLARES: u32 = 0x0022_c790;
const GAME_MODULE_RENDER_BEZIER_PATCHES: u32 = 0x0022_c620;
const MENU_SYS_IS_ACTIVE: u32 = 0x002c_c098;
const MENU_SYS_DRAW: u32 = 0x002c_c350;
const UI_ENGINE_RENDER: u32 = 0x0039_7df8;
const WSCRIPT_MAN_RENDER: u32 = 0x0030_b4b8;
const TOGGLE_MOVIE_PAUSE: u32 = 0x0027_89c0;
const LOAD_INDICATOR_RENDER: u32 = 0x001f_31e0;
const SSX_AUDIO_SYSTEM_UPDATE: u32 = 0x0028_5bf8;
const WORLD_TRIGGER_MAN_UPDATE: u32 = 0x002b_5d78;

// --- gp-relative globals. ----------------------------------------------------------------------

/// `gp - 0x84c`: the script engine (its `cVidEngine` part plays the movies).
const GP_SCRIPT_ENGINE: u32 = 0x84c;
/// `gp - 0x51e4`: the HUD scale factor (`0.8f`), also the HUD colour's green and blue.
const GP_HUD_FACTOR: u32 = 0x51e4;
/// `gp - 0x51e0`: seconds per audio tick.
const GP_AUDIO_STEP: u32 = 0x51e0;
/// `gp + 0x410`: the audio system.
const GP_AUDIO: u32 = 0x410;
/// `gp + 0x1450`: non-zero hides the UI layer (no UI engine or script render).
const GP_UI_HIDDEN: u32 = 0x1450;
/// `gp + 0x21e4`: the world-trigger manager.
const GP_WORLD_TRIGGER_MANAGER: u32 = 0x21e4;

// --- The game module (`this`). -----------------------------------------------------------------

/// The model state's copy of the view count.
#[cfg(test)]
const MODEL_STATE_VIEW_COUNT: u32 = 0x6490;
/// The loader's vtable: step slot (delta at `+0x10`, function at `+0x14`).
const LOADER_STEP: u32 = 0x10;
/// The renderer's vtable pointer (`+0xc`) and the scene's (`Ai::VTABLE`); both begin-pass slots at
/// `vt + 0x20`.
const RENDERER_VTABLE: u32 = 0x0c;
const BEGIN_PASS_SLOT: u32 = 0x20;

// --- The cameras. -------------------------------------------------------------------------------

const CAMERA_TRANSFORM: u32 = 0x40;

// --- The graphics manager. ---------------------------------------------------------------------

const GFX_DRAW_BUFFER: u32 = 0x24;
const GFX_DISPLAY_BUFFER: u32 = 0x44;
const GFX_VIEW_COUNT: u32 = 0x270;
const GFX_VIEW_INDEX: u32 = 0x274;
/// The GS state packet cursor.
const GFX_PACKET: u32 = 0xe84;
/// Frame-buffer texture handles, indexed by buffer.
const GFX_FRAME_TEXTURES: u32 = 0xf50;
const GFX_DRAW_TEXTURE: u32 = 0x10a8;
const GFX_DISPLAY_TEXTURE: u32 = 0x10ac;
/// Graphics vtable slots (byte offsets in the vtable: `lh` delta, `lw` function at `+4`).
const V_SCREEN_WIDTH: u32 = 0x50; // slot 10
const V_SCREEN_HEIGHT: u32 = 0x58; // slot 11
const V_READY: u32 = 0x88; // slot 17
const V_END_FRAME: u32 = 0xa0; // slot 20
const V_SET_ORTHO: u32 = 0xb8; // slot 23
const V_SET_VIEWPORT: u32 = 0xc0; // slot 24
const V_SET_PROJECTION: u32 = 0xc8; // slot 25
const V_SET_SCREEN: u32 = 0xd0; // slot 26
const V_SET_TRANSFORM: u32 = 0x110; // slot 34
/// `PS2GraphicsMan_LoadMatrix`, the typed implementation of slot 34.
const LOAD_MATRIX: u32 = 0x0039_5c38;

/// A camera view matrix (16 words, row-major) as the four VU rows `LoadMatrix` copies.
fn view_rows(m: &[u32; 16]) -> [[VuF32; 4]; 4] {
    std::array::from_fn(|r| std::array::from_fn(|k| VuF32(m[r * 4 + k])))
}
const V_BEGIN_VIEW: u32 = 0x210; // slot 66
const V_SELECT_VIEW: u32 = 0x3a0; // slot 116
/// The screen-space transform the overlay pass sets (`D_004FF1A0`).
const SCREEN_TRANSFORM: u32 = 0x004f_f1a0;
/// The overlay's GS state packet template (0x14 bytes).
const OVERLAY_PACKET: u32 = 0x0050_1420;

const ONE: u32 = 0x3f80_0000;
const TWO: u32 = 0x4000_0000;
const SCREEN_W: u32 = 0x4420_0000; // 640.0
const SCREEN_H: u32 = 0x43f0_0000; // 480.0

/// The view loop's scratch: the view box (min, max) at `+0`, the visible set at `+0x20`.
const LOOP_FRAME: u32 = 0x8200;
const FRAME_BOX: u32 = 0x0;
const FRAME_WORLD: u32 = 0x20;

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn args(a: &[u64]) -> [u64; 8] {
    std::array::from_fn(|i| a.get(i).copied().unwrap_or(0))
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp` (`sp` restored on completion).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

fn lw(c: &mut Cpu, at: u32) -> u32 {
    c.lw(at) as u32
}

/// One typed word of the game module at `this`, as the guest word the old code loaded.
fn module(c: &mut Cpu, this: u32, f: impl FnOnce(&GameModule) -> u32) -> u32 {
    c.read_object::<GameModule, _>(this, f)
}

fn graphics(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    lw(c, gp.wrapping_sub(GP_GRAPHICS))
}

/// A graphics virtual call: `gfx->slot(rest...)` on the current graphics manager.
fn gfx_call(c: &mut Cpu, slot: u32, rest: &[u64]) -> R<u64> {
    let gfx = graphics(c);
    let vt = c.lw(gfx.wrapping_add(GFX_VTABLE));
    let s = VSlot::read(c, vt, slot);
    let mut regs = args(rest);
    regs.rotate_right(1);
    regs[0] = s.this(sx(gfx));
    call_full(c, s.func as u32, regs)
}

/// A virtual call through the vtable pointer at `obj + vt_at`, slot `slot`, no arguments.
fn object_call(c: &mut Cpu, obj: u32, vt_at: u32, slot: u32) -> R<u64> {
    let vt = c.lw(obj.wrapping_add(vt_at));
    let s = VSlot::read(c, vt, slot);
    call_full(c, s.func as u32, args(&[s.this(sx(obj))]))
}

/// `top[off] = (top[off] & and) | or` on the current GS state packet of `gfx` (the cursor is
/// re-read for every patch, as the old body did).
fn patch(c: &mut Cpu, gfx: u32, off: u32, and: u32, or: u32) {
    let top = lw(c, gfx.wrapping_add(GFX_PACKET)).wrapping_add(off);
    let v = (lw(c, top) & and) | or;
    c.sw(top, sx(v));
}

/// The texture/alpha state of the packet's `+8` word (bits 5..9).
fn packet_alpha(c: &mut Cpu, gfx: u32, mode: u32) {
    patch(c, gfx, 8, 0xffff_fc1f, mode);
}

/// The view's depth/test state of the packet's `+4` word (three fields, in the old order).
fn packet_depth(c: &mut Cpu, gfx: u32) {
    patch(c, gfx, 4, 0xfe7f_ffff, 0x0080_0000);
    patch(c, gfx, 4, 0xffcf_ffff, 0x0030_0000);
    patch(c, gfx, 4, 0xfff0_0fff, 0x0000_d000);
}

fn set_f(c: &mut Cpu, first: usize, values: &[u32]) {
    c.f[first..first + values.len()].copy_from_slice(values);
}

/// An unsigned screen dimension as a float, the way the old body converted it: `cvt.s.w` of the
/// low word, or for a (64-bit) negative result the halved value (low bit kept) doubled.
fn unsigned_to_float(v: u64) -> FpuF32 {
    let lo = v as u32;
    if (v as i64) < 0 {
        let half = FpuF32::from_i32(((lo >> 1) | (lo & 1)) as i32);
        half + half
    } else {
        FpuF32::from_i32(lo as i32)
    }
}

/// One corner of the view box: `((pos ± front) ± right) ± up`, scaled by `depth`, with VU0
/// add/sub/mul semantics (x, y, z).
fn corner(axes: &[Row; 4], signs: [bool; 3], depth: u32) -> [u32; 3] {
    let [right, up, front, pos] = axes;
    let step = |a: VuF32, b: u32, plus: bool| {
        if plus { a + VuF32(b) } else { a - VuF32(b) }
    };
    std::array::from_fn(|k| {
        let v = step(VuF32(pos[k]), front[k], signs[0]);
        let v = step(v, right[k], signs[1]);
        let v = step(v, up[k], signs[2]);
        (v * VuF32(depth)).0
    })
}

/// The view box of the inverted camera matrix (`right, up, front, pos` rows): the bounds of the
/// four near corners (scaled by `near`) and the four far ones (scaled by `far`), grown in the old
/// corner order with `c.lt.s` (strictly smaller replaces the minimum, strictly larger the
/// maximum). Both `w` lanes are `1.0`.
fn view_box(axes: &[Row; 4], near: u32, far: u32) -> [Row; 2] {
    // (front, right, up) signs, then the depth.
    const CORNERS: [([bool; 3], bool); 8] = [
        ([false, true, true], false),
        ([false, true, false], false),
        ([false, false, true], false),
        ([false, false, false], false),
        ([true, false, false], true),
        ([true, false, true], true),
        ([true, true, false], true),
        ([true, true, true], true),
    ];
    let points = CORNERS.map(|(signs, is_far)| {
        let depth = if is_far { far } else { near };
        corner(axes, signs, depth)
    });
    let mut min = points[0];
    let mut max = points[0];
    for p in &points[1..] {
        for k in 0..3 {
            if FpuF32(p[k]).lt(FpuF32(min[k])) {
                min[k] = p[k];
            }
        }
        for k in 0..3 {
            if FpuF32(max[k]).lt(FpuF32(p[k])) {
                max[k] = p[k];
            }
        }
    }
    [[min[0], min[1], min[2], ONE], [max[0], max[1], max[2], ONE]]
}

fn write_words(c: &mut Cpu, at: u32, words: &[u32]) {
    for (i, w) in words.iter().enumerate() {
        c.bus.write32(at.wrapping_add(4 * i as u32), *w);
    }
}

/// The HUD's 2D scale (the debug font's shadow offset).
fn hud_scale(c: &mut Cpu, this: u32, s: u32) {
    let hud = module(c, this, |g| g.debug_font);
    with_font(c, hud, |f| f.shadow_offset = [FpuF32(s).to_f32(); 2]);
}

/// The HUD colour `(1, factor, factor, 0)` (the debug font's colour).
fn hud_color(c: &mut Cpu, this: u32, factor: u32) {
    let hud = module(c, this, |g| g.debug_font);
    let (one, factor) = (FpuF32(ONE).to_f32(), FpuF32(factor).to_f32());
    with_font(c, hud, |f| f.color = [one, factor, factor, 0.0]);
}

/// One view `i`: select it, set the viewport, camera transform and projection, the depth state,
/// begin the renderer pass, compute the view box, gather the visible set into `frame` and run
/// the process lists, crowds, emitters, scene, model, fog, flare and bezier passes.
fn render_view(c: &mut Cpu, this64: u64, i: u32, frame: u32) -> R<()> {
    let this = this64 as u32;
    let gfx = graphics(c);
    c.sw(gfx.wrapping_add(GFX_VIEW_INDEX), sx(i));
    gfx_call(c, V_BEGIN_VIEW, &[])?;

    let views = module(c, this, |g| g.view_man);
    with_view_man(c, views, |v| v.current_view = i);
    let views = module(c, this, |g| g.view_man);
    let camera = current_camera(c, views);
    // The view's rect goes to the viewport setter by pointer (it reads it with `view_rect_at`).
    let viewport = views
        .wrapping_add(VIEW_RECT)
        .wrapping_add(i.wrapping_mul(RECT_STRIDE));
    gfx_call(c, V_SET_VIEWPORT, &[sx(viewport), 1])?;
    // `gfx->LoadMatrix(&camera->view)`: the typed loader takes the matrix by value; any other
    // implementation reads it from the camera's guest bytes.
    let gfx = graphics(c);
    let vt = c.lw(gfx.wrapping_add(GFX_VTABLE));
    let s = VSlot::read(c, vt, V_SET_TRANSFORM);
    if s.func as u32 == LOAD_MATRIX {
        let rows = c.read_object::<GameCamera, _>(camera, |k| view_rows(&k.view_matrix));
        ssx3_game_render::font::load_matrix_rows(c, s.this(sx(gfx)) as u32, rows);
    } else {
        c.release_object(camera);
        gfx_call(
            c,
            V_SET_TRANSFORM,
            &[sx(camera.wrapping_add(CAMERA_TRANSFORM))],
        )?;
    }

    let (fov, far) = c.read_object::<GameCamera, _>(camera, |k| (k.fov, k.far));
    set_f(c, 12, &[fov, ONE, far]);
    gfx_call(c, V_SET_PROJECTION, &[])?;
    let gfx = graphics(c);
    packet_depth(c, gfx);
    let renderer = module(c, this, |g| g.sky_box);
    object_call(c, renderer, RENDERER_VTABLE, BEGIN_PASS_SLOT)?;
    let (fov, near, far) = c.read_object::<GameCamera, _>(camera, |k| (k.fov, k.near, k.far));
    set_f(c, 12, &[fov, near, far]);
    gfx_call(c, V_SET_PROJECTION, &[])?;
    gfx_call(c, V_SELECT_VIEW, &[sx(i)])?;

    let gfx = graphics(c);
    packet_alpha(c, gfx, 0x80);
    let draw = lw(c, gfx.wrapping_add(GFX_DRAW_BUFFER));
    let texture = lw(
        c,
        gfx.wrapping_add(draw.wrapping_shl(2))
            .wrapping_add(GFX_FRAME_TEXTURES),
    );
    let top = lw(c, gfx.wrapping_add(GFX_PACKET));
    c.sh(top.wrapping_add(0x12), sx(texture));
    patch(c, gfx, 4, 0xffff_f07f, 0x0000_0380);
    patch(c, gfx, 0, 0xffff_ffff, 0x0000_0030);
    packet_depth(c, gfx);
    packet_alpha(c, gfx, 0x80);

    let view = world_to_clip_matrix(c, gfx)?;
    let (near, far) = c.read_object::<GameCamera, _>(camera, |k| (k.near, k.far));
    let axes = mat4_inverse_value(c, view)?;
    let [min, max] = view_box(&axes, near, far);
    let view_box_at = frame.wrapping_add(FRAME_BOX);
    write_words(c, view_box_at, &min);
    write_words(c, view_box_at.wrapping_add(0x10), &max);

    let world = sx(frame.wrapping_add(FRAME_WORLD));
    let (tables, occlusion, roots) =
        c.read_object::<GameModule, _>(this, |g| (sx(g.world), sx(g.occlusion_man), sx(g.nash)));
    call_full(
        c,
        NASH_GATHER_VISIBLE,
        args(&[world, roots, occlusion, sx(view_box_at), tables]),
    )?;
    call_full(c, GAME_MODULE_RENDER_PROCESS_LISTS, args(&[this64]))?;
    let field: [fn(&GameModule) -> u32; 3] = [
        |g| g.crowd_man_2d,
        |g| g.crowd_man_3d,
        |g| g.multi_particle_man,
    ];
    for (target, field) in [
        (CROWD_MAN_2D_RENDER_SPRITES, field[0]),
        (CROWD_MAN_3D_RENDER, field[1]),
        (EMITTER_MAN_RENDER_ALL, field[2]),
    ] {
        let obj = sx(c.read_object::<GameModule, _>(this, field));
        call_full(c, target, args(&[obj]))?;
    }
    let gfx = graphics(c);
    packet_alpha(c, gfx, 0x80);
    let scene = module(c, this, |g| g.ai);
    object_call(c, scene, Ai::VTABLE, BEGIN_PASS_SLOT)?;
    call_full(c, GAME_MODULE_RENDER_MODELS, args(&[this64, world]))?;
    call_full(c, GAME_MODULE_RENDER_FOG_PARTICLES, args(&[this64, world]))?;
    call_full(
        c,
        GAME_MODULE_RENDER_LENS_FLARES,
        args(&[this64, world, sx(i)]),
    )?;
    let gfx = graphics(c);
    packet_alpha(c, gfx, 0x40);
    call_full(c, GAME_MODULE_RENDER_BEZIER_PATCHES, args(&[this64, world]))?;
    Ok(())
}

/// The screen-space overlay after the views: the 640x480 screen mapping, the HUD scale and
/// colour, the menu, the overlay GS state, the UI engine and scripts (unless hidden), then the
/// movie pause toggle, the load indicator, the frame end and the audio/world-trigger tick.
fn render_overlay(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let gfx = graphics(c);
    let vt = lw(c, gfx.wrapping_add(GFX_VTABLE));
    let ortho_delta = Addr(vt.wrapping_add(V_SET_ORTHO)).lh(c);
    let ortho_this = addu(sx(gfx), ortho_delta);
    let width = unsigned_to_float(gfx_call(c, V_SCREEN_WIDTH, &[])?);
    let height = unsigned_to_float(gfx_call(c, V_SCREEN_HEIGHT, &[])?);
    let ortho = lw(c, vt.wrapping_add(V_SET_ORTHO + 4));
    set_f(c, 12, &[0, 0, width.0, height.0]);
    call_full(c, ortho, args(&[ortho_this, 1]))?;
    set_f(c, 12, &[0, 0, SCREEN_W, SCREEN_H, 0, ONE]);
    gfx_call(c, V_SET_SCREEN, &[0, 0])?;
    let factor = lw(c, gp.wrapping_sub(GP_HUD_FACTOR));
    gfx_call(c, V_SET_TRANSFORM, &[sx(SCREEN_TRANSFORM)])?;

    let gfx = graphics(c);
    packet_alpha(c, gfx, 0x300);
    patch(c, gfx, 4, 0xffff_ff83, 0x14);
    let hud = module(c, this, |g| g.debug_font);
    let size = read_font(c, hud, |f| f.base_scale.map(FpuF32::from_f32));
    let scaled = size.map(|s| (s * FpuF32(factor)).to_f32());
    with_font(c, hud, |f| f.scale = scaled);
    hud_scale(c, this, TWO);
    hud_color(c, this, factor);

    let menu = sx(module(c, this, |g| g.menu_sys));
    if call_full(c, MENU_SYS_IS_ACTIVE, args(&[menu]))? != 0 {
        let menu = sx(module(c, this, |g| g.menu_sys));
        call_full(c, MENU_SYS_DRAW, args(&[menu]))?;
        hud_scale(c, this, TWO);
        hud_color(c, this, factor);
    }
    let gfx = graphics(c);
    let top = lw(c, gfx.wrapping_add(GFX_PACKET));
    let head = Addr(OVERLAY_PACKET).read_u64_unaligned(c);
    let body = Addr(OVERLAY_PACKET + 8).read_u64_unaligned(c);
    let tail = c.lw(OVERLAY_PACKET + 0x10);
    Addr(top).write_u64_unaligned(c, head);
    Addr(top.wrapping_add(8)).write_u64_unaligned(c, body);
    c.sw(top.wrapping_add(0x10), tail);
    let gfx = graphics(c);
    packet_alpha(c, gfx, 0x300);
    patch(c, gfx, 4, 0xffff_ff83, 0x14);
    hud_scale(c, this, TWO);
    hud_color(c, this, factor);

    if c.lw(gp.wrapping_add(GP_UI_HIDDEN)) == 0 {
        hud_scale(c, this, 0);
        let ui = sx(module(c, this, |g| g.ui_engine));
        call_full(c, UI_ENGINE_RENDER, args(&[ui]))?;
        let scripts = sx(module(c, this, |g| g.wscript_man));
        call_full(c, WSCRIPT_MAN_RENDER, args(&[scripts]))?;
    }
    let engine = c.lw(gp.wrapping_sub(GP_SCRIPT_ENGINE));
    call_full(c, TOGGLE_MOVIE_PAUSE, args(&[engine]))?;
    let indicator = sx(module(c, this, |g| g.load_indicator));
    call_full(c, LOAD_INDICATOR_RENDER, args(&[indicator]))?;
    gfx_call(c, V_END_FRAME, &[])?;
    let ticks = FpuF32::from_i32(c.read_object::<GameModule, _>(this, |g| g.update_tick));
    let step = FpuF32(lw(c, gp.wrapping_sub(GP_AUDIO_STEP)));
    c.f[12] = (ticks * step).0;
    let audio = c.lw(gp.wrapping_add(GP_AUDIO));
    call_full(c, SSX_AUDIO_SYSTEM_UPDATE, args(&[audio, 1]))?;
    let triggers = c.lw(gp.wrapping_add(GP_WORLD_TRIGGER_MANAGER));
    call_full(c, WORLD_TRIGGER_MAN_UPDATE, args(&[triggers]))?;
    c.object::<GameModule>(this).update_tick = 0;
    Ok(())
}

/// `bool GameModule_Render(cGame* this)` (0x22b008): draw one frame. `false` when the graphics
/// manager is not ready (nothing else happens); `true` otherwise, also when the loader step
/// reports nothing to draw, the fade owns the frame or the UI is active (then only the UI is
/// drawn). Selects view `-1`, prefetches the views and latches `+0x9c`/`+0xa0` when they first
/// become ready, advances the deferred deletes, publishes the frame-buffer textures and the
/// view count, renders each view into a visible set lent from this frame, then the overlay.
pub fn game_module_render(c: &mut Cpu, this64: u64) -> R<u64> {
    let this = this64 as u32;
    let gp = c.g[GP][0] as u32;
    if gfx_call(c, V_READY, &[])? == 0 {
        return Ok(0);
    }
    gfx_call(c, V_SELECT_VIEW, &[u64::MAX])?;
    let (loader, views) =
        c.read_object::<GameModule, _>(this, |g| (g.stream_pause, sx(g.view_man)));
    let loader_vt = lw(c, loader);
    let loader_this = addu(sx(loader), Addr(loader_vt.wrapping_add(LOADER_STEP)).lh(c));
    call_full(c, GAME_VIEW_MAN_PREFETCH_VIEWS, args(&[views]))?;
    let ready = if c.read_object::<GameModule, _>(this, |g| g.stream_paused) != 0 {
        0
    } else {
        let views = sx(module(c, this, |g| g.view_man));
        if call_full(c, GAME_VIEW_MAN_ALL_VIEWS_READY, args(&[views]))? != 0 {
            1
        } else {
            let g = c.object::<GameModule>(this);
            g.flush_streamer = 1;
            g.stream_paused = 1;
            0
        }
    };
    let step = lw(c, loader_vt.wrapping_add(LOADER_STEP + 4));
    if call_full(c, step, args(&[loader_this, ready]))? == 0 {
        return Ok(1);
    }
    if call_full(c, APP_MODULE_RENDER_FADE, args(&[this64]))? != 0 {
        return Ok(1);
    }
    // A movie playing (`cVidEngine::mIsPlaying`) owns the frame: only the UI draws.
    let engine = lw(c, gp.wrapping_sub(GP_SCRIPT_ENGINE));
    let vid = engine.wrapping_add(ScriptEngine::VID_ENGINE);
    if read_vid_engine(c, vid, |v| v.is_playing) != 0 {
        call_full(c, GAME_MODULE_RENDER_UI, args(&[this64]))?;
        return Ok(1);
    }
    call_full(c, DEFERRED_DELETE_ADVANCE_FRAME, args(&[]))?;

    let gfx = graphics(c);
    let draw = lw(c, gfx.wrapping_add(GFX_DRAW_BUFFER));
    let display = lw(c, gfx.wrapping_add(GFX_DISPLAY_BUFFER));
    let textures = gfx.wrapping_add(GFX_FRAME_TEXTURES);
    let t = c.lw(textures.wrapping_add(draw.wrapping_shl(2)));
    c.sw(gfx.wrapping_add(GFX_DRAW_TEXTURE), t);
    let t = c.lw(textures.wrapping_add(display.wrapping_shl(2)));
    c.sw(gfx.wrapping_add(GFX_DISPLAY_TEXTURE), t);
    // `m_uiNumView`, as the sign-extended word the old code loaded.
    let num_view = |c: &mut Cpu| {
        let views = module(c, this, |g| g.view_man);
        sx(view_count(c, views))
    };
    let model_state = module(c, this, |g| g.lens_fx_man);
    let n = num_view(c);
    with_lens_views(c, model_state, |v| v.view_count = n as i32);
    let n = num_view(c);
    c.sw(gfx.wrapping_add(GFX_VIEW_COUNT), n);
    if num_view(c) != 0 {
        with_stack(c, LOOP_FRAME, |c, frame| {
            let mut i = 0u32;
            loop {
                render_view(c, this64, i, frame)?;
                i = i.wrapping_add(1);
                if sx(i) >= num_view(c) {
                    return Ok(());
                }
            }
        })?;
    }
    render_overlay(c, this)?;
    Ok(1)
}

fn a_game_module_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    if let Ok(v) = game_module_render(c, this) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0022_b008, a_game_module_render, "GameModule_Render")];

#[cfg(test)]
mod tests {
    //! `GameModule_Render` against the old body. Branches: graphics not ready (returns 0), the
    //! views already latched / just ready / not ready (latching `+0x9c`/`+0xa0`), the loader
    //! step reporting nothing (returns 1), the fade owning the frame, the UI active (RenderUI
    //! only), and the full frame with 0..3 views (per view: the begin/viewport/transform/
    //! projection calls with their float arguments, the packet state, the slot-43 matrix (real
    //! `PS2GraphicsMan_GetWorldToClipMatrix`, its ensure call faked and changing the matrix),
    //! the real `Mat4_Inverse` callees, the view box journaled by the gather fake, the passes
    //! seeing the gathered world); then screen width/height positive, 64-bit negative and
    //! positive-with-bit-31, the menu active or not, the UI layer hidden or not. Every graphics
    //! slot has its own receiver delta. Not reached: a slot-43 target other than the real one
    //! (the typed side halts), unwinding callees (DET fakes never unwind).

    // `GameModule`, `GameCamera` and `Ai` offsets the fixtures write as guest bytes.
    const CAMERA_FAR: u32 = 0x8;
    const CAMERA_NEAR: u32 = 0x4;
    const CAMERA_FOV: u32 = 0x0;
    const SCENE_VTABLE: u32 = 0xcc;
    const GAME_SCENE: u32 = 0x0c;
    const GAME_RENDERER: u32 = 0x14;
    const GAME_MODEL_STATE: u32 = 0x1c;
    const GAME_HUD: u32 = 0x24;
    const GAME_VIEWS: u32 = 0x84;
    const GAME_LOADER: u32 = 0x98;
    const GAME_VIEWS_READY: u32 = 0x9c;
    const GAME_AUDIO_TICKS: u32 = 0xac;

    use super::*;
    use crate::difftest::fakes::{self, FAKE, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, adopt_stale, fill, put_vec};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_game_base::script_engine::VidEngine;
    use ssx3_game_base::view_man::{
        CAMERAS as VIEWS_CAMERAS, CURRENT_VIEW as VIEWS_CURRENT, GameViewMan,
        NUM_VIEW as VIEWS_COUNT,
    };

    /// This module's gate word and magic.
    const GATE: u32 = DATA + 0x3710;
    const MAGIC: u32 = 0x5e45_e002;

    const ENTRY: u32 = 0x0022_b008;
    const ENSURE_VIEW_MATRICES: u32 = 0x0039_56b0;
    const GET_WORLD_TO_CLIP_MATRIX: u32 = 0x0039_53b8;
    const MAT4_INVERSE: u32 = 0x0031_b6c8;
    /// The fake (unregistered) step/begin-pass functions of the loader, renderer and scene.
    const LOADER_STEP_FN: u32 = FAKE + 0x10;
    const RENDERER_PASS_FN: u32 = FAKE + 0x20;
    const SCENE_PASS_FN: u32 = FAKE + 0x30;
    /// Stack pointers (the two sides lay their frames out differently) compare as this.
    const STACK_MARK: u64 = 0x0bad_5000;

    /// Fixture layout (a fresh machine per seed).
    const F: u32 = DATA + 0x0124_0000;
    const RESULT: u32 = F + 0x100;
    /// Forced results (64-bit words), see `control`.
    const CTRL: u32 = F + 0x200;
    const JOURNAL_COUNT: u32 = F + 0x3f0;
    const JOURNAL: u32 = F + 0x400;
    const THIS: u32 = F + 0x2000;
    const VIEWS: u32 = F + 0x3000;
    const CAMERAS: u32 = F + 0x3400;
    const LOADER: u32 = F + 0x4000;
    const LOADER_VT: u32 = F + 0x4100;
    const RENDERER: u32 = F + 0x4200;
    const RENDERER_VT: u32 = F + 0x4300;
    const SCENE: u32 = F + 0x4400;
    const SCENE_VT: u32 = F + 0x4600;
    const HUD: u32 = F + 0x4800;
    /// The font's `base_scale`.
    const HUD_SIZE: u32 = 0x30;
    const MODEL_STATE: u32 = F + 0x5000;
    const APP: u32 = F + 0xc000;
    const PACKET: u32 = F + 0xd000;
    const GFX_VT: u32 = F + 0xe000;
    const GFX: u32 = F + 0x10000;

    /// The graphics slots and their real implementations (`0x493260`).
    const GFX_SLOTS: [(u32, u32); 12] = [
        (V_SCREEN_WIDTH, 0x0039_5330),
        (V_SCREEN_HEIGHT, 0x0039_5350),
        (V_READY, 0x0039_5f60),
        (V_END_FRAME, 0x0037_7a10),
        (V_SET_ORTHO, 0x0037_6a70),
        (V_SET_VIEWPORT, 0x0039_5370),
        (V_SET_PROJECTION, 0x0037_6c58),
        (V_SET_SCREEN, 0x0037_7458),
        (V_SET_TRANSFORM, 0x0039_5c38),
        (0x158, GET_WORLD_TO_CLIP_MATRIX),
        (V_BEGIN_VIEW, 0x0039_5420),
        (V_SELECT_VIEW, 0x0038_6688),
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn gated(c: &mut Cpu, me: fn(&mut Cpu), generated: fn(&mut Cpu), target: u32) -> bool {
        if c.bus.read32(GATE) != MAGIC {
            fall_back(c, prev_cell(me), generated);
            return false;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        true
    }

    fn journal(c: &mut Cpu, words: &[u32]) {
        let n = c.bus.read32(JOURNAL_COUNT);
        for (k, w) in words.iter().enumerate() {
            c.bus.write32(JOURNAL + 0x40 * n + 4 * k as u32, *w);
        }
        c.bus.write32(JOURNAL_COUNT, n + 1);
    }

    macro_rules! plain_fake {
        ($name:ident, $target:expr, $shard:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                gated(c, $name, ssx3_ee::$shard::$gen, $target);
            }
        };
    }

    plain_fake!(fake_width, 0x0039_5330, s13, f_00395330__generated);
    plain_fake!(fake_height, 0x0039_5350, s13, f_00395350__generated);
    plain_fake!(fake_ready, 0x0039_5f60, s13, f_00395f60__generated);
    plain_fake!(fake_end_frame, 0x0037_7a10, s12, f_00377a10__generated);
    plain_fake!(fake_ortho, 0x0037_6a70, s12, f_00376a70__generated);
    plain_fake!(fake_viewport, 0x0039_5370, s13, f_00395370__generated);
    plain_fake!(fake_projection, 0x0037_6c58, s12, f_00376c58__generated);
    plain_fake!(fake_screen, 0x0037_7458, s12, f_00377458__generated);

    /// The real `LoadMatrix` (its port), uncounted: the typed side loads the camera's matrix by
    /// value (`load_matrix_rows`) without a call, so the old side's loads write the matrix into
    /// RAM where the compare sees it (the camera-matrix calls are dropped by `map`).
    fn fake_transform(c: &mut Cpu) {
        fall_back(
            c,
            prev_cell(fake_transform),
            ssx3_ee::s13::f_00395c38__generated,
        );
    }
    plain_fake!(fake_begin_view, 0x0039_5420, s13, f_00395420__generated);
    plain_fake!(fake_select_view, 0x0038_6688, s12, f_00386688__generated);
    plain_fake!(fake_ui_engine, UI_ENGINE_RENDER, s13, f_00397df8__generated);
    plain_fake!(
        fake_deferred,
        DEFERRED_DELETE_ADVANCE_FRAME,
        s12,
        f_0036a1e8__generated
    );
    plain_fake!(
        fake_prefetch,
        GAME_VIEW_MAN_PREFETCH_VIEWS,
        s05,
        f_0022e8b8__generated
    );
    plain_fake!(
        fake_all_ready,
        GAME_VIEW_MAN_ALL_VIEWS_READY,
        s05,
        f_0022e920__generated
    );
    plain_fake!(
        fake_render_ui,
        GAME_MODULE_RENDER_UI,
        s05,
        f_0022c830__generated
    );
    plain_fake!(
        fake_sprites,
        CROWD_MAN_2D_RENDER_SPRITES,
        s05,
        f_00229ba8__generated
    );
    plain_fake!(
        fake_fade,
        APP_MODULE_RENDER_FADE,
        s06,
        f_00231d60__generated
    );
    plain_fake!(
        fake_process_lists,
        GAME_MODULE_RENDER_PROCESS_LISTS,
        s06,
        f_00230640__generated
    );
    plain_fake!(
        fake_crowd_3d,
        CROWD_MAN_3D_RENDER,
        s11,
        f_00344138__generated
    );
    plain_fake!(
        fake_emitters,
        EMITTER_MAN_RENDER_ALL,
        s11,
        f_00357c50__generated
    );
    plain_fake!(
        fake_menu_active,
        MENU_SYS_IS_ACTIVE,
        s09,
        f_002cc098__generated
    );
    plain_fake!(fake_menu_draw, MENU_SYS_DRAW, s09, f_002cc350__generated);
    plain_fake!(fake_scripts, WSCRIPT_MAN_RENDER, s10, f_0030b4b8__generated);
    plain_fake!(
        fake_movie_pause,
        TOGGLE_MOVIE_PAUSE,
        s07,
        f_002789c0__generated
    );
    plain_fake!(
        fake_audio,
        SSX_AUDIO_SYSTEM_UPDATE,
        s07,
        f_00285bf8__generated
    );
    plain_fake!(
        fake_load_indicator,
        LOAD_INDICATOR_RENDER,
        s04,
        f_001f31e0__generated
    );
    plain_fake!(
        fake_world_triggers,
        WORLD_TRIGGER_MAN_UPDATE,
        s08,
        f_002b5d78__generated
    );

    fn fake_ensure(c: &mut Cpu) {
        let manager = c.g[A0][0] as u32;
        if gated(
            c,
            fake_ensure,
            ssx3_ee::s13::f_003956b0__generated,
            ENSURE_VIEW_MATRICES,
        ) {
            let at = manager.wrapping_add(0x58a0 + 8);
            let v = c.bus.read32(at);
            c.bus.write32(at, v ^ 0x0040_0000);
        }
    }

    /// Journal the gather's arguments and the view box it was lent; leave a token in the world
    /// for the passes.
    fn fake_gather(c: &mut Cpu) {
        let world = c.g[A0][0] as u32;
        let view_box = c.g[A3][0] as u32;
        let lanes = [c.g[A1][0] as u32, c.g[A2][0] as u32, c.g[T0][0] as u32];
        if gated(
            c,
            fake_gather,
            ssx3_ee::s05::f_0022add8__generated,
            NASH_GATHER_VISIBLE,
        ) {
            let mut words = lanes.to_vec();
            words.extend((0..8).map(|k| c.bus.read32(view_box + 4 * k)));
            journal(c, &words);
            let n = c.bus.read32(JOURNAL_COUNT);
            c.bus.write32(world + 0x94, 0x7000 + n);
        }
    }

    /// Journal the world token a pass sees, and for the lens-flare pass (the only one taking a
    /// third argument) the view index; the other passes read only `this` and the world, and
    /// the old body leaves stale values in their `a2`.
    macro_rules! pass_fake {
        ($name:ident, $target:expr, $gen:ident, $takes_view:expr) => {
            fn $name(c: &mut Cpu) {
                let world = c.g[A1][0] as u32;
                let view = if $takes_view { c.g[A2][0] as u32 } else { 0 };
                if gated(c, $name, ssx3_ee::s05::$gen, $target) {
                    let token = c.bus.read32(world + 0x94);
                    journal(c, &[$target, token, view]);
                }
            }
        };
    }

    pass_fake!(
        fake_models,
        GAME_MODULE_RENDER_MODELS,
        f_0022c078__generated,
        false
    );
    pass_fake!(
        fake_fog,
        GAME_MODULE_RENDER_FOG_PARTICLES,
        f_0022c708__generated,
        false
    );
    pass_fake!(
        fake_flares,
        GAME_MODULE_RENDER_LENS_FLARES,
        f_0022c790__generated,
        true
    );
    pass_fake!(
        fake_patches,
        GAME_MODULE_RENDER_BEZIER_PATCHES,
        f_0022c620__generated,
        false
    );

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            macro_rules! hooks {
                ($(($shard:ident, $slot:ident, $fake:ident)),* $(,)?) => {
                    $(hook(addr_of_mut!(ssx3_ee::$shard::$slot), $fake, prev_cell($fake));)*
                };
            }
            hooks!(
                (s13, OVERRIDE_00395330, fake_width),
                (s13, OVERRIDE_00395350, fake_height),
                (s13, OVERRIDE_00395F60, fake_ready),
                (s12, OVERRIDE_00377A10, fake_end_frame),
                (s12, OVERRIDE_00376A70, fake_ortho),
                (s13, OVERRIDE_00395370, fake_viewport),
                (s12, OVERRIDE_00376C58, fake_projection),
                (s12, OVERRIDE_00377458, fake_screen),
                (s13, OVERRIDE_00395C38, fake_transform),
                (s13, OVERRIDE_00395420, fake_begin_view),
                (s12, OVERRIDE_00386688, fake_select_view),
                (s13, OVERRIDE_00397DF8, fake_ui_engine),
                (s12, OVERRIDE_0036A1E8, fake_deferred),
                (s05, OVERRIDE_0022E8B8, fake_prefetch),
                (s05, OVERRIDE_0022E920, fake_all_ready),
                (s05, OVERRIDE_0022C830, fake_render_ui),
                (s05, OVERRIDE_00229BA8, fake_sprites),
                (s06, OVERRIDE_00231D60, fake_fade),
                (s06, OVERRIDE_00230640, fake_process_lists),
                (s11, OVERRIDE_00344138, fake_crowd_3d),
                (s11, OVERRIDE_00357C50, fake_emitters),
                (s09, OVERRIDE_002CC098, fake_menu_active),
                (s09, OVERRIDE_002CC350, fake_menu_draw),
                (s10, OVERRIDE_0030B4B8, fake_scripts),
                (s07, OVERRIDE_002789C0, fake_movie_pause),
                (s07, OVERRIDE_00285BF8, fake_audio),
                (s04, OVERRIDE_001F31E0, fake_load_indicator),
                (s08, OVERRIDE_002B5D78, fake_world_triggers),
                (s13, OVERRIDE_003956B0, fake_ensure),
                (s05, OVERRIDE_0022ADD8, fake_gather),
                (s05, OVERRIDE_0022C078, fake_models),
                (s05, OVERRIDE_0022C708, fake_fog),
                (s05, OVERRIDE_0022C790, fake_flares),
                (s05, OVERRIDE_0022C620, fake_patches),
            );
        });
    }

    /// The forced result of a call, from the fixture's control words.
    fn control(c: &mut Cpu, target: u32) -> Option<u64> {
        let slot = match target {
            0x0039_5f60 => 0,
            GAME_VIEW_MAN_ALL_VIEWS_READY => 1,
            LOADER_STEP_FN => 2,
            APP_MODULE_RENDER_FADE => 3,
            0x0039_5330 => 4,
            0x0039_5350 => 5,
            MENU_SYS_IS_ACTIVE => 6,
            _ => return None,
        };
        Some(c.bus.read64(CTRL + 8 * slot))
    }

    /// The old body's calls of the slot-43 method and of `Mat4_Inverse` themselves (the typed
    /// side calls their owned cores) are not compared; their callees are. Stack pointers (the
    /// frames differ) compare as one mark; some results are forced from the control words.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let target = r[0] as u32;
        if target == GET_WORLD_TO_CLIP_MATRIX || target == MAT4_INVERSE {
            return Map::Drop(0);
        }
        // `gfx->LoadMatrix(&camera->view)`: the typed side passes the matrix by value.
        if target == LOAD_MATRIX
            && (0..3u32).any(|k| r[2] as u32 == CAMERAS + 0x80 * k + CAMERA_TRANSFORM)
        {
            return Map::Drop(0);
        }
        match fakes::kernel_map(c, r) {
            Map::Keep => {}
            m => return m,
        }
        let mut out = *r;
        for lane in &mut out[1..5] {
            if (STACK - 0x2_0000..STACK).contains(&(*lane as u32)) {
                *lane = STACK_MARK;
            }
        }
        match control(c, target) {
            Some(v0) => Map::AsWith(out, v0),
            None if out != *r => Map::As(out),
            None => Map::Keep,
        }
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s05::f_0022b008__generated(c);
        let v0 = c.g[V0][0];
        c.bus.write64(RESULT, v0);
    }

    fn typed(c: &mut Cpu) {
        a_game_module_render(c);
        let v0 = c.g[V0][0];
        c.bus.write64(RESULT, v0);
    }

    fn delta(r: &mut Rng) -> u16 {
        ((r.next_u32() % 5) as i16 * 0x10 - 0x20) as u16
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        install_fakes();
        put32(c, GATE, MAGIC);
        put32(c, JOURNAL_COUNT, 0);

        // Path selection.
        let path = seed % 8;
        let views_ready = (seed / 3) % 3;
        let n = (seed / 8) % 4;
        let mut ctrl = [1u64; 7];
        ctrl[0] = (path != 0) as u64 * 0x55;
        ctrl[1] = (views_ready == 1) as u64;
        ctrl[2] = (path != 1) as u64 * 0x66;
        ctrl[3] = (path == 2) as u64;
        let dimension = |r: &mut Rng, k: u32| match k {
            0 => 640,
            1 => 0xffff_ffff_8000_0001,
            2 => 0x0000_0000_8000_0003,
            _ => r.next_u32() as u64 | (r.next_u32() as u64) << 32,
        };
        ctrl[4] = dimension(&mut r, (seed >> 1) & 3);
        ctrl[5] = dimension(&mut r, (seed >> 3) & 3);
        ctrl[6] = (seed & 1) as u64;
        for (k, v) in ctrl.into_iter().enumerate() {
            c.bus.write64(CTRL + 8 * k as u32, v);
        }

        // gp globals.
        put32(c, GAME_GP.wrapping_sub(GP_GRAPHICS), GFX);
        put32(c, GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE), APP);
        put32(c, APP + ScriptEngine::VID_ENGINE + 4, (path == 3) as u32);
        put32(c, GAME_GP.wrapping_sub(GP_HUD_FACTOR), r.edge_f32());
        put32(c, GAME_GP.wrapping_sub(GP_AUDIO_STEP), r.edge_f32());
        put32(c, GAME_GP + GP_AUDIO, r.next_u32());
        put32(c, GAME_GP + GP_UI_HIDDEN, (seed >> 2) & 1);
        put32(c, GAME_GP + GP_WORLD_TRIGGER_MANAGER, r.next_u32());
        fill(c, &mut r, OVERLAY_PACKET, 5);

        // The graphics manager, its vtable and the GS state packet.
        fill(c, &mut r, GFX, 0x1100 / 4);
        put32(c, GFX + GFX_VTABLE, GFX_VT);
        put32(c, GFX + GFX_PACKET, PACKET);
        put32(c, GFX + GFX_DRAW_BUFFER, r.next_u32() % 4);
        put32(c, GFX + GFX_DISPLAY_BUFFER, r.next_u32() % 4);
        // The matrix stack top of every receiver the slot deltas can give (`LoadMatrix` writes
        // there), so the loaded matrix is compared through RAM.
        for k in 0..5u32 {
            put32(c, GFX + 0x10 * k - 0x20 + 0x13e4, F + 0x1_8000 + 0x100 * k);
        }
        fill(c, &mut r, PACKET, 0x40 / 4);
        fill(c, &mut r, GFX_VT, 0x400 / 4);
        for (off, f) in GFX_SLOTS {
            c.bus.write16(GFX_VT + off, delta(&mut r));
            put32(c, GFX_VT + off + 4, f);
        }
        // The world-to-clip rows of every receiver the slot-43 deltas can give.
        for k in 0..0x18u32 {
            let v = if r.next_u32() % 8 == 0 {
                r.edge_f32()
            } else {
                r.f32(8.0)
            };
            put_vec(
                c,
                GFX + 0x5860 + 0x10 * k,
                [v, r.f32(8.0), r.f32(8.0), r.f32(8.0)],
            );
        }

        // The game module and its objects.
        fill(c, &mut r, THIS, 0x100 / 4);
        put32(c, THIS + GAME_SCENE, SCENE);
        put32(c, THIS + GAME_RENDERER, RENDERER);
        put32(c, THIS + GAME_MODEL_STATE, MODEL_STATE);
        put32(c, THIS + GAME_HUD, HUD);
        put32(c, THIS + GAME_VIEWS, VIEWS);
        put32(c, THIS + GAME_LOADER, LOADER);
        put32(c, THIS + GAME_VIEWS_READY, (views_ready == 0) as u32);
        put32(c, THIS + GAME_AUDIO_TICKS, r.next_u32() % 9);
        put32(c, LOADER, LOADER_VT);
        c.bus.write16(LOADER_VT + LOADER_STEP, delta(&mut r));
        put32(c, LOADER_VT + LOADER_STEP + 4, LOADER_STEP_FN);
        put32(c, RENDERER + RENDERER_VTABLE, RENDERER_VT);
        c.bus.write16(RENDERER_VT + BEGIN_PASS_SLOT, delta(&mut r));
        put32(c, RENDERER_VT + BEGIN_PASS_SLOT + 4, RENDERER_PASS_FN);
        put32(c, SCENE + SCENE_VTABLE, SCENE_VT);
        c.bus.write16(SCENE_VT + BEGIN_PASS_SLOT, delta(&mut r));
        put32(c, SCENE_VT + BEGIN_PASS_SLOT + 4, SCENE_PASS_FN);
        fill(c, &mut r, HUD, 0x60 / 4);
        put32(c, HUD + HUD_SIZE, r.edge_f32());
        put32(c, HUD + HUD_SIZE + 4, r.f32(100.0));
        fill(c, &mut r, MODEL_STATE + MODEL_STATE_VIEW_COUNT, 1);

        // The views and their cameras.
        fill(c, &mut r, VIEWS, 0x100 / 4);
        put32(c, VIEWS + VIEWS_COUNT, n);
        put32(c, VIEWS + VIEWS_CURRENT, r.next_u32() % 3);
        for k in 0..3u32 {
            let camera = CAMERAS + 0x80 * k;
            put32(c, VIEWS + VIEWS_CAMERAS + 4 * k, camera);
            fill(c, &mut r, camera, 0x80 / 4);
            put32(c, camera + CAMERA_FOV, r.edge_f32());
            let near = if seed % 5 == 0 {
                r.edge_f32()
            } else {
                r.f32(2.0)
            };
            put32(c, camera + CAMERA_NEAR, near);
            put32(c, camera + CAMERA_FAR, r.f32(5000.0));
        }

        c.g[A0][0] = if seed % 3 == 1 {
            (r.next_u32() as u64) << 32 | THIS as u64
        } else {
            THIS as u64
        };
        // Half of the seeds over a live typed view manager.
        if r.next_u32() % 2 == 0 {
            adopt_stale::<GameViewMan>(c, VIEWS);
        }
        // Half of the seeds over a live typed movie engine.
        if r.next_u32() % 2 == 0 {
            adopt_stale::<VidEngine>(c, APP + ScriptEngine::VID_ENGINE);
        }
    }

    #[test]
    fn game_module_render_boundary() {
        fakes::boundary_mapped(
            old,
            typed,
            64,
            &setup,
            map,
            &[STACK - 0x2_0000..STACK - 0x1000],
        );
    }

    /// Any of the calls of a frame unwinds, with the UI layer shown and hidden on every path (in
    /// `setup` it is hidden on all that get that far). In half of the seeds slot 34 is a fake too,
    /// not `LoadMatrix`.
    #[test]
    fn game_module_render_unwinds() {
        fakes::boundary_mapped_unwinding(
            old,
            typed,
            1016,
            127,
            &|c, seed| {
                setup(c, seed);
                put32(c, GAME_GP + GP_UI_HIDDEN, seed >> 7 & 1);
                if seed >> 9 & 1 != 0 {
                    put32(c, GFX_VT + V_SET_TRANSFORM + 4, fakes::FAKE);
                }
            },
            map,
            &[STACK - 0x2_0000..STACK - 0x1000],
        );
    }
}
