//! `particle_8` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-8`): `PS2GraphicsMan_SetOrtho` and `Irradiance_Rotate`.
//!
//! `PS2GraphicsMan_SetOrtho` (0x00377458): the graphics manager stays in guest RAM at its real
//! layout (display table at `+0x10d8`, current view `+0x10dc`, drawing mode `+0x5a40`, the saved
//! views at `+0x6d20` with 0x230-byte stride, the screen/projection/local matrices and clip
//! quads). Its display width/height queries go through the table's virtual slots 10 and 11
//! (`gvcall`), and its final `SetScissorClamped` call and the display calls stay guest calls by
//! address/table (`gcall`/`gvcall`), so the call logs match the generated body's. The call's
//! `f12`/`f13` lanes are published at the old points (incoming `left`/`top`, `y_off` after the
//! second display query, and `vx`/`vy` with `vw`/`vh` for `SetScissorClamped`). The void
//! function's `v0` (the last callee's answer) is left untouched.
//!
//! `Irradiance_Rotate` (0x00389840): a leaf. The 3x3 rotation matrix is loaded once from the
//! caller's `rot`, then each channel column `first..=last` (whole 64-bit signed loop bounds,
//! with the original sign-extending 32-bit increment) reads the nine coefficients at rows
//! `+0x10..+0x90`, evaluates the original 126-operation FPU sequence in its exact order, and
//! stores the nine results back to the same rows. Every FPU operation in both functions uses
//! [`FpuF32`] (truncating PS2 arithmetic, no NaNs/infinities), in the original operation order.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and their saved GPRs/FPRs;
//! FPU scratch-register leftovers; the old `v0` frame-pointer scratch on the set-ortho path;
//! and stale argument registers for callees that ignore them (only the lanes the callees read
//! are passed). Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{gcall, gvcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{
    reg::{GP, V0},
    sx,
};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_SetScissorClamped(g, x, y, w, h)` (0x0037_6938; x/y/w/h in f12..f15).
const SET_SCISSOR_CLAMPED: u32 = 0x0037_6938;

// --- PS2GraphicsMan layout and constants. ------------------------------------------------------

/// Display object pointer (`+0x10d8`), current view index (`+0x10dc`) and drawing mode (`+0x5a40`).
const DISPLAY: u32 = 0x10d8;
const CUR_VIEW: u32 = 0x10dc;
const MODE: u32 = 0x5a40;

/// The display table's virtual slots for screen width and height.
const SLOT_WIDTH: u32 = 10;
const SLOT_HEIGHT: u32 = 11;

/// `sPtView views[]` at `+0x6d20`, 0x230-byte stride; view rectangle and near/far/ortho fields.
const VIEWS: u32 = 0x6d20;
const VIEW_STRIDE: u32 = 0x230;
const VIEW_X: u32 = 0x00;
const VIEW_Y: u32 = 0x04;
const VIEW_W: u32 = 0x08;
const VIEW_H: u32 = 0x0c;
const VIEW_NEAR: u32 = 0x10;
const VIEW_FAR: u32 = 0x14;
const VIEW_ORTHO: u32 = 0x20;

/// Screen projection matrix (`+0x6af0`), viewport quads (`+0x6b70`/`+0x6b80`) and ready flag.
const SCREEN_MAT: u32 = 0x6af0;
const VIEWPORT_MIN: u32 = 0x6b70;
const VIEWPORT_MAX: u32 = 0x6b80;
const MATS_READY: u32 = 0x6b90;

/// Clip-space matrix (`+0x57c0`), projection matrix (`+0x5860`), clip quads (`+0x5840`,
/// `+0x5850`) and viewport half sizes/offsets (`+0x58e0`, `+0x58f0`).
const LOCAL_MAT: u32 = 0x57c0;
const PROJ_MAT: u32 = 0x5860;
const CLIP_MIN: u32 = 0x5840;
const CLIP_MAX: u32 = 0x5850;
const VIEW_HALF: u32 = 0x58e0;
const VIEW_OFFSET: u32 = 0x58f0;
const FOG_5910: u32 = 0x5910;
const FOG_5920: u32 = 0x5920;
const FOG_5924: u32 = 0x5924;
const FOG_5928: u32 = 0x5928;
const FOG_592C: u32 = 0x592c;

/// `gp`-relative `.lit4` constants.
const GP_BIAS: u32 = 0x2794;
const GP_BIAS_BIG: u32 = 0x2790;
const GP_DEPTH_BIG: u32 = 0x278c;
const GP_DEPTH_FAR_BIG: u32 = 0x2788;
const GP_DEPTH: u32 = 0x2784;
const GP_DEPTH_FAR: u32 = 0x2780;
const GP_PIXEL_OFFSET: u32 = 0x277c;
const GP_5910: u32 = 0x2778;
const GP_5920: u32 = 0x2774;
const GP_592C: u32 = 0x2770;

// --- Irradiance_Rotate loop head. --------------------------------------------------------------

/// The loop back-edge head at which events are delivered.
const IRR_LOOP_HEAD: u32 = 0x0038_98c0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rdf(c: &mut Cpu, at: u32) -> FpuF32 {
    FpuF32(c.bus.read32(at))
}

#[inline]
fn wrf(c: &mut Cpu, at: u32, v: FpuF32) {
    c.bus.write32(at, v.0);
}

/// `(float)(int)(v << 3)` with the original negative-sign halving and doubling.
fn times8_to_float(v: u32) -> FpuF32 {
    let shifted = v << 3;
    if (shifted as i32) < 0 {
        let half = shifted >> 1;
        let h = FpuF32::from_i32(half as i32);
        h + h
    } else {
        FpuF32::from_i32(shifted as i32)
    }
}

/// `(float)(int)v0` (the 64-bit register value) with the original halve-and-1 path when the
/// whole value is negative.
fn u64_to_float(v0: u64) -> FpuF32 {
    if (v0 as i64) < 0 {
        let rounded = ((v0 as u32) & 1) | ((v0 as u32) >> 1);
        let h = FpuF32::from_i32(rounded as i32);
        h + h
    } else {
        FpuF32::from_i32(v0 as u32 as i32)
    }
}

// --- PS2GraphicsMan_SetOrtho (0x00377458). -----------------------------------------------------

/// `void PS2GraphicsMan_SetOrtho(PS2GraphicsMan* g, float left, float top, float width,
/// float height, float near, float far)` (0x377458): switch the current view to an
/// orthographic projection. Leaves the last callee's `v0` in place (void function).
pub fn ps2_graphics_man_set_ortho(
    c: &mut Cpu,
    gfx: u32,
    left: FpuF32,
    top: FpuF32,
    width: FpuF32,
    height: FpuF32,
    near: FpuF32,
    far: FpuF32,
) -> R<()> {
    // Mark the current view orthographic with its depth range.
    let cur_view = c.lw(gfx.wrapping_add(CUR_VIEW)) as u32;
    let view = gfx
        .wrapping_add(VIEWS)
        .wrapping_add(cur_view.wrapping_mul(VIEW_STRIDE));
    c.sw(view.wrapping_add(VIEW_ORTHO), 1);
    wrf(c, view.wrapping_add(VIEW_FAR), far);
    wrf(c, view.wrapping_add(VIEW_NEAR), near);

    // The view rectangle and the mode-dependent depth bias.
    let cur_view2 = c.lw(gfx.wrapping_add(CUR_VIEW)) as u32;
    let mode = c.lw(gfx.wrapping_add(MODE)) as u32;
    let rect = gfx
        .wrapping_add(VIEWS)
        .wrapping_add(cur_view2.wrapping_mul(VIEW_STRIDE));
    let vh = rdf(c, rect.wrapping_add(VIEW_H));
    let vx = rdf(c, rect.wrapping_add(VIEW_X));
    let vy = rdf(c, rect.wrapping_add(VIEW_Y));
    let gp = c.g[GP][0] as u32;
    let mut bias = rdf(c, gp.wrapping_sub(GP_BIAS));
    let vw = rdf(c, rect.wrapping_add(VIEW_W));
    if mode == 0x31 {
        bias = rdf(c, gp.wrapping_sub(GP_BIAS_BIG));
    }

    // Display width: x base = 32768 - 8 * width.
    let width_raw = gvcall(c, gfx, DISPLAY, SLOT_WIDTH, &[])?;
    let x_off = times8_to_float(width_raw);
    let k32768 = FpuF32(0x4700_0000);
    let x_base = k32768 - x_off;

    // Display height: y base = 32768 - 8 * height. The conversion leaves `y_off` in f12.
    let height_raw = gvcall(c, gfx, DISPLAY, SLOT_HEIGHT, &[])?;
    let y_off = times8_to_float(height_raw);
    c.f[12] = y_off.0;

    // Screen matrix and viewport quads.
    let one = FpuF32::ONE;
    let sixteen = FpuF32(0x4180_0000);
    let depth = far - near;
    let x_scale = vw.div(width) * sixteen;
    let y_scale = vh.div(height) * sixteen;
    let mode2 = c.lw(gfx.wrapping_add(MODE)) as u32;
    let z_scale = (-bias).div(depth);
    let x0 = vx * sixteen;
    let y0 = vy * sixteen;
    let y_base = k32768 - y_off;
    let x_min = (x0 - x_scale * left) + x_base;
    let y_min = (y0 - y_scale * top) + y_base;
    let z_off = (-far) * z_scale;
    let x_max = (vx + vw) * sixteen + x_base;
    let y_max = (vy + vh) * sixteen + y_base;
    let z_far = z_scale * far + z_off;
    let z_near = z_scale * near + z_off;
    let vp_x = x0 + x_base;
    let vp_y = y0 + y_base;

    let screen = gfx.wrapping_add(SCREEN_MAT);
    wrf(c, screen, x_scale);
    for o in [0x4, 0x8, 0x0c, 0x10, 0x18, 0x1c, 0x20, 0x24, 0x2c] {
        c.sw(screen.wrapping_add(o), 0);
    }
    wrf(c, screen.wrapping_add(0x14), y_scale);
    wrf(c, screen.wrapping_add(0x28), z_scale);
    wrf(c, screen.wrapping_add(0x30), x_min);
    wrf(c, screen.wrapping_add(0x34), y_min);
    wrf(c, screen.wrapping_add(0x38), z_off);
    wrf(c, screen.wrapping_add(0x3c), one);

    let vmin = gfx.wrapping_add(VIEWPORT_MIN);
    wrf(c, vmin, vp_x);
    wrf(c, vmin.wrapping_add(0x04), vp_y);
    wrf(c, vmin.wrapping_add(0x08), z_near);
    wrf(c, vmin.wrapping_add(0x0c), one);

    let vmax = gfx.wrapping_add(VIEWPORT_MAX);
    wrf(c, vmax, x_max);
    wrf(c, vmax.wrapping_add(0x04), y_max);
    wrf(c, vmax.wrapping_add(0x08), z_far);
    wrf(c, vmax.wrapping_add(0x0c), one);
    c.sw(gfx.wrapping_add(MATS_READY), 0);

    // Depth constants for the mode.
    let (depth_k, depth_far_k);
    if mode2 != 0x31 {
        let gp = c.g[GP][0] as u32;
        depth_k = rdf(c, gp.wrapping_sub(GP_DEPTH));
        depth_far_k = rdf(c, gp.wrapping_sub(GP_DEPTH_FAR));
    } else {
        let gp = c.g[GP][0] as u32;
        depth_k = rdf(c, gp.wrapping_sub(GP_DEPTH_BIG));
        depth_far_k = rdf(c, gp.wrapping_sub(GP_DEPTH_FAR_BIG));
    }

    // Screen width in pixels; x centre of the viewport.
    let two = FpuF32(0x4000_0000);
    let inv_h2 = two.div(height);
    let inv_w2 = two.div(width);
    gvcall(c, gfx, DISPLAY, SLOT_WIDTH, &[])?;
    let screen_w = u64_to_float(c.g[V0][0]);

    // Screen height in pixels; y centre of the viewport.
    let half = FpuF32(0x3f00_0000);
    let half_screen_w = screen_w * half;
    let dx = vw * half - half_screen_w;
    let cx = dx + vx;
    gvcall(c, gfx, DISPLAY, SLOT_HEIGHT, &[])?;
    let screen_h = u64_to_float(c.g[V0][0]);

    // Clip-space and projection matrices.
    let minus_one = FpuF32(0xbf80_0000);
    let guard_w = FpuF32(0x4500_0000) - (cx.abs() + cx.abs());
    let half_vh = vh * half;
    let cy = (half_vh - screen_h * half) + vy;
    let guard_h = FpuF32(0x4500_0000) - (cy.abs() + cy.abs());
    let gp = c.g[GP][0] as u32;
    let pixel = rdf(c, gp.wrapping_sub(GP_PIXEL_OFFSET));
    let gx = vw.div(guard_w);
    let gy = vh.div(guard_h);
    let z_proj = (-(far + near)).div(depth);
    let off_x = (cx + pixel) - (left * vw).div(width);
    let off_y = (cy + pixel) - (top * vh).div(height);
    let two_over_depth = two.div(depth);
    let sx_clip = gx * inv_w2;
    let sy_clip = gy * inv_h2;
    let half_guard_w = guard_w * half;
    let half_guard_h = guard_h * half;
    let half_vw = vw * half;

    let proj = gfx.wrapping_add(PROJ_MAT);
    wrf(c, proj, inv_w2);
    for o in [0x4, 0x8, 0x0c, 0x10, 0x18, 0x1c, 0x20, 0x24, 0x2c] {
        c.sw(proj.wrapping_add(o), 0);
    }
    wrf(c, proj.wrapping_add(0x14), inv_h2);
    wrf(c, proj.wrapping_add(0x28), two_over_depth);
    wrf(c, proj.wrapping_add(0x30), minus_one);
    wrf(c, proj.wrapping_add(0x34), minus_one);
    wrf(c, proj.wrapping_add(0x38), z_proj);
    wrf(c, proj.wrapping_add(0x3c), one);

    let g = gfx;
    wrf(c, g.wrapping_add(VIEW_HALF), half_vw);
    wrf(c, g.wrapping_add(VIEW_HALF + 0x04), half_vh);
    wrf(c, g.wrapping_add(VIEW_HALF + 0x08), depth_k);
    c.sw(g.wrapping_add(VIEW_HALF + 0x0c), 0);
    wrf(c, g.wrapping_add(VIEW_OFFSET), off_x);
    wrf(c, g.wrapping_add(VIEW_OFFSET + 0x04), off_y);
    wrf(c, g.wrapping_add(VIEW_OFFSET + 0x08), depth_far_k);
    c.sw(g.wrapping_add(VIEW_OFFSET + 0x0c), 0);

    let local = gfx.wrapping_add(LOCAL_MAT);
    wrf(c, local, sx_clip);
    for o in [0x4, 0x8, 0x0c, 0x10, 0x18, 0x1c, 0x20, 0x24, 0x2c] {
        c.sw(local.wrapping_add(o), 0);
    }
    wrf(c, local.wrapping_add(0x14), sy_clip);
    wrf(c, local.wrapping_add(0x28), two_over_depth);
    wrf(c, local.wrapping_add(0x30), -gx);
    wrf(c, local.wrapping_add(0x34), -gy);
    wrf(c, local.wrapping_add(0x38), z_proj);
    wrf(c, local.wrapping_add(0x3c), one);

    wrf(c, g.wrapping_add(CLIP_MIN), half_guard_w);
    wrf(c, g.wrapping_add(CLIP_MIN + 0x04), half_guard_h);
    wrf(c, g.wrapping_add(CLIP_MIN + 0x08), depth_k);
    c.sw(g.wrapping_add(CLIP_MIN + 0x0c), 0);
    wrf(c, g.wrapping_add(CLIP_MAX), off_x);
    wrf(c, g.wrapping_add(CLIP_MAX + 0x04), off_y);
    wrf(c, g.wrapping_add(CLIP_MAX + 0x08), depth_far_k);
    c.sw(g.wrapping_add(CLIP_MAX + 0x0c), 0);

    // Registers at the call: SetScissorClamped(g, vx, vy, vw, vh).
    c.f[12] = vx.0;
    c.f[13] = vy.0;
    c.f[14] = vw.0;
    c.f[15] = vh.0;
    gcall(c, SET_SCISSOR_CLAMPED, [gfx])?;

    let gp = c.g[GP][0] as u32;
    let k5910 = rdf(c, gp.wrapping_sub(GP_5910));
    let k5920 = rdf(c, gp.wrapping_sub(GP_5920));
    let k592c = rdf(c, gp.wrapping_sub(GP_592C));
    wrf(c, g.wrapping_add(FOG_5910), k5910);
    wrf(c, g.wrapping_add(FOG_592C), k592c);
    wrf(c, g.wrapping_add(FOG_5920), k5920);
    c.sw(g.wrapping_add(FOG_5924), 0);
    c.sw(g.wrapping_add(FOG_5928), 0);
    Ok(())
}

// --- Irradiance_Rotate (0x00389840). -----------------------------------------------------------

/// The exact 126-operation FPU sequence for one channel: the two 3x3 bands are linear except
/// that the middle three rows (0x40..0x60) double the three band-0 coefficients in the old
/// schedule (`k + k` before the multiply). Every operation is [`FpuF32`] in the old order.
pub(crate) fn rotate_channel(k: [FpuF32; 9], m: [FpuF32; 9]) -> [FpuF32; 9] {
    let k0 = k[0];
    let k1 = k[1];
    let k2 = k[2];
    let k3 = k[3];
    let k4 = k[4];
    let k5 = k[5];
    let k6 = k[6];
    let k7 = k[7];
    let k8 = k[8];
    let m0 = m[0];
    let m1 = m[1];
    let m2 = m[2];
    let m3 = m[3];
    let m4 = m[4];
    let m5 = m[5];
    let m6 = m[6];
    let m7 = m[7];
    let m8 = m[8];

    let t0 = k1 * m1;
    let t1 = t0 * m1;
    let t2 = k2 * m2;
    let t3 = t2 * m2;
    let t4 = t1 + t3;
    let t5 = k3 * m0;
    let t6 = t5 * m1;
    let t7 = t4 + t6;
    let t8 = k0 * m0;
    let t9 = t8 * m0;
    let t10 = t7 + t9;
    let t11 = k5 * m1;
    let t12 = t11 * m2;
    let t13 = t10 + t12;
    let t14 = k4 * m0;
    let t15 = t14 * m2;
    let t16 = t13 + t15;
    let t17 = k5 * m4;
    let t18 = t17 * m5;
    let t19 = k4 * m3;
    let t20 = t19 * m5;
    let t21 = t18 + t20;
    let t22 = k1 * m4;
    let t23 = t22 * m4;
    let t24 = t21 + t23;
    let t25 = k2 * m5;
    let t26 = t25 * m5;
    let t27 = t24 + t26;
    let t28 = k0 * m3;
    let t29 = t28 * m3;
    let t30 = t27 + t29;
    let t31 = k3 * m3;
    let t32 = t31 * m4;
    let t33 = t30 + t32;
    let t34 = k2 * m8;
    let t35 = t34 * m8;
    let t36 = k4 * m6;
    let t37 = t36 * m8;
    let t38 = t35 + t37;
    let t39 = k3 * m6;
    let t40 = t39 * m7;
    let t41 = t38 + t40;
    let t42 = k1 * m7;
    let t43 = t42 * m7;
    let t44 = t41 + t43;
    let t45 = k0 * m6;
    let t46 = t45 * m6;
    let t47 = t44 + t46;
    let t48 = k5 * m7;
    let t49 = t48 * m8;
    let t50 = t47 + t49;
    let t51 = t31 * m1;
    let t52 = k1 + k1;
    let t53 = t52 * m1;
    let t54 = t53 * m4;
    let t55 = t51 + t54;
    let t56 = t14 * m5;
    let t57 = t55 + t56;
    let t58 = k2 + k2;
    let t59 = t58 * m2;
    let t60 = t59 * m5;
    let t61 = t57 + t60;
    let t62 = t17 * m2;
    let t63 = t61 + t62;
    let t64 = t11 * m5;
    let t65 = t63 + t64;
    let t66 = t19 * m2;
    let t67 = t65 + t66;
    let t68 = t5 * m4;
    let t69 = t67 + t68;
    let t70 = k0 + k0;
    let t71 = t70 * m0;
    let t72 = t71 * m3;
    let t73 = t69 + t72;
    let t74 = t39 * m1;
    let t75 = t48 * m2;
    let t76 = t74 + t75;
    let t77 = t5 * m7;
    let t78 = t76 + t77;
    let t79 = t14 * m8;
    let t80 = t78 + t79;
    let t81 = t71 * m6;
    let t82 = t80 + t81;
    let t83 = t53 * m7;
    let t84 = t82 + t83;
    let t85 = t59 * m8;
    let t86 = t84 + t85;
    let t87 = t36 * m2;
    let t88 = t86 + t87;
    let t89 = t11 * m8;
    let t90 = t88 + t89;
    let t91 = t70 * m3;
    let t92 = t91 * m6;
    let t93 = t31 * m7;
    let t94 = t92 + t93;
    let t95 = t36 * m5;
    let t96 = t94 + t95;
    let t97 = t58 * m5;
    let t98 = t97 * m8;
    let t99 = t96 + t98;
    let t100 = t48 * m5;
    let t101 = t99 + t100;
    let t102 = t19 * m8;
    let t103 = t101 + t102;
    let t104 = t17 * m8;
    let t105 = t103 + t104;
    let t106 = t39 * m4;
    let t107 = t105 + t106;
    let t108 = t52 * m4;
    let t109 = t108 * m7;
    let t110 = t107 + t109;
    let t111 = k8 * m2;
    let t112 = k7 * m1;
    let t113 = t111 + t112;
    let t114 = k6 * m0;
    let t115 = t113 + t114;
    let t116 = k6 * m3;
    let t117 = k8 * m5;
    let t118 = t116 + t117;
    let t119 = k7 * m4;
    let t120 = t118 + t119;
    let t121 = k8 * m8;
    let t122 = k7 * m7;
    let t123 = t121 + t122;
    let t124 = k6 * m6;
    let t125 = t123 + t124;

    [t16, t33, t50, t73, t90, t110, t115, t120, t125]
}

/// `void Irradiance_Rotate(Irradiance* irr, const float rot[3][3], int first, int last)`
/// (0x389840): rotate the irradiance's spherical-harmonic coefficients by `rot` for channels
/// `first..=last` (signed 64-bit loop bounds, with the original 32-bit sign-extending step).
pub fn irradiance_rotate(c: &mut Cpu, irr: u32, rot: u32, first: u64, last: u64) {
    let m = [
        rdf(c, rot),
        rdf(c, rot.wrapping_add(0x04)),
        rdf(c, rot.wrapping_add(0x08)),
        rdf(c, rot.wrapping_add(0x0c)),
        rdf(c, rot.wrapping_add(0x10)),
        rdf(c, rot.wrapping_add(0x14)),
        rdf(c, rot.wrapping_add(0x18)),
        rdf(c, rot.wrapping_add(0x1c)),
        rdf(c, rot.wrapping_add(0x20)),
    ];
    let mut channel = first;
    if (last as i64) < (channel as i64) {
        c.g[ssx3_ee_rt::cpu::reg::V0][0] = 1;
        return;
    }
    loop {
        let col = (channel as u32) << 2;
        let k = [
            rdf(c, irr.wrapping_add(0x10).wrapping_add(col)),
            rdf(c, irr.wrapping_add(0x20).wrapping_add(col)),
            rdf(c, irr.wrapping_add(0x30).wrapping_add(col)),
            rdf(c, irr.wrapping_add(0x40).wrapping_add(col)),
            rdf(c, irr.wrapping_add(0x50).wrapping_add(col)),
            rdf(c, irr.wrapping_add(0x60).wrapping_add(col)),
            rdf(c, irr.wrapping_add(0x70).wrapping_add(col)),
            rdf(c, irr.wrapping_add(0x80).wrapping_add(col)),
            rdf(c, irr.wrapping_add(0x90).wrapping_add(col)),
        ];
        let out = rotate_channel(k, m);
        for (i, v) in out.into_iter().enumerate() {
            wrf(
                c,
                irr.wrapping_add(0x10 + 0x10 * i as u32).wrapping_add(col),
                v,
            );
        }
        channel = sx((channel as u32).wrapping_add(1));
        if (last as i64) < (channel as i64) {
            c.g[ssx3_ee_rt::cpu::reg::V0][0] = 1;
            break;
        }
        c.g[ssx3_ee_rt::cpu::reg::V0][0] = 0;
        if event_due(c) {
            deliver_event_here(c, IRR_LOOP_HEAD);
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_ps2_graphics_man_set_ortho(c: &mut Cpu) {
    let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
    let r = ps2_graphics_man_set_ortho(
        c,
        arg(c, 0),
        crate::abi::farg(c, 0),
        crate::abi::farg(c, 1),
        crate::abi::farg(c, 2),
        crate::abi::farg(c, 3),
        crate::abi::farg(c, 4),
        crate::abi::farg(c, 5),
    );
    if r.is_ok() {
        c.g[ssx3_ee_rt::cpu::reg::RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_irradiance_rotate(c: &mut Cpu) {
    irradiance_rotate(c, arg(c, 0), arg(c, 1), arg64(c, 2), arg64(c, 3));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0037_7458,
        a_ps2_graphics_man_set_ortho,
        "PS2GraphicsMan_SetOrtho",
    ),
    (0x0038_9840, a_irradiance_rotate, "Irradiance_Rotate"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, FAKE};
    use crate::difftest::{fill, put_words, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::cell::Cell;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_8`).
    const GATE: u32 = DATA + 0x3910;
    const MAGIC: u32 = 0x5e25_0022;

    const ORTHO_ENTRY: u32 = 0x0037_7458;
    const IRR_ENTRY: u32 = 0x0038_9840;

    /// Private fixture range: DATA + 0xf4_0000 .. DATA + 0xf8_0000.
    const FIX: u32 = DATA + 0xf4_0000;

    // --- PS2GraphicsMan_SetOrtho fixture. -----------------------------------------------------

    const GFX: u32 = FIX;
    const DISPLAY_OBJ: u32 = FIX + 0x8000;
    const RESULT: u32 = FIX + 0x10000;

    thread_local! {
        /// Display-query call index within one run and the desired negative-path bits.
        static ORTHO_CALL: Cell<u32> = const { Cell::new(0) };
        static ORTHO_PATTERN: Cell<u32> = const { Cell::new(0) };
    }

    /// Map the display-query fakes to forced results: calls 0/1 are the `<<3` width/height
    /// conversions (bit 28 selects the halving path) and calls 2/3 are the 64-bit width/height
    /// conversions (the whole value's sign selects the halving path). Calls from inside the real
    /// `SetScissorClamped` keep the default positive hashed answer.
    fn ortho_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let target = r[0] as u32;
        if target != FAKE && target != FAKE + 0x10 {
            return fakes::kernel_map(c, r);
        }
        let idx = ORTHO_CALL.with(|x| {
            let n = x.get();
            x.set(n + 1);
            n
        });
        if idx >= 4 {
            return fakes::kernel_map(c, r);
        }
        let pat = ORTHO_PATTERN.with(|p| p.get());
        let neg = (pat >> idx) & 1 != 0;
        let forced = if idx < 2 {
            if neg {
                0x0000_0000_1000_0140
            } else {
                0x0000_0000_0000_0140
            }
        } else if neg {
            0xffff_ffff_8000_0281
        } else {
            0x0000_0000_0000_0281
        };
        Map::AsWith(*r, forced)
    }

    fn ortho_old(c: &mut Cpu) {
        ssx3_ee::s12::f_00377458__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn ortho_new(c: &mut Cpu) {
        a_ps2_graphics_man_set_ortho(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn f(x: f32) -> u32 {
        x.to_bits()
    }

    fn uf(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        f(lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo))
    }

    /// `PS2GraphicsMan_SetOrtho` boundary, 240 seeds (15 for each of the 16 negative-path
    /// patterns). Reached branches:
    /// - mode 0x31 (`bias` big, big depth constants) and other modes (normal bias/depths);
    /// - view index 0 and 1; zero, negative and positive halfword display `this` deltas;
    /// - all four display-query conversion signs (halving/doubling and direct paths) in every
    ///   combination;
    /// - plausible and edge-case float arguments (including zero/denormal/±max), including
    ///   `near` negative and `far` positive, both non-zero;
    /// - the real `SetScissorClamped` runs on the same manager for the resulting quadrants.
    /// Not reached: the generated body's event check (a single call, far below the 60 Hz
    /// budget) and call-unwind returns (the boundary fake never unwinds).
    #[test]
    fn ps2_graphics_man_set_ortho_boundary() {
        fakes::boundary_mapped(
            ortho_old,
            ortho_new,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ORTHO_ENTRY as u64, 0);
                c.pc = ORTHO_ENTRY;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | GFX as u64;
                c.bus.write32(GATE, MAGIC);
                let pattern = seed % 16;
                let within = seed / 16;
                ORTHO_CALL.with(|x| x.set(0));
                ORTHO_PATTERN.with(|p| p.set(pattern));

                fill(c, &mut r, GFX, 0x7000 / 4);
                fill(c, &mut r, DISPLAY_OBJ, 0x40 / 4);

                c.bus.write32(GFX + DISPLAY, DISPLAY_OBJ);
                let delta_w: i16 = match within % 4 {
                    0 => -8,
                    2 => -0x40,
                    _ => 0,
                };
                let delta_h: i16 = match within % 4 {
                    1 => -4,
                    3 => 0x20,
                    _ => 0,
                };
                c.bus.write16(DISPLAY_OBJ + 0x50, delta_w as u16);
                c.bus.write32(DISPLAY_OBJ + 0x54, FAKE);
                c.bus.write16(DISPLAY_OBJ + 0x58, delta_h as u16);
                c.bus.write32(DISPLAY_OBJ + 0x5c, FAKE + 0x10);

                let idx = (within % 2) as u32;
                c.bus.write32(GFX + CUR_VIEW, idx);
                let mode = if within % 3 == 0 {
                    0x31
                } else {
                    0x10 + (within % 4) as u32
                };
                c.bus.write32(GFX + MODE, mode);

                let view = GFX + VIEWS + idx * VIEW_STRIDE;
                let rect = [
                    uf(&mut r, -64.0, 64.0),
                    uf(&mut r, -64.0, 64.0),
                    uf(&mut r, 1.0, 640.0),
                    uf(&mut r, 1.0, 480.0),
                ];
                put_words(c, view, &rect);
                put_words(
                    c,
                    GAME_GP - GP_BIAS,
                    &[
                        f(0.5),
                        f(-0.25),
                        f(65535.0),
                        f(16777215.0),
                        f(255.0),
                        f(65535.0),
                        f(0.5),
                        f(1.0),
                        f(2.0),
                        f(3.0),
                    ],
                );

                let args = if within % 5 == 0 {
                    [0; 6].map(|_| r.edge_f32())
                } else {
                    [
                        uf(&mut r, -32.0, 32.0),
                        uf(&mut r, -32.0, 32.0),
                        uf(&mut r, 1.0, 640.0),
                        uf(&mut r, 1.0, 480.0),
                        uf(&mut r, -16.0, 0.0),
                        uf(&mut r, 1.0, 4096.0),
                    ]
                };
                for (i, a) in args.into_iter().enumerate() {
                    c.f[12 + i] = a;
                }
            },
            ortho_map,
            &[],
        );
    }

    // --- Irradiance_Rotate fixture. -----------------------------------------------------------

    const IRR: u32 = FIX + 0x1000;
    const ROT: u32 = FIX + 0x2000;
    const IRR_RESULT: u32 = FIX + 0x100;

    fn irradiance_old(c: &mut Cpu) {
        ssx3_ee::s12::f_00389840__generated(c);
        c.bus.write64(IRR_RESULT, c.g[V0][0]);
    }

    fn irradiance_new(c: &mut Cpu) {
        a_irradiance_rotate(c);
        c.bus.write64(IRR_RESULT, c.g[V0][0]);
    }

    /// `Irradiance_Rotate` boundary, 200 seeds. Reached branches/loop cases:
    /// - empty range (`last < first`), single channel at 0 and at the last column, 2/3/4
    ///   channels, and random bounded ranges;
    /// - 64-bit signs: `last` negative in its high word (skips although its low word is 1) and
    ///   `first` negative in its high word with low word 2 (enters and writes channel 2 once);
    /// - negative low-word single channel `-1` (wrapping column offset 0xffff_fffc);
    /// - random and edge-case (zero/denormal/±max) coefficients and matrix entries.
    /// Not reached: a loop back-edge event (cycles stay far below the 60 Hz budget).
    /// The loop cannot take an unbounded range here: every non-random class terminates in one
    /// iteration and random ranges stay within 0..=3.
    #[test]
    fn irradiance_rotate_boundary() {
        fakes::boundary_mapped(
            irradiance_old,
            irradiance_new,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ IRR_ENTRY as u64, 0);
                c.pc = IRR_ENTRY;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write32(GATE, MAGIC);

                fill(c, &mut r, IRR - 0x40, 0x140 / 4);
                fill(c, &mut r, ROT, 0x40 / 4);
                for i in 0..0xa0 / 4 {
                    let v = if seed % 9 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(4.0)
                    };
                    c.bus.write32(IRR + 4 * i, v);
                }
                for i in 0..9 {
                    let v = if seed % 7 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(1.0)
                    };
                    c.bus.write32(ROT + 4 * i, v);
                }

                let (first, last) = match seed % 10 {
                    0 => (0u64, 0xffff_ffff_0000_0001u64),
                    1 => (0xffff_ffff_0000_0002u64, 0u64),
                    2 => (2, 1),
                    3 => (0, 0),
                    4 => (3, 3),
                    5 => (0, 1),
                    6 => (1, 3),
                    7 => (0, 3),
                    8 => (0xffff_ffff_ffff_ffffu64, 0xffff_ffff_ffff_ffffu64),
                    _ => {
                        let f = r.next_u32() % 3;
                        let l = f + r.next_u32() % (4 - f);
                        (f as u64, l as u64)
                    }
                };
                let high = match seed % 3 {
                    0 => 0u64,
                    1 => 0xdead_beef_0000_0000u64,
                    _ => (r.next_u32() as u64) << 32,
                };
                c.g[A0][0] = high | IRR as u64;
                c.g[ssx3_ee_rt::cpu::reg::A1][0] = high | ROT as u64;
                c.g[ssx3_ee_rt::cpu::reg::A2][0] = first;
                c.g[ssx3_ee_rt::cpu::reg::A3][0] = last;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
