//! `font_2` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-font-2`): the graphics-manager rotation axis, grid-mesh scale, the seven
//! Vfx/visual-effect destructors, rail-tube point copy, `TexMan_InvalidateBound`, the two
//! `PS2GraphicsMan` acquire/idle wrappers, `Font_DrawTextW`, `Font_FindLineBreak` and the four
//! font varargs forwarders.
//!
//! The graphics manager, glyph tables, texture manager, render-state stack and the
//! caller's stack layout stay in guest RAM where register-level code still reads them, through
//! the named field offsets below. Calls into code that is still register-level go by address
//! through [`call_full`]/[`gcall`] (or the font draw vtable slot), preserving whole 64-bit
//! argument lanes where the old bodies forwarded them; the varargs wrappers spill their argument
//! save area into lent guest memory (`scratch::lend`) and pass the callee a pointer into it.
//!
//! Floats: the FPU arithmetic (`mul_s`, `add_s`, `sub_s`, `div_s`, `abs_s` and the total-order
//! compares) goes through [`FpuF32`] in the old operation order; the VU0 macro code of
//! `PS2GraphicsMan_RotateAxis` goes through [`VuF32`] lane by lane in the old `vmula`/`vmadda`/
//! `vmaddw` order, and publishes the old VF4..VF15/ACC leftovers through `ps2f::vu0_scratch`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, VU0 MAC
//! flags and FPU leftover registers, stale argument registers for callees that ignore them, and
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz fixtures never
//! make an event due; the old event checks stay at the same back edges). Kernel services: none.

use crate::abi::{arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `Math_SinCos(float angle /*f12*/, float* sin, float* cos)`.
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `operator delete(void*)` (the deleting destructors' free).
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `PS2GraphicsMan_AcquireFrameBuffer(PS2GraphicsMan*)`.
const PS2_GM_ACQUIRE_FRAME_BUFFER: u32 = 0x0038_26e0;
/// `PS2GraphicsMan_IsRenderIdle(PS2GraphicsMan*)`.
const PS2_GM_IS_RENDER_IDLE: u32 = 0x0038_2730;
/// `Font_DrawTextF(cFont* font, const char* fmt, void* ap, float x /*f12*/, float y /*f13*/)`.
const FONT_DRAW_TEXT_F: u32 = 0x0039_1c48;

// --- Guest data and object field offsets. ------------------------------------------------------

/// The `D_00488680` vtable installed by the seven visual-effect destructors.
const VFX_VTABLE: u32 = 0x0048_8680;

/// `ps2_graphics_man` current matrix (`+0x13e4`), matrices-valid flag (`+0x6b90`).
const GM_CUR_MATRIX: u32 = 0x13e4;
const GM_MATRICES_VALID: u32 = 0x6b90;

/// Graphics manager `gp + 0x2a90`; render-state top (`+0xe84`), vtable (`+0x10d8`), glyph slot
/// (`+0x288`, delta at +0, function at +4).
const AVALANCHE_GRMAN_GP: u32 = 0x2a90;
const GM_STATE_TOP: u32 = 0xe84;
const GM_VTABLE: u32 = 0x10d8;
const GM_VT_DRAW_GLYPHS_W: u32 = 0x288;

/// RenderState: flags word (`+8`, bits 5..9 are the layer) and texture slot (`+0x10`).
const STATE_FLAGS: u32 = 8;
const STATE_TEX: u32 = 0x10;

/// cFont colour (+0x40) and shadow colour (+0x50) offsets, handed to the glyph drawer as pointers;
/// the glyph entry size.
const FONT_COLOUR: u32 = 0x40;
const FONT_SHADOW_COLOUR: u32 = 0x50;
const GLYPH_STRIDE: u32 = 0xc;

/// Texture manager bound slots (+0x1f4c and +0x1f50) and bound palette (+0x1f54).
const TEXMAN_BOUND_SLOTS: u32 = 0x1f4c;
const TEXMAN_BOUND_PALETTE: u32 = 0x1f54;

/// Event back-edge heads.
const TEXMAN_INVALIDATE_LOOP_HEAD: u32 = 0x0039_6138;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wr_f32(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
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

#[inline]
fn sx32(v: u32) -> i64 {
    v as i32 as i64
}

fn rd_vec4(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wr_vec4(c: &mut Cpu, a: u32, v: [VuF32; 4]) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn as_vec4(v: [VuF32; 4]) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

// --- PS2GraphicsMan_RotateAxis (0x395d60). ------------------------------------------------------

/// `void PS2GraphicsMan_RotateAxis(PS2GraphicsMan* self, const float* axis, float angle /*f12*/)`
/// (0x395d60): build the axis-angle rotation matrix through `Math_SinCos` and transform the
/// manager's `+0x13e4` current matrix in place, then clear `+0x6b90`.
pub fn ps2_graphics_man_rotate_axis(c: &mut Cpu, this: u64, axis: u64, angle: FpuF32) -> R<()> {
    let self_lo = this as u32;
    let axis_lo = axis as u32;
    let cur = c.lw(self_lo.wrapping_add(GM_CUR_MATRIX)) as u32;

    // Math_SinCos(&sin, &cos) into lent guest memory, read back once.
    let (s, k) = lend(c, 0x10, |c, out| -> R<(FpuF32, FpuF32)> {
        let sin_ptr = out;
        let cos_ptr = out.wrapping_add(4);
        c.f[12] = angle.0;
        gcall(c, MATH_SIN_COS, [sin_ptr, cos_ptr])?;
        Ok((FpuF32(c.bus.read32(sin_ptr)), FpuF32(c.bus.read32(cos_ptr))))
    })?;

    let one = FpuF32::ONE;
    let z = rd_f32(c, axis_lo.wrapping_add(8));
    let t = one - k;
    let x = rd_f32(c, axis_lo);
    let y = rd_f32(c, axis_lo.wrapping_add(4));
    let tz = t * z;
    let tx = t * x;
    let ty = t * y;
    let sz = s * z;
    let sx_ = s * x;
    let tzz = tz * z;
    let txz = tx * z;
    let tzx = tz * x;
    let txx = tx * x;
    let tyz = ty * z;
    let tyx = ty * x;
    let sy = s * y;
    let tzy = tz * y;
    let txy = tx * y;
    let tyy = ty * y;
    let m00 = txx + k;
    let m01 = tyx - sz;
    let m02 = tzx + sy;
    let m10 = txy + sz;
    let m11 = tyy + k;
    let m12 = tzy - sx_;
    let m20 = txz - sy;
    let m21 = tyz + sx_;
    let m22 = tzz + k;

    let r = [
        [VuF32(m00.0), VuF32(m01.0), VuF32(m02.0), VuF32::ZERO],
        [VuF32(m10.0), VuF32(m11.0), VuF32(m12.0), VuF32::ZERO],
        [VuF32(m20.0), VuF32(m21.0), VuF32(m22.0), VuF32::ZERO],
        [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
    ];
    let cur_rows = [
        rd_vec4(c, cur),
        rd_vec4(c, cur.wrapping_add(0x10)),
        rd_vec4(c, cur.wrapping_add(0x20)),
        rd_vec4(c, cur.wrapping_add(0x30)),
    ];
    let mut result = [[VuF32::ZERO; 4]; 4];
    let mut acc_last = [VuF32::ZERO; 4];
    for row_index in 0..4 {
        let v = r[row_index];
        for lane in 0..4 {
            let a0 = cur_rows[0][lane] * v[0];
            let a1 = VuF32::madd(a0, cur_rows[1][lane], v[1]);
            let a2 = VuF32::madd(a1, cur_rows[2][lane], v[2]);
            result[row_index][lane] = VuF32::madd(a2, cur_rows[3][lane], v[3]);
            if row_index == 3 {
                acc_last[lane] = a2;
            }
        }
    }
    for (row_index, row) in result.into_iter().enumerate() {
        wr_vec4(c, cur.wrapping_add(0x10 * row_index as u32), row);
    }
    for (reg, row) in (4..=7).zip(cur_rows) {
        vu0_scratch::set_vf(c, reg, 0b1111, as_vec4(row));
    }
    for (reg, row) in (8..=11).zip(r) {
        vu0_scratch::set_vf(c, reg, 0b1111, as_vec4(row));
    }
    for (reg, row) in (12..=15).zip(result) {
        vu0_scratch::set_vf(c, reg, 0b1111, as_vec4(row));
    }
    vu0_scratch::set_acc(c, 0b1111, as_vec4(acc_last));
    c.sw(self_lo.wrapping_add(GM_MATRICES_VALID), 0);
    Ok(())
}

// --- cPS2GridMesh_SetScale (0x396110). ---------------------------------------------------------

/// `void cPS2GridMesh_SetScale(cPS2GridMesh* self, float range /*f12*/)` (0x396110): store the
/// range at `+0x194` and `32767.0f / range` at `+0x198`.
pub fn c_ps2_grid_mesh_set_scale(c: &mut Cpu, this: u64, range: FpuF32) {
    let lo = this as u32;
    wr_f32(c, lo.wrapping_add(0x194), range);
    let reciprocal = FpuF32::from_f32(32767.0).div(range);
    wr_f32(c, lo.wrapping_add(0x198), reciprocal);
}

// --- Vfx/visual-effect destructors (0x3961a8, 0x3964c8, 0x396838, 0x3968e8, 0x396928, 0x396a00,
//     0x396d30). ---------------------------------------------------------------------------------

/// The shared deleting destructor: republish the vtable at `this` and delete when bit 0 of the
/// flags is set. Returns the old body's live `v0`: the vtable constant on the non-delete path,
/// the callee's whole `v0` on the delete path.
fn vfx_dtor(c: &mut Cpu, this: u64, flags: u64, vtable: u32) -> R<u64> {
    let lo = this as u32;
    c.sw(lo, vtable as u64);
    let tail = flags & 1;
    if tail != 0 {
        return call_full(c, OPERATOR_DELETE, [this, tail, 0, 0, 0, 0, 0, 0]);
    }
    Ok(vtable as u64)
}

/// `VfxRenderToggles_dtor` (0x3961a8).
pub fn vfx_render_toggles_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    vfx_dtor(c, this, flags, VFX_VTABLE)
}

/// `VfxPlants_dtor` (0x3964c8).
pub fn vfx_plants_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    vfx_dtor(c, this, flags, VFX_VTABLE)
}

/// `VfxTube_dtor` (0x396838).
pub fn vfx_tube_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    vfx_dtor(c, this, flags, VFX_VTABLE)
}

/// `PathArrow_v01` (0x3968e8).
pub fn path_arrow_v01(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    vfx_dtor(c, this, flags, VFX_VTABLE)
}

/// `DetailSystem_v01` (0x396928).
pub fn detail_system_v01(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    vfx_dtor(c, this, flags, VFX_VTABLE)
}

/// `VfxVisualEffectsTest_dtor` (0x396a00).
pub fn vfx_visual_effects_test_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    vfx_dtor(c, this, flags, VFX_VTABLE)
}

/// `VfxScreenTint_dtor` (0x396d30).
pub fn vfx_screen_tint_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    vfx_dtor(c, this, flags, VFX_VTABLE)
}

