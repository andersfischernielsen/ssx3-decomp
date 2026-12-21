//! `uitext_4` (ui), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uitext-4`): the 2D tiled/wipe/sprite quad draws through the renderer.
//!
//! The element fields (`+0` texture id, `+0xc` top v, `+0x10` left u, `+0x14` right u,
//! `+0x18` bottom v), the graphics manager chain (`gp-0x854` -> `+0xe84` draw state, whose
//! texture id at `+0x10` is written as a halfword), the 2D context (`gp-0x844`) and the stack
//! buffers handed to the legacy renderer calls stay in guest RAM at their real layouts, reached
//! through the named offsets below. `Render2D_DrawQuad*Xform` calls pass the rect, uv and matrix
//! pointers to the legacy draw functions by address with whole 64-bit call lanes; the draw
//! functions are reached through their override slots, so the boundary fixtures' gated fakes
//! see both sides.
//!
//! Floats: tile widths/heights, tile/uv positions, the wipe fill cut (`1 - fill`, `1 - k`,
//! the scaled rect height and top v), the vertex colour conversions (`cvt.w.s`) and the
//! `(float)nx` / `(float)ny` comparisons all use [`FpuF32`] in the generated bodies' operation
//! order. `Render2D_DrawWipeQuad` leaves `f12 = (1 - fill) * (bottom - top)` at its draw call;
//! the other two leave the incoming `f12`/`f13` untouched, as the old bodies do.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers; event
//! back-edge timing (native code charges no cycles); uninitialised vertex position/padding
//! words; stale argument registers for callees that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DRAW_QUAD: u32 = 0x0038_e118;
const DRAW_QUAD_ROT90: u32 = 0x0038_e200;
const DRAW_QUAD_XFORM: u32 = 0x0038_e2e8;
const DRAW_QUAD_ROT90_XFORM: u32 = 0x0038_e468;
const DRAW_UV_XFORM: u32 = 0x0038_e880;
const DRAW_UV_ROT_XFORM: u32 = 0x0038_ea60;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp - 0x854`: the graphics manager (`GrMan`); `+0xe84`: the current draw state.
const GP_GRMAN: u32 = 0x854;
const GRMAN_DRAWSTATE: u32 = 0xe84;
const DRAWSTATE_TEXID: u32 = 0x10;

/// `gp - 0x844`: the 2D renderer context passed as `a0` to every draw call.
const GP_G2D: u32 = 0x844;

/// Texture element fields (`sSprite_2BC8` / `sSprite_2A00` / `sSprite_2220`).
const ELEM_TEX: u32 = 0x00;
const ELEM_TOP: u32 = 0x0c;
const ELEM_LEFT: u32 = 0x10;
const ELEM_RIGHT: u32 = 0x14;
const ELEM_BOTTOM: u32 = 0x18;

/// Rect `{x, y, w, h}` (also the uv rect `{u, v, du, dv}`) word offsets.
const RECT_X: u32 = 0x00;
const RECT_Y: u32 = 0x04;
const RECT_W: u32 = 0x08;
const RECT_H: u32 = 0x0c;

/// A quad vertex (`tBxVertex` / `sQuadVtx`, stride 0x30):
/// `s, t, q, pad, r, g, b, a, pad, pos[4]` words.
const VERT_STRIDE: u32 = 0x30;
const VERT_S: u32 = 0x00;
const VERT_T: u32 = 0x04;
const VERT_Q: u32 = 0x08;
const VERT_R: u32 = 0x10;
const VERT_G: u32 = 0x14;
const VERT_B: u32 = 0x18;
const VERT_A: u32 = 0x1c;

/// The 3x3 transform is nine floats (`0x24` bytes); the colour is `{a, r, g, b}`.
const MATRIX_BYTES: u32 = 0x24;

/// Vertex colour conversion constants.
const ALPHA_SCALE: u32 = 0x4300_0000; // 128.0f
const RGB_SCALE: u32 = 0x437f_0000; // 255.0f
const ONE_BITS: u32 = 0x3f80_0000; // 1.0f

/// Stack frame sizes and buffer offsets of the old bodies.
const FRAME_TILED: u32 = 0x240;
const FRAME_WIPE: u32 = 0xf0;
const FRAME_SPRITE: u32 = 0x120;

const TILED_RECT: u32 = 0x00;
const TILED_MATRIX: u32 = 0x10;
const TILED_COLOUR: u32 = 0x40;
const TILED_VERTS: u32 = 0x50;
const TILED_DST: u32 = 0x110;
const TILED_UV: u32 = 0x120;

const WIPE_RECT: u32 = 0x00;
const WIPE_COLOUR: u32 = 0x10;
const WIPE_VERTS: u32 = 0x20;

const SPRITE_RECT: u32 = 0x00;
const SPRITE_MATRIX: u32 = 0x10;
const SPRITE_COLOUR: u32 = 0x40;
const SPRITE_VERTS: u32 = 0x50;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn read_fpu(c: &mut Cpu, addr: u32) -> FpuF32 {
    FpuF32(c.bus.read32(addr))
}

#[inline]
fn write_fpu(c: &mut Cpu, addr: u32, v: FpuF32) {
    c.bus.write32(addr, v.0);
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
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

/// `ldl`/`ldr` x2 + `sdl`/`sdr` x2: copy 16 unaligned bytes (both reads before both writes).
fn copy_unaligned16(c: &mut Cpu, src: u32, dst: u32) {
    let lo = Addr(src).read_u64_unaligned(c);
    let hi = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, lo);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, hi);
}

/// Copy the 3x3 matrix: four unaligned doublewords, then the ninth word through a plain `lw`/`sw`.
fn copy_matrix(c: &mut Cpu, src: u32, dst: u32) {
    let w0 = Addr(src).read_u64_unaligned(c);
    let w1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let w2 = Addr(src.wrapping_add(16)).read_u64_unaligned(c);
    let w3 = Addr(src.wrapping_add(24)).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, w0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(dst.wrapping_add(16)).write_u64_unaligned(c, w2);
    Addr(dst.wrapping_add(24)).write_u64_unaligned(c, w3);
    let last = c.lw(src.wrapping_add(MATRIX_BYTES - 4));
    c.sw(dst.wrapping_add(MATRIX_BYTES - 4), last);
}

/// Select the element's texture as texture 0 of the current draw state (`sh` keeps the low 16
/// bits of the element's `+0` word; the reads happen in the old bodies' order).
fn write_texid(c: &mut Cpu, elem: u32) {
    let gp = c.g[GP][0] as u32;
    let grman = c.lw(gp.wrapping_sub(GP_GRMAN)) as u32;
    let tex = c.lw(elem.wrapping_add(ELEM_TEX));
    let drawstate = c.lw(grman.wrapping_add(GRMAN_DRAWSTATE)) as u32;
    c.sh(drawstate.wrapping_add(DRAWSTATE_TEXID), tex);
}

/// `lw(gp - 0x844)`: the 2D renderer context (read fresh before every draw call).
fn g2d(c: &mut Cpu) -> u64 {
    let gp = c.g[GP][0] as u32;
    c.lw(gp.wrapping_sub(GP_G2D))
}

/// Write a rect `{x, y, w, h}` into the scratch buffer at `at`.
fn put_rect(c: &mut Cpu, at: u32, x: FpuF32, y: FpuF32, w: FpuF32, h: FpuF32) {
    write_fpu(c, at.wrapping_add(RECT_X), x);
    write_fpu(c, at.wrapping_add(RECT_Y), y);
    write_fpu(c, at.wrapping_add(RECT_W), w);
    write_fpu(c, at.wrapping_add(RECT_H), h);
}

/// Write a uv rect `{u, v, du, dv}` into the scratch buffer at `at`.
fn put_uv(c: &mut Cpu, at: u32, u: FpuF32, v: FpuF32, du: FpuF32, dv: FpuF32) {
    write_fpu(c, at.wrapping_add(RECT_X), u);
    write_fpu(c, at.wrapping_add(RECT_Y), v);
    write_fpu(c, at.wrapping_add(RECT_W), du);
    write_fpu(c, at.wrapping_add(RECT_H), dv);
}

/// Fill the four quad vertices' colour fields and `q = 1.0` from the colour copy at `colour`
/// (in the old loop's order: alpha, red, green, `q`, blue for each vertex).
fn build_vertex_colours(c: &mut Cpu, verts: u32, colour: u32) {
    let alpha_scale = FpuF32(ALPHA_SCALE);
    let rgb_scale = FpuF32(RGB_SCALE);
    for i in 0..4u32 {
        let v = verts.wrapping_add(i * VERT_STRIDE);
        let a = (read_fpu(c, colour) * alpha_scale).to_i32() as u32;
        c.bus.write32(v.wrapping_add(VERT_A), a);
        let r = read_fpu(c, colour.wrapping_add(4));
        let r = (r * rgb_scale).to_i32() as u32;
        c.bus.write32(v.wrapping_add(VERT_R), r);
        let g = read_fpu(c, colour.wrapping_add(8));
        let g = (g * rgb_scale).to_i32() as u32;
        c.bus.write32(v.wrapping_add(VERT_G), g);
        c.bus.write32(v.wrapping_add(VERT_Q), ONE_BITS);
        let b = read_fpu(c, colour.wrapping_add(12));
        let b = (b * rgb_scale).to_i32() as u32;
        c.bus.write32(v.wrapping_add(VERT_B), b);
    }
}

/// Store the four vertices' `s`/`t` pairs in corner order `(left,top), (right,top),
/// (left,bottom), (right,bottom)`.
fn put_quad_uv(c: &mut Cpu, verts: u32, left: FpuF32, right: FpuF32, top: FpuF32, bottom: FpuF32) {
    write_fpu(c, verts.wrapping_add(VERT_S), left);
    write_fpu(c, verts.wrapping_add(VERT_T), top);
    write_fpu(c, verts.wrapping_add(VERT_STRIDE + VERT_S), right);
    write_fpu(c, verts.wrapping_add(VERT_STRIDE + VERT_T), top);
    write_fpu(c, verts.wrapping_add(2 * VERT_STRIDE + VERT_S), left);
    write_fpu(c, verts.wrapping_add(2 * VERT_STRIDE + VERT_T), bottom);
    write_fpu(c, verts.wrapping_add(3 * VERT_STRIDE + VERT_S), right);
    write_fpu(c, verts.wrapping_add(3 * VERT_STRIDE + VERT_T), bottom);
}

