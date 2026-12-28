//! `font` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-font-1`): the font text/width helpers, the flash-trail state, the sine-table
//! builder, the graphics-manager screen/lighting/matrix helpers, the light instance table and the
//! deferred draw-state bucket/state managers.
//!
//! Guest objects and tables stay in guest RAM at their original layouts, reached through the
//! named offsets below. Calls into code that is still register-level (including the same-unit
//! font helpers) stay `call_full` calls by address with whole 64-bit argument lanes, so the call
//! logs match the generated bodies'.
//!
//! Floats: the scalar FPU operations (`sub.s`, `mul.s`, `cvt.w.s`, `cvt.s.w`) run on [`FpuF32`]
//! in the original order; the VU0 matrix copies, products and translation run on [`VuF32`] in
//! the original `mula`/`madda`/`madd` order, and publish the final VF/ACC leftovers at the points
//! the old bodies wrote them (`vu0_scratch`). `Renderer_BuildSineTable` reads its step constant
//! from the real `gp`-relative global and `PS2GraphicsMan_LoadIdentity` reads the real identity
//! matrix at `0x004ff1a0`.
//!
//! `Font_DrawTextCenteredF` (0x003929f8) and `Font_DrawTextRightF` (0x00392b40): the `sBXStr`
//! temporary is a 4-byte stack cell lent to the typed `cBXString_FormatV`, read back once and passed
//! to the draw call, then lent to `cBXString_dtor` (accepted bridge: one cell, lent call by call).
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers; FPU/GPR
//! and VU0 MAC/status leftovers on void paths; stale argument registers for callees that ignore
//! them (only the lanes the callees read are passed). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::read_font;
use ssx3_game_base::lighting::{read_irradiance, read_player_lights, with_player_lights};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `vsprintf(buf, fmt, ap)` (0x004186c8).
const VSPRINTF: u32 = 0x0041_86c8;
/// `Font_DrawText(font, text, x, y)` (0x00391cb0).
const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;
/// `Font_MeasureText(font, text, out, n, sx, sy)` (0x00391fb0).
const FONT_MEASURE_TEXT: u32 = 0x0039_1fb0;
/// `Font_DrawTextCentered(font, text, x, y)` (0x00392908).
const FONT_DRAW_TEXT_CENTERED: u32 = 0x0039_2908;
/// `Font_DrawTextRight(font, text, x, y)` (0x00392a60).
const FONT_DRAW_TEXT_RIGHT: u32 = 0x0039_2a60;
/// `cBXString_FormatV(self, fmt, ap)` (0x003191c0).
const BXSTRING_FORMAT_V: u32 = 0x0031_91c0;
/// `cBXString_dtor(self, flags)` (0x00318260).
const BXSTRING_DTOR: u32 = 0x0031_8260;
/// `Math_Sin(x)` (0x0031bf60).
const MATH_SIN: u32 = 0x0031_bf60;
/// `operator new(size, tag, flags, d)` (0x00317e30).
const BUILTIN_NEW: u32 = 0x0031_7e30;
/// `operator delete(ptr)` (0x00317e50).
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `EA_MemFree(ptr)` (0x00317e98).
const EA_MEM_FREE: u32 = 0x0031_7e98;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// The `gp`-relative slot holding the shared empty string.
const GP_EMPTY_STRING: u32 = 0xda0;
/// The old `0x40`-byte frame; the `sBXStr` cell is at its base.
const BX_STR_FRAME: u32 = 0x40;
/// `D_00500CA0`: the shared formatted-text buffer `Font_DrawTextF` uses.
const FONT_TEXT_BUFFER: u32 = 0x0050_0ca0;
/// `D_004FF1A0`: the identity matrix copied by `PS2GraphicsMan_LoadIdentity`.
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;
/// `gp - 0x2694`: the sine-table angle step.
const GP_SINE_STEP: u32 = 0x2694;
/// `D_00491FA0`: the allocation tag passed to `operator new`.
const LIGHT_INSTANCE_TAG: u32 = 0x0049_1fa0;
/// The `cGarbageMan` base v-table written at `self + 4` by `GridMeshBase_BaseDtor`.
const GRID_MESH_BASE_VTABLE: u32 = 0x0049_3938;
const GRID_MESH_BASE_VTABLE_OFF: u32 = 0x04;

/// `FXTrail` / `sFontState` layout (`sFontVec3` cursor, count, vecs, quads, flags).
const TRAIL_COUNT: u32 = 0x0c;
const TRAIL_VECS: u32 = 0x10;
const TRAIL_VEC_STRIDE: u32 = 0x0c;
const TRAIL_QUADS: u32 = 0x50;
const TRAIL_QUAD_STRIDE: u32 = 0x10;

/// `sGlyphTable` / `sGlyph` layout.
const GLYPH_CODE: u32 = 0x00;
const GLYPH_WIDTH: u32 = 0x08;
const GLYPH_STRIDE: u32 = 0x0c;

/// `DeferMan` layout (offsets from the manager pointer).
const DEFER_STATE_HEADS: u32 = 0x0006_74a0;
const DEFER_BUCKETS: u32 = 0x0006_78a0;
const DEFER_STATE_POOL_COUNT: u32 = 0x0005_1480;
const DEFER_STATE_POOL_RECORDS: u32 = 0x0005_1484;
const DEFER_STATE_RECORD_SIZE: u32 = 0x18;
const DEFER_NODE_KEY0: u32 = 0x00;
const DEFER_NODE_KEY1: u32 = 0x04;
const DEFER_NODE_KEY2: u32 = 0x08;
const DEFER_NODE_SKIP: u32 = 0x14;
const DEFER_NODE_NEXT: u32 = 0x1c;
const DEFER_STATE_NEXT: u32 = 0x14;

/// `PS2GraphicsMan` layout fields used here.
const GM_SCREEN_INDEX: u32 = 0x59c8;
const GM_SCREEN_TABLE: u32 = 0x59cc;
const GM_FONT_ENTRY_STRIDE: u32 = 0xa4;
const GM_FONT_ENTRY_WIDTH: u32 = 0x88;
const GM_FONT_ENTRY_HEIGHT: u32 = 0x8c;
const GM_LIGHTING: u32 = 0x6bb0;
const GM_MATRIX_TOP: u32 = 0x13e4;
const GM_MATRIX_DEPTH: u32 = 0x13e0;
const GM_MATRIX_CACHE_VALID: u32 = 0x6b90;
const GM_MATRIX_BYTES: u32 = 0x40;
const GM_MATRIX_COL3: u32 = 0x30;

/// `LightMan` layout.
const LIGHT_BASE: u32 = 0x08;
const LIGHT_INDEX: u32 = 0x0c;
const LIGHT_CAPACITY: u32 = 0x10;
const LIGHT_INSTANCES: u32 = 0x04;
const LIGHT_EXTRA_SLOTS: u32 = 0x32;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn rdq(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: [VuF32; 4]) {
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
}

fn read_mat(c: &mut Cpu, at: u32) -> [[VuF32; 4]; 4] {
    [
        rdq(c, at),
        rdq(c, at.wrapping_add(0x10)),
        rdq(c, at.wrapping_add(0x20)),
        rdq(c, at.wrapping_add(0x30)),
    ]
}

fn write_mat(c: &mut Cpu, at: u32, rows: [[VuF32; 4]; 4]) {
    for i in 0..4u32 {
        wrq(c, at.wrapping_add(0x10 * i), rows[i as usize]);
    }
}

fn copy_mat(c: &mut Cpu, dst: u32, src: u32) -> [[VuF32; 4]; 4] {
    let rows = read_mat(c, src);
    write_mat(c, dst, rows);
    rows
}

fn copy_quad(c: &mut Cpu, dst: u32, src: u32) {
    let q = c.bus.read128(src);
    c.bus.write128(dst, q);
}

fn publish_vf(c: &mut Cpu, reg: usize, v: [VuF32; 4]) {
    vu0_scratch::set_vf(
        c,
        reg,
        0b1111,
        Vec4 {
            x: v[0],
            y: v[1],
            z: v[2],
            w: v[3],
        },
    );
}

fn publish_acc(c: &mut Cpu, v: [VuF32; 4]) {
    vu0_scratch::set_acc(
        c,
        0b1111,
        Vec4 {
            x: v[0],
            y: v[1],
            z: v[2],
            w: v[3],
        },
    );
}

/// One VU0 row accumulation: `((r0 * v.x + r1 * v.y) + r2 * v.z) + r3 * v.w`.
fn mat_row(rows: [[VuF32; 4]; 4], v: [VuF32; 4]) -> ([VuF32; 4], [VuF32; 4]) {
    let acc: [VuF32; 4] = std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        VuF32::madd(VuF32::madd(acc, rows[1][l], v[1]), rows[2][l], v[2])
    });
    let product: [VuF32; 4] = std::array::from_fn(|l| VuF32::madd(acc[l], rows[3][l], v[3]));
    (acc, product)
}

fn finish_void(c: &mut Cpu, ra: u64) {
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn finish_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    finish_void(c, ra);
}

fn finish_u32(c: &mut Cpu, ra: u64, v: u32) {
    c.g[V0][0] = sx(v);
    finish_void(c, ra);
}

fn finish_i32(c: &mut Cpu, ra: u64, v: i32) {
    c.g[V0][0] = sx(v as u32);
    finish_void(c, ra);
}

fn finish_f32(c: &mut Cpu, ra: u64, v: FpuF32) {
    c.f[0] = v.0;
    finish_void(c, ra);
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        finish_void(c, ra);
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        finish_u64(c, ra, v);
    }
}

// --- Font_DrawTextF (0x00391c48). --------------------------------------------------------------