// --- RailTube_SetPoint (0x3968d0). --------------------------------------------------------------

/// `void RailTube_SetPoint(RailTube* self, int index, const Quad* point)` (0x3968d0): copy the
/// quadword `point` into the tube's point array (`array + index * 0x10`). Leaves the load of the
/// array pointer in `v0`.
pub fn rail_tube_set_point(c: &mut Cpu, this: u64, index: u64, point: u64) -> u64 {
    let this_lo = this as u32;
    let base_full = c.lw(this_lo.wrapping_add(8));
    let base = base_full as u32;
    let offset = (index as u32).wrapping_shl(4);
    let dst = base.wrapping_add(offset);
    let q = c.bus.read128(point as u32);
    c.bus.write128(dst, q);
    base_full
}

// --- TexMan_InvalidateBound (0x396128). --------------------------------------------------------

/// `void TexMan_InvalidateBound(TexMan* self)` (0x396128): set both bound-texture slots
/// (+0x1f50 then +0x1f4c) and the bound palette (+0x1f54) to -1.
pub fn tex_man_invalidate_bound(c: &mut Cpu, this: u64) -> u64 {
    let lo = this as u32;
    let mut value: u32 = 1;
    let mut addr = lo.wrapping_add(TEXMAN_BOUND_SLOTS + 4);
    loop {
        c.sw(addr, 0xffff_ffff);
        value = value.wrapping_sub(1);
        let more = (value as i32) >= 0;
        addr = addr.wrapping_sub(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, TEXMAN_INVALIDATE_LOOP_HEAD);
        }
    }
    c.sw(lo.wrapping_add(TEXMAN_BOUND_PALETTE), 0xffff_ffff);
    u64::MAX
}

// --- PS2GraphicsMan_TryAcquireFrame / PS2GraphicsMan_IsIdle (0x395f60 / 0x395f80). --------------

