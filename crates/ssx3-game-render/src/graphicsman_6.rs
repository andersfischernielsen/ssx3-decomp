//! `graphicsman_6` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-graphicsman-6`): the depth-fog blend and flat-fill packet emitters
//! `PS2GraphicsMan_EmitDepthFogBlend` (0x36b158) and
//! `PS2GraphicsMan_EmitDepthFogFlatFill` (0x36b5e8).
//!
//! Both build a GS packet in the caller's GIF cursor (`*pp`), then advance it. The
//! manager (`PS2GraphicsMan`) stays in guest RAM at its real layout, reached through named
//! offsets: the vtable pointer at `+0x10d8` (the width/height queries are vtable slots 10
//! and 11), the per-view rectangles at `+0x59b0 + view*8` (`x, y, w, h` as four shorts), the
//! Z-buffer/draw framebuffer words at `+0x5a80`/`+0x5a84`, the full-screen scissor at
//! `+0x5900` (four shorts), and the per-view fog records at `+0x6c64 + view*0x20` (the
//! colour floats at `+0x14/+0x18/+0x1c`).
//!
//! The two virtual calls (`cPS2GraphicsMan_GetScreenWidth` 0x395330 and
//! `cPS2GraphicsMan_GetScreenHeight` 0x395350) stay calls by address through `gvcall`, which
//! reads the vtable pointer and the signed slot delta each time and calls with the adjusted
//! receiver.
//!
//! Floats: the flat-fill colour scale (`float * 256.0f`) and its `cvt.w.s` conversion go
//! through [`FpuF32`], whose multiply and truncation are the FPU's (`mul.s`/`cvt.w.s`); its
//! sign-extended 32-bit words feed the RGBAQ packing exactly as the old `mfc1` registers did.
//! Blend does no float arithmetic.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! event back-edge timing in the strip loops (native code charges no cycles, so the 60 Hz
//! boundary fixtures never make an event due), the stale argument registers the old body
//! leaves for the width/height queries, and the dead `-1 < w` false arm (the old body tests a
//! zero-extended `lhu` width against -1, so it always takes the `w` arm). Kernel services:
//! none.