/// Draw one transformed uv quad: `(g2d, verts, dst, uv, matrix)`.
fn call_quad_uv(c: &mut Cpu, target: u32, verts: u32, dst: u32, uv: u32, matrix: u32) -> R<()> {
    let ctx = g2d(c);
    call_full(
        c,
        target,
        [
            ctx,
            sx(verts) as u64,
            sx(dst) as u64,
            sx(uv) as u64,
            sx(matrix) as u64,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

/// Draw one transformed quad without a uv rect: `(g2d, verts, rect, matrix)`.
fn call_quad_xform(c: &mut Cpu, target: u32, verts: u32, rect: u32, matrix: u32) -> R<()> {
    let ctx = g2d(c);
    call_full(
        c,
        target,
        [
            ctx,
            sx(verts) as u64,
            sx(rect) as u64,
            sx(matrix) as u64,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

/// Draw one plain quad: `(g2d, verts, rect)`.
fn call_quad(c: &mut Cpu, target: u32, verts: u32, rect: u32) -> R<()> {
    let ctx = g2d(c);
    call_full(
        c,
        target,
        [ctx, sx(verts) as u64, sx(rect) as u64, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Render2D_DrawTiledSpriteXform (0x3a2bc8). ------------------------------------------------

/// `void Render2D_DrawTiledSpriteXform(Element* el, Rect* dst, Mat* xform, Colour* col,
/// float tx, float ty, int flags)` (0x3a2bc8, `cTextureElement_renderRotTiled`): set the
/// element's texture in the draw state, then (when `tx > 0` and `ty > 0`) draw
/// `floor(tx) x floor(ty)` whole tiles of `dst.w / tx` by `dst.h / ty` plus the fractional
/// right column and bottom row, through `Render2D_DrawQuadUVRot90Xform` (flags bit 2) or
/// `Render2D_DrawQuadUVXform`, each tile's rect and uv built on the scratch stack.
pub fn render2d_draw_tiled_sprite_xform(
    c: &mut Cpu,
    element: u64,
    dest: u64,
    transform: u64,
    colour: u64,
    flags: u64,
    tx: FpuF32,
    ty: FpuF32,
) -> R<()> {
    let elem = element as u32;
    let dst_src = dest as u32;
    let xf_src = transform as u32;
    let col_src = colour as u32;
    with_stack(c, FRAME_TILED, |c, frame| {
        copy_unaligned16(c, dst_src, frame.wrapping_add(TILED_RECT));
        copy_matrix(c, xf_src, frame.wrapping_add(TILED_MATRIX));
        copy_unaligned16(c, col_src, frame.wrapping_add(TILED_COLOUR));
        write_texid(c, elem);
        let rect_at = frame.wrapping_add(TILED_RECT);
        let x0 = read_fpu(c, rect_at.wrapping_add(RECT_X));
        let y0 = read_fpu(c, rect_at.wrapping_add(RECT_Y));
        let rect_w = read_fpu(c, rect_at.wrapping_add(RECT_W));
        let rect_h = read_fpu(c, rect_at.wrapping_add(RECT_H));
        let mut top_v = read_fpu(c, elem.wrapping_add(ELEM_TOP));
        let mut bottom_v = read_fpu(c, elem.wrapping_add(ELEM_BOTTOM));
        let mut left_u = read_fpu(c, elem.wrapping_add(ELEM_LEFT));
        let mut right_u = read_fpu(c, elem.wrapping_add(ELEM_RIGHT));
        if tx.le(FpuF32::ZERO) {
            return Ok(());
        }
        if ty.le(FpuF32::ZERO) {
            return Ok(());
        }
        let tile_w = rect_w.div(tx);
        let tile_h = rect_h.div(ty);
        if flags & 1 != 0 {
            left_u = right_u;
            right_u = read_fpu(c, elem.wrapping_add(ELEM_LEFT));
        }
        if flags & 2 != 0 {
            top_v = bottom_v;
            bottom_v = read_fpu(c, elem.wrapping_add(ELEM_TOP));
        }
        let nx = tx.to_i32();
        let ny = ty.to_i32();
        let float_nx = FpuF32::from_i32(nx);
        let float_ny = FpuF32::from_i32(ny);
        let verts = frame.wrapping_add(TILED_VERTS);
        let colour_at = frame.wrapping_add(TILED_COLOUR);
        let dst_at = frame.wrapping_add(TILED_DST);
        let uv_at = frame.wrapping_add(TILED_UV);
        let matrix_at = frame.wrapping_add(TILED_MATRIX);
        build_vertex_colours(c, verts, colour_at);
        let rot = flags & 4 != 0;
        let mut y = y0;
        let mut j: i64 = 0;
        while j < ny as i64 {
            let mut x = x0;
            let y_next = y + tile_h;
            if nx > 0 {
                let mut remaining = nx;
                if rot {
                    let du = right_u - left_u;
                    let dv = bottom_v - top_v;
                    while remaining > 0 {
                        put_rect(c, dst_at, x, y, tile_w, tile_h);
                        put_uv(c, uv_at, left_u, top_v, du, dv);
                        x = x + tile_w;
                        call_quad_uv(c, DRAW_UV_ROT_XFORM, verts, dst_at, uv_at, matrix_at)?;
                        remaining -= 1;
                    }
                } else {
                    let du = right_u - left_u;
                    let dv = bottom_v - top_v;
                    while remaining > 0 {
                        put_rect(c, dst_at, x, y, tile_w, tile_h);
                        put_uv(c, uv_at, left_u, top_v, du, dv);
                        x = x + tile_w;
                        call_quad_uv(c, DRAW_UV_XFORM, verts, dst_at, uv_at, matrix_at)?;
                        remaining -= 1;
                    }
                }
            }
            if !float_nx.eq_s(tx) {
                let tx_frac = tx - float_nx;
                let rem_w = (x0 + rect_w) - x;
                if rot {
                    let dv = bottom_v - top_v;
                    let dv_frac = dv * tx_frac;
                    let top_new = top_v + dv_frac;
                    let vh = top_new - top_v;
                    let du = right_u - left_u;
                    put_rect(c, dst_at, x, y, rem_w, tile_h);
                    put_uv(c, uv_at, left_u, top_v, du, vh);
                    call_quad_uv(c, DRAW_UV_ROT_XFORM, verts, dst_at, uv_at, matrix_at)?;
                } else {
                    let du = right_u - left_u;
                    let du_frac = du * tx_frac;
                    let left_new = left_u + du_frac;
                    let uw = left_new - left_u;
                    let dv = bottom_v - top_v;
                    put_rect(c, dst_at, x, y, rem_w, tile_h);
                    put_uv(c, uv_at, left_u, top_v, uw, dv);
                    call_quad_uv(c, DRAW_UV_XFORM, verts, dst_at, uv_at, matrix_at)?;
                }
            }
            y = y_next;
            j += 1;
        }
        if !float_ny.eq_s(ty) {
            let mut x = x0;
            if rot {
                let d_ty = ty - float_ny;
                let one_minus = FpuF32::ONE - d_ty;
                let du = right_u - left_u;
                let scaled = du * one_minus;
                let full_bottom = y0 + rect_h;
                let u0b = left_u + scaled;
                let hh = full_bottom - y;
                let dv = bottom_v - top_v;
                let uw = right_u - u0b;
                if nx > 0 {
                    let mut remaining = nx;
                    while remaining > 0 {
                        put_rect(c, dst_at, x, y, tile_w, hh);
                        put_uv(c, uv_at, u0b, top_v, uw, dv);
                        x = x + tile_w;
                        call_quad_uv(c, DRAW_UV_ROT_XFORM, verts, dst_at, uv_at, matrix_at)?;
                        remaining -= 1;
                    }
                }
                if !float_nx.eq_s(tx) {
                    let tx_frac = tx - float_nx;
                    let dv_frac = dv * tx_frac;
                    let bottom_new = top_v + dv_frac;
                    let vh = bottom_new - top_v;
                    let rem_w = (x0 + rect_w) - x;
                    put_rect(c, dst_at, x, y, rem_w, hh);
                    put_uv(c, uv_at, u0b, top_v, uw, vh);
                    call_quad_uv(c, DRAW_UV_ROT_XFORM, verts, dst_at, uv_at, matrix_at)?;
                }
            } else {
                let d_ty = ty - float_ny;
                let dv = bottom_v - top_v;
                let full_bottom = y0 + rect_h;
                let dv_frac = dv * d_ty;
                let hh = full_bottom - y;
                let v1b = top_v + dv_frac;
                let vh = v1b - top_v;
                if nx > 0 {
                    let du = right_u - left_u;
                    let mut remaining = nx;
                    while remaining > 0 {
                        put_rect(c, dst_at, x, y, tile_w, hh);
                        put_uv(c, uv_at, left_u, top_v, du, vh);
                        x = x + tile_w;
                        call_quad_uv(c, DRAW_UV_XFORM, verts, dst_at, uv_at, matrix_at)?;
                        remaining -= 1;
                    }
                }
                if !float_nx.eq_s(tx) {
                    let tx_frac = tx - float_nx;
                    let du = right_u - left_u;
                    let du_frac = du * tx_frac;
                    let left_new = left_u + du_frac;
                    let uw = left_new - left_u;
                    let rem_w = (x0 + rect_w) - x;
                    put_rect(c, dst_at, x, y, rem_w, hh);
                    put_uv(c, uv_at, left_u, top_v, uw, vh);
                    call_quad_uv(c, DRAW_UV_XFORM, verts, dst_at, uv_at, matrix_at)?;
                }
            }
        }
        Ok(())
    })
}

// --- Render2D_DrawWipeQuad (0x3a2220). --------------------------------------------------------

/// `void Render2D_DrawWipeQuad(Element* e, Rect* rect, Colour* col, int flags, float fill)`
/// (0x3a2220, `cTextureElement::render2`): draw the bottom `fill` part of the element as one
/// quad (rect y/h and top v cut by `1 - fill`), tinted `col`, through
/// `Render2D_DrawQuadRot90` (flags bit 2) or `Render2D_DrawQuad`.
pub fn render2d_draw_wipe_quad(
    c: &mut Cpu,
    element: u64,
    rect: u64,
    colour: u64,
    flags: u64,
    fill: FpuF32,
) -> R<()> {
    let elem = element as u32;
    let rect_src = rect as u32;
    let col_src = colour as u32;
    let rot = flags & 4 != 0;
    with_stack(c, FRAME_WIPE, |c, frame| {
        copy_unaligned16(c, rect_src, frame.wrapping_add(WIPE_RECT));
        let k = FpuF32::ONE - fill;
        copy_unaligned16(c, col_src, frame.wrapping_add(WIPE_COLOUR));
        let one_minus_k = FpuF32::ONE - k;
        write_texid(c, elem);
        let rect_at = frame.wrapping_add(WIPE_RECT);
        let top0 = read_fpu(c, elem.wrapping_add(ELEM_TOP));
        let bottom = read_fpu(c, elem.wrapping_add(ELEM_BOTTOM));
        let rect_h0 = read_fpu(c, rect_at.wrapping_add(RECT_H));
        let dv = bottom - top0;
        let rect_y0 = read_fpu(c, rect_at.wrapping_add(RECT_Y));
        let k_h = k * rect_h0;
        let right = read_fpu(c, elem.wrapping_add(ELEM_RIGHT));
        let h_new = rect_h0 * one_minus_k;
        let left = read_fpu(c, elem.wrapping_add(ELEM_LEFT));
        let k_dv = k * dv;
        let y_new = rect_y0 + k_h;
        write_fpu(c, rect_at.wrapping_add(RECT_H), h_new);
        let top = top0 + k_dv;
        write_fpu(c, rect_at.wrapping_add(RECT_Y), y_new);
        let verts = frame.wrapping_add(WIPE_VERTS);
        let colour_at = frame.wrapping_add(WIPE_COLOUR);
        build_vertex_colours(c, verts, colour_at);
        put_quad_uv(c, verts, left, right, top, bottom);
        c.f[12] = k_dv.0;
        let target = if rot { DRAW_QUAD_ROT90 } else { DRAW_QUAD };
        call_quad(c, target, verts, frame)?;
        Ok(())
    })
}

// --- Render2D_DrawSpriteXform (0x3a2a00). ------------------------------------------------------

/// `void Render2D_DrawSpriteXform(Element* e, Rect* rect, Mat* xform, Colour* col, int flags)`
/// (0x3a2a00, `cTextureElement::renderRot`): draw the element as one transformed quad, with
/// flags bit 0/1 swapping the element's u/v pairs and bit 2 selecting
/// `Render2D_DrawQuadRot90Xform` over `Render2D_DrawQuadXform`.
pub fn render2d_draw_sprite_xform(
    c: &mut Cpu,
    element: u64,
    rect: u64,
    transform: u64,
    colour: u64,
    flags: u64,
) -> R<()> {
    let elem = element as u32;
    let rect_src = rect as u32;
    let xf_src = transform as u32;
    let col_src = colour as u32;
    with_stack(c, FRAME_SPRITE, |c, frame| {
        copy_unaligned16(c, rect_src, frame.wrapping_add(SPRITE_RECT));
        copy_matrix(c, xf_src, frame.wrapping_add(SPRITE_MATRIX));
        copy_unaligned16(c, col_src, frame.wrapping_add(SPRITE_COLOUR));
        write_texid(c, elem);
        let mut top_v = read_fpu(c, elem.wrapping_add(ELEM_TOP));
        let mut bottom_v = read_fpu(c, elem.wrapping_add(ELEM_BOTTOM));
        let mut left_u = read_fpu(c, elem.wrapping_add(ELEM_LEFT));
        let mut right_u = read_fpu(c, elem.wrapping_add(ELEM_RIGHT));
        if flags & 1 != 0 {
            left_u = right_u;
            right_u = read_fpu(c, elem.wrapping_add(ELEM_LEFT));
        }
        if flags & 2 != 0 {
            top_v = bottom_v;
            bottom_v = read_fpu(c, elem.wrapping_add(ELEM_TOP));
        }
        let verts = frame.wrapping_add(SPRITE_VERTS);
        let colour_at = frame.wrapping_add(SPRITE_COLOUR);
        build_vertex_colours(c, verts, colour_at);
        put_quad_uv(c, verts, left_u, right_u, top_v, bottom_v);
        let rot = flags & 4 != 0;
        let target = if rot {
            DRAW_QUAD_ROT90_XFORM
        } else {
            DRAW_QUAD_XFORM
        };
        call_quad_xform(
            c,
            target,
            verts,
            frame.wrapping_add(SPRITE_RECT),
            frame.wrapping_add(SPRITE_MATRIX),
        )?;
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_render2d_draw_tiled_sprite_xform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let tx = FpuF32(c.f[12]);
    let ty = FpuF32(c.f[13]);
    let r = render2d_draw_tiled_sprite_xform(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        tx,
        ty,
    );
    done_void(c, ra, r);
}

fn a_render2d_draw_wipe_quad(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fill = FpuF32(c.f[12]);
    let r = render2d_draw_wipe_quad(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3), fill);
    done_void(c, ra, r);
}

fn a_render2d_draw_sprite_xform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = render2d_draw_sprite_xform(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_2bc8,
        a_render2d_draw_tiled_sprite_xform,
        "Render2D_DrawTiledSpriteXform",
    ),
    (
        0x003a_2220,
        a_render2d_draw_wipe_quad,
        "Render2D_DrawWipeQuad",
    ),
    (
        0x003a_2a00,
        a_render2d_draw_sprite_xform,
        "Render2D_DrawSpriteXform",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uitext_4`).
    const GATE: u32 = DATA + 0x40f0;
    const MAGIC: u32 = 0x5e28_0012;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const LOG_N: u32 = F + 0x20;
    const UNWIND_AT: u32 = F + 0x24;

    const ELEM: u32 = F + 0x1000;
    const RECT: u32 = F + 0x1100;
    const MAT: u32 = F + 0x1200;
    const COL: u32 = F + 0x1300;
    const GRMAN: u32 = F + 0x2000;
    const DRAWSTATE: u32 = F + 0x3000;
    const G2D: u32 = F + 0x4000;
    const LOG: u32 = F + 0x8000;
    const LOG_STRIDE: u32 = 0xc0;

    fn base_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(LOG_N, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        arm(c);
        r
    }

    fn flt(r: &mut Rng, seed: u32) -> u32 {
        if seed % 5 == 0 {
            r.edge_f32()
        } else {
            r.f32(100.0)
        }
    }

    fn sprite_data(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write32(GAME_GP.wrapping_sub(0x854), GRMAN);
        c.bus.write32(GRMAN + 0xe84, DRAWSTATE);
        fill(c, r, DRAWSTATE, 0x40 / 4);
        c.bus.write32(GAME_GP.wrapping_sub(0x844), G2D);
        fill(c, r, ELEM, 0x20 / 4);
        c.bus.write32(ELEM, r.next_u32());
        for off in [0xcu32, 0x10, 0x14, 0x18] {
            let v = flt(r, seed);
            c.bus.write32(ELEM + off, v);
        }
        for i in 0..4u32 {
            let v = flt(r, seed);
            c.bus.write32(RECT + 4 * i, v);
        }
        for i in 0..4u32 {
            let v = flt(r, seed);
            c.bus.write32(COL + 4 * i, v);
        }
        for i in 0..9u32 {
            let v = r.next_u32();
            c.bus.write32(MAT + 4 * i, v);
        }
        c.g[A0][0] = sx(ELEM);
        c.g[A1][0] = sx(RECT);
    }

    // --- Gated fake draw callees. --------------------------------------------------------------

    fn log_words(c: &mut Cpu, p: u32, src: u32, n: u32) {
        for i in 0..n {
            let w = c.bus.read32(src.wrapping_add(4 * i));
            c.bus.write32(p.wrapping_add(4 * i), w);
        }
    }

    /// Log the four vertices' colour fields and q (tiled uv quads take s/t from the uv ptr).
    fn log_vertex_colours(c: &mut Cpu, p: u32, verts: u32) {
        let mut at = p;
        for i in 0..4u32 {
            let v = verts.wrapping_add(i * VERT_STRIDE);
            for off in [VERT_Q, VERT_R, VERT_G, VERT_B, VERT_A] {
                let w = c.bus.read32(v.wrapping_add(off));
                c.bus.write32(at, w);
                at += 4;
            }
        }
    }

    /// Log the four vertices' `s, t, q, r, g, b, a` fields.
    fn log_vertices_uv(c: &mut Cpu, p: u32, verts: u32) {
        let mut at = p;
        for i in 0..4u32 {
            let v = verts.wrapping_add(i * VERT_STRIDE);
            for off in [VERT_S, VERT_T, VERT_Q, VERT_R, VERT_G, VERT_B, VERT_A] {
                let w = c.bus.read32(v.wrapping_add(off));
                c.bus.write32(at, w);
                at += 4;
            }
        }
    }

    fn finish_fake(c: &mut Cpu, target: u32, n: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | ((n & 0xff) << 4);
        }
    }

    fn fake_tiled_common(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(LOG_N);
        c.bus.write32(LOG_N, n + 1);
        let p = LOG + n * LOG_STRIDE;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let a3 = c.g[A3][0] as u32;
        let t0 = c.g[T0][0] as u32;
        log_vertex_colours(c, p, a1);
        log_words(c, p + 0x50, a2, 4);
        log_words(c, p + 0x60, a3, 4);
        log_words(c, p + 0x70, t0, 9);
        finish_fake(c, target, n);
    }

    fn fake_wipe_common(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(LOG_N);
        c.bus.write32(LOG_N, n + 1);
        let p = LOG + n * LOG_STRIDE;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        log_vertices_uv(c, p, a1);
        log_words(c, p + 0x70, a2, 4);
        finish_fake(c, target, n);
    }

    fn fake_sprite_common(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(LOG_N);
        c.bus.write32(LOG_N, n + 1);
        let p = LOG + n * LOG_STRIDE;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let a3 = c.g[A3][0] as u32;
        log_vertices_uv(c, p, a1);
        log_words(c, p + 0x70, a2, 4);
        log_words(c, p + 0x80, a3, 9);
        finish_fake(c, target, n);
    }

    fn fake_draw_quad(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_quad),
                ssx3_ee::s12::f_0038e118__generated,
            );
        }
        fake_wipe_common(c, 0x0038_e118);
    }

    fn fake_draw_quad_rot90(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_quad_rot90),
                ssx3_ee::s12::f_0038e200__generated,
            );
        }
        fake_wipe_common(c, 0x0038_e200);
    }

    fn fake_draw_quad_xform(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_quad_xform),
                ssx3_ee::s12::f_0038e2e8__generated,
            );
        }
        fake_sprite_common(c, 0x0038_e2e8);
    }

    fn fake_draw_quad_rot90_xform(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_quad_rot90_xform),
                ssx3_ee::s12::f_0038e468__generated,
            );
        }
        fake_sprite_common(c, 0x0038_e468);
    }

    fn fake_draw_uv_xform(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_uv_xform),
                ssx3_ee::s12::f_0038e880__generated,
            );
        }
        fake_tiled_common(c, 0x0038_e880);
    }

    fn fake_draw_uv_rot_xform(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_uv_rot_xform),
                ssx3_ee::s12::f_0038ea60__generated,
            );
        }
        fake_tiled_common(c, 0x0038_ea60);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038E118),
                fake_draw_quad,
                prev_cell(fake_draw_quad),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038E200),
                fake_draw_quad_rot90,
                prev_cell(fake_draw_quad_rot90),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038E2E8),
                fake_draw_quad_xform,
                prev_cell(fake_draw_quad_xform),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038E468),
                fake_draw_quad_rot90_xform,
                prev_cell(fake_draw_quad_rot90_xform),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038E880),
                fake_draw_uv_xform,
                prev_cell(fake_draw_uv_xform),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038EA60),
                fake_draw_uv_rot_xform,
                prev_cell(fake_draw_uv_rot_xform),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Render2D_DrawTiledSpriteXform. --------------------------------------------------------
    // Branches: tx <= 0 and ty <= 0 early returns; w/h division; flags bit 0/1 uv flips; flags
    // bit 2 rotated vs plain; nx <= 0 and positive; ny == 0, positive and fractional; whole tiles,
    // fractional right column in full rows and in the fractional bottom row; every call unwinds
    // at each of the 16 call indices for both quad kinds in the final unwind seeds. Not reached:
    // event back-edge delivery (events are off at 60 Hz).

    fn tiled_setup(c: &mut Cpu, seed: u32) {
        let mut r = base_fixture(c, seed, 0x003a_2bc8);
        sprite_data(c, &mut r, seed);
        const COUNTS: [f32; 7] = [-1.0, 0.0, 0.5, 1.0, 1.5, 2.5, 3.25];
        const NORMAL: u32 = 392;
        let (tx_i, ty_i, flag_i, unwind) = if seed < NORMAL {
            (
                (seed % 7) as usize,
                ((seed / 7) % 7) as usize,
                ((seed / 49) % 8) as usize,
                u32::MAX,
            )
        } else {
            let e = seed - NORMAL;
            (6, 6, (e / 16) as usize, e % 16)
        };
        let noise = if seed % 3 == 0 {
            0
        } else {
            (r.next_u32() as u64) & !7
        };
        c.g[T0][0] = noise | flag_i as u64;
        c.f[12] = COUNTS[tx_i].to_bits();
        c.f[13] = COUNTS[ty_i].to_bits();
        c.g[A2][0] = sx(MAT);
        c.g[A3][0] = sx(COL);
        c.bus.write32(UNWIND_AT, unwind);
        c.pc = 0x003a_2bc8;
    }

    fn old_tiled(c: &mut Cpu) {
        ssx3_ee::s13::f_003a2bc8__generated(c);
    }

    fn new_tiled(c: &mut Cpu) {
        a_render2d_draw_tiled_sprite_xform(c);
    }

    #[test]
    fn render2d_draw_tiled_sprite_xform_boundary() {
        fakes::boundary(old_tiled, new_tiled, 520, &|c, seed| {
            tiled_setup(c, seed);
        });
    }

    // --- Render2D_DrawWipeQuad. -----------------------------------------------------------------
    // Branches: flags bit 2 rotated vs plain and the other flag bits/high word ignored; fill
    // fractions 0, 0.25, 0.5, 1, 1.5, -0.5 and float edge cases; both draw call sites unwind.

    fn wipe_setup(c: &mut Cpu, seed: u32) {
        let mut r = base_fixture(c, seed, 0x003a_2220);
        sprite_data(c, &mut r, seed);
        c.g[A2][0] = sx(COL);
        let fills = [0.0f32, 0.25, 0.5, 1.0, 1.5, -0.5];
        let (fill_bits, flags_low, unwind) = if seed < 256 {
            let fill_bits = match seed % 8 {
                0..=5 => fills[(seed % 6) as usize].to_bits(),
                _ => r.edge_f32(),
            };
            let flag_i = ((seed / 8) % 8) as u64;
            (fill_bits, flag_i, u32::MAX)
        } else {
            let fill_bits = fills[((seed - 256) % 6) as usize].to_bits();
            let flag_i = if seed % 2 == 0 { 4 } else { 0 };
            (fill_bits, flag_i, 0)
        };
        let noise = if seed % 3 == 0 {
            0
        } else {
            (r.next_u32() as u64) & !7
        };
        c.g[A3][0] = noise | flags_low;
        c.f[12] = fill_bits;
        c.f[13] = r.next_u32();
        c.bus.write32(UNWIND_AT, unwind);
        c.pc = 0x003a_2220;
    }

    fn old_wipe(c: &mut Cpu) {
        ssx3_ee::s13::f_003a2220__generated(c);
    }

    fn new_wipe(c: &mut Cpu) {
        a_render2d_draw_wipe_quad(c);
    }

    #[test]
    fn render2d_draw_wipe_quad_boundary() {
        fakes::boundary(old_wipe, new_wipe, 288, &|c, seed| {
            wipe_setup(c, seed);
        });
    }

    // --- Render2D_DrawSpriteXform. --------------------------------------------------------------
    // Branches: all eight combinations of flip-u, flip-v and rotated vs plain quads, with random
    // high flag words; both draw call sites unwind in the final seeds.

    fn sprite_setup(c: &mut Cpu, seed: u32) {
        let mut r = base_fixture(c, seed, 0x003a_2a00);
        sprite_data(c, &mut r, seed);
        c.g[A2][0] = sx(MAT);
        c.g[A3][0] = sx(COL);
        let (flags, unwind) = if seed < 256 {
            let base = (seed % 8) as u64;
            let noise = if seed % 3 == 0 {
                0
            } else {
                (r.next_u32() as u64) & !7
            };
            (noise | base, u32::MAX)
        } else {
            (if seed % 2 == 0 { 4 } else { 0 }, 0)
        };
        c.g[T0][0] = flags;
        c.bus.write32(UNWIND_AT, unwind);
        c.pc = 0x003a_2a00;
    }

    fn old_sprite(c: &mut Cpu) {
        ssx3_ee::s13::f_003a2a00__generated(c);
    }

    fn new_sprite(c: &mut Cpu) {
        a_render2d_draw_sprite_xform(c);
    }

    #[test]
    fn render2d_draw_sprite_xform_boundary() {
        fakes::boundary(old_sprite, new_sprite, 272, &|c, seed| {
            sprite_setup(c, seed);
        });
    }
}