/// `void Font_DrawTextF(font, fmt, ap, x, y)` (0x00391c48): format through legacy `vsprintf`
/// into the shared buffer `D_00500CA0`, then draw the resulting string.
pub fn font_draw_text_f(c: &mut Cpu, font: u64, fmt: u64, ap: u64, x: FpuF32, y: FpuF32) -> R<()> {
    c.f[12] = x.0;
    c.f[13] = y.0;
    call_full(
        c,
        VSPRINTF,
        [FONT_TEXT_BUFFER as u64, fmt, ap, 0, 0, 0, 0, 0],
    )?;
    c.f[12] = x.0;
    c.f[13] = y.0;
    call_full(
        c,
        FONT_DRAW_TEXT,
        [font, FONT_TEXT_BUFFER as u64, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Font_DrawTextCenteredF (0x003929f8). -------------------------------------------------------

/// Run `f` with a guest stack frame of `bytes` below `sp` (restored only on success, as the
/// generated epilogue does); `f` gets the frame's base.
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

/// Format `fmt`/`ap` into a temporary `cBXString` (the `sBXStr` cell starts as the shared empty
/// string), draw its text with `draw(font, text, x, y)` and destroy it.
fn draw_formatted(
    c: &mut Cpu,
    draw: u32,
    font: u64,
    fmt: u64,
    ap: u64,
    x: FpuF32,
    y: FpuF32,
) -> R<()> {
    with_stack(c, BX_STR_FRAME, |c, cell| {
        let empty = rd32(c, (c.g[GP][0] as u32).wrapping_add(GP_EMPTY_STRING));
        c.sw(cell, u64::from(empty));
        c.f[12] = x.0;
        c.f[13] = y.0;
        call_full(c, BXSTRING_FORMAT_V, [cell as u64, fmt, ap, 0, 0, 0, 0, 0])?;
        let text = sx(rd32(c, cell));
        c.f[12] = x.0;
        c.f[13] = y.0;
        call_full(c, draw, [font, text, 0, 0, 0, 0, 0, 0])?;
        c.f[12] = x.0;
        c.f[13] = y.0;
        call_full(c, BXSTRING_DTOR, [cell as u64, 2, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

/// `void Font_DrawTextCenteredF(font, fmt, ap, x, y)` (0x003929f8): format and draw a centred
/// string.
pub fn font_draw_text_centered_f(
    c: &mut Cpu,
    font: u64,
    fmt: u64,
    ap: u64,
    x: FpuF32,
    y: FpuF32,
) -> R<()> {
    draw_formatted(c, FONT_DRAW_TEXT_CENTERED, font, fmt, ap, x, y)
}

// --- Font_DrawTextRight (0x00392a60). ----------------------------------------------------------

/// `void Font_DrawTextRight(font, text, x, y)` (0x00392a60): measure the string with the font's
/// X/Y scales, subtract the width from `x`, and draw the string.
pub fn font_draw_text_right(c: &mut Cpu, font: u64, text: u64, x: FpuF32, y: FpuF32) -> R<()> {
    let font_lo = font as u32;
    let [scale_x, scale_y] = read_font(c, font_lo, |f| f.scale.map(FpuF32::from_f32));
    c.f[12] = scale_x.0;
    c.f[13] = scale_y.0;
    call_full(c, FONT_MEASURE_TEXT, [font, text, 0, 0, 0, 0, 0, 0])?;
    let width = FpuF32(c.f[0]);
    let shifted_x = x - width;
    c.f[12] = shifted_x.0;
    c.f[13] = y.0;
    call_full(c, FONT_DRAW_TEXT, [font, text, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Font_DrawTextRightF (0x00392b40). ---------------------------------------------------------

/// `void Font_DrawTextRightF(font, fmt, ap, x, y)` (0x00392b40): format and draw a right-aligned
/// string.
pub fn font_draw_text_right_f(
    c: &mut Cpu,
    font: u64,
    fmt: u64,
    ap: u64,
    x: FpuF32,
    y: FpuF32,
) -> R<()> {
    draw_formatted(c, FONT_DRAW_TEXT_RIGHT, font, fmt, ap, x, y)
}

// --- Font_GetCharWidth (0x00392ba8). -----------------------------------------------------------

/// `float Font_GetCharWidth(sGlyphTable* t, char c)` (0x00392ba8): direct-index glyphs in
/// `first..=last`, otherwise binary search the sorted list and fall back to the missing glyph;
/// a found glyph's signed byte width is returned as a float, else 0.0.
pub fn font_get_char_width(c: &mut Cpu, font_full: u64, ch_full: u64) -> FpuF32 {
    let font = font_full as u32;
    let c_code = (ch_full as u8) as i8 as i32;
    let (first, last, glyph_list, glyph_count, fallback) = read_font(c, font, |f| {
        (
            f.first_code,
            f.last_linear_code,
            f.glyphs,
            f.num_glyphs,
            f.missing_glyph,
        )
    });
    let mut glyph = 0u32;
    if (c_code as i64) >= (first as i64) {
        if (last as i64) < (c_code as i64) {
            let glyphs = glyph_list;
            let mut lo = ((last as u32).wrapping_sub(first as u32)) as i32;
            let mut hi = glyph_count;
            loop {
                let mid = lo.wrapping_add(hi) >> 1;
                let code_at = glyphs.wrapping_add((mid as u32).wrapping_mul(GLYPH_STRIDE));
                let code = c.lhu(code_at.wrapping_add(GLYPH_CODE)) as u32;
                if (c_code as i64) == (code as i64) {
                    glyph = code_at;
                    break;
                }
                if (c_code as i64) < (code as i64) {
                    hi = mid;
                } else {
                    lo = mid.wrapping_add(1);
                }
                if (lo as i64) < (hi as i64) {
                    if event_due(c) {
                        deliver_event_here(c, 0x0039_2c00);
                    }
                    continue;
                }
                glyph = fallback;
                break;
            }
        } else {
            let glyphs = glyph_list;
            let a0 = (c_code as u32).wrapping_mul(GLYPH_STRIDE);
            let first_off = (first as u32).wrapping_mul(GLYPH_STRIDE);
            let v1 = glyphs.wrapping_add(a0);
            glyph = v1.wrapping_sub(first_off);
        }
    }
    if glyph != 0 {
        let width = c.lb(glyph.wrapping_add(GLYPH_WIDTH)) as u32 as i32;
        FpuF32::from_i32(width)
    } else {
        FpuF32::ZERO
    }
}

// --- Font_GetCharWidthW (0x00392c60). ----------------------------------------------------------

/// `float Font_GetCharWidthW(sGlyphTable* t, unsigned short c)` (0x00392c60): the same glyph
/// lookup for an unsigned 16-bit character code.
pub fn font_get_char_width_w(c: &mut Cpu, font_full: u64, ch_full: u64) -> FpuF32 {
    let font = font_full as u32;
    let c_code = (ch_full as u32) & 0xffff;
    let (first, last, glyph_list, glyph_count, fallback) = read_font(c, font, |f| {
        (
            f.first_code,
            f.last_linear_code,
            f.glyphs,
            f.num_glyphs,
            f.missing_glyph,
        )
    });
    let mut glyph = 0u32;
    if (c_code as i64) >= (first as i64) {
        if (last as i64) < (c_code as i64) {
            let glyphs = glyph_list;
            let mut lo = ((last as u32).wrapping_sub(first as u32)) as i32;
            let mut hi = glyph_count;
            loop {
                let mid = lo.wrapping_add(hi) >> 1;
                let code_at = glyphs.wrapping_add((mid as u32).wrapping_mul(GLYPH_STRIDE));
                let code = c.lhu(code_at.wrapping_add(GLYPH_CODE)) as u32;
                if (c_code as i64) == (code as i64) {
                    glyph = code_at;
                    break;
                }
                if (c_code as i64) < (code as i64) {
                    hi = mid;
                } else {
                    lo = mid.wrapping_add(1);
                }
                if (lo as i64) < (hi as i64) {
                    if event_due(c) {
                        deliver_event_here(c, 0x0039_2cb8);
                    }
                    continue;
                }
                glyph = fallback;
                break;
            }
        } else {
            let glyphs = glyph_list;
            let a0 = c_code.wrapping_mul(GLYPH_STRIDE);
            let first_off = (first as u32).wrapping_mul(GLYPH_STRIDE);
            let v1 = glyphs.wrapping_add(a0);
            glyph = v1.wrapping_sub(first_off);
        }
    }
    if glyph != 0 {
        let width = c.lb(glyph.wrapping_add(GLYPH_WIDTH)) as u32 as i32;
        FpuF32::from_i32(width)
    } else {
        FpuF32::ZERO
    }
}

// --- FXTrail_Reset (0x00392d18). ---------------------------------------------------------------

/// `void FXTrail_Reset(FXTrail* trail)` (0x00392d18), `cPlayerLights::Clear`: no ambient, no
/// directional lights, and neither additive flag.
pub fn fx_trail_reset(c: &mut Cpu, trail_full: u64) {
    with_player_lights(c, trail_full as u32, |l| {
        l.num_directional_lights = 0;
        l.extra_ambient_light = [0.0; 3];
        l.player_is_additive = 0;
        l.board_is_additive = 0;
    });
}

// --- FXTrail_AddPoint (0x00392d90). ------------------------------------------------------------

/// `void FXTrail_AddPoint(FXTrail* t, const sFontQuad* quad, const sFontVec3* vec)`
/// (0x00392d90), `cPlayerLights::AddDirectional(colour, direction)`: append the 12-byte colour
/// and 16-byte direction at `count`, then increment the count. A count outside the five slots
/// (the game never reaches one) writes the words past the object, as the old body did.
pub fn fxtrail_add_point(c: &mut Cpu, state_full: u64, quad_full: u64, vec_full: u64) {
    let state = state_full as u32;
    let quad = quad_full as u32;
    let vec = vec_full as u32;
    let lo = Addr(vec).read_u64_unaligned(c);
    let word = c.lw(vec.wrapping_add(8)) as u32;
    let direction = c.bus.read128(quad);
    let count = read_player_lights(c, state, |l| l.num_directional_lights) as u32;
    if count < 5 {
        let colour = [lo as u32, (lo >> 32) as u32, word].map(f32::from_bits);
        let direction = [0, 32, 64, 96].map(|s| f32::from_bits((direction >> s) as u32));
        with_player_lights(c, state, |l| {
            l.directional_light_colours[count as usize] = colour;
            l.directional_light_directions[count as usize] = direction;
            l.num_directional_lights = count as i32 + 1;
        });
        return;
    }
    let vec_slot = state.wrapping_add(count.wrapping_mul(TRAIL_VEC_STRIDE));
    Addr(vec_slot.wrapping_add(TRAIL_VECS)).write_u64_unaligned(c, lo);
    c.sw(vec_slot.wrapping_add(TRAIL_VECS + 8), word as u64);
    let quad_slot = state.wrapping_add(count.wrapping_mul(TRAIL_QUAD_STRIDE));
    c.bus
        .write128(quad_slot.wrapping_add(TRAIL_QUADS), direction);
    c.sw(
        state.wrapping_add(TRAIL_COUNT),
        count.wrapping_add(1) as u64,
    );
}

// --- Renderer_BuildSineTable (0x00392df0). -----------------------------------------------------

/// `void* Renderer_BuildSineTable(float* table)` (0x00392df0): fill 640 floats with
/// `sin(i * step)`, returning the original pointer.
pub fn renderer_build_sine_table(c: &mut Cpu, table_full: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let step = FpuF32(rd32(c, gp.wrapping_sub(GP_SINE_STEP)));
    let table = table_full as u32;
    let mut at = table;
    for i in 0..640i32 {
        let angle = FpuF32::from_i32(i) * step;
        c.f[12] = angle.0;
        call_full(c, MATH_SIN, [0; 8])?;
        let value = c.f[0];
        c.bus.write32(at, value);
        at = at.wrapping_add(4);
        if i + 1 < 640 && event_due(c) {
            deliver_event_here(c, 0x0039_2e18);
        }
    }
    Ok(table_full)
}

// --- GraphicsMan screen offsets and colour/scale init. -----------------------------------------

/// `void GraphicsMan_SetScreenOffset(self, int x, int y)` (0x00393fb8): store the integer
/// arguments as the two screen-offset floats.
pub fn graphics_man_set_screen_offset(c: &mut Cpu, this_full: u64, x: u32, y: u32) {
    let this = this_full as u32;
    let fx = FpuF32::from_i32(x as i32);
    let fy = FpuF32::from_i32(y as i32);
    Addr(this).write_fpu(c, fx);
    Addr(this.wrapping_add(4)).write_fpu(c, fy);
}

/// `int GraphicsMan_GetScreenOffsetX(self)` (0x00393fd8): truncate the float at `+0`.
pub fn graphics_man_get_screen_offset_x(c: &mut Cpu, this_full: u64) -> i32 {
    let this = this_full as u32;
    FpuF32(rd32(c, this)).to_i32()
}

/// `int GraphicsMan_GetScreenOffsetY(self)` (0x00393ff0): truncate the float at `+4`.
pub fn graphics_man_get_screen_offset_y(c: &mut Cpu, this_full: u64) -> i32 {
    let this = this_full as u32;
    FpuF32(rd32(c, this.wrapping_add(4))).to_i32()
}

/// `self GraphicsMan_v58(self)` (0x003942a0): initialise `{1.0f, 1.0f, 0, 1.0f}` and return
/// the original pointer.
pub fn graphics_man_v58(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this, 0x3f80_0000);
    c.sw(this.wrapping_add(4), 0x3f80_0000);
    c.sw(this.wrapping_add(8), 0);
    c.sw(this.wrapping_add(0xc), 0x3f80_0000);
    this_full
}

// --- GridMeshBase destructor and v22 forwarding call. -----------------------------------------

/// `void GridMeshBase_BaseDtor(GridMeshBase* this, int flags)` (0x00394b38): publish the base
/// v-table at `this + 4` and free `this` when bit 0 of `flags` is set.
pub fn grid_mesh_base_base_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(
        this.wrapping_add(GRID_MESH_BASE_VTABLE_OFF),
        GRID_MESH_BASE_VTABLE as u64,
    );
    let flag = flags_full & 1;
    if flag != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, flag, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void GridMeshBase_CallV22(this, a, b, c, d, e)` (0x00394b98): call slot `0x16` of the base
/// v-table at `*(this + 4)` with `this + delta` and the incoming argument lanes.
#[allow(clippy::too_many_arguments)]
pub fn grid_mesh_base_call_v22(
    c: &mut Cpu,
    this_full: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
) -> R<()> {
    let this = this_full as u32;
    let vtable = c.lw(this.wrapping_add(0x04));
    let vt = vtable as u32;
    let delta = c.lh(vt.wrapping_add(0xb0)) as u32;
    let target = c.lw(vt.wrapping_add(0xb4)) as u32;
    let adjusted = sx(this.wrapping_add(delta));
    let _ = t2;
    call_full(c, target, [adjusted, a1, a2, a3, t0, t1, vtable, t3])?;
    Ok(())
}

// --- LightMan instance table. ------------------------------------------------------------------

/// `void LightMan_InitInstances(self, int n)` (0x00394c98): record `n`, the capacity `n + 0x32`,
/// zero the index, and allocate the `(n + 0x32) * 4`-byte instance table.
pub fn light_man_init_instances(c: &mut Cpu, this_full: u64, n_full: u64) -> R<()> {
    let this = this_full as u32;
    let n = n_full as u32;
    let capacity = sx(n.wrapping_add(LIGHT_EXTRA_SLOTS));
    c.sw(this.wrapping_add(LIGHT_INDEX), 0);
    c.sw(this.wrapping_add(LIGHT_CAPACITY), capacity);
    c.sw(this.wrapping_add(LIGHT_BASE), n_full);
    let size = sx((capacity as u32).wrapping_shl(2));
    let ptr = call_full(
        c,
        BUILTIN_NEW,
        [size, LIGHT_INSTANCE_TAG as u64, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(LIGHT_INSTANCES), ptr);
    Ok(())
}

/// `void LightMan_FreeInstances(self)` (0x00394ce8): free the instance table at `+4`, if any.
pub fn light_man_free_instances(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let list = c.lw(this.wrapping_add(LIGHT_INSTANCES));
    if list != 0 {
        call_full(c, EA_MEM_FREE, [list, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void* LightMan_NextId(self)` (0x00394d18): `base + index` and post-increment the index.
pub fn light_man_next_id(c: &mut Cpu, this_full: u64) -> u32 {
    let this = this_full as u32;
    let index = c.lw(this.wrapping_add(LIGHT_INDEX)) as u32;
    let base = c.lw(this.wrapping_add(LIGHT_BASE)) as u32;
    let result = base.wrapping_add(index);
    let next = index.wrapping_add(1);
    c.sw(this.wrapping_add(LIGHT_INDEX), sx(next) as u64);
    result
}

// --- Deferred draw-state managers. -------------------------------------------------------------

/// `DeferStateRecord* DeferMan_InternState(man, state, pass)` (0x00394ed0): find a record in the
/// pass chain whose first four words equal `state` (moving it to the head), else take the next
/// pool record, copy all five words, link it at the head and return it.
pub fn defer_man_intern_state(c: &mut Cpu, man_full: u64, state_full: u64, pass_full: u64) -> u32 {
    let man = man_full as u32;
    let state = state_full as u32;
    let pass = (pass_full & 0xff) as u32;
    let slot_off = pass.wrapping_shl(2);
    let heads = man.wrapping_add(DEFER_STATE_HEADS);
    let mut link = heads.wrapping_add(slot_off);
    if c.lw(link) != 0 {
        loop {
            let rec = c.lw(link) as u32;
            let mut same = true;
            let mut rec_at = rec;
            let mut state_at = state;
            for count in 1..=4u32 {
                let word = c.lw(rec_at) as u32;
                let want = c.lw(state_at) as u32;
                rec_at = rec_at.wrapping_add(4);
                state_at = state_at.wrapping_add(4);
                if word != want {
                    same = false;
                    break;
                }
                if count < 4 && event_due(c) {
                    deliver_event_here(c, 0x0039_4f18);
                }
            }
            if !same {
                let next = c.lw(rec.wrapping_add(DEFER_STATE_NEXT));
                link = rec.wrapping_add(DEFER_STATE_NEXT);
                if next != 0 {
                    if event_due(c) {
                        deliver_event_here(c, 0x0039_4f08);
                    }
                    continue;
                }
                break;
            }
            let head_slot = heads.wrapping_add(slot_off);
            let head = c.lw(head_slot) as u32;
            if rec != head {
                let next = c.lw(rec.wrapping_add(DEFER_STATE_NEXT)) as u32;
                c.sw(link, next as u64);
                let old_head = c.lw(head_slot);
                c.sw(rec.wrapping_add(DEFER_STATE_NEXT), old_head);
                c.sw(head_slot, rec as u64);
            }
            return rec;
        }
    }

    let pool_count_at = man.wrapping_add(DEFER_STATE_POOL_COUNT);
    let count = c.lw(pool_count_at) as u32;
    let rec_off = count.wrapping_mul(DEFER_STATE_RECORD_SIZE);
    let rec = man
        .wrapping_add(DEFER_STATE_POOL_RECORDS)
        .wrapping_add(rec_off);
    c.sw(pool_count_at, sx(count.wrapping_add(1)) as u64);
    let head_slot = heads.wrapping_add(slot_off);
    let words01 = Addr(state).read_u64_unaligned(c);
    let words23 = Addr(state.wrapping_add(8)).read_u64_unaligned(c);
    let word4 = c.lw(state.wrapping_add(0x10));
    Addr(rec).write_u64_unaligned(c, words01);
    Addr(rec.wrapping_add(8)).write_u64_unaligned(c, words23);
    c.sw(rec.wrapping_add(0x10), word4);
    let old_head = c.lw(head_slot);
    c.sw(rec.wrapping_add(DEFER_STATE_NEXT), old_head);
    c.sw(head_slot, rec as u64);
    rec
}

/// `DeferManBucket* DeferMan_FindBucket(man, hash, key1, pass, key2)` (0x00395000): walk the
/// pass bucket chain for a non-skipped node with equal hash/key1/key2, move a hit to the head,
/// and return it; a miss returns 0.
pub fn defer_man_find_bucket(
    c: &mut Cpu,
    man_full: u64,
    hash: u64,
    key1: u64,
    pass_full: u64,
    key2: u64,
) -> u32 {
    let man = man_full as u32;
    let slot_off = ((pass_full & 0xff) as u32).wrapping_shl(2);
    let buckets = man.wrapping_add(DEFER_BUCKETS);
    let head_slot = buckets.wrapping_add(slot_off);
    if c.lw(head_slot) == 0 {
        return 0;
    }
    let mut link = head_slot;
    loop {
        let node = c.lw(link) as u32;
        let skip = c.lw(node.wrapping_add(DEFER_NODE_SKIP));
        let mut hit = false;
        if skip == 0 {
            let k1 = c.lw(node.wrapping_add(DEFER_NODE_KEY1));
            if k1 == key1 {
                let k2 = c.lw(node.wrapping_add(DEFER_NODE_KEY2));
                if k2 == key2 {
                    let h = c.lw(node.wrapping_add(DEFER_NODE_KEY0));
                    if h == hash {
                        hit = true;
                    }
                }
            }
        }
        if !hit {
            let next = c.lw(node.wrapping_add(DEFER_NODE_NEXT));
            link = node.wrapping_add(DEFER_NODE_NEXT);
            if next != 0 {
                if event_due(c) {
                    deliver_event_here(c, 0x0039_5030);
                }
                continue;
            }
            return 0;
        }
        let head = c.lw(head_slot) as u32;
        if node != head {
            let next = c.lw(node.wrapping_add(DEFER_NODE_NEXT));
            c.sw(link, next);
            let old_head = c.lw(head_slot);
            c.sw(node.wrapping_add(DEFER_NODE_NEXT), old_head);
            c.sw(head_slot, node as u64);
        }
        return node;
    }
}

// --- View-state copy and graphics-manager helpers. ---------------------------------------------

/// `PS2GraphicsMan_ViewState* operator=(dst, src)` (0x003950c0): copy the whole saved view state
/// (`0x22c` bytes) and return `dst` whole.
pub fn ps2_graphics_man_copy_view_state(c: &mut Cpu, dst_full: u64, src_full: u64) -> u64 {
    let dst = dst_full as u32;
    let src = src_full as u32;
    for i in 0..12u32 {
        let w = rd32(c, src.wrapping_add(4 * i));
        c.bus.write32(dst.wrapping_add(4 * i), w);
    }
    for off in [0x30u32, 0x40, 0x50] {
        copy_quad(c, dst.wrapping_add(off), src.wrapping_add(off));
    }
    copy_mat(c, dst.wrapping_add(0x60), src.wrapping_add(0x60));
    copy_mat(c, dst.wrapping_add(0xa0), src.wrapping_add(0xa0));
    copy_mat(c, dst.wrapping_add(0xe0), src.wrapping_add(0xe0));
    copy_mat(c, dst.wrapping_add(0x120), src.wrapping_add(0x120));
    copy_quad(c, dst.wrapping_add(0x160), src.wrapping_add(0x160));
    copy_quad(c, dst.wrapping_add(0x170), src.wrapping_add(0x170));
    copy_mat(c, dst.wrapping_add(0x180), src.wrapping_add(0x180));
    let last_rows = copy_mat(c, dst.wrapping_add(0x1c0), src.wrapping_add(0x1c0));
    copy_quad(c, dst.wrapping_add(0x200), src.wrapping_add(0x200));
    copy_quad(c, dst.wrapping_add(0x210), src.wrapping_add(0x210));
    let scissor = Addr(src.wrapping_add(0x220)).read_u64_unaligned(c);
    Addr(dst.wrapping_add(0x220)).write_u64_unaligned(c, scissor);
    let key = c.lw(src.wrapping_add(0x228));
    c.sw(dst.wrapping_add(0x228), key);
    for i in 0..4usize {
        publish_vf(c, 1 + i, last_rows[i]);
    }
    dst_full
}

/// `int PS2GraphicsMan_GetScreenWidth(self)` (0x00395330): the current font entry's width at
/// `+0x88`.
pub fn ps2_graphics_man_get_screen_width(c: &mut Cpu, this_full: u64) -> i32 {
    let this = this_full as u32;
    let index = c.lw(this.wrapping_add(GM_SCREEN_INDEX)) as u32;
    let table = c.lw(this.wrapping_add(GM_SCREEN_TABLE)) as u32;
    let entry = table.wrapping_add(index.wrapping_mul(GM_FONT_ENTRY_STRIDE));
    c.lw(entry.wrapping_add(GM_FONT_ENTRY_WIDTH)) as u32 as i32
}

/// `int PS2GraphicsMan_GetScreenHeight(self)` (0x00395350): the current font entry's height at
/// `+0x8c`.
pub fn ps2_graphics_man_get_screen_height(c: &mut Cpu, this_full: u64) -> i32 {
    let this = this_full as u32;
    let index = c.lw(this.wrapping_add(GM_SCREEN_INDEX)) as u32;
    let table = c.lw(this.wrapping_add(GM_SCREEN_TABLE)) as u32;
    let entry = table.wrapping_add(index.wrapping_mul(GM_FONT_ENTRY_STRIDE));
    c.lw(entry.wrapping_add(GM_FONT_ENTRY_HEIGHT)) as u32 as i32
}

/// `void PS2GraphicsMan_SetLighting(self, src)` (0x003955d0): copy the `0xa0`-byte lighting set
/// (`src` a typed `cIrradiance` when one lives there) to the manager's own copy at
/// `self + 0x6bb0` (guest words: render data).
pub fn ps2_graphics_man_set_lighting(c: &mut Cpu, this_full: u64, src_full: u64) {
    let dst = (this_full as u32).wrapping_add(GM_LIGHTING);
    let set = read_irradiance(c, src_full as u32, |i| i.qwords());
    for (k, q) in set.into_iter().enumerate() {
        c.bus.write128(dst.wrapping_add(16 * k as u32), q);
    }
}

/// `void PS2GraphicsMan_PushMatrix(self)` (0x003956e8): copy the current matrix to the next
/// stack slot and advance the matrix stack pointer and depth.
pub fn ps2_graphics_man_push_matrix(c: &mut Cpu, this_full: u64) {
    let this = this_full as u32;
    let top = c.lw(this.wrapping_add(GM_MATRIX_TOP)) as u32;
    let rows = read_mat(c, top);
    write_mat(c, top.wrapping_add(GM_MATRIX_BYTES), rows);
    for i in 0..4usize {
        publish_vf(c, 1 + i, rows[i]);
    }
    let new_top = (c.lw(this.wrapping_add(GM_MATRIX_TOP)) as u32).wrapping_add(GM_MATRIX_BYTES);
    let new_depth = (c.lw(this.wrapping_add(GM_MATRIX_DEPTH)) as u32).wrapping_add(1);
    c.sw(this.wrapping_add(GM_MATRIX_TOP), sx(new_top) as u64);
    c.sw(this.wrapping_add(GM_MATRIX_DEPTH), sx(new_depth) as u64);
}

/// `void PS2GraphicsMan_LoadMatrix(self, m)` (0x00395c38): copy `m` over the current matrix and
/// invalidate the cached-matrix flag.
pub fn ps2_graphics_man_load_matrix(c: &mut Cpu, this_full: u64, m_full: u64) {
    let rows = read_mat(c, m_full as u32);
    load_matrix_rows(c, this_full as u32, rows);
}

/// `PS2GraphicsMan_LoadMatrix` with the matrix by value: what a typed caller that holds the
/// matrix in Rust (the race camera's view matrix) calls instead of lending it in guest RAM.
pub fn load_matrix_rows(c: &mut Cpu, this: u32, rows: [[VuF32; 4]; 4]) {
    let dst = c.lw(this.wrapping_add(GM_MATRIX_TOP)) as u32;
    write_mat(c, dst, rows);
    for i in 0..4usize {
        publish_vf(c, 1 + i, rows[i]);
    }
    c.sw(this.wrapping_add(GM_MATRIX_CACHE_VALID), 0);
}

/// `void PS2GraphicsMan_MultMatrix(self, m)` (0x00395c70): multiply the current matrix by `m`
/// through the VU0 dot-product sequence, store the four result rows and invalidate the cache.
pub fn ps2_graphics_man_mult_matrix(c: &mut Cpu, this_full: u64, m_full: u64) {
    let this = this_full as u32;
    let dst = c.lw(this.wrapping_add(GM_MATRIX_TOP)) as u32;
    let current = read_mat(c, dst);
    let m = read_mat(c, m_full as u32);
    let mut out = [[VuF32::ZERO; 4]; 4];
    let mut acc = [VuF32::ZERO; 4];
    for i in 0..4usize {
        let (row_acc, row) = mat_row(current, m[i]);
        acc = row_acc;
        out[i] = row;
    }
    write_mat(c, dst, out);
    for i in 0..4usize {
        publish_vf(c, 4 + i, current[i]);
        publish_vf(c, 8 + i, m[i]);
        publish_vf(c, 12 + i, out[i]);
    }
    publish_acc(c, acc);
    c.sw(this.wrapping_add(GM_MATRIX_CACHE_VALID), 0);
}

/// `void PS2GraphicsMan_LoadIdentity(self)` (0x00395cf0): copy the identity matrix at
/// `0x004ff1a0` over the current matrix and invalidate the cache.
pub fn ps2_graphics_man_load_identity(c: &mut Cpu, this_full: u64) {
    let this = this_full as u32;
    let dst = c.lw(this.wrapping_add(GM_MATRIX_TOP)) as u32;
    let rows = read_mat(c, IDENTITY_MATRIX);
    write_mat(c, dst, rows);
    for i in 0..4usize {
        publish_vf(c, 1 + i, rows[i]);
    }
    c.sw(this.wrapping_add(GM_MATRIX_CACHE_VALID), 0);
}

/// `void PS2GraphicsMan_Translate(self, v)` (0x00395d28): replace the current matrix's
/// translation row by the VU0 dot product with `v`, and invalidate the cache.
pub fn ps2_graphics_man_translate(c: &mut Cpu, this_full: u64, v_full: u64) {
    let this = this_full as u32;
    let dst = c.lw(this.wrapping_add(GM_MATRIX_TOP)) as u32;
    let current = read_mat(c, dst);
    let v = rdq(c, v_full as u32);
    let (acc, product) = mat_row(current, v);
    wrq(c, dst.wrapping_add(GM_MATRIX_COL3), product);
    for i in 0..4usize {
        publish_vf(c, 4 + i, current[i]);
    }
    publish_vf(c, 8, v);
    publish_vf(c, 12, product);
    publish_acc(c, acc);
    c.sw(this.wrapping_add(GM_MATRIX_CACHE_VALID), 0);
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_font_draw_text_f(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let font = arg64(c, 0);
    let fmt = arg64(c, 1);
    let ap = arg64(c, 2);
    let x = FpuF32(c.f[12]);
    let y = FpuF32(c.f[13]);
    let r = font_draw_text_f(c, font, fmt, ap, x, y);
    done_void(c, ra, r);
}

fn a_font_draw_text_centered_f(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (font, fmt, ap) = (arg64(c, 0), arg64(c, 1), arg64(c, 2));
    let (x, y) = (FpuF32(c.f[12]), FpuF32(c.f[13]));
    let r = font_draw_text_centered_f(c, font, fmt, ap, x, y);
    done_void(c, ra, r);
}

fn a_font_draw_text_right_f(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (font, fmt, ap) = (arg64(c, 0), arg64(c, 1), arg64(c, 2));
    let (x, y) = (FpuF32(c.f[12]), FpuF32(c.f[13]));
    let r = font_draw_text_right_f(c, font, fmt, ap, x, y);
    done_void(c, ra, r);
}

fn a_font_draw_text_right(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let font = arg64(c, 0);
    let text = arg64(c, 1);
    let x = FpuF32(c.f[12]);
    let y = FpuF32(c.f[13]);
    let r = font_draw_text_right(c, font, text, x, y);
    done_void(c, ra, r);
}

fn a_font_get_char_width(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let font = arg64(c, 0);
    let ch = arg64(c, 1);
    let v = font_get_char_width(c, font, ch);
    finish_f32(c, ra, v);
}

fn a_font_get_char_width_w(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let font = arg64(c, 0);
    let ch = arg64(c, 1);
    let v = font_get_char_width_w(c, font, ch);
    finish_f32(c, ra, v);
}

fn a_fx_trail_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let trail = arg64(c, 0);
    fx_trail_reset(c, trail);
    finish_void(c, ra);
}

fn a_fxtrail_add_point(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let state = arg64(c, 0);
    let quad = arg64(c, 1);
    let vec = arg64(c, 2);
    fxtrail_add_point(c, state, quad, vec);
    finish_void(c, ra);
}

fn a_renderer_build_sine_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let table = arg64(c, 0);
    let r = renderer_build_sine_table(c, table);
    done_u64(c, ra, r);
}

fn a_graphics_man_set_screen_offset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let x = arg(c, 1);
    let y = arg(c, 2);
    graphics_man_set_screen_offset(c, this, x, y);
    finish_void(c, ra);
}

fn a_graphics_man_get_screen_offset_x(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let v = graphics_man_get_screen_offset_x(c, this);
    finish_i32(c, ra, v);
}

fn a_graphics_man_get_screen_offset_y(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let v = graphics_man_get_screen_offset_y(c, this);
    finish_i32(c, ra, v);
}

fn a_graphics_man_v58(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let v = graphics_man_v58(c, this);
    finish_u64(c, ra, v);
}

fn a_grid_mesh_base_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let flags = arg64(c, 1);
    let r = grid_mesh_base_base_dtor(c, this, flags);
    done_void(c, ra, r);
}

fn a_grid_mesh_base_call_v22(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let a3 = arg64(c, 3);
    let t0 = arg64(c, 4);
    let t1 = arg64(c, 5);
    let t2 = arg64(c, 6);
    let t3 = arg64(c, 7);
    let r = grid_mesh_base_call_v22(c, this, a1, a2, a3, t0, t1, t2, t3);
    done_void(c, ra, r);
}

fn a_light_man_init_instances(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let n = arg64(c, 1);
    let r = light_man_init_instances(c, this, n);
    done_void(c, ra, r);
}

fn a_light_man_free_instances(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = light_man_free_instances(c, this);
    done_void(c, ra, r);
}

fn a_light_man_next_id(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let v = light_man_next_id(c, this);
    finish_u32(c, ra, v);
}

fn a_defer_man_intern_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let man = arg64(c, 0);
    let state = arg64(c, 1);
    let pass = arg64(c, 2);
    let v = defer_man_intern_state(c, man, state, pass);
    finish_u32(c, ra, v);
}

fn a_defer_man_find_bucket(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let man = arg64(c, 0);
    let hash = arg64(c, 1);
    let key1 = arg64(c, 2);
    let pass = arg64(c, 3);
    let key2 = arg64(c, 4);
    let v = defer_man_find_bucket(c, man, hash, key1, pass, key2);
    finish_u32(c, ra, v);
}

fn a_ps2_graphics_man_copy_view_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let dst = arg64(c, 0);
    let src = arg64(c, 1);
    let v = ps2_graphics_man_copy_view_state(c, dst, src);
    finish_u64(c, ra, v);
}

fn a_ps2_graphics_man_get_screen_width(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let v = ps2_graphics_man_get_screen_width(c, this);
    finish_i32(c, ra, v);
}

fn a_ps2_graphics_man_get_screen_height(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let v = ps2_graphics_man_get_screen_height(c, this);
    finish_i32(c, ra, v);
}

fn a_ps2_graphics_man_set_lighting(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let src = arg64(c, 1);
    ps2_graphics_man_set_lighting(c, this, src);
    finish_void(c, ra);
}

fn a_ps2_graphics_man_push_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    ps2_graphics_man_push_matrix(c, this);
    finish_void(c, ra);
}

fn a_ps2_graphics_man_load_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let m = arg64(c, 1);
    ps2_graphics_man_load_matrix(c, this, m);
    finish_void(c, ra);
}

fn a_ps2_graphics_man_mult_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let m = arg64(c, 1);
    ps2_graphics_man_mult_matrix(c, this, m);
    finish_void(c, ra);
}

fn a_ps2_graphics_man_load_identity(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    ps2_graphics_man_load_identity(c, this);
    finish_void(c, ra);
}

fn a_ps2_graphics_man_translate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let v = arg64(c, 1);
    ps2_graphics_man_translate(c, this, v);
    finish_void(c, ra);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_1c48, a_font_draw_text_f, "Font_DrawTextF"),
    (
        0x0039_29f8,
        a_font_draw_text_centered_f,
        "Font_DrawTextCenteredF",
    ),
    (0x0039_2a60, a_font_draw_text_right, "Font_DrawTextRight"),
    (0x0039_2b40, a_font_draw_text_right_f, "Font_DrawTextRightF"),
    (0x0039_2ba8, a_font_get_char_width, "Font_GetCharWidth"),
    (0x0039_2c60, a_font_get_char_width_w, "Font_GetCharWidthW"),
    (0x0039_2d18, a_fx_trail_reset, "FXTrail_Reset"),
    (0x0039_2d90, a_fxtrail_add_point, "FXTrail_AddPoint"),
    (
        0x0039_2df0,
        a_renderer_build_sine_table,
        "Renderer_BuildSineTable",
    ),
    (
        0x0039_3fb8,
        a_graphics_man_set_screen_offset,
        "GraphicsMan_SetScreenOffset",
    ),
    (
        0x0039_3fd8,
        a_graphics_man_get_screen_offset_x,
        "GraphicsMan_GetScreenOffsetX",
    ),
    (
        0x0039_3ff0,
        a_graphics_man_get_screen_offset_y,
        "GraphicsMan_GetScreenOffsetY",
    ),
    (0x0039_42a0, a_graphics_man_v58, "GraphicsMan_v58"),
    (
        0x0039_4b38,
        a_grid_mesh_base_base_dtor,
        "GridMeshBase_BaseDtor",
    ),
    (
        0x0039_4b98,
        a_grid_mesh_base_call_v22,
        "GridMeshBase_CallV22",
    ),
    (
        0x0039_4c98,
        a_light_man_init_instances,
        "LightMan_InitInstances",
    ),
    (
        0x0039_4ce8,
        a_light_man_free_instances,
        "LightMan_FreeInstances",
    ),
    (0x0039_4d18, a_light_man_next_id, "LightMan_NextId"),
    (
        0x0039_4ed0,
        a_defer_man_intern_state,
        "DeferMan_InternState",
    ),
    (0x0039_5000, a_defer_man_find_bucket, "DeferMan_FindBucket"),
    (
        0x0039_50c0,
        a_ps2_graphics_man_copy_view_state,
        "PS2GraphicsMan_CopyViewState",
    ),
    (
        0x0039_5330,
        a_ps2_graphics_man_get_screen_width,
        "PS2GraphicsMan_GetScreenWidth",
    ),
    (
        0x0039_5350,
        a_ps2_graphics_man_get_screen_height,
        "PS2GraphicsMan_GetScreenHeight",
    ),
    (
        0x0039_54d0,
        a_ps2_graphics_man_set_lighting,
        "PS2GraphicsMan_SetLighting",
    ),
    (
        0x0039_56e8,
        a_ps2_graphics_man_push_matrix,
        "PS2GraphicsMan_PushMatrix",
    ),
    (
        0x0039_5c38,
        a_ps2_graphics_man_load_matrix,
        "PS2GraphicsMan_LoadMatrix",
    ),
    (
        0x0039_5c70,
        a_ps2_graphics_man_mult_matrix,
        "PS2GraphicsMan_MultMatrix",
    ),
    (
        0x0039_5cf0,
        a_ps2_graphics_man_load_identity,
        "PS2GraphicsMan_LoadIdentity",
    ),
    (
        0x0039_5d28,
        a_ps2_graphics_man_translate,
        "PS2GraphicsMan_Translate",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const GLYPH_COUNT: u32 = 0x00;
    const GLYPH_LIST: u32 = 0x04;
    const GLYPH_FALLBACK: u32 = 0x08;
    const GLYPH_FIRST: u32 = 0x0c;
    const GLYPH_LAST: u32 = 0x10;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::lighting::{Irradiance, PlayerLights};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3750;
    const MAGIC: u32 = 0x5e25_0006;

    const FIX: u32 = DATA + 0x84_0000;
    const RESULT: u32 = FIX;
    const VUOUT: u32 = FIX + 0x200;
    const OBJ: u32 = FIX + 0x1000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..8u32 {
            c.bus.write32(RESULT + 4 * i, 0);
        }
        c.bus.write32(GATE, 0);
        r
    }

    fn prepare_armed(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = prepare(c, seed, salt);
        arm(c);
        r
    }

    #[derive(Clone, Copy)]
    enum Out {
        None,
        V0,
        F0,
    }

    fn finish(c: &mut Cpu, ra: u64, out: Out) {
        match out {
            Out::V0 => {
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            Out::F0 => {
                let v = c.f[0] as u64;
                c.bus.write64(RESULT, v);
            }
            Out::None => {}
        }
        let pc = c.pc;
        c.bus.write64(RESULT + 8, pc as u64);
        if pc == ra as u32 {
            c.bus.write64(RESULT + 0x10, c.g[SP][0]);
            c.bus.write64(RESULT + 0x18, c.g[RA][0]);
        }
    }

    fn store_vu(c: &mut Cpu) {
        for r in 1..32usize {
            let v = c.bus.plat.vf(r);
            for l in 0..4u32 {
                c.bus
                    .write32(VUOUT + 0x10 * r as u32 + 4 * l, v[l as usize]);
            }
        }
        let acc = c.bus.plat.acc();
        for l in 0..4u32 {
            c.bus.write32(VUOUT + 0x200 + 4 * l, acc[l as usize]);
        }
        let ctrl_vif = c.bus.plat.read_ctrl(21);
        let ctrl_q = c.bus.plat.read_ctrl(22);
        c.bus.write32(VUOUT + 0x210, ctrl_vif);
        c.bus.write32(VUOUT + 0x214, ctrl_q);
    }

    fn finish_vu(c: &mut Cpu, ra: u64, out: Out) {
        store_vu(c);
        finish(c, ra, out);
    }

    // --- Gated fakes. ---------------------------------------------------------------------------

    fn fake_vsprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_vsprintf),
                ssx3_ee::s15::f_004186c8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_font_draw_text(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_font_draw_text),
                ssx3_ee::s12::f_00391cb0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_font_measure_text(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_font_measure_text),
                ssx3_ee::s12::f_00391fb0__generated,
            );
        }
        let h = fakes::mix((c.f[12] as u64) | ((c.f[13] as u64) << 32));
        c.f[0] = h as u32;
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_math_sin(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_math_sin),
                ssx3_ee::s10::f_0031bf60__generated,
            );
        }
        c.f[0] = fakes::mix(c.f[12] as u64) as u32;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_builtin_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_builtin_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let h =
            fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(17) ^ (c.g[A2][0] << 32) ^ c.g[A3][0]);
        c.g[V0][0] = h;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_builtin_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ea_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_mem_free),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004186C8),
            fake_vsprintf,
            prev_cell(fake_vsprintf),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00391CB0),
            fake_font_draw_text,
            prev_cell(fake_font_draw_text),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00391FB0),
            fake_font_measure_text,
            prev_cell(fake_font_measure_text),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031BF60),
            fake_math_sin,
            prev_cell(fake_math_sin),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            fake_builtin_new,
            prev_cell(fake_builtin_new),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_builtin_delete,
            prev_cell(fake_builtin_delete),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
            fake_ea_mem_free,
            prev_cell(fake_ea_mem_free),
        );
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident, $out:expr) => {
            fn $old(c: &mut Cpu) {
                let ra = c.g[RA][0];
                ($oldf)(c);
                finish(c, ra, $out);
            }
            fn $new(c: &mut Cpu) {
                let ra = c.g[RA][0];
                $adm(c);
                finish(c, ra, $out);
            }
        };
    }

    macro_rules! pair_vu {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident, $out:expr) => {
            fn $old(c: &mut Cpu) {
                let ra = c.g[RA][0];
                ($oldf)(c);
                finish_vu(c, ra, $out);
            }
            fn $new(c: &mut Cpu) {
                let ra = c.g[RA][0];
                $adm(c);
                finish_vu(c, ra, $out);
            }
        };
    }

    fn fill_mat(c: &mut Cpu, r: &mut Rng, at: u32) {
        for i in 0..16u32 {
            let w = match r.next_u32() % 8 {
                0 => r.edge_f32(),
                1 => 0x3f80_0000,
                2 => r.f32(2.0),
                _ => r.next_u32(),
            };
            c.bus.write32(at + 4 * i, w);
        }
    }

    // --- Font_DrawTextF. ------------------------------------------------------------------------
    // Branches: straight-line body (two calls); both calls reached every seed. Font/format/ap
    // lanes and f12/f13 edge floats vary, including noncanonical high halves. Unwind checks not
    // taken (gated fakes always return).

    pair!(
        old_font_draw_text_f,
        new_font_draw_text_f,
        ssx3_ee::s12::f_00391c48__generated,
        a_font_draw_text_f,
        Out::None
    );

    #[test]
    fn font_draw_text_f_boundary() {
        fakes::boundary(
            old_font_draw_text_f,
            new_font_draw_text_f,
            32,
            &|c, seed| {
                c.pc = 0x0039_1c48;
                let mut r = prepare_armed(c, seed, 0x0039_1c48);
                let font = high_bits(&mut r, seed) | (OBJ + 0x100) as u64;
                let fmt = high_bits(&mut r, seed / 2) | (OBJ + 0x200) as u64;
                let ap = full64(&mut r);
                c.g[A0][0] = font;
                c.g[A1][0] = fmt;
                c.g[A2][0] = ap;
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- Font_DrawTextRight. --------------------------------------------------------------------
    // Branches: straight-line body (measure then shifted draw); both calls reached every seed.
    // Font X/Y scale fields and f12/f13 are edge floats; pointers carry high halves.

    pair!(
        old_font_draw_text_right,
        new_font_draw_text_right,
        ssx3_ee::s13::f_00392a60__generated,
        a_font_draw_text_right,
        Out::None
    );

    #[test]
    fn font_draw_text_right_boundary() {
        fakes::boundary(
            old_font_draw_text_right,
            new_font_draw_text_right,
            32,
            &|c, seed| {
                c.pc = 0x0039_2a60;
                let mut r = prepare_armed(c, seed, 0x0039_2a60);
                let str_at = OBJ + 0x200;
                fill(c, &mut r, OBJ, 0x40 / 4);
                fill(c, &mut r, str_at, 0x40 / 4);
                put32(c, OBJ + 0x38, r.edge_f32());
                put32(c, OBJ + 0x3c, r.edge_f32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | str_at as u64;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- Font_DrawTextCenteredF / Font_DrawTextRightF. ------------------------------------------
    // Branches: straight-line body (format into the stack cell, draw, destroy); all three calls
    // reached every seed. The fake `cBXString_FormatV` writes a hashed text pointer (some with the
    // sign bit set) into the cell it is given, so the draw call's text argument proves the typed
    // side reads the cell back; the shared empty string seeds the cell. Font/format/ap carry high
    // halves; f12/f13 are edge floats and must reach all three calls.

    const EMPTY_STRING: u32 = FIX + 0x800;

    fn fake_bx_format_v(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_bx_format_v),
                ssx3_ee::s10::f_003191c0__generated,
            );
        }
        let cell = c.g[A0][0] as u32;
        let seen = c.bus.read32(cell) as u64;
        let h = fakes::mix(seen ^ c.g[A1][0].rotate_left(9) ^ c.g[A2][0].rotate_left(21));
        c.bus.write32(cell, (h as u32 & !0xf) | 0x10);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_bx_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_bx_dtor),
                ssx3_ee::s10::f_00318260__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_draw_centered(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_centered),
                ssx3_ee::s12::f_00392908__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_draw_right(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_right),
                ssx3_ee::s13::f_00392a60__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm_format(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_003191C0),
            fake_bx_format_v,
            prev_cell(fake_bx_format_v),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318260),
            fake_bx_dtor,
            prev_cell(fake_bx_dtor),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00392908),
            fake_draw_centered,
            prev_cell(fake_draw_centered),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_00392A60),
            fake_draw_right,
            prev_cell(fake_draw_right),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn setup_draw_formatted(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = prepare(c, seed, salt);
        arm_format(c);
        put32(c, GAME_GP + GP_EMPTY_STRING, EMPTY_STRING);
        c.g[A0][0] = high_bits(&mut r, seed) | (OBJ + 0x100) as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | (OBJ + 0x200) as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
    }

    pair!(
        old_font_draw_text_centered_f,
        new_font_draw_text_centered_f,
        ssx3_ee::s13::f_003929f8__generated,
        a_font_draw_text_centered_f,
        Out::None
    );

    #[test]
    fn font_draw_text_centered_f_boundary() {
        fakes::boundary(
            old_font_draw_text_centered_f,
            new_font_draw_text_centered_f,
            32,
            &|c, seed| {
                c.pc = 0x0039_29f8;
                setup_draw_formatted(c, seed, 0x0039_29f8)
            },
        );
    }

    pair!(
        old_font_draw_text_right_f,
        new_font_draw_text_right_f,
        ssx3_ee::s13::f_00392b40__generated,
        a_font_draw_text_right_f,
        Out::None
    );

    #[test]
    fn font_draw_text_right_f_boundary() {
        fakes::boundary(
            old_font_draw_text_right_f,
            new_font_draw_text_right_f,
            32,
            &|c, seed| {
                c.pc = 0x0039_2b40;
                setup_draw_formatted(c, seed, 0x0039_2b40)
            },
        );
    }

    // --- Font_GetCharWidth / Font_GetCharWidthW. ------------------------------------------------
    // Branches: below first (including negative narrow byte), direct index (first..last), binary
    // search hit at several indices, search miss with fallback pointer and with fallback null,
    // both search directions (miss values between/around the codes), signed byte width with high
    // bit set, and the zero-width path. The loop back edge is reached; event delivery is not
    // scheduled (60 Hz boundary).

    const GLYPH_TABLE: u32 = OBJ;
    const GLYPH_LIST_AT: u32 = OBJ + 0x1000;
    const GLYPH_FALLBACK_AT: u32 = OBJ + 0x2000;

    fn setup_glyphs(c: &mut Cpu, r: &mut Rng, seed: u32, wide: bool) -> u64 {
        const CODES: [u16; 12] = [0x20, 0x21, 0x22, 40, 45, 50, 55, 60, 70, 80, 90, 100];
        put32(c, GLYPH_TABLE + GLYPH_COUNT, 12);
        put32(c, GLYPH_TABLE + GLYPH_LIST, GLYPH_LIST_AT);
        put32(c, GLYPH_TABLE + GLYPH_FALLBACK, GLYPH_FALLBACK_AT);
        put32(c, GLYPH_TABLE + GLYPH_FIRST, 0x20);
        put32(c, GLYPH_TABLE + GLYPH_LAST, 0x22);
        for (i, code) in CODES.iter().enumerate() {
            let at = GLYPH_LIST_AT + GLYPH_STRIDE * i as u32;
            c.bus.write16(at, *code);
            c.bus.write8(at + GLYPH_WIDTH, r.next_u32() as u8);
        }
        fill(c, r, GLYPH_FALLBACK_AT, 4);
        let idx = 3 + ((seed / 8) as usize % 9);
        let ch: u32 = match seed % 8 {
            0 => 0,
            1 => {
                if wide {
                    0x11
                } else {
                    0xffff_ff80
                }
            }
            2 => 0x20 + (seed % 3),
            3 => CODES[idx] as u32,
            4 => CODES[idx] as u32 + 1,
            5 => CODES[idx] as u32 - 1,
            6 => {
                put32(c, GLYPH_TABLE + GLYPH_FALLBACK, 0);
                CODES[idx] as u32 + 2
            }
            _ => 0x7f,
        };
        ch as u64
    }

    pair!(
        old_font_get_char_width,
        new_font_get_char_width,
        ssx3_ee::s13::f_00392ba8__generated,
        a_font_get_char_width,
        Out::F0
    );

    #[test]
    fn font_get_char_width_boundary() {
        fakes::boundary_mapped(
            old_font_get_char_width,
            new_font_get_char_width,
            96,
            &|c, seed| {
                c.pc = 0x0039_2ba8;
                let mut r = prepare(c, seed, 0x0039_2ba8);
                let ch = setup_glyphs(c, &mut r, seed, false);
                c.g[A0][0] = high_bits(&mut r, seed) | GLYPH_TABLE as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ch;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_font_get_char_width_w,
        new_font_get_char_width_w,
        ssx3_ee::s13::f_00392c60__generated,
        a_font_get_char_width_w,
        Out::F0
    );

    #[test]
    fn font_get_char_width_w_boundary() {
        fakes::boundary_mapped(
            old_font_get_char_width_w,
            new_font_get_char_width_w,
            96,
            &|c, seed| {
                c.pc = 0x0039_2c60;
                let mut r = prepare(c, seed, 0x0039_2c60);
                let ch = setup_glyphs(c, &mut r, seed, true);
                c.g[A0][0] = high_bits(&mut r, seed) | GLYPH_TABLE as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ch;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FXTrail_Reset / FXTrail_AddPoint. ------------------------------------------------------
    // Reset: straight-line clear of cursor/count/endpoint flags; 4-byte-aligned trail with high
    // pointer halves. AddPoint: count 0..4, 4-aligned vec slot (un-aligned 8-byte ldl/ldr copy),
    // 16-byte-aligned quad slot with varying low address bits, both copy paths every seed.

    pair!(
        old_fx_trail_reset,
        new_fx_trail_reset,
        ssx3_ee::s13::f_00392d18__generated,
        a_fx_trail_reset,
        Out::None
    );

    #[test]
    fn fx_trail_reset_boundary() {
        fakes::boundary_mapped(
            old_fx_trail_reset,
            new_fx_trail_reset,
            48,
            &|c, seed| {
                c.pc = 0x0039_2d18;
                let mut r = prepare(c, seed, 0x0039_2d18);
                let trail = OBJ + 4 * (seed % 2);
                fill(c, &mut r, trail, 0x108 / 4);
                // The player lights are a live typed object on half the seeds.
                if seed / 2 % 2 == 1 {
                    c.object::<PlayerLights>(trail);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | trail as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_fxtrail_add_point,
        new_fxtrail_add_point,
        ssx3_ee::s13::f_00392d90__generated,
        a_fxtrail_add_point,
        Out::None
    );

    #[test]
    fn fxtrail_add_point_boundary() {
        fakes::boundary_mapped(
            old_fxtrail_add_point,
            new_fxtrail_add_point,
            64,
            &|c, seed| {
                c.pc = 0x0039_2d90;
                let mut r = prepare(c, seed, 0x0039_2d90);
                let state = OBJ;
                let vec = OBJ + 0x1000 + 4 * (seed % 2);
                let quad = OBJ + 0x2000 + 16 * (seed % 2);
                fill(c, &mut r, state, 0x100 / 4);
                // Counts 0..4 fill a slot; 5..7 (seeds 6 mod 7, never reached in the game) take
                // the raw path past the object and are never adopted.
                let out_of_range = seed % 7 == 6;
                let count = if out_of_range { 5 + seed % 3 } else { seed % 5 };
                put32(c, state + TRAIL_COUNT, count);
                fill(c, &mut r, OBJ + 0x1000, 0x40 / 4);
                fill(c, &mut r, OBJ + 0x2000, 0x40 / 4);
                if !out_of_range && seed / 5 % 2 == 1 {
                    c.object::<PlayerLights>(state);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | state as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | quad as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | vec as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Renderer_BuildSineTable. ---------------------------------------------------------------
    // Branches: fixed 640-iteration loop with fSin call every iteration; angle argument covers
    // i = 0..639; table pointer returns the whole incoming pointer (including high halves).

    pair!(
        old_renderer_build_sine_table,
        new_renderer_build_sine_table,
        ssx3_ee::s13::f_00392df0__generated,
        a_renderer_build_sine_table,
        Out::V0
    );

    #[test]
    fn renderer_build_sine_table_boundary() {
        fakes::boundary(
            old_renderer_build_sine_table,
            new_renderer_build_sine_table,
            4,
            &|c, seed| {
                c.pc = 0x0039_2df0;
                let mut r = prepare_armed(c, seed, 0x0039_2df0);
                put32(c, GAME_GP.wrapping_sub(GP_SINE_STEP), 0x3c49_0fdb);
                let table = OBJ + 0x1000;
                fill(c, &mut r, table, 640);
                c.g[A0][0] = high_bits(&mut r, seed) | table as u64;
            },
        );
    }

    // --- GraphicsMan screen offsets and v58. ----------------------------------------------------
    // SetScreenOffset: int-to-float via signed 32-bit conversion, including 0, ±1, high-bit,
    // INT_MAX/INT_MIN and random words; high halves on a1/a2 ignored. Getters: edge/NaN/denormal
    // float words truncated toward zero. v58: straight-line four-word store, returns whole self.

    pair!(
        old_graphics_man_set_screen_offset,
        new_graphics_man_set_screen_offset,
        ssx3_ee::s13::f_00393fb8__generated,
        a_graphics_man_set_screen_offset,
        Out::None
    );

    #[test]
    fn graphics_man_set_screen_offset_boundary() {
        fakes::boundary_mapped(
            old_graphics_man_set_screen_offset,
            new_graphics_man_set_screen_offset,
            64,
            &|c, seed| {
                c.pc = 0x0039_3fb8;
                let mut r = prepare(c, seed, 0x0039_3fb8);
                fill(c, &mut r, OBJ, 8);
                let pick = |r: &mut Rng, mode: u32| -> u32 {
                    match mode {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        3 => 0x8000_0000,
                        4 => 0x7fff_ffff,
                        _ => r.next_u32(),
                    }
                };
                let x = pick(&mut r, seed % 6);
                let y = pick(&mut r, (seed / 6) % 6);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | x as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | y as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_graphics_man_get_screen_offset_x,
        new_graphics_man_get_screen_offset_x,
        ssx3_ee::s13::f_00393fd8__generated,
        a_graphics_man_get_screen_offset_x,
        Out::V0
    );

    #[test]
    fn graphics_man_get_screen_offset_x_boundary() {
        fakes::boundary_mapped(
            old_graphics_man_get_screen_offset_x,
            new_graphics_man_get_screen_offset_x,
            96,
            &|c, seed| {
                c.pc = 0x0039_3fd8;
                let mut r = prepare(c, seed, 0x0039_3fd8);
                put32(c, OBJ, r.edge_f32());
                put32(c, OBJ + 4, r.edge_f32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_graphics_man_get_screen_offset_y,
        new_graphics_man_get_screen_offset_y,
        ssx3_ee::s13::f_00393ff0__generated,
        a_graphics_man_get_screen_offset_y,
        Out::V0
    );

    #[test]
    fn graphics_man_get_screen_offset_y_boundary() {
        fakes::boundary_mapped(
            old_graphics_man_get_screen_offset_y,
            new_graphics_man_get_screen_offset_y,
            96,
            &|c, seed| {
                c.pc = 0x0039_3ff0;
                let mut r = prepare(c, seed, 0x0039_3ff0);
                put32(c, OBJ, r.edge_f32());
                put32(c, OBJ + 4, r.edge_f32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_graphics_man_v58,
        new_graphics_man_v58,
        ssx3_ee::s13::f_003942a0__generated,
        a_graphics_man_v58,
        Out::V0
    );

    #[test]
    fn graphics_man_v58_boundary() {
        fakes::boundary_mapped(
            old_graphics_man_v58,
            new_graphics_man_v58,
            32,
            &|c, seed| {
                c.pc = 0x0039_42a0;
                let mut r = prepare(c, seed, 0x0039_42a0);
                fill(c, &mut r, OBJ, 8);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GridMeshBase_BaseDtor / GridMeshBase_CallV22. ------------------------------------------
    // BaseDtor: flags bit 0 clear (no delete call) and set (delete call), high pointer halves,
    // v-table store at +4. CallV22: v-table slot delta zero/positive/negative/extremes, FAKE
    // target, all incoming a1..t3 lanes forwarded (including high halves).

    pair!(
        old_grid_mesh_base_base_dtor,
        new_grid_mesh_base_base_dtor,
        ssx3_ee::s13::f_00394b38__generated,
        a_grid_mesh_base_base_dtor,
        Out::None
    );

    #[test]
    fn grid_mesh_base_base_dtor_boundary() {
        fakes::boundary(
            old_grid_mesh_base_base_dtor,
            new_grid_mesh_base_base_dtor,
            32,
            &|c, seed| {
                c.pc = 0x0039_4b38;
                let mut r = prepare_armed(c, seed, 0x0039_4b38);
                fill(c, &mut r, OBJ, 4);
                let flags = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0xffff_ffff_ffff_fffe,
                    _ => full64(&mut r) | 1,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = flags;
            },
        );
    }

    pair!(
        old_grid_mesh_base_call_v22,
        new_grid_mesh_base_call_v22,
        ssx3_ee::s13::f_00394b98__generated,
        a_grid_mesh_base_call_v22,
        Out::None
    );

    #[test]
    fn grid_mesh_base_call_v22_boundary() {
        fakes::boundary(
            old_grid_mesh_base_call_v22,
            new_grid_mesh_base_call_v22,
            64,
            &|c, seed| {
                c.pc = 0x0039_4b98;
                let mut r = prepare(c, seed, 0x0039_4b98);
                let vtable = OBJ + 0x2000;
                fill(c, &mut r, OBJ, 8);
                fill(c, &mut r, vtable, 0xc0 / 4);
                let delta = match seed % 5 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    _ => i16::MIN,
                };
                c.bus.write16(vtable + 0xb0, delta as u16);
                put32(c, vtable + 0xb4, fakes::FAKE);
                put32(c, OBJ + 4, vtable);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
                c.g[T1][0] = full64(&mut r);
                c.g[T2][0] = full64(&mut r);
                c.g[T3][0] = full64(&mut r);
            },
        );
    }

    // --- LightMan_InitInstances / LightMan_FreeInstances / LightMan_NextId. ---------------------
    // InitInstances: n 0, 1, 0x32, 0xfffffffe (wrap), random and noncanonical high halves; new
    // call's size/tag/flags lanes and low-word store of its answer. FreeInstances: null and
    // non-null table pointers (including high-bit words and whole high halves). NextId: base +
    // index low-word add with post-increment, high pointer halves ignored for addressing.

    pair!(
        old_light_man_init_instances,
        new_light_man_init_instances,
        ssx3_ee::s13::f_00394c98__generated,
        a_light_man_init_instances,
        Out::None
    );

    #[test]
    fn light_man_init_instances_boundary() {
        fakes::boundary(
            old_light_man_init_instances,
            new_light_man_init_instances,
            48,
            &|c, seed| {
                c.pc = 0x0039_4c98;
                let mut r = prepare_armed(c, seed, 0x0039_4c98);
                fill(c, &mut r, OBJ, 0x20 / 4);
                let n = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x32,
                    3 => 0xffff_fffe,
                    4 => r.next_u32() as u64,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | n;
            },
        );
    }

    pair!(
        old_light_man_free_instances,
        new_light_man_free_instances,
        ssx3_ee::s13::f_00394ce8__generated,
        a_light_man_free_instances,
        Out::None
    );

    #[test]
    fn light_man_free_instances_boundary() {
        fakes::boundary(
            old_light_man_free_instances,
            new_light_man_free_instances,
            48,
            &|c, seed| {
                c.pc = 0x0039_4ce8;
                let mut r = prepare_armed(c, seed, 0x0039_4ce8);
                fill(c, &mut r, OBJ, 8);
                let list = if seed % 3 == 0 {
                    0u32
                } else {
                    match seed % 5 {
                        0 => 0x8000_0000,
                        1 => 0xffff_ffff,
                        2 => OBJ + 0x2000,
                        _ => r.next_u32(),
                    }
                };
                put32(c, OBJ + 4, list);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
        );
    }

    pair!(
        old_light_man_next_id,
        new_light_man_next_id,
        ssx3_ee::s13::f_00394d18__generated,
        a_light_man_next_id,
        Out::V0
    );

    #[test]
    fn light_man_next_id_boundary() {
        fakes::boundary_mapped(
            old_light_man_next_id,
            new_light_man_next_id,
            64,
            &|c, seed| {
                c.pc = 0x0039_4d18;
                let mut r = prepare(c, seed, 0x0039_4d18);
                fill(c, &mut r, OBJ, 8);
                put32(c, OBJ + 8, r.next_u32());
                put32(c, OBJ + 0xc, r.next_u32() % 100);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DeferMan_InternState. ------------------------------------------------------------------
    // Branches: empty head (insert), chain walk miss to insert, hit at head (no relink), hit
    // later (unlink and move to head), first 4-word compare mismatch at every prefix length,
    // fifth word differing on a hit, unaligned state pointer, pool count 0..4 and high pointer/
    // pass halves. Loop back edges are reached; event delivery is not scheduled.

    const MAN: u32 = FIX - 0x4f_480;
    const POOL_COUNT: u32 = FIX + 0x2000;
    const POOL_RECORDS: u32 = FIX + 0x2004;
    const STATE_HEADS: u32 = FIX + 0x18_020;
    const BUCKETS: u32 = FIX + 0x18_420;
    const STATE: u32 = FIX + 0x800;
    const STATE_NODES: u32 = FIX + 0x1000;
    const BUCKET_NODES: u32 = FIX + 0x20_000;

    pair!(
        old_defer_man_intern_state,
        new_defer_man_intern_state,
        ssx3_ee::s13::f_00394ed0__generated,
        a_defer_man_intern_state,
        Out::V0
    );

    #[test]
    fn defer_man_intern_state_boundary() {
        fakes::boundary_mapped(
            old_defer_man_intern_state,
            new_defer_man_intern_state,
            96,
            &|c, seed| {
                c.pc = 0x0039_4ed0;
                let mut r = prepare(c, seed, 0x0039_4ed0);
                // Pass 0 on the first seed (an empty chain), random ones after.
                let pass = if seed == 0 { 0 } else { r.next_u32() };
                let slot = STATE_HEADS + (pass & 0xff) * 4;
                let state = STATE + 4 * (seed % 2);
                for i in 0..5u32 {
                    put32(c, state + 4 * i, r.next_u32());
                }
                put32(c, POOL_COUNT, seed % 5);
                fill(c, &mut r, POOL_RECORDS, 0x100 / 4);
                let n = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    _ => 8,
                };
                let hit = if n == 0 || seed % 7 == 0 {
                    None
                } else if seed % 2 == 0 {
                    Some(0)
                } else {
                    Some(n - 1)
                };
                let rec = |i: u32| STATE_NODES + i * 0x20;
                put32(c, slot, if n == 0 { 0 } else { rec(0) });
                for i in 0..n {
                    let at = rec(i);
                    fill(c, &mut r, at, 0x20 / 4);
                    if hit == Some(i) {
                        for w in 0..4u32 {
                            let v = c.bus.read32(state + 4 * w);
                            put32(c, at + 4 * w, v);
                        }
                        let fifth = c.bus.read32(state + 0x10) ^ 0xffff_ffff;
                        put32(c, at + 0x10, fifth);
                    } else if hit.is_none() || hit != Some(i) {
                        let words = r.next_u32() % 4;
                        for w in 0..words {
                            let v = c.bus.read32(state + 4 * w);
                            put32(c, at + 4 * w, v);
                        }
                    }
                    put32(
                        c,
                        at + DEFER_STATE_NEXT,
                        if i + 1 < n { rec(i + 1) } else { 0 },
                    );
                }
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | state as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | pass as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DeferMan_FindBucket. -------------------------------------------------------------------
    // Branches: empty head (0), chain miss (0), hit at head (no relink), hit later (unlink/move),
    // skip/non-skip nodes, mismatch on hash/key1/key2, key2 mismatch after key1 match, hash
    // mismatch after both keys match, noncanonical high halves in the searched keys, pass high
    // bits masked to 0xff and high pointer halves.

    pair!(
        old_defer_man_find_bucket,
        new_defer_man_find_bucket,
        ssx3_ee::s13::f_00395000__generated,
        a_defer_man_find_bucket,
        Out::V0
    );

    #[test]
    fn defer_man_find_bucket_boundary() {
        fakes::boundary_mapped(
            old_defer_man_find_bucket,
            new_defer_man_find_bucket,
            96,
            &|c, seed| {
                c.pc = 0x0039_5000;
                let mut r = prepare(c, seed, 0x0039_5000);
                // Pass 0 on seed 8 (a hit at the head), random ones on the others.
                let pass = if seed == 8 { 0 } else { r.next_u32() };
                let slot = BUCKETS + (pass & 0xff) * 4;
                let words = [r.next_u32(), r.next_u32(), r.next_u32()];
                let canonical = seed % 5 != 0;
                let lane = |r: &mut Rng, word: u32, canonical: bool| -> u64 {
                    if canonical {
                        sx(word) as u64
                    } else {
                        full64(r)
                    }
                };
                let hash = lane(&mut r, words[0], canonical);
                let key1 = lane(&mut r, words[1], canonical);
                let key2 = lane(&mut r, words[2], canonical);
                let n = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    _ => 8,
                };
                let hit = if n == 0 || seed % 7 == 0 {
                    None
                } else if seed % 2 == 0 {
                    Some(0)
                } else {
                    Some(n - 1)
                };
                let node = |i: u32| BUCKET_NODES + i * 0x40;
                put32(c, slot, if n == 0 { 0 } else { node(0) });
                for i in 0..n {
                    let at = node(i);
                    fill(c, &mut r, at, 0x20 / 4);
                    let (h, k1, k2, skip) = if hit == Some(i) {
                        (words[0], words[1], words[2], 0)
                    } else {
                        let mut h = words[0];
                        let mut k1 = words[1];
                        let mut k2 = words[2];
                        let mut skip = 0;
                        match (seed / 4 + i) % 5 {
                            0 => h ^= 1 << (r.next_u32() % 32),
                            1 => k1 = r.next_u32(),
                            2 => k2 = r.next_u32(),
                            3 => skip = r.next_u32() | 1,
                            _ => {
                                h = r.next_u32();
                                k1 = r.next_u32();
                                k2 = r.next_u32();
                            }
                        }
                        (h, k1, k2, skip)
                    };
                    put32(c, at + DEFER_NODE_KEY0, h);
                    put32(c, at + DEFER_NODE_KEY1, k1);
                    put32(c, at + DEFER_NODE_KEY2, k2);
                    put32(c, at + DEFER_NODE_SKIP, skip);
                    put32(
                        c,
                        at + DEFER_NODE_NEXT,
                        if i + 1 < n { node(i + 1) } else { 0 },
                    );
                }
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = hash;
                c.g[A2][0] = key1;
                c.g[A3][0] = high_bits(&mut r, seed / 2) | pass as u64;
                c.g[T0][0] = key2;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_CopyViewState. ----------------------------------------------------------
    // Straight-line block copy of every field (scalar words, qwords, six 4x4 matrices, scissor
    // pair, key word). Whole dst pointer returned (high halves), VF1..VF4 left from the last
    // matrix copy (0x1c0).

    pair_vu!(
        old_ps2_graphics_man_copy_view_state,
        new_ps2_graphics_man_copy_view_state,
        ssx3_ee::s13::f_003950c0__generated,
        a_ps2_graphics_man_copy_view_state,
        Out::V0
    );

    #[test]
    fn ps2_graphics_man_copy_view_state_boundary() {
        fakes::boundary_mapped(
            old_ps2_graphics_man_copy_view_state,
            new_ps2_graphics_man_copy_view_state,
            32,
            &|c, seed| {
                c.pc = 0x0039_50c0;
                let mut r = prepare(c, seed, 0x0039_50c0);
                let dst = FIX + 0x1_0000;
                let src = FIX + 0x1_4000;
                fill(c, &mut r, dst, 0x240 / 4);
                fill(c, &mut r, src, 0x240 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | dst as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_GetScreenWidth / GetScreenHeight. --------------------------------------
    // Straight-line table lookup: index 0..3 into a `0xa4`-stride table, both fields, high pointer
    // halves and arbitrary result words (sign-extended by the return).

    pair!(
        old_ps2_graphics_man_get_screen_width,
        new_ps2_graphics_man_get_screen_width,
        ssx3_ee::s13::f_00395330__generated,
        a_ps2_graphics_man_get_screen_width,
        Out::V0
    );

    #[test]
    fn ps2_graphics_man_get_screen_width_boundary() {
        fakes::boundary_mapped(
            old_ps2_graphics_man_get_screen_width,
            new_ps2_graphics_man_get_screen_width,
            64,
            &|c, seed| {
                c.pc = 0x0039_5330;
                let mut r = prepare(c, seed, 0x0039_5330);
                let table = OBJ + 0x4000;
                fill(c, &mut r, OBJ, 0x5a00 / 4);
                fill(c, &mut r, table, 0x300 / 4);
                let idx = seed % 4;
                put32(c, OBJ + GM_SCREEN_INDEX, idx);
                put32(c, OBJ + GM_SCREEN_TABLE, table);
                let entry = table + idx * GM_FONT_ENTRY_STRIDE;
                put32(c, entry + GM_FONT_ENTRY_WIDTH, r.next_u32());
                put32(c, entry + GM_FONT_ENTRY_HEIGHT, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_graphics_man_get_screen_height,
        new_ps2_graphics_man_get_screen_height,
        ssx3_ee::s13::f_00395350__generated,
        a_ps2_graphics_man_get_screen_height,
        Out::V0
    );

    #[test]
    fn ps2_graphics_man_get_screen_height_boundary() {
        fakes::boundary_mapped(
            old_ps2_graphics_man_get_screen_height,
            new_ps2_graphics_man_get_screen_height,
            64,
            &|c, seed| {
                c.pc = 0x0039_5350;
                let mut r = prepare(c, seed, 0x0039_5350);
                let table = OBJ + 0x4000;
                fill(c, &mut r, OBJ, 0x5a00 / 4);
                fill(c, &mut r, table, 0x300 / 4);
                let idx = seed % 4;
                put32(c, OBJ + GM_SCREEN_INDEX, idx);
                put32(c, OBJ + GM_SCREEN_TABLE, table);
                let entry = table + idx * GM_FONT_ENTRY_STRIDE;
                put32(c, entry + GM_FONT_ENTRY_WIDTH, r.next_u32());
                put32(c, entry + GM_FONT_ENTRY_HEIGHT, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_SetLighting. ------------------------------------------------------------
    // Straight-line five-iteration quadword-pair copy of 0xa0 bytes; source/destination random,
    // surroundings prefilled so over-copy shows; high pointer halves ignored for addressing.
    // Loop back edge reached; event delivery not scheduled.

    pair!(
        old_ps2_graphics_man_set_lighting,
        new_ps2_graphics_man_set_lighting,
        ssx3_ee::s13::f_003954d0__generated,
        a_ps2_graphics_man_set_lighting,
        Out::None
    );

    #[test]
    fn ps2_graphics_man_set_lighting_boundary() {
        fakes::boundary_mapped(
            old_ps2_graphics_man_set_lighting,
            new_ps2_graphics_man_set_lighting,
            32,
            &|c, seed| {
                c.pc = 0x0039_54d0;
                let mut r = prepare(c, seed, 0x0039_54d0);
                let src = OBJ + 0x8000;
                fill(c, &mut r, OBJ, 0x6c60 / 4);
                fill(c, &mut r, src, 0xa0 / 4);
                // The source is a live typed irradiance set on half the seeds.
                if seed / 2 % 2 == 1 {
                    c.object::<Irradiance>(src);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan matrix stack helpers. ---------------------------------------------------
    // PushMatrix: copy top matrix to top+0x40, advance top/depth, VF1..VF4 final from source.
    // LoadMatrix: copy m over current matrix, invalidate flag, VF1..VF4 from m.
    // MultMatrix: four VU0 row products (edge/random floats), VF4..VF15 and ACC leftovers.
    // LoadIdentity: copy the `.data` identity matrix at 0x004ff1a0, VF1..VF4 leftovers.
    // Translate: compute one VU0 translation row, store only the third row, VF4..VF8/VF12/ACC.

    pair_vu!(
        old_ps2_graphics_man_push_matrix,
        new_ps2_graphics_man_push_matrix,
        ssx3_ee::s13::f_003956e8__generated,
        a_ps2_graphics_man_push_matrix,
        Out::None
    );

    #[test]
    fn ps2_graphics_man_push_matrix_boundary() {
        fakes::boundary_mapped(
            old_ps2_graphics_man_push_matrix,
            new_ps2_graphics_man_push_matrix,
            48,
            &|c, seed| {
                c.pc = 0x0039_56e8;
                let mut r = prepare(c, seed, 0x0039_56e8);
                let top = OBJ + 0x4000;
                fill(c, &mut r, OBJ, 0x1400 / 4);
                fill(c, &mut r, top, 0x80 / 4);
                put32(c, OBJ + GM_MATRIX_TOP, top);
                put32(c, OBJ + GM_MATRIX_DEPTH, r.next_u32() % 16);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_vu!(
        old_ps2_graphics_man_load_matrix,
        new_ps2_graphics_man_load_matrix,
        ssx3_ee::s13::f_00395c38__generated,
        a_ps2_graphics_man_load_matrix,
        Out::None
    );

    #[test]
    fn ps2_graphics_man_load_matrix_boundary() {
        fakes::boundary_mapped(
            old_ps2_graphics_man_load_matrix,
            new_ps2_graphics_man_load_matrix,
            48,
            &|c, seed| {
                c.pc = 0x0039_5c38;
                let mut r = prepare(c, seed, 0x0039_5c38);
                let dst = OBJ + 0x4000;
                let m = OBJ + 0x5000;
                fill(c, &mut r, OBJ, 0x6ba0 / 4);
                fill(c, &mut r, dst, 0x40 / 4);
                fill_mat(c, &mut r, m);
                put32(c, OBJ + GM_MATRIX_TOP, dst);
                put32(c, OBJ + GM_MATRIX_CACHE_VALID, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | m as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_vu!(
        old_ps2_graphics_man_mult_matrix,
        new_ps2_graphics_man_mult_matrix,
        ssx3_ee::s13::f_00395c70__generated,
        a_ps2_graphics_man_mult_matrix,
        Out::None
    );

    #[test]
    fn ps2_graphics_man_mult_matrix_boundary() {
        fakes::boundary_mapped(
            old_ps2_graphics_man_mult_matrix,
            new_ps2_graphics_man_mult_matrix,
            64,
            &|c, seed| {
                c.pc = 0x0039_5c70;
                let mut r = prepare(c, seed, 0x0039_5c70);
                let dst = OBJ + 0x4000;
                let m = OBJ + 0x5000;
                fill(c, &mut r, OBJ, 0x6ba0 / 4);
                fill_mat(c, &mut r, dst);
                fill_mat(c, &mut r, m);
                put32(c, OBJ + GM_MATRIX_TOP, dst);
                put32(c, OBJ + GM_MATRIX_CACHE_VALID, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | m as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_vu!(
        old_ps2_graphics_man_load_identity,
        new_ps2_graphics_man_load_identity,
        ssx3_ee::s13::f_00395cf0__generated,
        a_ps2_graphics_man_load_identity,
        Out::None
    );

    #[test]
    fn ps2_graphics_man_load_identity_boundary() {
        fakes::boundary_mapped(
            old_ps2_graphics_man_load_identity,
            new_ps2_graphics_man_load_identity,
            48,
            &|c, seed| {
                c.pc = 0x0039_5cf0;
                let mut r = prepare(c, seed, 0x0039_5cf0);
                let dst = OBJ + 0x4000;
                fill(c, &mut r, OBJ, 0x6ba0 / 4);
                fill(c, &mut r, dst, 0x40 / 4);
                put_vec(c, IDENTITY_MATRIX, [0x3f80_0000, 0, 0, 0]);
                put_vec(c, IDENTITY_MATRIX + 0x10, [0, 0x3f80_0000, 0, 0]);
                put_vec(c, IDENTITY_MATRIX + 0x20, [0, 0, 0x3f80_0000, 0]);
                put_vec(c, IDENTITY_MATRIX + 0x30, [0, 0, 0, 0x3f80_0000]);
                put32(c, OBJ + GM_MATRIX_TOP, dst);
                put32(c, OBJ + GM_MATRIX_CACHE_VALID, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_vu!(
        old_ps2_graphics_man_translate,
        new_ps2_graphics_man_translate,
        ssx3_ee::s13::f_00395d28__generated,
        a_ps2_graphics_man_translate,
        Out::None
    );

    #[test]
    fn ps2_graphics_man_translate_boundary() {
        fakes::boundary_mapped(
            old_ps2_graphics_man_translate,
            new_ps2_graphics_man_translate,
            64,
            &|c, seed| {
                c.pc = 0x0039_5d28;
                let mut r = prepare(c, seed, 0x0039_5d28);
                let dst = OBJ + 0x4000;
                let v = OBJ + 0x5000;
                fill(c, &mut r, OBJ, 0x6ba0 / 4);
                fill_mat(c, &mut r, dst);
                fill_mat(c, &mut r, v);
                put32(c, OBJ + GM_MATRIX_TOP, dst);
                put32(c, OBJ + GM_MATRIX_CACHE_VALID, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | v as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