use crate::abi::arg;
use crate::call::{Unwound, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest object fields. ----------------------------------------------------------------------

/// `PS2GraphicsMan`, vtable pointer at the secondary base (`+0x10d8`).
const GM_VPTR: u32 = 0x10d8;
/// Per-view rectangles (`+0x59b0 + view * 8`), four shorts.
const GM_RECTS: u32 = 0x59b0;
const RECT_STRIDE: u32 = 8;
const RECT_X: u32 = 0x00;
const RECT_Y: u32 = 0x02;
const RECT_W: u32 = 0x04;
const RECT_H: u32 = 0x06;
/// Z-buffer page and draw framebuffer page words.
const GM_ZBUF: u32 = 0x5a80;
const GM_FRAME: u32 = 0x5a84;
/// Full-screen scissor (`+0x5900`), four shorts.
const GM_SCISSOR: u32 = 0x5900;
const SCISSOR_X: u32 = 0x00;
const SCISSOR_Y: u32 = 0x02;
const SCISSOR_W: u32 = 0x04;
const SCISSOR_H: u32 = 0x06;
/// Per-view fog colour records (`+0x6c64 + view * 0x20`).
const GM_VIEW_FX: u32 = 0x6c64;
const VIEW_FX_STRIDE: u32 = 0x20;
const FOG_R: u32 = 0x14;
const FOG_G: u32 = 0x18;
const FOG_B: u32 = 0x1c;

/// `cPS2GraphicsMan` vtable slots: screen width and screen height.
const SLOT_SCREEN_WIDTH: u32 = 10;
const SLOT_SCREEN_HEIGHT: u32 = 11;

// --- GIF A+D packet tags (the register id word of each 128-bit entry). -------------------------

const GIF_AD_TAG: u64 = 0x0e;
const TAG_PRIM: u64 = 0x00;
const TAG_RGBAQ: u64 = 0x01;
const TAG_UV: u64 = 0x03;
const TAG_XYZ2: u64 = 0x05;
const TAG_TEX0: u64 = 0x06;
const TAG_TEXA: u64 = 0x14;
const TAG_XYOFFSET: u64 = 0x18;
const TAG_TEXFLUSH: u64 = 0x3f;
const TAG_SCISSOR: u64 = 0x40;
const TAG_ALPHA: u64 = 0x42;
const TAG_TEST: u64 = 0x47;
const TAG_FRAME: u64 = 0x4c;
const TAG_ZBUF: u64 = 0x4e;

// --- Helpers. ----------------------------------------------------------------------------------

/// The vtable query `(this, gm+delta)` of `PS2GraphicsMan` slot `slot`; its `v0` word.
#[inline]
fn vquery(c: &mut Cpu, gm: u32, slot: u32) -> R<u32> {
    gvcall(c, gm, GM_VPTR, slot, &[])
}

/// Pack a rectangle `(x, y, w, h)` as the SCISSOR qword `x | (x-1+w)<<16 | y<<32 |
/// (y-1+h)<<48` the old bodies build (all four values are zero-extended `lhu` words). Also
/// returns the old body's leftover `v0` (`sx(x-1+w) << 16`).
#[inline]
fn pack_scissor(x: u64, w: u64, y: u64, h: u64) -> (u64, u64) {
    let right = sx((x as u32).wrapping_sub(1).wrapping_add(w as u32));
    let bottom = sx((y as u32).wrapping_sub(1).wrapping_add(h as u32));
    let packed = x | (right << 16) | (y << 32) | (bottom << 48);
    (packed, right << 16)
}

/// Read the full-screen scissor fields at `gm+0x5900` and pack them like [`pack_scissor`].
#[inline]
fn full_scissor(c: &mut Cpu, gm: u32) -> (u64, u64) {
    let base = gm.wrapping_add(GM_SCISSOR);
    let x = c.lhu(base.wrapping_add(SCISSOR_X));
    let w = c.lhu(base.wrapping_add(SCISSOR_W));
    let y = c.lhu(base.wrapping_add(SCISSOR_Y));
    let h = c.lhu(base.wrapping_add(SCISSOR_H));
    pack_scissor(x, w, y, h)
}

// --- PS2GraphicsMan_EmitDepthFogBlend (0x36b158). ----------------------------------------------

/// `void PS2GraphicsMan_EmitDepthFogBlend(PS2GraphicsMan* gm, int view, u32 tbp, u32* pp)`
/// (0x36b158): append the second depth-fog packet at `*pp` (the CLUT-indexed Z copy at `tbp`
/// blended over view rectangle `view` in 32-pixel columns, then the full-screen restore
/// packet) and advance `*pp`. Returns the old body's leftover `v0`.
pub fn ps2_graphics_man_emit_depth_fog_blend(
    c: &mut Cpu,
    gm: u32,
    view: u32,
    tbp: u32,
    pp: u32,
) -> R<u64> {
    let cursor = c.lw(pp) as u32;
    let (end, v0) = ps2_graphics_man_emit_depth_fog_blend_value(c, gm, view, tbp, cursor)?;
    c.sw(pp, end as u64);
    Ok(v0)
}

/// [`ps2_graphics_man_emit_depth_fog_blend`] on a cursor value: the packet is appended at
/// `cursor`; returns the cursor past it and the old body's leftover `v0` (the pointer form is a
/// wrapper around this).
pub fn ps2_graphics_man_emit_depth_fog_blend_value(
    c: &mut Cpu,
    gm: u32,
    view: u32,
    tbp: u32,
    cursor: u32,
) -> R<(u32, u64)> {
    let rect = gm
        .wrapping_add(GM_RECTS)
        .wrapping_add(view.wrapping_mul(RECT_STRIDE));
    let x0 = c.lhu(rect.wrapping_add(RECT_X));
    let y0 = c.lhu(rect.wrapping_add(RECT_Y));
    let w = c.lhu(rect.wrapping_add(RECT_W));
    let h = c.lhu(rect.wrapping_add(RECT_H));
    let y1 = sx((y0 as u32).wrapping_add(h as u32));

    let width = vquery(c, gm, SLOT_SCREEN_WIDTH)?;
    let dx = (0x1000u32.wrapping_sub(width)) >> 1;
    let xpos = sx(dx.wrapping_add(x0 as u32) << 4);
    let height = vquery(c, gm, SLOT_SCREEN_HEIGHT)?;
    let dy = (0x1000u32.wrapping_sub(height)) >> 1;
    let ypos = sx(dy.wrapping_add(y0 as u32) << 4);

    // The old body's `-1 < w` test on a zero-extended `lhu` is always true.
    let n = sx(((w as u32 as i32) >> 5) as u32);
    let draw_fbp = c.lw(gm.wrapping_add(GM_FRAME));
    let zbp = c.lw(gm.wrapping_add(GM_ZBUF));

    let four_n = sx((n as u32) << 2);
    let dma = 0x1000_0000u64 | sx((four_n as u32).wrapping_add(0xc));
    let gif_tag = sx((four_n as u32).wrapping_add(0xb)) | (0x8000u64 << 45);
    let body = cursor.wrapping_add(0x10);
    c.sd(cursor, dma);
    c.sd(cursor.wrapping_add(8), 0);
    c.sd(body, gif_tag);
    c.sd(body.wrapping_add(8), GIF_AD_TAG);

    let width3 = vquery(c, gm, SLOT_SCREEN_WIDTH)?;
    let frame = (draw_fbp as u32 as u64) | (((width3 >> 6) as u64) << 16);
    let zbuf = (((zbp as u32) | 0x0100_0000) as u64) | (1u64 << 32);
    let xyoff = xpos | (ypos << 32);
    let scissor = pack_scissor(x0, w, y0, h).0;

    c.sd(body.wrapping_add(0x28), TAG_ZBUF);
    c.sd(body.wrapping_add(0x40), xyoff);
    c.sd(body.wrapping_add(0x18), TAG_FRAME);
    c.sd(body.wrapping_add(0x30), 0x70000);
    c.sd(body.wrapping_add(0x10), frame);
    c.sd(body.wrapping_add(0x20), zbuf);
    c.sd(body.wrapping_add(0x38), TAG_TEST);
    c.sd(body.wrapping_add(0x48), TAG_XYOFFSET);
    c.sd(body.wrapping_add(0x58), TAG_ALPHA);
    c.sd(body.wrapping_add(0x68), TAG_TEXFLUSH);
    c.sd(body.wrapping_add(0x70), scissor);
    c.sd(body.wrapping_add(0x78), TAG_SCISSOR);
    c.sd(body.wrapping_add(0x88), TAG_TEXA);
    c.sd(body.wrapping_add(0x50), 1);
    c.sd(body.wrapping_add(0x60), 0);
    c.sd(body.wrapping_add(0x80), 0);

    let width4 = vquery(c, gm, SLOT_SCREEN_WIDTH)?;
    let tex0 = ((((draw_fbp as u32) << 5) as u64)
        | (((width4 >> 6) as u64) << 14)
        | ((tbp as u64) << 37)
        | (0xea9b_u64 << 20))
        | (1u64 << 61);
    c.sd(body.wrapping_add(0xb0), 0x3f80_0000_8080_8080);
    c.sd(body.wrapping_add(0x90), tex0);
    c.sd(body.wrapping_add(0x98), TAG_TEX0);
    c.sd(body.wrapping_add(0xa0), 0x156);
    c.sd(body.wrapping_add(0xb8), TAG_RGBAQ);
    c.sd(body.wrapping_add(0xa8), TAG_PRIM);

    let mut next = body.wrapping_add(0xc0);
    if n != 0 {
        let y0_16 = sx((y0 as u32) << 4);
        let y1_16 = sx((y1 as u32) << 4);
        let a2_base = sx((x0 as u32) << 4);
        let mut a3 = sx((a2_base as u32).wrapping_add(8));
        let y_base0 = sx((ypos as u32).wrapping_add(y0_16 as u32));
        let y_base1 = sx((ypos as u32).wrapping_add(y1_16 as u32));
        let s1 = y_base1 << 16;
        let y0_8 = sx((y0_16 as u32).wrapping_add(8));
        let t7 = y0_8 << 16;
        let a2_200 = sx((a2_base as u32).wrapping_add(0x200));
        let y1_8 = sx((y1_16 as u32).wrapping_add(8));
        let mut t0 = sx((a2_base as u32).wrapping_add(xpos as u32));
        let s0 = y_base0 << 16;
        let t6 = y1_8 << 16;
        let mut t1 = sx((a2_200 as u32).wrapping_add(xpos as u32));
        let t4 = 0xffffu64 << 32;
        let mut a2 = sx((a2_base as u32).wrapping_add(0x208));
        let mut left = n;
        let mut at = next;
        while left != 0 {
            let v0 = a3 | t7;
            let v1 = t0 | s0 | t4;
            let a1 = a2 | t6;
            let a0 = t1 | s1 | t4;
            c.sd(at, v0);
            c.sd(at.wrapping_add(0x10), v1);
            c.sd(at.wrapping_add(0x20), a1);
            c.sd(at.wrapping_add(0x30), a0);
            c.sd(at.wrapping_add(0x08), TAG_UV);
            c.sd(at.wrapping_add(0x18), TAG_XYZ2);
            c.sd(at.wrapping_add(0x28), TAG_UV);
            c.sd(at.wrapping_add(0x38), TAG_XYZ2);
            a2 = sx((a2 as u32).wrapping_add(0x200));
            a3 = sx((a3 as u32).wrapping_add(0x200));
            t1 = sx((t1 as u32).wrapping_add(0x200));
            t0 = sx((t0 as u32).wrapping_add(0x200));
            left = sx((left as u32).wrapping_sub(1));
            at = at.wrapping_add(0x40);
        }
        next = at;
    }

    let closing = next;
    c.sd(closing, 0x1000_0004);
    c.sd(closing.wrapping_add(0x10), 0x1000_0000_0000_8003);
    c.sd(closing.wrapping_add(0x18), GIF_AD_TAG);
    c.sd(closing.wrapping_add(0x08), 0);

    let closing_fbp = c.lw(gm.wrapping_add(GM_FRAME));
    let width5 = vquery(c, gm, SLOT_SCREEN_WIDTH)?;
    let frame2 = (closing_fbp as u32 as u64) | (((width5 >> 6) as u64) << 16);
    c.sd(closing.wrapping_add(0x28), TAG_FRAME);
    c.sd(closing.wrapping_add(0x20), frame2);

    let width6 = vquery(c, gm, SLOT_SCREEN_WIDTH)?;
    let xoff = sx(((0x1000u32.wrapping_sub(width6)) >> 1) << 4);
    let height6 = vquery(c, gm, SLOT_SCREEN_HEIGHT)?;
    let yoff = sx(((0x1000u32.wrapping_sub(height6)) >> 1) << 4);
    let xyoff2 = xoff | (yoff << 32);
    c.sd(closing.wrapping_add(0x38), TAG_XYOFFSET);
    c.sd(closing.wrapping_add(0x30), xyoff2);

    let (scissor2, v0) = full_scissor(c, gm);
    c.sd(closing.wrapping_add(0x48), TAG_SCISSOR);
    c.sd(closing.wrapping_add(0x40), scissor2);
    let end = closing.wrapping_add(0x50);
    Ok((end, v0))
}

// --- PS2GraphicsMan_EmitDepthFogFlatFill (0x36b5e8). -------------------------------------------

/// `void PS2GraphicsMan_EmitDepthFogFlatFill(PS2GraphicsMan* gm, int view, u32* pp)`
/// (0x36b5e8): emit the flat fog-colour fill packet (a sprite strip of `w/32` columns in
/// the view rectangle `view` at `gm+idx*8+0x59b0`, its colour from
/// `gm+view*0x20+0x6c64`) and the full-screen restore packet at `*pp`, advancing `*pp`.
/// Returns the old body's leftover `v0`.
pub fn ps2_graphics_man_emit_depth_fog_flat_fill(
    c: &mut Cpu,
    gm: u32,
    view: u32,
    pp: u32,
) -> R<u64> {
    let rect = gm
        .wrapping_add(GM_RECTS)
        .wrapping_add(view.wrapping_mul(RECT_STRIDE));
    let fog = gm.wrapping_add(view.wrapping_mul(VIEW_FX_STRIDE).wrapping_add(GM_VIEW_FX));
    let x0 = c.lhu(rect.wrapping_add(RECT_X));
    let y0 = c.lhu(rect.wrapping_add(RECT_Y));
    let w = c.lhu(rect.wrapping_add(RECT_W));
    let h = c.lhu(rect.wrapping_add(RECT_H));

    let width1 = vquery(c, gm, SLOT_SCREEN_WIDTH)?;
    let xpos = sx(((0x1000u32.wrapping_sub(width1)) >> 1).wrapping_add(x0 as u32) << 4);
    let height1 = vquery(c, gm, SLOT_SCREEN_HEIGHT)?;
    let dy1 = (0x1000u32.wrapping_sub(height1)) >> 1;
    let ypos = sx(dy1.wrapping_add(y0 as u32) << 4);

    // The old body's `-1 < w` test on a zero-extended `lhu` is always true.
    let ncols = sx(((w as u32 as i32) >> 5) as u32);
    let draw_fbp = c.lw(gm.wrapping_add(GM_FRAME));
    let cursor0 = c.lw(pp) as u32;
    let body1 = cursor0.wrapping_add(0x10);
    let zbp = c.lw(gm.wrapping_add(GM_ZBUF));
    let gif_tag = sx((ncols as u32).wrapping_shl(1).wrapping_add(7)) | (0x8000u64 << 45);
    c.sd(body1, gif_tag);
    c.sd(body1.wrapping_add(8), GIF_AD_TAG);

    let width2 = vquery(c, gm, SLOT_SCREEN_WIDTH)?;
    let frame = (draw_fbp as u32 as u64) | (((width2 >> 6) as u64) << 16);
    let zbuf = (((zbp as u32) | 0x0100_0000) as u64) | (1u64 << 32);
    let xyoff = xpos | (ypos << 32);

    c.sd(body1.wrapping_add(0x28), TAG_ZBUF);
    c.sd(body1.wrapping_add(0x40), xyoff);
    c.sd(body1.wrapping_add(0x18), TAG_FRAME);
    c.sd(body1.wrapping_add(0x30), 0x70000);
    c.sd(body1.wrapping_add(0x10), frame);
    c.sd(body1.wrapping_add(0x20), zbuf);
    c.sd(body1.wrapping_add(0x38), TAG_TEST);
    c.sd(body1.wrapping_add(0x48), TAG_XYOFFSET);
    c.sd(body1.wrapping_add(0x50), 0x11);
    c.sd(body1.wrapping_add(0x58), TAG_ALPHA);
    c.sd(body1.wrapping_add(0x60), 0x46);
    c.sd(body1.wrapping_add(0x68), TAG_PRIM);

    let k = FpuF32(0x4380_0000);
    let g_scaled = FpuF32(c.bus.read32(fog.wrapping_add(FOG_G))) * k;
    let b_scaled = FpuF32(c.bus.read32(fog.wrapping_add(FOG_B))) * k;
    let r_scaled = FpuF32(c.bus.read32(fog.wrapping_add(FOG_R))) * k;
    let gv = sx(g_scaled.to_i32() as u32);
    let bv = sx(b_scaled.to_i32() as u32);
    let rv = sx(r_scaled.to_i32() as u32);
    let rgbaq = (rv | (gv << 8) | (bv << 16)) | 0x3f80_0000_8000_0000;
    c.sd(body1.wrapping_add(0x78), TAG_RGBAQ);
    c.sd(body1.wrapping_add(0x70), rgbaq);

    let mut out = body1.wrapping_add(0x80);
    if ncols != 0 {
        let t1 = ypos << 16;
        let h16 = sx((h as u32) << 4);
        let y_base = sx((ypos as u32).wrapping_add(h16 as u32));
        let s0 = y_base << 16;
        let t0 = 0xfffeu64 << 31;
        let mut a2 = xpos;
        let mut a1 = sx((xpos as u32).wrapping_add(0x200));
        let mut left = ncols;
        let mut at = out;
        while left != 0 {
            let d0 = a2 | t1 | t0;
            let d1 = a1 | s0 | t0;
            c.sd(at, d0);
            c.sd(at.wrapping_add(0x10), d1);
            c.sd(at.wrapping_add(0x08), TAG_XYZ2);
            c.sd(at.wrapping_add(0x18), TAG_XYZ2);
            a1 = sx((a1 as u32).wrapping_add(0x200));
            a2 = sx((a2 as u32).wrapping_add(0x200));
            left = sx((left as u32).wrapping_sub(1));
            at = at.wrapping_add(0x20);
        }
        out = at;
    }

    let ep = c.lw(pp) as u32;
    let diff = out.wrapping_sub(ep);
    let sign = diff >> 31;
    let q = ((diff as i32) >> 3) as u32;
    let q = q.wrapping_add(sign);
    let q = ((q as i32) >> 1) as u32;
    let q = q.wrapping_sub(1);
    let dma = sx(q) | 0x1000_0000u64;
    c.sd(ep, dma);
    let ep2 = c.lw(pp) as u32;
    c.sd(ep2.wrapping_add(8), 0);

    c.sd(out, 0x1000_0004);
    c.sd(out.wrapping_add(0x10), 0x1000_0000_0000_8003);
    c.sd(out.wrapping_add(0x18), GIF_AD_TAG);
    c.sd(out.wrapping_add(0x08), 0);

    let fbp2 = c.lw(gm.wrapping_add(GM_FRAME));
    let width4 = vquery(c, gm, SLOT_SCREEN_WIDTH)?;
    let frame2 = (fbp2 as u32 as u64) | (((width4 >> 6) as u64) << 16);
    c.sd(out.wrapping_add(0x28), TAG_FRAME);
    c.sd(out.wrapping_add(0x20), frame2);

    let width5 = vquery(c, gm, SLOT_SCREEN_WIDTH)?;
    let xoff = sx(((0x1000u32.wrapping_sub(width5)) >> 1) << 4);
    let height6 = vquery(c, gm, SLOT_SCREEN_HEIGHT)?;
    let yoff = sx(((0x1000u32.wrapping_sub(height6)) >> 1) << 4);
    let xyoff2 = xoff | (yoff << 32);
    c.sd(out.wrapping_add(0x38), TAG_XYOFFSET);
    c.sd(out.wrapping_add(0x30), xyoff2);

    let (scissor2, v0) = full_scissor(c, gm);
    c.sd(out.wrapping_add(0x48), TAG_SCISSOR);
    c.sd(out.wrapping_add(0x40), scissor2);
    let end = out.wrapping_add(0x50);
    c.sw(pp, end as u64);
    Ok(v0)
}

// --- Register adapters. ------------------------------------------------------------------------

/// Finish a function that made calls: restore the caller's return address and the old
/// body's whole leftover `v0` (nothing if a callee unwound).
fn done_v0(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_emit_depth_fog_blend(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_emit_depth_fog_blend(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_v0(c, ra, r);
}

fn a_ps2_graphics_man_emit_depth_fog_flat_fill(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_emit_depth_fog_flat_fill(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_v0(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0036_b158,
        a_ps2_graphics_man_emit_depth_fog_blend,
        "PS2GraphicsMan_EmitDepthFogBlend",
    ),
    (
        0x0036_b5e8,
        a_ps2_graphics_man_emit_depth_fog_flat_fill,
        "PS2GraphicsMan_EmitDepthFogFlatFill",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row
    /// `graphicsman_6`).
    const GATE: u32 = DATA + 0x37f0;
    const MAGIC: u32 = 0x5e25_0010;

    // Private fixture range: DATA + 0xac_0000 .. DATA + 0xb0_0000.
    const F: u32 = DATA + 0xac_0000;
    const GM: u32 = F;
    const CFG: u32 = F + 0x8000;
    const CFG_CALLS: u32 = CFG;
    const CFG_UNWIND: u32 = CFG + 0x04;
    const CFG_W: u32 = CFG + 0x08;
    const CFG_H: u32 = CFG + 0x0c;
    const VT: u32 = F + 0x8100;
    const PP: u32 = F + 0x8200;
    const PACKET: u32 = F + 0x9000;
    const PACKET_BYTES: u32 = 0x2_2000;

    /// The real `cPS2GraphicsMan` vtable slot targets (width and height queries).
    const GET_SCREEN_WIDTH: u32 = 0x0039_5330;
    const GET_SCREEN_HEIGHT: u32 = 0x0039_5350;
    const ENTRY_BLEND: u32 = 0x0036_b158;
    const ENTRY_FLAT_FILL: u32 = 0x0036_b5e8;

    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        n
    }

    fn fake_width(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_width),
                ssx3_ee::s13::f_00395330__generated,
            );
        }
        let n = next_call(c);
        if n == c.bus.read32(CFG_UNWIND) {
            let marker = 0xdead_0000u64 | ((n as u64) << 4);
            c.g[V0][0] = marker;
            c.pc = marker as u32;
            return;
        }
        c.g[V0][0] = sx(c.bus.read32(CFG_W));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_height(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_height),
                ssx3_ee::s13::f_00395350__generated,
            );
        }
        let n = next_call(c);
        if n == c.bus.read32(CFG_UNWIND) {
            let marker = 0xdead_0000u64 | ((n as u64) << 4);
            c.g[V0][0] = marker;
            c.pc = marker as u32;
            return;
        }
        c.g[V0][0] = sx(c.bus.read32(CFG_H));
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395330),
                fake_width,
                prev_cell(fake_width),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395350),
                fake_height,
                prev_cell(fake_height),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        let sp = crate::difftest::SP;
        for a in (sp - 0x1000..sp).step_by(4) {
            c.bus.write32(a, 0);
        }
        for off in (0..0x10).step_by(4) {
            c.bus.write32(CFG + off, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(GM.wrapping_add(GM_VPTR), VT);
        c.bus.write16(VT + SLOT_SCREEN_WIDTH * 8, 0);
        c.bus
            .write32(VT + SLOT_SCREEN_WIDTH * 8 + 4, GET_SCREEN_WIDTH);
        c.bus.write16(VT + SLOT_SCREEN_HEIGHT * 8, 0);
        c.bus
            .write32(VT + SLOT_SCREEN_HEIGHT * 8 + 4, GET_SCREEN_HEIGHT);
        arm();
        r
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32
    }

    fn set_dims(c: &mut Cpu, seed: u32, r: &mut Rng) {
        let w = match (seed / 3) % 8 {
            0 => 0,
            1 => 512,
            2 => 0x1000,
            3 => 0x1001,
            4 => 0xffff_ffff,
            5 => 0x8000_0000,
            6 => 0xffff_f000,
            _ => r.next_u32(),
        };
        let h = match (seed / 5) % 8 {
            0 => 0,
            1 => 512,
            2 => 0x1000,
            3 => 0x1001,
            4 => 0xffff_ffff,
            5 => 0x8000_0000,
            6 => 0xffff_f000,
            _ => r.next_u32(),
        };
        c.bus.write32(CFG_W, w);
        c.bus.write32(CFG_H, h);
    }

    fn set_scissor(c: &mut Cpu, seed: u32, r: &mut Rng) {
        let x: u16 = if seed % 11 == 0 {
            0
        } else {
            (r.next_u32() % 700) as u16
        };
        let y: u16 = if seed % 13 == 0 {
            0
        } else {
            (r.next_u32() % 500) as u16
        };
        let w: u16 = if seed % 5 == 0 {
            0
        } else {
            (r.next_u32() % 800) as u16
        };
        let h: u16 = if seed % 7 == 0 {
            0
        } else {
            (r.next_u32() % 600) as u16
        };
        let base = GM.wrapping_add(GM_SCISSOR);
        c.bus.write16(base.wrapping_add(SCISSOR_X), x);
        c.bus.write16(base.wrapping_add(SCISSOR_Y), y);
        c.bus.write16(base.wrapping_add(SCISSOR_W), w);
        c.bus.write16(base.wrapping_add(SCISSOR_H), h);
    }

    fn set_rect(c: &mut Cpu, seed: u32, r: &mut Rng, view: u32) {
        let base = GM
            .wrapping_add(GM_RECTS)
            .wrapping_add(view.wrapping_mul(RECT_STRIDE));
        let x: u16 = if seed % 9 == 0 {
            0
        } else {
            (r.next_u32() % 640) as u16
        };
        let y: u16 = if seed % 10 == 0 {
            0
        } else {
            (r.next_u32() % 480) as u16
        };
        let w: u16 = match seed % 6 {
            0 => 0,
            1 => (r.next_u32() % 32) as u16,
            2 => (32 + r.next_u32() % 8) as u16,
            3 => (40 + r.next_u32() % 200) as u16,
            4 => (r.next_u32() % 1024) as u16,
            _ => {
                if seed % 19 == 0 {
                    u16::MAX
                } else {
                    (r.next_u32() % 256) as u16
                }
            }
        };
        let h: u16 = match seed % 7 {
            0 => 0,
            1 => 1,
            2 => u16::MAX,
            _ => (r.next_u32() % 480) as u16,
        };
        c.bus.write16(base.wrapping_add(RECT_X), x);
        c.bus.write16(base.wrapping_add(RECT_Y), y);
        c.bus.write16(base.wrapping_add(RECT_W), w);
        c.bus.write16(base.wrapping_add(RECT_H), h);
    }

    fn set_fog(c: &mut Cpu, seed: u32, r: &mut Rng, view: u32) {
        let base = GM.wrapping_add(view.wrapping_mul(VIEW_FX_STRIDE).wrapping_add(GM_VIEW_FX));
        for off in [FOG_R, FOG_G, FOG_B] {
            let v = if seed % 5 == 0 {
                r.edge_f32()
            } else {
                r.f32(2.0)
            };
            c.bus.write32(base.wrapping_add(off), v);
        }
    }

    fn set_frame_words(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(GM.wrapping_add(GM_ZBUF), r.next_u32());
        c.bus.write32(GM.wrapping_add(GM_FRAME), r.next_u32());
    }

    fn unwind_at(seed: u32) -> u32 {
        if seed % 4 == 3 {
            (seed / 4) % 8
        } else {
            u32::MAX
        }
    }

    /// `PS2GraphicsMan_EmitDepthFogBlend`: all seven width/height query sites (unwinding at
    /// calls 0..6 and never unwinding), no columns (`n = 0`), one column, several and the
    /// 2047-column rectangle, zero-width/zero-height scissor corners (x/y/w/h 0), negative
    /// query results and wrapping screen offsets, and sign-extension of the Z/frame words.
    /// Not reached: the dead `-1 < w` false arm (a zero-extended `lhu` width is never -1), and
    /// the old bodies' event back-edge (not in native loops; the fixture never makes an event
    /// due).
    #[test]
    fn ps2_graphics_man_emit_depth_fog_blend_boundary() {
        fakes::boundary(
            ssx3_ee::s12::f_0036b158__generated,
            a_ps2_graphics_man_emit_depth_fog_blend,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_b158_u64 ^ MAGIC as u64, ENTRY_BLEND);
                let view = seed % 4;
                set_dims(c, seed, &mut r);
                set_scissor(c, seed, &mut r);
                set_rect(c, seed, &mut r, view);
                set_frame_words(c, &mut r);
                fill(c, &mut r, PACKET, PACKET_BYTES / 4);
                c.bus.write32(PP, PACKET + 16 * (seed % 4));
                c.bus.write32(CFG_UNWIND, unwind_at(seed));
                let tbp = r.next_u32();
                c.g[A0][0] = high64(&mut r) | GM as u64;
                c.g[A1][0] = high64(&mut r) | view as u64;
                c.g[A2][0] = high64(&mut r) | tbp as u64;
                c.g[A3][0] = high64(&mut r) | PP as u64;
            },
        );
    }

    /// `PS2GraphicsMan_EmitDepthFogFlatFill`: all six width/height query sites (unwinding at
    /// calls 0..5 and never unwinding), no columns (`n = 0`), one column, several and the
    /// 2047-column rectangle, zero and extreme fog colours (normal values, denormals, exponent
    /// 255, negative and saturating `cvt.w.s` results), and zero-width/zero-height scissor
    /// corners. Not reached: the dead `-1 < w` false arm and the old bodies' event back-edge.
    #[test]
    fn ps2_graphics_man_emit_depth_fog_flat_fill_boundary() {
        fakes::boundary(
            ssx3_ee::s12::f_0036b5e8__generated,
            a_ps2_graphics_man_emit_depth_fog_flat_fill,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_b5e8_u64 ^ MAGIC as u64, ENTRY_FLAT_FILL);
                let view = seed % 4;
                set_dims(c, seed, &mut r);
                set_scissor(c, seed, &mut r);
                set_rect(c, seed, &mut r, view);
                set_fog(c, seed, &mut r, view);
                set_frame_words(c, &mut r);
                fill(c, &mut r, PACKET, PACKET_BYTES / 4);
                c.bus.write32(PP, PACKET + 16 * (seed % 4));
                c.bus.write32(CFG_UNWIND, unwind_at(seed));
                c.g[A0][0] = high64(&mut r) | GM as u64;
                c.g[A1][0] = high64(&mut r) | view as u64;
                c.g[A2][0] = high64(&mut r) | PP as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