/// `bool PS2GraphicsMan_TryAcquireFrame(PS2GraphicsMan* self)` (0x395f60): tail wrapper around
/// `PS2GraphicsMan_AcquireFrameBuffer(self)` (0x3826e0).
pub fn ps2_graphics_man_try_acquire_frame(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, PS2_GM_ACQUIRE_FRAME_BUFFER, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// `bool PS2GraphicsMan_IsIdle(PS2GraphicsMan* self)` (0x395f80): tail wrapper around
/// `PS2GraphicsMan_IsRenderIdle(self)` (0x382730).
pub fn ps2_graphics_man_is_idle(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, PS2_GM_IS_RENDER_IDLE, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- Font_DrawTextW (0x391e30). -----------------------------------------------------------------

/// One virtual glyph draw through the graphics manager's vtable slot 0x288 (`DrawGlyphsW`):
/// read the slot's delta/function, set the whole pointer arguments, the position (`f12`/`f13`)
/// and the font scales/UV/z (`f14`..`f18`), and call it.
fn font_draw_glyphs(
    c: &mut Cpu,
    grman: u32,
    vt: u32,
    font_full: u64,
    str_full: u64,
    colour_off: u32,
    x: FpuF32,
    y: FpuF32,
) -> R<u64> {
    let delta = c.lh(vt.wrapping_add(GM_VT_DRAW_GLYPHS_W)) as u32;
    let func = c.lw(vt.wrapping_add(GM_VT_DRAW_GLYPHS_W + 4)) as u32;
    let this = sx(grman.wrapping_add(delta)) as u64;
    let font = font_full as u32;
    let a3 = sx(font.wrapping_add(colour_off)) as u64;
    c.f[12] = x.0;
    c.f[13] = y.0;
    let (scale, uv_scale) = read_font(c, font, |f| (f.scale, f.uv_scale));
    [c.f[14], c.f[15]] = scale.map(|v| FpuF32::from_f32(v).0);
    [c.f[16], c.f[17]] = uv_scale.map(|v| FpuF32::from_f32(v).0);
    c.f[18] = FpuF32::ZERO.0;
    call_full(c, func, [this, font_full, str_full, a3, 0, 0, 0, 0])
}

/// `void Font_DrawTextW(cFont* font, const u16* str, float x /*f12*/, float y /*f13*/)`
/// (0x391e30): bind the font texture, draw the string at `(x, y) + offset * scale` through the
/// graphics manager, first drawing the shadow shifted by the shadow offset and one render layer
/// lower when that offset is nonzero.
pub fn font_draw_text_w(
    c: &mut Cpu,
    font_full: u64,
    str_full: u64,
    x: FpuF32,
    y: FpuF32,
) -> R<u64> {
    let font = font_full as u32;
    let gp = c.g[GP][0] as u32;
    let grman = c.lw(gp.wrapping_add(AVALANCHE_GRMAN_GP)) as u32;
    let tex = read_font(c, font, |f| f.texture_id) as i64 as u64;
    let ds = c.lw(grman.wrapping_add(GM_STATE_TOP)) as u32;
    c.sh(ds.wrapping_add(STATE_TEX), tex);

    let (scale, offset, shadow_offset) = read_font(c, font, |f| {
        (
            f.scale.map(FpuF32::from_f32),
            f.offset.map(FpuF32::from_f32),
            f.shadow_offset.map(FpuF32::from_f32),
        )
    });
    let (scale_x, scale_y) = (scale[0], scale[1]);
    let (offset_x, offset_y) = (offset[0], offset[1]);
    let dx = offset_x * scale_x;
    let shadow_x = shadow_offset[0];
    let dy = offset_y * scale_y;
    let pos_x = x + dx;
    let pos_y = y + dy;
    let mut shadow = !shadow_x.eq_s(FpuF32::ZERO);
    if !shadow {
        let shadow_y = shadow_offset[1];
        shadow = !shadow_y.eq_s(FpuF32::ZERO);
    }
    if shadow {
        let ds = c.lw(grman.wrapping_add(GM_STATE_TOP)) as u32;
        let mask_clear = 0xffff_ffff_ffff_fc1f_u64;
        let w = c.lw(ds.wrapping_add(STATE_FLAGS));
        let layer = ((w & 0x3e0) as u32) >> 5;
        let dec = sx(layer.wrapping_sub(1)) as i64;
        let positive = (-1_i64) < dec;
        let new_layer = if positive { dec as u32 } else { 0 };
        let layer_bits = sx(new_layer.wrapping_shl(5)) & 0x3e0;
        let patched = (w & mask_clear) | layer_bits;
        c.sw(ds.wrapping_add(STATE_FLAGS), patched);

        let vt = c.lw(grman.wrapping_add(GM_VTABLE)) as u32;
        let [shadow_dx, shadow_dy] = read_font(c, font, |f| f.shadow_offset.map(FpuF32::from_f32));
        let shadow_x = pos_x + shadow_dx;
        let shadow_y = pos_y + shadow_dy;
        let _ = font_draw_glyphs(
            c,
            grman,
            vt,
            font_full,
            str_full,
            FONT_SHADOW_COLOUR,
            shadow_x,
            shadow_y,
        )?;

        let ds = c.lw(grman.wrapping_add(GM_STATE_TOP)) as u32;
        let restore_bits = sx(layer.wrapping_shl(5));
        let w2 = c.lw(ds.wrapping_add(STATE_FLAGS));
        c.sw(
            ds.wrapping_add(STATE_FLAGS),
            (w2 & mask_clear) | restore_bits,
        );
    }
    let vt = c.lw(grman.wrapping_add(GM_VTABLE)) as u32;
    font_draw_glyphs(c, grman, vt, font_full, str_full, FONT_COLOUR, pos_x, pos_y)
}

// --- Font_FindLineBreak (0x392430). ------------------------------------------------------------

/// Store `byte` at `index` of the owned line, growing it (the old body writes `dst[n]` once per
/// copied character, then the terminating NUL at an index at or below `n`).
fn line_put(line: &mut Vec<u8>, index: usize, byte: u8) {
    if line.len() <= index {
        line.resize(index + 1, 0);
    }
    line[index] = byte;
}

/// The "line is full" exit of `Font_FindLineBreak`: the NUL goes after the last complete word,
/// then the spaces that follow it in the source are skipped; returns the start of the next line.
fn find_line_break_skip_spaces(
    c: &mut Cpu,
    line: &mut Vec<u8>,
    start: u32,
    last_space: i64,
) -> u64 {
    let at = (last_space + 1) as usize;
    line_put(line, at, 0);
    let mut p = start.wrapping_add(last_space as u32).wrapping_add(1);
    while c.lb(p) == 0x20 {
        p = p.wrapping_add(1);
    }
    sx(p)
}

/// End-of-string / max-length exit of `Font_FindLineBreak`.
fn find_line_break_tail(
    c: &mut Cpu,
    limit: FpuF32,
    w: FpuF32,
    line: &mut Vec<u8>,
    start: u32,
    last_space: i64,
    n: i64,
) -> u64 {
    if limit.le(w) {
        find_line_break_skip_spaces(c, line, start, last_space)
    } else {
        line_put(line, n as usize, 0);
        0
    }
}

/// Find the glyph entry pointer for byte `ccode`: none below `lo`, direct `lo..=hi`, else a
/// binary search of the sorted extra entries after `hi - lo`, falling back to the default glyph.
fn find_glyph(c: &mut Cpu, font: u32, ccode: u64) -> u32 {
    let (lo, hi, count, table, default) = read_font(c, font, |f| {
        (
            f.first_code as i64 as u64,
            f.last_linear_code as i64 as u64,
            f.num_glyphs as i64,
            f.glyphs,
            f.missing_glyph,
        )
    });
    if (ccode as i64) < (lo as i64) {
        return 0;
    }
    if (hi as i64) < (ccode as i64) {
        let mut hi_bound = count;
        let mut lo_index = sx32((hi as u32).wrapping_sub(lo as u32));
        let mut v0 = sx32((lo_index as u32).wrapping_add(hi_bound as u32));
        loop {
            let mid = (v0 as i32 >> 1) as i64;
            let a0 = (mid as i32).wrapping_mul(12) as i64;
            let addr = sx32((a0 as u32).wrapping_add(table));
            let code = c.lhu(addr as u32);
            if ccode == code {
                return addr as u32;
            }
            if ccode < code {
                hi_bound = mid;
            } else {
                lo_index = sx32((mid as u32).wrapping_add(1));
            }
            let more = lo_index < hi_bound;
            v0 = sx32((lo_index as u32).wrapping_add(hi_bound as u32));
            if !more {
                return default;
            }
        }
    }
    let char_off = (ccode as u32).wrapping_mul(GLYPH_STRIDE);
    let lo_off = (lo as u32).wrapping_mul(GLYPH_STRIDE);
    table.wrapping_add(char_off).wrapping_sub(lo_off)
}

/// The owned result of `Font_FindLineBreak`: its return value and the bytes it wrote through
/// `dst`.
pub struct LineBreak {
    /// The return value: the start of the next line (sign-extended pointer) when the line is
    /// full, `0` when the whole string fitted, or the current source pointer when one word is
    /// wider than the line.
    pub next: u64,
    /// `dst[0..line.len()]` as the old body leaves it: every character copied (`dst[n]` is
    /// written once per round), then the terminating NUL overwriting the break position. Text
    /// before the first NUL is the line.
    pub line: Vec<u8>,
}

/// Owned core of `Font_FindLineBreak(font, str, dst, max, scale, width)` (0x392430): copy `str`
/// until the scaled glyph widths reach `width` (less the shadow offset) or `max - 1` characters.
/// Reads the font and the string, writes nothing; the caller stores `line` at `dst`. (The source
/// and destination must not overlap: the old body interleaved reads and writes.)
pub fn font_find_line_break_value(
    c: &mut Cpu,
    font_full: u64,
    str_full: u64,
    max_full: u64,
    scale: FpuF32,
    width: FpuF32,
) -> LineBreak {
    let font = font_full as u32;
    let start = str_full as u32;
    let mut p = start;
    let mut line: Vec<u8> = Vec::new();

    let shadow_x = read_font(c, font, |f| FpuF32::from_f32(f.shadow_offset[0]));
    let adjusted = width - shadow_x.abs();
    let limit = if adjusted.lt(FpuF32::ZERO) {
        FpuF32::ZERO
    } else {
        adjusted
    };

    let mut w = FpuF32::ZERO;
    let mut pend = FpuF32::ZERO;
    let mut last_space: i64 = -1;
    let mut n: i64 = 0;
    let mut k: i64 = 0;
    let mut t0_full = str_full;

    let first = c.lb(p);
    if first == 0 {
        let next = find_line_break_tail(c, limit, w, &mut line, start, last_space, n);
        return LineBreak { next, line };
    }
    let max_minus1 = sx32((max_full as u32).wrapping_sub(1));
    let mut is_space = (first ^ 0x20) == 0;

    loop {
        let t9 = c.lbu(p);
        if is_space {
            if limit.le(w) {
                let next = find_line_break_skip_spaces(c, &mut line, start, last_space);
                return LineBreak { next, line };
            }
            if k > 0 {
                let v0 = start.wrapping_add(k as u32);
                let prev = c.lb(v0.wrapping_sub(1));
                if (prev ^ 0x20) != 0 {
                    last_space = k - 1;
                }
            }
        }

        let ccode = c.lbu(p);
        let glyph = find_glyph(c, font, ccode);
        if glyph != 0 {
            let xoff = c.lb(glyph.wrapping_add(9));
            let w_byte = c.lbu(glyph.wrapping_add(2));
            let adv = c.lb(glyph.wrapping_add(8));
            let sum = sx32((xoff as u32).wrapping_add(w_byte as u32));
            let right = FpuF32::from_i32(sum as i32) * scale;
            let adv_scaled = FpuF32::from_i32(adv as i32) * scale;
            let f2 = pend + right;
            pend = adv_scaled - right;
            w = w + f2;
        }

        let full = limit.le(w);
        if full && last_space == -1 {
            line_put(&mut line, n as usize, 0);
            return LineBreak {
                next: t0_full,
                line,
            };
        }
        line_put(&mut line, n as usize, t9 as u8);

        n = sx32((n as u32).wrapping_add(1));
        k = sx32((k as u32).wrapping_add(1));
        let at_max = n == max_minus1;
        p = p.wrapping_add(1);
        t0_full = sx(p);
        if at_max {
            let next = find_line_break_tail(c, limit, w, &mut line, start, last_space, n);
            return LineBreak { next, line };
        }
        let ch = c.lb(p);
        if ch == 0 {
            let next = find_line_break_tail(c, limit, w, &mut line, start, last_space, n);
            return LineBreak { next, line };
        }
        is_space = (ch ^ 0x20) == 0;
    }
}

/// `char* Font_FindLineBreak(cFont* font, const char* str, char* dst, int max, float scale
/// /*f12*/, float width /*f13*/)` (0x392430): calls the owned core, stores its line bytes at
/// `dst` in order and returns its result.
pub fn font_find_line_break(
    c: &mut Cpu,
    font_full: u64,
    str_full: u64,
    dst_full: u64,
    max_full: u64,
    scale: FpuF32,
    width: FpuF32,
) -> u64 {
    let r = font_find_line_break_value(c, font_full, str_full, max_full, scale, width);
    let dst = dst_full as u32;
    for (i, &b) in r.line.iter().enumerate() {
        c.sb(dst.wrapping_add(i as u32), b as u64);
    }
    r.next
}

// --- Font varargs forwarders (0x1dc990, 0x1dc9d0, 0x1dca40, 0x1dca80). --------------------------

/// The GCC varargs save area of the font forwarders, in lent guest memory: the six incoming
/// integer registers `a2, a3, t0..t3` at `+0x10..+0x38` (the old frame's `+0x40..+0x68`), the
/// float varargs just below them at `+0x04/+0x08/+0x0c` (the old `+0x34/+0x38/+0x3c`), and the
/// callee's `ap` pointing at `+0x10`.
const VARARGS_AREA: u32 = 0x40;
/// The integer save area inside [`VARARGS_AREA`] (the callee's `ap`).
const VARARGS_AP: u32 = 0x10;

/// Spill the varargs into the lent save area and call `draw(a0, a1, ap, a3)`.
fn draw_font_varargs(
    c: &mut Cpu,
    draw: u32,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
    f14: FpuF32,
    f16: FpuF32,
    f18: FpuF32,
) -> R<u64> {
    lend(c, VARARGS_AREA, |c, area| -> R<u64> {
        let base = area.wrapping_add(VARARGS_AP);
        c.sd(base, a2);
        let ap = sx(base);
        c.sd(base.wrapping_add(0x08), a3);
        c.sd(base.wrapping_add(0x10), t0);
        c.sd(base.wrapping_add(0x18), t1);
        c.sd(base.wrapping_add(0x20), t2);
        c.sd(base.wrapping_add(0x28), t3);
        c.sw(base.wrapping_sub(0x0c), f14.0 as u64);
        c.sw(base.wrapping_sub(0x08), f16.0 as u64);
        c.sw(base.wrapping_sub(0x04), f18.0 as u64);
        call_full(c, draw, [a0, a1, ap, a3, 0, 0, 0, 0])
    })
}

/// `void Font_DrawTextVarargs(cFont* font, const char* fmt, ...)` (0x1dc990): forward to
/// `Font_DrawTextF` (0x391c48).
pub fn font_draw_text_varargs(
    c: &mut Cpu,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
    f14: FpuF32,
    f16: FpuF32,
    f18: FpuF32,
) -> R<u64> {
    draw_font_varargs(
        c,
        FONT_DRAW_TEXT_F,
        a0,
        a1,
        a2,
        a3,
        t0,
        t1,
        t2,
        t3,
        f14,
        f16,
        f18,
    )
}

/// `void Font_DrawTextCenteredVarargs(cFont* font, const char* fmt, ...)` (0x1dca40): forward to
/// `Font_DrawTextCenteredF` (0x3929f8).
pub fn font_draw_text_centered_varargs(
    c: &mut Cpu,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
    f14: FpuF32,
    f16: FpuF32,
    f18: FpuF32,
) -> R<u64> {
    draw_font_varargs(
        c,
        0x0039_29f8,
        a0,
        a1,
        a2,
        a3,
        t0,
        t1,
        t2,
        t3,
        f14,
        f16,
        f18,
    )
}

/// `void Font_DrawTextRightVarargs(cFont* font, const char* fmt, ...)` (0x1dca80): forward to
/// `Font_DrawTextRightF` (0x392b40).
pub fn font_draw_text_right_varargs(
    c: &mut Cpu,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
    f14: FpuF32,
    f16: FpuF32,
    f18: FpuF32,
) -> R<u64> {
    draw_font_varargs(
        c,
        0x0039_2b40,
        a0,
        a1,
        a2,
        a3,
        t0,
        t1,
        t2,
        t3,
        f14,
        f16,
        f18,
    )
}

/// `void Font_DrawTextScaledVarargs(cFont* font, const char* fmt, ...)` (0x1dc9d0): scale the
/// font's stored scales (`+0x30 * f14`, `+0x34 * f15`) into `+0x38/+0x3c`, forward to
/// `Font_DrawTextF`, then copy the 8 bytes at `+0x30` to `+0x38` through the unaligned `v0` pair.
pub fn font_draw_text_scaled_varargs(
    c: &mut Cpu,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
    f14: FpuF32,
    f15: FpuF32,
    f16: FpuF32,
    f18: FpuF32,
) -> R<u64> {
    let obj = a0 as u32;
    lend(c, VARARGS_AREA, |c, area| -> R<u64> {
        let base = area.wrapping_add(VARARGS_AP);
        c.sd(base, a2);
        let ap = sx(base);
        let [base_scale_x, base_scale_y] =
            read_font(c, obj, |f| f.base_scale.map(FpuF32::from_f32));
        let f1 = base_scale_x * f14;
        c.sd(base.wrapping_add(0x08), a3);
        let f0 = base_scale_y * f15;
        c.sd(base.wrapping_add(0x10), t0);
        c.sd(base.wrapping_add(0x18), t1);
        c.sd(base.wrapping_add(0x20), t2);
        c.sd(base.wrapping_add(0x28), t3);
        c.sw(base.wrapping_sub(0x08), f16.0 as u64);
        c.sw(base.wrapping_sub(0x04), f18.0 as u64);
        with_font(c, obj, |f| f.scale = [f1.to_f32(), f0.to_f32()]);
        call_full(c, FONT_DRAW_TEXT_F, [a0, a1, ap, a3, 0, 0, 0, 0])?;
        let base_scale = read_font(c, obj, |f| f.base_scale);
        with_font(c, obj, |f| f.scale = base_scale);
        Ok(u64::from(base_scale[0].to_bits()) | (u64::from(base_scale[1].to_bits()) << 32))
    })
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

fn a_ps2_graphics_man_rotate_axis(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_rotate_axis(c, arg64(c, 0), arg64(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_grid_mesh_set_scale(c: &mut Cpu) {
    c_ps2_grid_mesh_set_scale(c, arg64(c, 0), farg(c, 0));
    crate::abi::ret(c);
}

fn a_vfx_render_toggles_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_render_toggles_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_plants_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_plants_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_tube_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_tube_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_rail_tube_set_point(c: &mut Cpu) {
    let v = rail_tube_set_point(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    c.g[V0][0] = v;
    crate::abi::ret(c);
}

fn a_path_arrow_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_arrow_v01(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_detail_system_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = detail_system_v01(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_visual_effects_test_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_visual_effects_test_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_screen_tint_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_screen_tint_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_tex_man_invalidate_bound(c: &mut Cpu) {
    let v = tex_man_invalidate_bound(c, arg64(c, 0));
    c.g[V0][0] = v;
    crate::abi::ret(c);
}

fn a_ps2_graphics_man_try_acquire_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_try_acquire_frame(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_font_draw_text_w(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_draw_text_w(c, arg64(c, 0), arg64(c, 1), farg(c, 0), farg(c, 1));
    done_u64(c, ra, r);
}

fn a_font_find_line_break(c: &mut Cpu) {
    let v = font_find_line_break(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        farg(c, 0),
        farg(c, 1),
    );
    c.g[V0][0] = v;
    crate::abi::ret(c);
}

fn a_ps2_graphics_man_is_idle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_is_idle(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_font_draw_text_varargs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_draw_text_varargs(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
        FpuF32(c.f[14]),
        FpuF32(c.f[16]),
        FpuF32(c.f[18]),
    );
    done_u64(c, ra, r);
}

fn a_font_draw_text_scaled_varargs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_draw_text_scaled_varargs(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
        FpuF32(c.f[14]),
        FpuF32(c.f[15]),
        FpuF32(c.f[16]),
        FpuF32(c.f[18]),
    );
    done_u64(c, ra, r);
}

fn a_font_draw_text_centered_varargs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_draw_text_centered_varargs(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
        FpuF32(c.f[14]),
        FpuF32(c.f[16]),
        FpuF32(c.f[18]),
    );
    done_u64(c, ra, r);
}

fn a_font_draw_text_right_varargs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_draw_text_right_varargs(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
        FpuF32(c.f[14]),
        FpuF32(c.f[16]),
        FpuF32(c.f[18]),
    );
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0039_5d60,
        a_ps2_graphics_man_rotate_axis,
        "PS2GraphicsMan_RotateAxis",
    ),
    (
        0x0039_6110,
        a_c_ps2_grid_mesh_set_scale,
        "cPS2GridMesh_SetScale",
    ),
    (
        0x0039_61a8,
        a_vfx_render_toggles_dtor,
        "VfxRenderToggles_dtor",
    ),
    (0x0039_64c8, a_vfx_plants_dtor, "VfxPlants_dtor"),
    (0x0039_6838, a_vfx_tube_dtor, "VfxTube_dtor"),
    (0x0039_68d0, a_rail_tube_set_point, "RailTube_SetPoint"),
    (0x0039_68e8, a_path_arrow_v01, "PathArrow_v01"),
    (0x0039_6928, a_detail_system_v01, "DetailSystem_v01"),
    (
        0x0039_6a00,
        a_vfx_visual_effects_test_dtor,
        "VfxVisualEffectsTest_dtor",
    ),
    (0x0039_6d30, a_vfx_screen_tint_dtor, "VfxScreenTint_dtor"),
    (
        0x0039_6128,
        a_tex_man_invalidate_bound,
        "TexMan_InvalidateBound",
    ),
    (
        0x0039_5f60,
        a_ps2_graphics_man_try_acquire_frame,
        "PS2GraphicsMan_TryAcquireFrame",
    ),
    (0x0039_1e30, a_font_draw_text_w, "Font_DrawTextW"),
    (0x0039_2430, a_font_find_line_break, "Font_FindLineBreak"),
    (
        0x0039_5f80,
        a_ps2_graphics_man_is_idle,
        "PS2GraphicsMan_IsIdle",
    ),
    (
        0x001d_c990,
        a_font_draw_text_varargs,
        "Font_DrawTextVarargs",
    ),
    (
        0x001d_c9d0,
        a_font_draw_text_scaled_varargs,
        "Font_DrawTextScaledVarargs",
    ),
    (
        0x001d_ca40,
        a_font_draw_text_centered_varargs,
        "Font_DrawTextCenteredVarargs",
    ),
    (
        0x001d_ca80,
        a_font_draw_text_right_varargs,
        "Font_DrawTextRightVarargs",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const FONT_GLYPH_HI: u32 = 0x10;
    const FONT_GLYPH_LO: u32 = 0xc;
    const FONT_GLYPH_DEFAULT: u32 = 0x8;
    const FONT_GLYPH_TABLE: u32 = 0x4;
    const FONT_GLYPH_COUNT: u32 = 0x0;
    const FONT_TEXTURE: u32 = 0x60;
    const FONT_SCALE: u32 = 0x38;
    const FONT_SCALE_BASE: u32 = 0x30;
    const FONT_SHADOW: u32 = 0x28;
    const FONT_UV_SCALE: u32 = 0x20;
    const FONT_OFFSET: u32 = 0x18;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `font_2`).
    const GATE: u32 = DATA + 0x3760;
    const MAGIC: u32 = 0x5e25_0007;

    // Fixture range: DATA + 0x880000 .. +0x8c0000.
    const F: u32 = DATA + 0x88_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x10;
    const CFG_DELETE_RET: u32 = CFG;
    const CFG_FAKE_RET0: u32 = CFG + 8;
    const CFG_FAKE_RET1: u32 = CFG + 0x10;
    const CFG_UNWIND: u32 = CFG + 0x18;
    const JOURNAL: u32 = F + 0x100;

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

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at.wrapping_add(4 * i), 0);
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_operator_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_DELETE_RET);
        c.pc = if c.bus.read32(CFG_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_draw_glyphs_w(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_glyphs_w),
                ssx3_ee::s12::f_00379028__generated,
            );
        }
        let n = c.bus.read32(JOURNAL);
        let at = JOURNAL + 0x10 + n * 0x40;
        for i in 0..5u32 {
            c.bus.write32(at + 4 * i, c.f[14 + i as usize]);
        }
        c.bus.write32(JOURNAL, n + 1);
        let ret = if n == 0 { CFG_FAKE_RET0 } else { CFG_FAKE_RET1 };
        c.g[V0][0] = c.bus.read64(ret);
        c.pc = if c.bus.read32(CFG_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_font_draw_text_f(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_font_draw_text_f),
                ssx3_ee::s12::f_00391c48__generated,
            );
        }
        journal_draw_args(c);
    }

    fn fake_centered(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_centered),
                ssx3_ee::s13::f_003929f8__generated,
            );
        }
        journal_aligned(c, 0x0039_29f8);
    }

    fn fake_right(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_right),
                ssx3_ee::s13::f_00392b40__generated,
            );
        }
        journal_aligned(c, 0x0039_2b40);
    }

    fn journal_aligned(c: &mut Cpu, target: u32) {
        c.bus.write32(JOURNAL + 4, target);
        c.bus.write64(JOURNAL + 8, c.g[A1][0]);
        journal_draw_args(c);
    }

    fn journal_draw_args(c: &mut Cpu) {
        let n = c.bus.read32(JOURNAL);
        let base = JOURNAL + 0x10 + n * 0x80;
        let va = (c.g[A2][0] as u32).wrapping_sub(0x10);
        for i in 0..16u32 {
            let v = c.bus.read32(va + 4 * i);
            c.bus.write32(base + 4 * i, v);
        }
        for i in 0..7u32 {
            c.bus.write32(base + 0x40 + 4 * i, c.f[12 + i as usize]);
        }
        let font = c.g[A0][0] as u32;
        for i in 0..4u32 {
            let a = font.wrapping_add(FONT_SCALE_BASE + 4 * i);
            let v = c.bus.read32(a);
            c.bus.write32(base + 0x60 + 4 * i, v);
        }
        c.bus.write32(JOURNAL, n + 1);
        let ret = if n == 0 { CFG_FAKE_RET0 } else { CFG_FAKE_RET1 };
        c.g[V0][0] = c.bus.read64(ret);
        c.pc = if c.bus.read32(CFG_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_operator_delete,
            prev_cell(fake_operator_delete),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_00379028),
            fake_draw_glyphs_w,
            prev_cell(fake_draw_glyphs_w),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_00391C48),
            fake_font_draw_text_f,
            prev_cell(fake_font_draw_text_f),
        );
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $newf:expr) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $newf:expr) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
            }
        };
    }

    // --- PS2GraphicsMan_RotateAxis. ------------------------------------------------------------
    // Branches: the single call to Math_SinCos, the shadow/non-shadow none (none here), and the
    // four quarter-turn angle quadrants through the real generated Math_SinCos constants; axis
    // and matrix edge floats exercise the FPU order and the VU0 MAC lane order. The old event
    // back edge is not reached at 60 Hz.

    pair_u64!(
        old_rotate_axis,
        new_rotate_axis,
        ssx3_ee::s13::f_00395d60__generated,
        a_ps2_graphics_man_rotate_axis
    );

    #[test]
    fn ps2_graphics_man_rotate_axis_boundary() {
        fakes::boundary(old_rotate_axis, new_rotate_axis, 120, &|c, seed| {
            c.pc = 0x0039_5d60;
            let mut r = fakes::machine(c, seed, 0x395d_60, 0);
            let man = F + 0x2_0000;
            let axis = F + 0x9000;
            let cur = F + 0x8000;
            c.g[GP][0] = GAME_GP as u64;
            // Math_SinCos's .lit4 constants (gp-0x2ec0 .. gp-0x2eac).
            c.bus.write32(GAME_GP.wrapping_sub(0x2ec0), 0x3f22_f983);
            c.bus.write32(GAME_GP.wrapping_sub(0x2ebc), 0x3fc9_0fdb);
            c.bus.write32(GAME_GP.wrapping_sub(0x2eb8), 0x3638_ef1f);
            c.bus.write32(GAME_GP.wrapping_sub(0x2eb4), 0xb950_0d03);
            c.bus.write32(GAME_GP.wrapping_sub(0x2eb0), 0x3c08_8889);
            c.bus.write32(GAME_GP.wrapping_sub(0x2eac), 0xbe2a_aaab);
            fill(c, &mut r, cur, 0x40 / 4);
            for off in [0u32, 4, 8] {
                c.bus.write32(axis + off, r.edge_f32());
            }
            c.bus.write32(axis + 0xc, r.next_u32());
            c.bus.write32(man + GM_CUR_MATRIX, cur);
            c.bus.write32(man + GM_MATRICES_VALID, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | man as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | axis as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.f[12] = match seed % 8 {
                0 => 0,
                1 => 0x8000_0000,
                2 => 0x3fc9_0fdb,
                3 => 0x4049_0fdb,
                4 => 0x7f80_0000,
                _ => r.edge_f32(),
            };
            c.f[13] = r.edge_f32();
        });
    }

    // --- cPS2GridMesh_SetScale. ----------------------------------------------------------------
    // Leaf, straight line: range stored at +0x194 and 32767/range at +0x198; range covers zero,
    // edge floats and normal values; high bits of `this` are ignored by the old body.

    pair_void!(
        old_grid_mesh_set_scale,
        new_grid_mesh_set_scale,
        ssx3_ee::s13::f_00396110__generated,
        a_c_ps2_grid_mesh_set_scale
    );

    #[test]
    fn c_ps2_grid_mesh_set_scale_boundary() {
        fakes::boundary_mapped(
            old_grid_mesh_set_scale,
            new_grid_mesh_set_scale,
            120,
            &|c, seed| {
                c.pc = 0x0039_6110;
                let mut r = fakes::machine(c, seed, 0x3961_10, 0);
                let obj = F + 0x2_0000;
                fill(c, &mut r, obj + 0x180, 0x20 / 4);
                c.g[GP][0] = GAME_GP as u64;
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x254c), 32767.0f32.to_bits());
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
                c.f[12] = match seed % 6 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => 0x0000_0001,
                    3 => 0x3f80_0000,
                    _ => r.edge_f32(),
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- The seven Vfx/visual-effect destructors. ---------------------------------------------
    // Branches: flags bit 0 clear (vtable stored, no call, v0 = vtable constant) vs set (whole
    // operator_delete call with `flags & 1` in a1, whole 64-bit v0 forwarded, returning normally
    // or unwinding); high flags bits are masked before the branch and the call. The fake returns
    // a whole 64-bit value through v0.

    pair_u64!(
        old_vfx_render_toggles_dtor,
        new_vfx_render_toggles_dtor,
        ssx3_ee::s13::f_003961a8__generated,
        a_vfx_render_toggles_dtor
    );

    #[test]
    fn vfx_render_toggles_dtor_boundary() {
        destructor_boundary(
            old_vfx_render_toggles_dtor,
            new_vfx_render_toggles_dtor,
            0x0039_61a8,
        );
    }

    pair_u64!(
        old_vfx_plants_dtor,
        new_vfx_plants_dtor,
        ssx3_ee::s13::f_003964c8__generated,
        a_vfx_plants_dtor
    );

    #[test]
    fn vfx_plants_dtor_boundary() {
        destructor_boundary(old_vfx_plants_dtor, new_vfx_plants_dtor, 0x0039_64c8);
    }

    pair_u64!(
        old_vfx_tube_dtor,
        new_vfx_tube_dtor,
        ssx3_ee::s13::f_00396838__generated,
        a_vfx_tube_dtor
    );

    #[test]
    fn vfx_tube_dtor_boundary() {
        destructor_boundary(old_vfx_tube_dtor, new_vfx_tube_dtor, 0x0039_6838);
    }

    pair_u64!(
        old_path_arrow_v01,
        new_path_arrow_v01,
        ssx3_ee::s13::f_003968e8__generated,
        a_path_arrow_v01
    );

    #[test]
    fn path_arrow_v01_boundary() {
        destructor_boundary(old_path_arrow_v01, new_path_arrow_v01, 0x0039_68e8);
    }

    pair_u64!(
        old_detail_system_v01,
        new_detail_system_v01,
        ssx3_ee::s13::f_00396928__generated,
        a_detail_system_v01
    );

    #[test]
    fn detail_system_v01_boundary() {
        destructor_boundary(old_detail_system_v01, new_detail_system_v01, 0x0039_6928);
    }

    pair_u64!(
        old_vfx_visual_effects_test_dtor,
        new_vfx_visual_effects_test_dtor,
        ssx3_ee::s13::f_00396a00__generated,
        a_vfx_visual_effects_test_dtor
    );

    #[test]
    fn vfx_visual_effects_test_dtor_boundary() {
        destructor_boundary(
            old_vfx_visual_effects_test_dtor,
            new_vfx_visual_effects_test_dtor,
            0x0039_6a00,
        );
    }

    pair_u64!(
        old_vfx_screen_tint_dtor,
        new_vfx_screen_tint_dtor,
        ssx3_ee::s13::f_00396d30__generated,
        a_vfx_screen_tint_dtor
    );

    #[test]
    fn vfx_screen_tint_dtor_boundary() {
        destructor_boundary(
            old_vfx_screen_tint_dtor,
            new_vfx_screen_tint_dtor,
            0x0039_6d30,
        );
    }

    fn destructor_boundary(old: fn(&mut Cpu), new: fn(&mut Cpu), entry: u32) {
        fakes::boundary(old, new, 48, &|c, seed| {
            c.pc = entry;
            let mut r = fakes::machine(c, seed, entry.into(), 0);
            arm(c);
            let this = F + 0x2_0000;
            fill(c, &mut r, this, 0x40 / 4);
            c.bus.write64(CFG_DELETE_RET, full64(&mut r));
            c.bus.write32(CFG_UNWIND, if seed % 5 == 0 { 1 } else { 0 });
            let bit = (seed % 2) as u64;
            let flags = match seed % 4 {
                0 => bit,
                1 => 0xffff_ffff_ffff_fffe | bit,
                2 => (full64(&mut r) & !1) | bit,
                _ => (full64(&mut r) & 0xffff_ffff_ffff_ff00) | bit,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- RailTube_SetPoint. --------------------------------------------------------------------
    // Leaf: base pointer loaded from `this+8` (left in v0), `index<<4` added (wrapping 32-bit),
    // quadword copied from `point` to `dst` with lq/sq alignment; high argument bits ignored.

    pair_u64!(
        old_rail_tube_set_point,
        new_rail_tube_set_point,
        ssx3_ee::s13::f_003968d0__generated,
        a_rail_tube_set_point
    );

    #[test]
    fn rail_tube_set_point_boundary() {
        fakes::boundary_mapped(
            old_rail_tube_set_point,
            new_rail_tube_set_point,
            64,
            &|c, seed| {
                c.pc = 0x0039_68d0;
                let mut r = fakes::machine(c, seed, 0x3968_d0, 0);
                let this = F + 0x2_0000;
                let points = F + 0x5000;
                let point = F + 0x6000;
                fill(c, &mut r, this, 0x20 / 4);
                c.bus.write32(this + 8, points);
                fill(c, &mut r, points, 0x80 / 4);
                fill(c, &mut r, point, 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | (seed % 8) as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | point as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_InvalidateBound. ---------------------------------------------------------------
    // Leaf: the two bound slots are cleared from +0x1f50 down to +0x1f4c and palette +0x1f54
    // becomes -1 (returning whole -1 in v0). The loop's event back edge is not reached at 60 Hz.

    pair_u64!(
        old_tex_man_invalidate_bound,
        new_tex_man_invalidate_bound,
        ssx3_ee::s13::f_00396128__generated,
        a_tex_man_invalidate_bound
    );

    #[test]
    fn tex_man_invalidate_bound_boundary() {
        fakes::boundary_mapped(
            old_tex_man_invalidate_bound,
            new_tex_man_invalidate_bound,
            48,
            &|c, seed| {
                c.pc = 0x0039_6128;
                let mut r = fakes::machine(c, seed, 0x3961_28, 0);
                let this = F + (r.next_u32() & 0x1_fff0);
                fill(c, &mut r, this + 0x1f40, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_TryAcquireFrame. -------------------------------------------------------
    // The wrapper forwards whole `self` to the real AcquireFrameBuffer; its fixture exercises
    // buildIndex 0/1 and buffer states 0 (free -> claimed), 1 (building -> busy), 2/3 (queued).

    pair_u64!(
        old_try_acquire_frame,
        new_try_acquire_frame,
        ssx3_ee::s13::f_00395f60__generated,
        a_ps2_graphics_man_try_acquire_frame
    );

    #[test]
    fn ps2_graphics_man_try_acquire_frame_boundary() {
        fakes::boundary(
            old_try_acquire_frame,
            new_try_acquire_frame,
            36,
            &|c, seed| {
                c.pc = 0x0039_5f60;
                let mut r = fakes::machine(c, seed, 0x395f_60, 0);
                let this = F + 0x2_0000;
                fill(c, &mut r, this + 0x5a00, 0x100 / 4);
                let cur = (seed % 2) as u32;
                c.bus.write32(this + 0x5a10, cur);
                let state = ((seed / 2) % 4) as u32;
                c.bus.write32(this + 0x5a90 + 4 * cur, state);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- PS2GraphicsMan_IsIdle. ----------------------------------------------------------------
    // The wrapper forwards whole `self` to the real IsRenderIdle; busy word 0 (idle -> 1), 1,
    // sign-bit set and random nonzero (busy -> 0).

    pair_u64!(
        old_is_idle,
        new_is_idle,
        ssx3_ee::s13::f_00395f80__generated,
        a_ps2_graphics_man_is_idle
    );

    #[test]
    fn ps2_graphics_man_is_idle_boundary() {
        fakes::boundary(old_is_idle, new_is_idle, 32, &|c, seed| {
            c.pc = 0x0039_5f80;
            let mut r = fakes::machine(c, seed, 0x395f_80, 0);
            let this = F + 0x2_0000;
            fill(c, &mut r, this + 0x5a80, 0x10 / 4);
            let busy = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                _ => r.next_u32() | 1,
            };
            c.bus.write32(this + 0x5a8c, busy);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- Font_DrawTextW. -----------------------------------------------------------------------
    // Branches: shadow offset both zero, x nonzero, x zero y nonzero, denormal/-0 treated as
    // zero by the PS2 total-order compare; render layer 0 (clamped), 1, 15, 31 and sign-extended
    // flags; signed vtable deltas; shadow/normal draw returning normally or unwinding, with the
    // real slot target 0x379028 faked to journal f14..f18 and return whole 64-bit v0 values. The
    // old event back edge is not reached.

    pair_u64!(
        old_font_draw_text_w,
        new_font_draw_text_w,
        ssx3_ee::s12::f_00391e30__generated,
        a_font_draw_text_w
    );

    #[test]
    fn font_draw_text_w_boundary() {
        fakes::boundary(
            old_font_draw_text_w,
            new_font_draw_text_w,
            120,
            &|c, seed| {
                c.pc = 0x0039_1e30;
                let mut r = fakes::machine(c, seed, 0x391e_30, 0);
                arm(c);
                let font = F + 0x2000;
                let grman = F + 0x3000;
                let vt = F + 0x4000;
                let state = F + 0x5000;
                let strp = F + 0x6000;
                fill(c, &mut r, font, 0x80 / 4);
                for off in [
                    FONT_OFFSET,
                    FONT_OFFSET + 4,
                    FONT_SCALE,
                    FONT_SCALE + 4,
                    FONT_UV_SCALE,
                    FONT_UV_SCALE + 4,
                ] {
                    c.bus.write32(font + off, r.edge_f32());
                }
                let (shadow_x, shadow_y) = match seed % 6 {
                    0 => (0, 0),
                    1 => (r.edge_f32() | 1, r.next_u32()),
                    2 => (0, r.edge_f32() | 1),
                    3 => (0x0000_0001, 0),
                    4 => (0x8000_0000, 0),
                    _ => (0, 0x0000_0001),
                };
                c.bus.write32(font + FONT_SHADOW, shadow_x);
                c.bus.write32(font + FONT_SHADOW + 4, shadow_y);
                c.bus.write32(font + FONT_TEXTURE, r.next_u32());
                c.bus.write32(grman + GM_STATE_TOP, state);
                c.bus.write32(grman + GM_VTABLE, vt);
                fill(c, &mut r, state, 0x20 / 4);
                let flags = match seed % 5 {
                    0 => 0,
                    1 => 0x20,
                    2 => 0x3e0,
                    3 => 0x1a0,
                    _ => (r.next_u32() & !0x3e0) | (r.next_u32() & 0x3e0),
                };
                c.bus.write32(state + STATE_FLAGS, flags);
                fill(c, &mut r, vt, 0x300 / 4);
                let delta: i16 = match seed % 5 {
                    0 => 0,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    _ => i16::MIN,
                };
                c.bus.write16(vt + GM_VT_DRAW_GLYPHS_W, delta as u16);
                c.bus.write32(vt + GM_VT_DRAW_GLYPHS_W + 4, 0x0037_9028);
                fill(c, &mut r, strp, 0x40 / 4);
                c.bus.write32(GAME_GP + AVALANCHE_GRMAN_GP, grman);
                c.bus.write64(CFG_FAKE_RET0, full64(&mut r));
                c.bus.write64(CFG_FAKE_RET1, full64(&mut r));
                c.bus.write32(CFG_UNWIND, if seed % 7 == 0 { 1 } else { 0 });
                clear(c, JOURNAL, 0x100 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | font as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | strp as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- Font_FindLineBreak. -------------------------------------------------------------------
    // Branches: empty string, fits (returns 0), break at a space with lastSpace, break at the
    // end/max, break inside one long word (lastSpace == -1 returns the current source pointer),
    // max = -1/1/2/6/random, direct glyph range, below lo (no glyph), above hi binary search hit
    // and miss (default glyph zero or table+0x900), width zero/negative/denormal/shadow-clamped,
    // scale edge floats. Event back edges are not reached at 60 Hz.

    pair_u64!(
        old_font_find_line_break,
        new_font_find_line_break,
        ssx3_ee::s12::f_00392430__generated,
        a_font_find_line_break
    );

    #[test]
    fn font_find_line_break_boundary() {
        fakes::boundary_mapped(
            old_font_find_line_break,
            new_font_find_line_break,
            300,
            &|c, seed| {
                c.pc = 0x0039_2430;
                line_break_setup(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn line_break_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x3924_30, 0);
        let font = F + 0x1000;
        let table = F + 0x2000;
        let text = F + 0x4000;
        let out = F + 0x5000;
        let (lo, hi) = (0x20u32, 0x60u32);
        let direct = hi - lo + 1;
        let count = direct + 12;
        c.bus.write32(font + FONT_GLYPH_COUNT, count);
        c.bus.write32(font + FONT_GLYPH_TABLE, table);
        let default = if seed % 4 == 0 { 0 } else { table + 0x900 };
        c.bus.write32(font + FONT_GLYPH_DEFAULT, default);
        c.bus.write32(font + FONT_GLYPH_LO, lo);
        c.bus.write32(font + FONT_GLYPH_HI, hi);
        let shadow = match seed % 8 {
            0 => 0,
            1 => 0x8000_0000,
            2 => 0x0000_0001,
            _ => r.f32(3.0),
        };
        c.bus.write32(font + FONT_SHADOW, shadow);
        for i in 0..=count {
            let g = table + i * GLYPH_STRIDE;
            let code = if i < direct {
                lo + i
            } else {
                0x61 + 2 * (i - direct)
            };
            c.bus.write16(g, code as u16);
            c.bus.write8(g + 2, (r.next_u32() % 12) as u8);
            c.bus.write8(g + 8, (r.next_u32() % 16) as u8);
            c.bus.write8(g + 9, ((r.next_u32() % 7) as i8 - 2) as u8);
        }
        c.bus.write8(table + 0x900 + 2, 5);
        c.bus.write8(table + 0x900 + 8, 6);
        c.bus.write8(table + 0x900 + 9, 0xff);
        let len = if seed % 13 == 0 { 0 } else { r.next_u32() % 48 };
        const CHARS: &[u8] = b"  abcdeAB  ,.xyz\x10\x7a\x63\x64\x90\xff qrs   ";
        for i in 0..len {
            let ch = CHARS[(r.next_u32() as usize) % CHARS.len()];
            c.bus.write8(text + i, ch);
        }
        c.bus.write8(text + len, 0);
        for i in 0..64 {
            c.bus.write8(out + i, 0xcc);
        }
        let max = match seed % 5 {
            0 => 0xffff_ffffu32,
            1 => 6,
            2 => 1,
            3 => 2,
            _ => 1 + r.next_u32() % 60,
        };
        c.g[A0][0] = high_bits(&mut r, seed) | font as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | text as u64;
        c.g[A2][0] = high_bits(&mut r, seed / 3) | out as u64;
        c.g[A3][0] = ((r.next_u32() as u64) << 32) | max as u64;
        c.f[12] = match seed % 6 {
            0 => 0x3f00_0000,
            1 => r.edge_f32(),
            2 => 0x3f80_0000,
            _ => 0.5f32.to_bits().wrapping_add(r.next_u32() % 0x0080_0000),
        };
        c.f[13] = match seed % 7 {
            0 => 0,
            1 => 0x8000_0000,
            2 => 0x0000_0001,
            3 => 1000.0f32.to_bits(),
            4 => 1.0f32.to_bits(),
            _ => ((r.next_u32() % 200) as f32).to_bits(),
        };
    }

    /// Owned core vs the old body: the bytes the old body left at `dst` (the written region, up to
    /// the 0xcc fill) and its return value equal the core's `line` and `next`, over the
    /// boundary test's seeds and fixtures (same branches).
    #[test]
    fn font_find_line_break_value_matches_old_body() {
        use crate::difftest::vectors;
        for seed in 0..crate::difftest::seed_count(300) {
            // Only the oracle has the old body; a replay checks the core's recorded outcome.
            let old_result = (!vectors::replay()).then(|| {
                let mut old = crate::difftest::fresh();
                line_break_setup(&mut old, seed);
                let out = old.g[A2][0] as u32;
                old_font_find_line_break(&mut old);
                let next_old = old.g[V0][0];
                let mut written = Vec::new();
                let mut i = 0;
                // The fixture pre-fills 64 bytes of `dst` with 0xcc; a written 0xcc cannot occur
                // (the text alphabet has none), so the written region ends at the first 0xcc.
                while i < 64 && old.bus.read8(out + i) != 0xcc {
                    written.push(old.bus.read8(out + i));
                    i += 1;
                }
                (next_old, written)
            });
            let mut new = crate::difftest::fresh();
            line_break_setup(&mut new, seed);
            let (a0, a1, a3) = (new.g[A0][0], new.g[A1][0], new.g[A3][0]);
            let (scale, width) = (FpuF32(new.f[12]), FpuF32(new.f[13]));
            let r = font_find_line_break_value(&mut new, a0, a1, a3, scale, width);
            let mut d = vectors::Digest::default();
            d.u64(r.next);
            d.u64(r.line.len() as u64);
            for &b in &r.line {
                d.u64(b as u64);
            }
            vectors::check_outcome(seed, &d);
            if let Some((next_old, written)) = old_result {
                assert_eq!(r.next, next_old, "seed {seed}: next");
                assert_eq!(r.line, written, "seed {seed}: line");
            }
        }
    }

    // --- Font_DrawTextVarargs / CenteredVarargs / RightVarargs. --------------------------------
    // Each wrapper builds the old 0x70-byte save area (`a2,a3,t0..t3` at +0x40..+0x68 and
    // f14/f16/f18 at +0x34/+0x38/+0x3c), passes the pointer in a2 with whole a0/a1/a3 and
    // untouched f12..f18, and forwards the callee's whole 64-bit v0. Each drawing fake
    // journals the buffer words, f12..f18 and the font scales at +0x30..+0x3c and returns a whole
    // 64-bit result (normally or unwinding); no branches inside the wrappers.

    fn varargs_fixture(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = fakes::machine(c, seed, salt, 0);
        arm(c);
        clear(c, JOURNAL, 0x100 / 4);
        c.bus.write64(CFG_FAKE_RET0, full64(&mut r));
        c.bus.write64(CFG_FAKE_RET1, full64(&mut r));
        c.bus.write32(CFG_UNWIND, if seed % 5 == 0 { 1 } else { 0 });
        let font = F + 0x7000;
        fill(c, &mut r, font, 0x60 / 4);
        c.g[A0][0] = high_bits(&mut r, seed) | font as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | (F + 0x8000) as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        c.g[T0][0] = full64(&mut r);
        c.g[T1][0] = full64(&mut r);
        c.g[T2][0] = full64(&mut r);
        c.g[T3][0] = full64(&mut r);
        for f in [12usize, 13, 14, 15, 16, 17, 18] {
            c.f[f] = r.edge_f32();
        }
        r
    }

    pair_u64!(
        old_font_draw_text_varargs,
        new_font_draw_text_varargs,
        ssx3_ee::s04::f_001dc990__generated,
        a_font_draw_text_varargs
    );

    #[test]
    fn font_draw_text_varargs_boundary() {
        fakes::boundary(
            old_font_draw_text_varargs,
            new_font_draw_text_varargs,
            48,
            &|c, seed| {
                c.pc = 0x001d_c990;
                let _ = varargs_fixture(c, seed, 0x1dc9_90);
            },
        );
    }

    // The aligned wrappers call different targets. Intercept both so a misplaced argument
    // is visible in the saved slots even when the drawing code would ignore it.
    fn aligned_fixture(c: &mut Cpu, seed: u32, salt: u64) {
        varargs_fixture(c, seed, salt);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003929F8),
            fake_centered,
            prev_cell(fake_centered),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_00392B40),
            fake_right,
            prev_cell(fake_right),
        );
    }

    pair_u64!(
        old_font_draw_text_centered_varargs,
        new_font_draw_text_centered_varargs,
        ssx3_ee::s04::f_001dca40__generated,
        a_font_draw_text_centered_varargs
    );

    #[test]
    fn font_draw_text_centered_varargs_boundary() {
        fakes::boundary(
            old_font_draw_text_centered_varargs,
            new_font_draw_text_centered_varargs,
            48,
            &|c, seed| {
                c.pc = 0x001d_ca40;
                aligned_fixture(c, seed, 0x1dca_40);
            },
        );
    }

    pair_u64!(
        old_font_draw_text_right_varargs,
        new_font_draw_text_right_varargs,
        ssx3_ee::s04::f_001dca80__generated,
        a_font_draw_text_right_varargs
    );

    #[test]
    fn font_draw_text_right_varargs_boundary() {
        fakes::boundary(
            old_font_draw_text_right_varargs,
            new_font_draw_text_right_varargs,
            48,
            &|c, seed| {
                c.pc = 0x001d_ca80;
                aligned_fixture(c, seed, 0x1dca_80);
            },
        );
    }

    // --- Font_DrawTextScaledVarargs. -----------------------------------------------------------
    // No branches inside: the two base scales at +0x30/+0x34 are multiplied by f14/f15 with
    // FPU mul, written to +0x38/+0x3c before the call, and the unaligned 8-byte copy from +0x30
    // to +0x38 runs after it through v0; the save area omits the f14 slot (old body leaves it
    // untouched) and the callee's whole v0 is replaced by the copied doubleword (unless the call
    // unwinds, which returns before the copy). Odd seeds use a 4-mod-8 object address to exercise
    // ldl/ldr + sdl/sdr.

    pair_u64!(
        old_font_draw_text_scaled_varargs,
        new_font_draw_text_scaled_varargs,
        ssx3_ee::s04::f_001dc9d0__generated,
        a_font_draw_text_scaled_varargs
    );

    #[test]
    fn font_draw_text_scaled_varargs_boundary() {
        fakes::boundary(
            old_font_draw_text_scaled_varargs,
            new_font_draw_text_scaled_varargs,
            64,
            &|c, seed| {
                c.pc = 0x001d_c9d0;
                let mut r = fakes::machine(c, seed, 0x1dc9_d0, 0);
                arm(c);
                clear(c, JOURNAL, 0x100 / 4);
                c.bus.write64(CFG_FAKE_RET0, full64(&mut r));
                c.bus.write64(CFG_FAKE_RET1, full64(&mut r));
                c.bus.write32(CFG_UNWIND, if seed % 5 == 0 { 1 } else { 0 });
                let base = F + 0x7000;
                let obj = base + if seed % 2 == 0 { 0 } else { 4 };
                fill(c, &mut r, obj, 0x40 / 4);
                c.bus.write32(obj + FONT_SCALE_BASE, r.edge_f32());
                c.bus.write32(obj + FONT_SCALE_BASE + 4, r.edge_f32());
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
                c.g[T1][0] = full64(&mut r);
                c.g[T2][0] = full64(&mut r);
                c.g[T3][0] = full64(&mut r);
                for f in [12usize, 13, 14, 15, 16, 17, 18] {
                    c.f[f] = r.edge_f32();
                }
            },
        );
    }
}
