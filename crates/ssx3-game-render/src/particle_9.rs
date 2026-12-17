//! `particle_9` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-9`): `PS2GraphicsMan_SetPerspective`, `PS2GraphicsMan_v111`,
//! `Irradiance_AddDirectionalScaled` and `PS2GraphicsMan_v91`.
//!
//! The graphics manager, its current-view record, the projection/screen/clip matrices and
//! viewport quads, the display method table, and the SH irradiance accumulator all stay in
//! guest RAM at their real layouts and addresses, reached through the named offsets below.
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes, so the call logs match the generated twins' calls. The display
//! width/height queries are the real slots 10/11 (`cPS2GraphicsMan_GetScreenWidth` /
//! `GetScreenHeight`) reached through the display table.
//!
//! `PS2GraphicsMan_SetPerspective` needs the old `0xc0`-byte stack frame for the two words
//! `Math_SinCos` writes through its output pointers (the accepted bridge to the installed
//! `Math_SinCos` owner); the gated fake writes them in the boundary fixture. Everything else
//! is typed locals.
//!
//! Floats: the perspective projection arithmetic, conversions (`div.s`/`mul.s`/`add.s`/
//! `sub.s`/`cvt.s.w` and the unsigned halving conversions) run on [`FpuF32`] in the old
//! instruction order; the `v111` blend accumulation uses the VU0 FMAC operation order on
//! [`VuF32`] (`mul`, then `madd` with the 0.01 scale, plus the `mula` multiply by VF0.w);
//! `Irradiance_AddDirectionalScaled` runs its whole SH projection on [`FpuF32`]; the clip
//! point transform (`mula`/`madda`/`madda`/`madd`) uses [`VuF32`] and the `1/w` divide and
//! bound compares use [`FpuF32`].
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart
//! from the `Math_SinCos` output slots), the old `mult` LO/HI scratch words, FPU/VU0 scratch
//! leftovers, stale argument lanes for callees that ignore them, and event back-edge
//! delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never make
//! an event due). Kernel services: none.

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type Row = [VuF32; 4];
type Mat4 = [Row; 4];

// --- Guest functions still called by address. --------------------------------------------------

const MATH_SIN_COS: u32 = 0x0031_be50;
const TAN_FUNC: u32 = 0x0040_d588;
const SET_SCISSOR_CLAMPED: u32 = 0x0037_6938;
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;

// --- Graphics manager / view layout. ----------------------------------------------------------

const GM_VIEW_TABLE: u32 = 0x10d8;
const GM_CURRENT_VIEW: u32 = 0x10dc;
const GM_MODE: u32 = 0x5a40;
const GM_VIEWS: u32 = 0x6d20;
const VIEW_STRIDE: u32 = 0x230;
const VIEW_X: u32 = 0x00;
const VIEW_Y: u32 = 0x04;
const VIEW_W: u32 = 0x08;
const VIEW_H: u32 = 0x0c;
const VIEW_NEAR: u32 = 0x10;
const VIEW_FAR: u32 = 0x14;
const VIEW_FOV: u32 = 0x18;
const VIEW_DEPTH: u32 = 0x1c;
const VIEW_ORTHO: u32 = 0x20;
const VIEW_SLOT_WIDTH: u32 = 0x50;
const VIEW_SLOT_HEIGHT: u32 = 0x58;
const VIEW_SLOT_FN: u32 = 4;
const MODE_LARGE: u32 = 0x31;

const GM_FOV: u32 = 0x5908;
const GM_FAR: u32 = 0x590c;
const GM_CLAMP_MODE: u32 = 0x6b94;
const GM_CLAMP_SX: u32 = 0x6ba0;
const GM_CLAMP_SY: u32 = 0x6ba4;

const GM_ZCONST_A: u32 = 0x5910;
const GM_ZCONST_B: u32 = 0x5920;
const GM_ZCONST_C: u32 = 0x5924;
const GM_ZCONST_D: u32 = 0x5928;
const GM_ZCONST_E: u32 = 0x592c;

/// Screen matrix (`0x6af0`), clip-bounds/matrix area (`0x6b30..0x6b90`), projection matrix
/// (`0x5840..0x5860`), guard-band matrix (`0x57c0..0x57fc`) and quads (`0x5840` etc.).
const GM_M6AF0: u32 = 0x6af0;
const GM_Q6B70: u32 = 0x6b70;
const GM_Q6B80: u32 = 0x6b80;
const GM_M5860: u32 = 0x5860;
const GM_Q58E0: u32 = 0x58e0;
const GM_Q58F0: u32 = 0x58f0;
const GM_M57C0: u32 = 0x57c0;
const GM_Q5840: u32 = 0x5840;
const GM_Q5850: u32 = 0x5850;
const GM_CLIP_VALID: u32 = 0x6b90;

/// Clip-code matrix and bounds (`PS2GraphicsMan_v91`).
const CLIP_MATRIX: u32 = 0x6b30;
const CLIP_MIN_X: u32 = 0x6b70;
const CLIP_MIN_Y: u32 = 0x6b74;
const CLIP_MAX_Z: u32 = 0x6b78;
const CLIP_MAX_X: u32 = 0x6b80;
const CLIP_MAX_Y: u32 = 0x6b84;
const CLIP_MIN_Z: u32 = 0x6b88;

/// `PS2GraphicsMan_v111` default output buffer field.
const GM_OUT_BUFFER: u32 = 0x13e8;
/// VU0 `I` register for the hundredths weight scale (`0.01f`).
const BLEND_WEIGHT_SCALE: VuF32 = VuF32(0x3c23_d70a);
const BLEND_RECORD_STRIDE: u32 = 0x0c;
const BLEND_INFLUENCE_STRIDE: u32 = 0x04;
const MATRIX_STRIDE: u32 = 0x40;
const ROW_STRIDE: u32 = 0x10;

/// `Irradiance_AddDirectionalScaled`: SH coefficient block (channel stride 4, coefficient
/// block stride 0x10) and the `gp`-relative SH basis constants (offsets from `gp`).
const SH_BAND0: u32 = 0x00;
const SH_BAND1_X: u32 = 0x70;
const SH_BAND1_Y: u32 = 0x80;
const SH_BAND1_Z: u32 = 0x90;
const SH_BAND2_END: u32 = 0x60;
const SH_CHANNEL_BYTES: u32 = 4;
const GP_SH_272C: u32 = 0x272c;
const GP_SH_2728: u32 = 0x2728;
const GP_SH_2724: u32 = 0x2724;
const GP_SH_2720: u32 = 0x2720;
const GP_SH_271C: u32 = 0x271c;
const GP_SH_2718: u32 = 0x2718;
const GP_SH_2714: u32 = 0x2714;
const GP_SH_2710: u32 = 0x2710;
const GP_SH_270C: u32 = 0x270c;
const GP_SH_2708: u32 = 0x2708;
const GP_SH_2704: u32 = 0x2704;

/// `gp`-relative projection constants.
const GP_DEPTH_LARGE_LO: u32 = 0x27c8;
const GP_DEPTH_LARGE_HI: u32 = 0x27c4;
const GP_DEPTH_LARGE_SCALE: u32 = 0x27c0;
const GP_DEPTH_SMALL_LO: u32 = 0x27bc;
const GP_DEPTH_SMALL_HI: u32 = 0x27b8;
const GP_DEPTH_SMALL_SCALE: u32 = 0x27b4;
const GP_ASPECT: u32 = 0x27b0;
const GP_CENTRE_HALF: u32 = 0x27ac;
const GP_ZCONST_A: u32 = 0x27a8;
const GP_ZCONST_B: u32 = 0x27a4;
const GP_ZCONST_E: u32 = 0x27a0;

const FRAME_0XC0: u32 = 0x0c0;

/// Loop back-edge heads for event delivery.
const SH_LOOP_HEAD: u32 = 0x0038_93a8;
const BLEND_INNER_HEAD: u32 = 0x0038_6c68;
const BLEND_OUTER_HEAD: u32 = 0x0038_6c00;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and
/// left lowered when `f` unwinds (the old prologue/epilogue).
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

/// The old unsigned-word `(float)v` conversion for a raw 32-bit result (the slow halving
/// path runs when the full 64-bit result is negative, as the old `as i64 < 0` tests do).
fn raw_to_fpu(v: u64) -> FpuF32 {
    let low = v as u32;
    if (v as i64) < 0 {
        let f = FpuF32::from_i32(((low >> 1) | (low & 1)) as i32);
        f + f
    } else {
        FpuF32::from_i32(low as i32)
    }
}

/// The old `(float)(u32)(v << 3)` conversion: the slow path halves the shifted word (its low
/// bit is zero, so no rounding bit is ORed in) and doubles it.
fn shift3_to_fpu(v: u64) -> FpuF32 {
    let shifted = (v as u32).wrapping_shl(3);
    if (shifted as i32) < 0 {
        let f = FpuF32::from_i32((shifted >> 1) as i32);
        f + f
    } else {
        FpuF32::from_i32(shifted as i32)
    }
}

#[inline]
fn read_row(c: &mut Cpu, a: u32) -> Row {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn write_row(c: &mut Cpu, a: u32, r: Row) {
    let q =
        (r[0].0 as u128) | (r[1].0 as u128) << 32 | (r[2].0 as u128) << 64 | (r[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `mula` / `madda` / `madda` / `madd`: each row of `rows` weighted by the matching lane of
/// `v`, product rounded before every add.
fn vecmat(rows: &Mat4, v: [VuF32; 4]) -> [VuF32; 4] {
    std::array::from_fn(|i| {
        let acc = rows[0][i] * v[0];
        let acc = VuF32::madd(acc, rows[1][i], v[1]);
        let acc = VuF32::madd(acc, rows[2][i], v[2]);
        VuF32::madd(acc, rows[3][i], v[3])
    })
}

// --- PS2GraphicsMan_SetPerspective (0x376c58). ------------------------------------------------

/// `void PS2GraphicsMan_SetPerspective(PS2GraphicsMan* g, float fov, float near, float far)`
/// (0x0037_6c58): store the view's near/far/fov and clear its ortho flag, ask the display for
/// its width and height through vtable slots 10/11, convert them (fast and unsigned-halving
/// paths), take `Math_SinCos(fov)` and `tanf(fov)` to scale the focal lengths, build the screen
/// matrix and GS quads, then the guard-band clip matrix, projection matrix and clip quads,
/// finish with `PS2GraphicsMan_SetScissorClamped(g, x, y, w, h)` and reset the constants at
/// `g+0x5910..0x592c`.
pub fn ps2_graphics_man_set_perspective(
    c: &mut Cpu,
    g_full: u64,
    fov: FpuF32,
    near: FpuF32,
    far: FpuF32,
) -> R<()> {
    let g = g_full as u32;
    with_frame(c, FRAME_0XC0, |c, frame| {
        // The current view record: clear its ortho flag and store near/far/fov.
        let cur = rd32(c, g.wrapping_add(GM_CURRENT_VIEW));
        let view_w = g
            .wrapping_add(cur.wrapping_mul(VIEW_STRIDE))
            .wrapping_add(GM_VIEWS);
        wr32(c, view_w.wrapping_add(VIEW_ORTHO), 0);
        wrf(c, view_w.wrapping_add(VIEW_NEAR), near);
        wrf(c, view_w.wrapping_add(VIEW_FAR), far);
        wrf(c, view_w.wrapping_add(VIEW_FOV), fov);

        // Reload the view index and mode, then the view rectangle (x, y, w, h) and depth.
        let cur2 = rd32(c, g.wrapping_add(GM_CURRENT_VIEW));
        let mode = rd32(c, g.wrapping_add(GM_MODE));
        let view_r = g
            .wrapping_add(cur2.wrapping_mul(VIEW_STRIDE))
            .wrapping_add(GM_VIEWS);
        let h = rdf(c, view_r.wrapping_add(VIEW_H));
        let x = rdf(c, view_r.wrapping_add(VIEW_X));
        let y = rdf(c, view_r.wrapping_add(VIEW_Y));
        let w = rdf(c, view_r.wrapping_add(VIEW_W));

        let gp = c.g[GP][0] as u32;
        let (zlo, zhi, zscale) = if mode != MODE_LARGE {
            let zlo = rdf(c, gp.wrapping_sub(GP_DEPTH_SMALL_LO));
            let zhi = rdf(c, gp.wrapping_sub(GP_DEPTH_SMALL_HI));
            let zscale = rdf(c, gp.wrapping_sub(GP_DEPTH_SMALL_SCALE));
            (zlo, zhi, zscale)
        } else {
            let zlo = rdf(c, gp.wrapping_sub(GP_DEPTH_LARGE_LO));
            let zhi = rdf(c, gp.wrapping_sub(GP_DEPTH_LARGE_HI));
            let zscale = rdf(c, gp.wrapping_sub(GP_DEPTH_LARGE_SCALE));
            (zlo, zhi, zscale)
        };

        // Store the fov/far on the manager, then query display height (slot 11) and width
        // (slot 10), reloading the display table between calls as the old body does.
        let vt = rd32(c, g.wrapping_add(GM_VIEW_TABLE));
        wrf(c, g.wrapping_add(GM_FAR), far);
        wrf(c, g.wrapping_add(GM_FOV), fov);

        let delta_h = c.lh(vt.wrapping_add(VIEW_SLOT_HEIGHT)) as i32;
        let fn_h = rd32(c, vt.wrapping_add(VIEW_SLOT_HEIGHT + VIEW_SLOT_FN));
        let height_ret = call_full(
            c,
            fn_h,
            [sx(g.wrapping_add(delta_h as u32)), 0, 0, 0, 0, 0, 0, 0],
        )?;

        let vt = rd32(c, g.wrapping_add(GM_VIEW_TABLE));
        let delta_w = c.lh(vt.wrapping_add(VIEW_SLOT_WIDTH)) as i32;
        let fn_w = rd32(c, vt.wrapping_add(VIEW_SLOT_WIDTH + VIEW_SLOT_FN));
        let width_ret = call_full(
            c,
            fn_w,
            [sx(g.wrapping_add(delta_w as u32)), 0, 0, 0, 0, 0, 0, 0],
        )?;

        // Height and width to floats (old unsigned conversions), then the aspect ratio.
        let height_f = raw_to_fpu(height_ret);
        let four_thirds = rdf(c, gp.wrapping_sub(GP_ASPECT));
        let scaled_h = height_f * four_thirds;
        let width_f = raw_to_fpu(width_ret);
        let aspect = scaled_h.div(width_f);

        // Math_SinCos(fov, sp+0, sp+4).
        c.f[12] = fov.0;
        let sp_full = c.g[SP][0];
        call_full(c, MATH_SIN_COS, [sp_full, sp_full | 4, 0, 0, 0, 0, 0, 0])?;
        let sin = rdf(c, frame);
        let cos = rdf(c, frame.wrapping_add(4));

        let half = FpuF32(0x3f00_0000);
        let sin_over_cos = sin.div(cos);
        let half_w = w * half;
        let mut sx_scale = half_w.div(sin_over_cos);
        let clamp1 = rd32(c, g.wrapping_add(GM_CLAMP_MODE)) as i32 as i64;
        let mut sy_scale = sx_scale * aspect;
        if (0..3).contains(&clamp1) {
            let kx = rdf(c, g.wrapping_add(GM_CLAMP_SX));
            let ky = rdf(c, g.wrapping_add(GM_CLAMP_SY));
            sx_scale = sx_scale * kx;
            sy_scale = sy_scale * ky;
        }

        // First screen-size pair (width then height, both scaled by 8 for the offsets).
        let vt = rd32(c, g.wrapping_add(GM_VIEW_TABLE));
        let delta_w2 = c.lh(vt.wrapping_add(VIEW_SLOT_WIDTH)) as i32;
        let fn_w2 = rd32(c, vt.wrapping_add(VIEW_SLOT_WIDTH + VIEW_SLOT_FN));
        let width2_ret = call_full(
            c,
            fn_w2,
            [sx(g.wrapping_add(delta_w2 as u32)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let width8_f = shift3_to_fpu(width2_ret);

        let vt = rd32(c, g.wrapping_add(GM_VIEW_TABLE));
        let delta_h2 = c.lh(vt.wrapping_add(VIEW_SLOT_HEIGHT)) as i32;
        let fn_h2 = rd32(c, vt.wrapping_add(VIEW_SLOT_HEIGHT + VIEW_SLOT_FN));
        let thirty_two_k = FpuF32(0x4700_0000);
        let off_x = thirty_two_k - width8_f;
        let height2_ret = call_full(
            c,
            fn_h2,
            [sx(g.wrapping_add(delta_h2 as u32)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let height8_f = shift3_to_fpu(height2_ret);

        // Screen matrix and GS viewport quads.
        let sixteen = FpuF32(0x4180_0000);
        let one = FpuF32::ONE;
        let neg_zscale = -zscale;
        let far_minus_near = far - near;
        let h_half = h * half;
        wr32(c, g.wrapping_add(GM_M6AF0 + 0x10), 0);
        let w_half = w * half;
        let f5a = neg_zscale * near;
        let f1b = h_half + y;
        wr32(c, g.wrapping_add(GM_M6AF0 + 0x30), 0);
        let f0b = w_half + x;
        wr32(c, g.wrapping_add(GM_M6AF0 + 0x04), 0);
        let za = f5a.div(far_minus_near);
        wr32(c, g.wrapping_add(GM_M6AF0 + 0x34), 0);
        let off_y = thirty_two_k - height8_f;
        wr32(c, g.wrapping_add(GM_M6AF0 + 0x08), 0);
        let f0c = f0b * sixteen;
        wr32(c, g.wrapping_add(GM_M6AF0 + 0x18), 0);
        let f1c = f1b * sixteen;
        let neg_sy = -sy_scale;
        c.f[12] = fov.0;
        let f6a = sx_scale * sixteen;
        let f1d = f1c + off_y;
        wrf(c, g.wrapping_add(GM_M6AF0 + 0x28), za);
        let f2b = neg_sy * sixteen;
        let f0d = f0c + off_x;
        wrf(c, g.wrapping_add(GM_M6AF0), f6a);
        let neg_far = -far;
        wrf(c, g.wrapping_add(GM_M6AF0 + 0x24), f1d);
        wrf(c, g.wrapping_add(GM_M6AF0 + 0x14), f2b);
        let f6b = x + w;
        wrf(c, g.wrapping_add(GM_M6AF0 + 0x20), f0d);
        let f2c = y + h;
        let f3a = neg_far * za;
        let depth1 = rdf(c, view_w.wrapping_add(VIEW_DEPTH));
        let f6c = f6b * sixteen;
        let f2d = f2c * sixteen;
        wrf(c, g.wrapping_add(GM_M6AF0 + 0x2c), one);
        let zb = f3a + depth1;
        wr32(c, g.wrapping_add(GM_M6AF0 + 0x0c), 0);
        let f0e = za * far;
        wr32(c, g.wrapping_add(GM_M6AF0 + 0x1c), 0);
        let f1e = x * sixteen;
        wr32(c, g.wrapping_add(GM_M6AF0 + 0x3c), 0);
        let inv_near = one.div(near);
        wr32(c, g.wrapping_add(GM_CLIP_VALID), 0);
        let inv_far = one.div(far);
        wrf(c, g.wrapping_add(GM_M6AF0 + 0x38), zb);
        let f4a = y * sixteen;
        let f5b = za * near;
        let aspect2 = w.div(h);
        let f6d = f6c + off_x;
        let f2e = f2d + off_y;
        wrf(c, g.wrapping_add(GM_Q6B70 + 0x0c), inv_near);
        let f0f = f0e + zb;
        wrf(c, g.wrapping_add(GM_Q6B80 + 0x0c), inv_far);
        let f1f = f1e + off_x;
        wrf(c, g.wrapping_add(GM_Q6B80), f6d);
        let f4b = f4a + off_y;
        wrf(c, g.wrapping_add(GM_Q6B80 + 0x04), f2e);
        let f5c = f5b + zb;
        wrf(c, g.wrapping_add(GM_Q6B80 + 0x08), f0f);
        let aspect2b = aspect * aspect2;
        wrf(c, g.wrapping_add(GM_Q6B70), f1f);
        wrf(c, g.wrapping_add(GM_Q6B70 + 0x04), f4b);
        wrf(c, g.wrapping_add(GM_Q6B70 + 0x08), f5c);

        // 1 / tan(fov), twice (the fake answers the same way as the real tanf).
        c.f[12] = fov.0;
        call_full(c, TAN_FUNC, [0; 8])?;
        let tan1 = FpuF32(c.f[0]);
        let px_raw = one.div(tan1);
        c.f[12] = fov.0;
        call_full(c, TAN_FUNC, [0; 8])?;
        let tan2 = FpuF32(c.f[0]);
        let py_raw = one.div(tan2);
        let clamp2 = rd32(c, g.wrapping_add(GM_CLAMP_MODE)) as i32 as i64;
        let mut py = py_raw * aspect2b;
        let mut px = px_raw;
        if (0..3).contains(&clamp2) {
            let kx = rdf(c, g.wrapping_add(GM_CLAMP_SX));
            let ky = rdf(c, g.wrapping_add(GM_CLAMP_SY));
            px = px * kx;
            py = py * ky;
        }

        // Second screen-size pair (width then height, raw conversions).
        let vt = rd32(c, g.wrapping_add(GM_VIEW_TABLE));
        let delta_w3 = c.lh(vt.wrapping_add(VIEW_SLOT_WIDTH)) as i32;
        let fn_w3 = rd32(c, vt.wrapping_add(VIEW_SLOT_WIDTH + VIEW_SLOT_FN));
        let width3_ret = call_full(
            c,
            fn_w3,
            [sx(g.wrapping_add(delta_w3 as u32)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let sw_f = raw_to_fpu(width3_ret);

        let vt = rd32(c, g.wrapping_add(GM_VIEW_TABLE));
        let sw_half = sw_f * half;
        let w_half2 = w * half;
        let delta_h3 = c.lh(vt.wrapping_add(VIEW_SLOT_HEIGHT)) as i32;
        let fn_h3 = rd32(c, vt.wrapping_add(VIEW_SLOT_HEIGHT + VIEW_SLOT_FN));
        let center_x = (w_half2 - sw_half) + x;
        let height3_ret = call_full(
            c,
            fn_h3,
            [sx(g.wrapping_add(delta_h3 as u32)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let sh_f = raw_to_fpu(height3_ret);

        // Projection matrix, guard-band matrix and clip quads.
        let mut f4b = far + far;
        let one2 = FpuF32::ONE;
        let f10 = far + near;
        let f7b = h * half;
        wrf(c, g.wrapping_add(GM_M5860), px);
        let f3b = sh_f * half;
        wrf(c, g.wrapping_add(GM_M5860 + 0x2c), one2);
        f4b = f4b * near;
        wr32(c, g.wrapping_add(GM_M5860 + 0x04), 0);
        let abs_cx = center_x.abs();
        let c2048 = FpuF32(0x4500_0000);
        let f3c = f7b - f3b;
        let fmn = far - near;
        let neg_f4b = -f4b;
        let centre_half = rdf(c, gp.wrapping_sub(GP_CENTRE_HALF));
        let f2b = abs_cx + abs_cx;
        wrf(c, g.wrapping_add(GM_M5860 + 0x14), py);
        let cy = f3c + y;
        wr32(c, g.wrapping_add(GM_M5860 + 0x08), 0);
        let abs_cy = cy.abs();
        let zz = f10.div(fmn);
        let zw = neg_f4b.div(fmn);
        wr32(c, g.wrapping_add(GM_M5860 + 0x0c), 0);
        let f0b = abs_cy + abs_cy;
        wr32(c, g.wrapping_add(GM_M5860 + 0x10), 0);
        let gw = c2048 - f2b;
        wr32(c, g.wrapping_add(GM_M5860 + 0x18), 0);
        let cy_2047 = cy + centre_half;
        wr32(c, g.wrapping_add(GM_M5860 + 0x1c), 0);
        let cx_2047 = center_x + centre_half;
        wr32(c, g.wrapping_add(GM_M5860 + 0x20), 0);
        let gh = c2048 - f0b;
        wrf(c, g.wrapping_add(GM_M5860 + 0x28), zz);
        let neg_h_half = -f7b;
        wrf(c, g.wrapping_add(GM_M5860 + 0x38), zw);
        let w_half3 = w * half;
        wrf(c, g.wrapping_add(GM_Q58F0 + 0x04), cy_2047);
        let w_over_gw = w.div(gw);
        wrf(c, g.wrapping_add(GM_Q58F0), cx_2047);
        wrf(c, g.wrapping_add(GM_Q58E0 + 0x04), neg_h_half);
        let h_over_gh = h.div(gh);
        wr32(c, g.wrapping_add(GM_M5860 + 0x24), 0);
        let gh_half = gh * half;
        wr32(c, g.wrapping_add(GM_M5860 + 0x30), 0);
        let gw_half = gw * half;
        wr32(c, g.wrapping_add(GM_M5860 + 0x34), 0);
        c.f[12] = x.0;
        wr32(c, g.wrapping_add(GM_M5860 + 0x3c), 0);
        wrf(c, g.wrapping_add(GM_Q58E0), w_half3);
        let guard_x = w_over_gw * px;
        let zlo2 = zlo;
        let guard_y = h_over_gh * py;
        wr32(c, g.wrapping_add(GM_Q58E0 + 0x0c), 0);
        c.f[13] = y.0;
        wrf(c, g.wrapping_add(GM_Q58E0 + 0x08), zlo2);
        c.f[14] = w.0;
        c.f[15] = h.0;
        let depth2 = rdf(c, view_w.wrapping_add(VIEW_DEPTH));
        wrf(c, g.wrapping_add(GM_M57C0), guard_x);
        let zhi2 = zhi;
        wrf(c, g.wrapping_add(GM_M57C0 + 0x14), guard_y);
        let zhi_depth = zhi2 + depth2;
        wr32(c, g.wrapping_add(GM_Q58F0 + 0x0c), 0);
        wr32(c, g.wrapping_add(GM_M57C0 + 0x04), 0);
        wr32(c, g.wrapping_add(GM_M57C0 + 0x08), 0);
        wrf(c, g.wrapping_add(GM_Q58F0 + 0x08), zhi_depth);
        wr32(c, g.wrapping_add(GM_M57C0 + 0x0c), 0);
        wr32(c, g.wrapping_add(GM_M57C0 + 0x10), 0);
        wr32(c, g.wrapping_add(GM_M57C0 + 0x18), 0);
        wr32(c, g.wrapping_add(GM_M57C0 + 0x1c), 0);
        wr32(c, g.wrapping_add(GM_M57C0 + 0x20), 0);
        wrf(c, g.wrapping_add(GM_M57C0 + 0x28), zz);
        wrf(c, g.wrapping_add(GM_M57C0 + 0x2c), one2);
        wrf(c, g.wrapping_add(GM_M57C0 + 0x38), zw);
        wrf(c, g.wrapping_add(GM_Q5840), gw_half);
        wrf(c, g.wrapping_add(GM_Q5840 + 0x04), -gh_half);
        wrf(c, g.wrapping_add(GM_Q5850), cx_2047);
        wrf(c, g.wrapping_add(GM_Q5850 + 0x04), cy_2047);
        wrf(c, g.wrapping_add(GM_Q5840 + 0x08), zlo);
        wr32(c, g.wrapping_add(GM_M57C0 + 0x24), 0);
        wr32(c, g.wrapping_add(GM_M57C0 + 0x30), 0);
        wr32(c, g.wrapping_add(GM_M57C0 + 0x34), 0);
        wr32(c, g.wrapping_add(GM_M57C0 + 0x3c), 0);
        wr32(c, g.wrapping_add(GM_Q5840 + 0x0c), 0);
        let depth3 = rdf(c, view_w.wrapping_add(VIEW_DEPTH));
        wr32(c, g.wrapping_add(GM_Q5850 + 0x0c), 0);
        let zhi_depth2 = zhi2 + depth3;
        wrf(c, g.wrapping_add(GM_Q5850 + 0x08), zhi_depth2);

        // Clamp the scissor with the view rectangle floats, then restore the constants.
        call_full(c, SET_SCISSOR_CLAMPED, [g_full, 0, 0, 0, 0, 0, 0, 0])?;
        let zcon_a = rdf(c, gp.wrapping_sub(GP_ZCONST_A));
        let zcon_b = rdf(c, gp.wrapping_sub(GP_ZCONST_B));
        let zcon_e = rdf(c, gp.wrapping_sub(GP_ZCONST_E));
        wrf(c, g.wrapping_add(GM_ZCONST_A), zcon_a);
        wrf(c, g.wrapping_add(GM_ZCONST_E), zcon_e);
        wrf(c, g.wrapping_add(GM_ZCONST_B), zcon_b);
        wr32(c, g.wrapping_add(GM_ZCONST_C), 0);
        wr32(c, g.wrapping_add(GM_ZCONST_D), 0);
        Ok(())
    })
}

// --- PS2GraphicsMan_v111 (0x386bd0). ----------------------------------------------------------

/// One weighted influence of a blend: `rows (+)= bone_matrix(bone) * (weight / 100)` in VU0
/// FMAC order. `inf` points at `{ s16 weight; u8 bone; u8 pad }`.
fn blend_bone_into(c: &mut Cpu, bones: u32, inf: u32, first: bool, rows: &mut Mat4) {
    let weight = c.lh(inf) as i16 as i32;
    let bone = c.lbu(inf.wrapping_add(2)) as u32;
    let m = bones.wrapping_add(bone.wrapping_shl(6));
    let w = VuF32(FpuF32::from_i32(weight).0) * BLEND_WEIGHT_SCALE;
    let src = [
        read_row(c, m),
        read_row(c, m.wrapping_add(ROW_STRIDE)),
        read_row(c, m.wrapping_add(2 * ROW_STRIDE)),
        read_row(c, m.wrapping_add(3 * ROW_STRIDE)),
    ];
    for r in 0..4usize {
        let src_row = src[r];
        let cur = rows[r];
        let new_row: Row = if first {
            std::array::from_fn(|l| src_row[l] * w)
        } else {
            std::array::from_fn(|l| {
                let acc = cur[l] * VuF32::ONE;
                VuF32::madd(acc, src_row[l], w)
            })
        };
        rows[r] = new_row;
    }
}

/// `void PS2GraphicsMan_v111(PS2GraphicsMan* gm, const Matrix* bones, int, const Blend*
/// blends, int count, Matrix* out)` (0x0038_6bd0): for each of the signed 64-bit `count` blends
/// (12 bytes: influence count and pointer), write into the next 64-byte output matrix the
/// weighted sum of the bone matrices (weights in hundredths, the first influence always
/// applied) and advance `out` (or `gm+0x13e8` when `out` is null).
pub fn ps2_graphics_man_blend_bone_matrices(
    c: &mut Cpu,
    gm: u32,
    bones: u32,
    blends: u32,
    count_full: u64,
    out_full: u64,
) {
    let mut out_ptr = if out_full == 0 {
        rd32(c, gm.wrapping_add(GM_OUT_BUFFER))
    } else {
        out_full as u32
    };
    if (count_full as i64) <= 0 {
        return;
    }
    let mut index: u64 = 0;
    loop {
        let out = out_ptr;
        out_ptr = out_ptr.wrapping_add(MATRIX_STRIDE);
        let blend = blends.wrapping_add((index as u32).wrapping_mul(BLEND_RECORD_STRIDE));
        let infs = rd32(c, blend.wrapping_add(4));
        let mut rows: Mat4 = [[VuF32::ZERO; 4]; 4];
        blend_bone_into(c, bones, infs, true, &mut rows);
        let blend_count = c.lw(blend) as i64;
        let next_index = sx((index as u32).wrapping_add(1)) as u64;
        if 1i64 < blend_count {
            let mut remaining = sx((blend_count as u32).wrapping_sub(1)) as u64;
            let mut inf = infs.wrapping_add(BLEND_INFLUENCE_STRIDE);
            loop {
                blend_bone_into(c, bones, inf, false, &mut rows);
                remaining = sx((remaining as u32).wrapping_sub(1)) as u64;
                inf = inf.wrapping_add(BLEND_INFLUENCE_STRIDE);
                if remaining == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, BLEND_INNER_HEAD);
                }
            }
        }
        for r in 0..4usize {
            write_row(c, out.wrapping_add(ROW_STRIDE * r as u32), rows[r]);
        }
        index = next_index;
        let more = (index as i64) < (count_full as i64);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, BLEND_OUTER_HEAD);
        }
    }
}

// --- Irradiance_AddDirectionalScaled (0x389308). ----------------------------------------------

/// `void Irradiance_AddDirectionalScaled(SH9Color* sh, const float rgb[3], float scale,
/// float x, float y, float z)` (0x0038_9308): for each of the three colour channels add the
/// scaled directional light's nine-term spherical-harmonic projection into `sh` (band 0 at
/// `sh+0x00`, band 2 terms at `sh+0x10..+0x60` in 0x10 strides, band 1 terms at
/// `sh+0x70/+0x80/+0x90`). The `gp`-relative basis constants are read before the channel loop.
pub fn irradiance_add_directional_scaled(
    c: &mut Cpu,
    sh: u32,
    rgb: u32,
    scale: FpuF32,
    x: FpuF32,
    y: FpuF32,
    z: FpuF32,
) {
    let three = FpuF32(0x4040_0000);
    let one = FpuF32::ONE;
    let x2 = x * x;
    let three_z = three * z;
    let y2 = y * y;
    let three_z2 = three_z * z;
    let xy_diff = x2 - y2;
    let z_term = three_z2 - one;

    let gp = c.g[GP][0] as u32;
    let k_272c = rdf(c, gp.wrapping_sub(GP_SH_272C));
    let k_2728 = rdf(c, gp.wrapping_sub(GP_SH_2728));
    let k_2724 = rdf(c, gp.wrapping_sub(GP_SH_2724));
    let k_2720 = rdf(c, gp.wrapping_sub(GP_SH_2720));
    let k_271c = rdf(c, gp.wrapping_sub(GP_SH_271C));
    let k_2718 = rdf(c, gp.wrapping_sub(GP_SH_2718));
    let k_2714 = rdf(c, gp.wrapping_sub(GP_SH_2714));
    let k_2710 = rdf(c, gp.wrapping_sub(GP_SH_2710));
    let k_270c = rdf(c, gp.wrapping_sub(GP_SH_270C));
    let k_2708 = rdf(c, gp.wrapping_sub(GP_SH_2708));
    let k_2704 = rdf(c, gp.wrapping_sub(GP_SH_2704));

    let mut band0_cursor = sh.wrapping_add(SH_BAND0);
    let mut rgb_cursor = rgb;
    let mut band2_cursor = sh.wrapping_add(SH_BAND2_END);
    let mut channel: u32 = 0;
    loop {
        let ch_off = channel.wrapping_shl(2);
        let rgb_val = rdf(c, rgb_cursor);
        let band0 = rdf(c, band0_cursor);
        let band1_x_ptr = sh.wrapping_add(SH_BAND1_X).wrapping_add(ch_off);
        let band1_y_ptr = sh.wrapping_add(SH_BAND1_Y).wrapping_add(ch_off);
        let band1_z_ptr = sh.wrapping_add(SH_BAND1_Z).wrapping_add(ch_off);

        let colour = rgb_val * scale;
        let f4_272c = colour * k_272c;
        channel = channel.wrapping_add(1);
        rgb_cursor = rgb_cursor.wrapping_add(SH_CHANNEL_BYTES);
        let more = (channel as i32 as i64) < 3;
        let stored_f4 = f4_272c;
        let f4_2728 = colour * k_2728;
        let f2 = stored_f4;
        let f11 = f4_2728 * x;
        let f12 = f4_2728 * y;
        let f13 = f4_2728 * z;
        let f4_2724 = colour * k_2724;
        let f2b = f2 * k_2710;
        let f11b = f11 * k_2718;
        let f6 = f4_2724 * x;
        let f8 = f4_2724 * y;
        let f4_2720 = colour * k_2720;
        let f9 = f6 * z;
        let f8b = f8 * z;
        let f7 = f4_2720 * z_term;
        let f4_2714 = colour * k_2714;
        let f6b = f6 * y;
        let f1 = f7 * k_270c;
        let f0b = f4_2714 * xy_diff;
        let f7b = f7 * k_2704;
        let f2c = f2b - f1;
        let f10 = f0b * k_2708;
        let f6c = f6b * k_271c;
        let new_band0 = band0 + f2c;
        let f9b = f9 * k_271c;
        let f8c = f8b * k_271c;
        wrf(c, band0_cursor, new_band0);
        let f12b = f12 * k_2718;
        let f13b = f13 * k_2718;
        band0_cursor = band0_cursor.wrapping_add(SH_CHANNEL_BYTES);

        let b2 = band2_cursor;
        let m50 = rdf(c, b2.wrapping_sub(0x50));
        let m40 = rdf(c, b2.wrapping_sub(0x40));
        let m30 = rdf(c, b2.wrapping_sub(0x30));
        let m50 = m50 + f10;
        let m20 = rdf(c, b2.wrapping_sub(0x20));
        let m40 = m40 - f10;
        let m10 = rdf(c, b2.wrapping_sub(0x10));
        let m30 = m30 + f7b;
        let m00 = rdf(c, b2);
        let m20 = m20 + f6c;
        let m10 = m10 + f9b;
        wrf(c, b2.wrapping_sub(0x50), m50);
        let m00 = m00 + f8c;
        wrf(c, b2.wrapping_sub(0x40), m40);
        wrf(c, b2.wrapping_sub(0x30), m30);
        wrf(c, b2.wrapping_sub(0x20), m20);
        wrf(c, b2.wrapping_sub(0x10), m10);
        wrf(c, b2, m00);
        band2_cursor = b2.wrapping_add(SH_CHANNEL_BYTES);

        let b1x = rdf(c, band1_x_ptr) + f11b;
        wrf(c, band1_x_ptr, b1x);
        let b1y = rdf(c, band1_y_ptr) + f12b;
        wrf(c, band1_y_ptr, b1y);
        let b1z = rdf(c, band1_z_ptr) + f13b;
        wrf(c, band1_z_ptr, b1z);

        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, SH_LOOP_HEAD);
        }
    }
}

// --- PS2GraphicsMan_v91 (0x37dbe8). -----------------------------------------------------------

/// `int PS2GraphicsMan_v91(PS2GraphicsMan* self, const Vec4* p)` (0x0037_dbe8): refresh the
/// view matrices when `self+0x6b90` is clear, transform `p` by the world-to-clip matrix
/// (VU0 `mula`/`madda`/`madda`/`madd`), divide x and y by w, and return the clip outcode:
/// x below/above (2/1), y below/above (8/4), and behind the eye (`1/w < 0`) flips with
/// `0x2f`, otherwise z above/below adds `0x20`/`0x10`.
pub fn ps2_graphics_man_clip_code(c: &mut Cpu, gfx_full: u64, p: u32) -> R<u32> {
    let gfx = gfx_full as u32;
    let valid = rd32(c, gfx.wrapping_add(GM_CLIP_VALID));
    if valid == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [gfx_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    let m = gfx.wrapping_add(CLIP_MATRIX);
    let rows = [
        read_row(c, m),
        read_row(c, m.wrapping_add(ROW_STRIDE)),
        read_row(c, m.wrapping_add(2 * ROW_STRIDE)),
        read_row(c, m.wrapping_add(3 * ROW_STRIDE)),
    ];
    let p_row = read_row(c, p);
    let v = vecmat(&rows, p_row);

    let x0 = FpuF32(v[0].0);
    let y0 = FpuF32(v[1].0);
    let z = FpuF32(v[2].0);
    let w = FpuF32(v[3].0);
    let inv_w = FpuF32::ONE.div(w);
    let x = x0 * inv_w;
    let y = y0 * inv_w;

    let mut code: u32 = 0;
    if x.lt(rdf(c, gfx.wrapping_add(CLIP_MIN_X))) {
        code |= 2;
    }
    if rdf(c, gfx.wrapping_add(CLIP_MAX_X)).lt(x) {
        code |= 1;
    }
    if y.lt(rdf(c, gfx.wrapping_add(CLIP_MIN_Y))) {
        code |= 8;
    }
    if rdf(c, gfx.wrapping_add(CLIP_MAX_Y)).lt(y) {
        code |= 4;
    }
    if inv_w.lt(FpuF32::ZERO) {
        code ^= 0x2f;
    } else {
        if rdf(c, gfx.wrapping_add(CLIP_MAX_Z)).lt(z) {
            code |= 0x20;
        }
        if z.lt(rdf(c, gfx.wrapping_add(CLIP_MIN_Z))) {
            code |= 0x10;
        }
    }
    Ok(code)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_ps2_graphics_man_set_perspective(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let g = arg64(c, 0);
    let fov = farg(c, 0);
    let near = farg(c, 1);
    let far = farg(c, 2);
    let r = ps2_graphics_man_set_perspective(c, g, fov, near, far);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_blend_bone_matrices(c: &mut Cpu) {
    ps2_graphics_man_blend_bone_matrices(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    ret(c);
}

fn a_irradiance_add_directional_scaled(c: &mut Cpu) {
    let sh = arg(c, 0);
    let rgb = arg(c, 1);
    let scale = farg(c, 0);
    let x = farg(c, 1);
    let y = farg(c, 2);
    let z = farg(c, 3);
    irradiance_add_directional_scaled(c, sh, rgb, scale, x, y, z);
    ret(c);
}

fn a_ps2_graphics_man_clip_code(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let gfx = arg64(c, 0);
    let p = arg(c, 1);
    let r = ps2_graphics_man_clip_code(c, gfx, p);
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0037_6c58,
        a_ps2_graphics_man_set_perspective,
        "PS2GraphicsMan_SetPerspective",
    ),
    (
        0x0038_6bd0,
        a_ps2_graphics_man_blend_bone_matrices,
        "PS2GraphicsMan_v111",
    ),
    (
        0x0038_9308,
        a_irradiance_add_directional_scaled,
        "Irradiance_AddDirectionalScaled",
    ),
    (
        0x0037_dbe8,
        a_ps2_graphics_man_clip_code,
        "PS2GraphicsMan_v91",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP, SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_9`).
    const GATE: u32 = DATA + 0x3920;
    const MAGIC: u32 = 0x5e25_0023;

    /// This module's private fixture range: `DATA + 0xf8_0000 .. DATA + 0xfc_0000`.
    const F: u32 = DATA + 0xf8_0000;

    // Perspective controls in the first fixture block.
    const P_CTRL: u32 = F;
    const P_W_N: u32 = P_CTRL;
    const P_H_N: u32 = P_CTRL + 4;
    const P_W_RETS: u32 = P_CTRL + 8;
    const P_H_RETS: u32 = P_CTRL + 0x20;
    const P_G: u32 = F + 0x1000;
    const P_DISPLAY: u32 = F + 0x10000;

    // Clip-code fixture block.
    const C_G: u32 = F + 0x12000;
    const C_P: u32 = F + 0x1a000;
    const C_RESULT: u32 = F + 0x1a100;

    // Blend fixture block.
    const BL_G: u32 = F + 0x20000;
    const BL_BONES: u32 = F + 0x21000;
    const BL_BLENDS: u32 = F + 0x22000;
    const BL_INFS: u32 = F + 0x22200;
    const BL_OUT: u32 = F + 0x23000;
    const BL_DEFAULT_OUT: u32 = F + 0x24000;

    /// Real `cPS2GraphicsMan` vtable slot 10/11 implementations (width/height queries).
    const GET_SCREEN_WIDTH: u32 = 0x0039_5330;
    const GET_SCREEN_HEIGHT: u32 = 0x0039_5350;

    // Irradiance fixture block.
    const IR_SH: u32 = F + 0x30000;
    const IR_RGB: u32 = F + 0x31000;

    /// Real `.lit4` words at the `gp`-relative SH basis slots (from the game image).
    const SH_CONSTS: [(u32, u32); 11] = [
        (0x272c, 0x3e90_6ec1),
        (0x2728, 0x3efa_2a2c),
        (0x2724, 0x3f8b_d89d),
        (0x2720, 0x3ea1_7b0f),
        (0x271c, 0x3f5b_ab86),
        (0x2718, 0x3f82_fc69),
        (0x2714, 0x3f0b_d89d),
        (0x2710, 0x3f62_dfc6),
        (0x270c, 0x3e7d_a72a),
        (0x2708, 0x3edb_ab86),
        (0x2704, 0x3f3e_3d71),
    ];

    /// Real `.lit4` words read by the perspective projection (depth range, aspect, centre,
    /// and the post-scissor constants).
    const PERSP_CONSTS: [(u32, u32); 11] = [
        (0x27c8, 0xcaff_fee7),
        (0x27c4, 0x4aff_fee7),
        (0x27c0, 0x4b7f_ffff),
        (0x27bc, 0xc6ff_ff00),
        (0x27b8, 0x46ff_ff00),
        (0x27b4, 0x477f_ff00),
        (0x27b0, 0x3faa_aaab),
        (0x27ac, 0x44ff_f000),
        (0x27a8, 0x471c_4000),
        (0x27a4, 0x447f_c000),
        (0x27a0, 0x3cd1_82aa),
    ];

    fn zero_stack(c: &mut Cpu) {
        for a in (SP - 0x1000..SP).step_by(4) {
            c.bus.write32(a, 0);
        }
    }

    // --- Gated fakes. ---------------------------------------------------------------------------

    /// `Math_SinCos(float angle, float* sin, float* cos)` (0x31be50): writes deterministic
    /// sin/cos words into the old frame's output slots, derived from the angle bits.
    fn fake_sin_cos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sin_cos),
                ssx3_ee::s10::f_0031be50__generated,
            );
        }
        let out_sin = c.g[A0][0] as u32;
        let out_cos = c.g[A1][0] as u32;
        let angle = c.f[12];
        const SINS: [u32; 6] = [
            0x3f80_0000,
            0xbf80_0000,
            0x3f00_0000,
            0xbe80_0000,
            0x0000_0000,
            0x3f40_0000,
        ];
        const COSES: [u32; 6] = [
            0x3f00_0000,
            0x3f00_0000,
            0x3f80_0000,
            0x3f00_0000,
            0x3f80_0000,
            0xbf00_0000,
        ];
        let h = fakes::mix(angle as u64 ^ 0x0031_be50);
        let i = (h as usize) % 6;
        let mantissa = angle & 0x000f_ffff;
        c.bus.write32(out_sin, SINS[i] ^ mantissa);
        c.bus
            .write32(out_cos, COSES[i] ^ (mantissa.rotate_left(7) & 0x000f_ffff));
        c.pc = c.g[RA][0] as u32;
    }

    /// `tanf(float angle)` (0x40d588): answers a deterministic float in `f0`.
    fn fake_tanf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_tanf), ssx3_ee::s15::f_0040d588__generated);
        }
        const TANS: [u32; 6] = [
            0x3f80_0000,
            0x4000_0000,
            0x3f00_0000,
            0x0000_0000,
            0xbf80_0000,
            0x3f40_0000,
        ];
        let angle = c.f[12];
        let h = fakes::mix(angle as u64 ^ 0x0040_d588);
        c.f[0] = TANS[(h as usize) % 6];
        c.pc = c.g[RA][0] as u32;
    }

    /// `PS2GraphicsMan_SetScissorClamped(self, x, y, w, h)` (0x376938): no outputs used.
    fn fake_set_scissor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_scissor),
                ssx3_ee::s12::f_00376938__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// `PS2GraphicsMan_UpdateViewMatrices(self)` (0x37d968): no outputs read back here.
    fn fake_update_view(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_view),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn next_ret(c: &mut Cpu, counter: u32, table: u32) -> u32 {
        let n = c.bus.read32(counter);
        c.bus.write32(counter, n.wrapping_add(1));
        c.bus.read32(table.wrapping_add(4 * (n % 3)))
    }

    /// `cPS2GraphicsMan_GetScreenWidth(self)` (0x395330): real vtable slot 10 implementation.
    fn fake_screen_width(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_screen_width),
                ssx3_ee::s13::f_00395330__generated,
            );
        }
        let v = next_ret(c, P_W_N, P_W_RETS);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `cPS2GraphicsMan_GetScreenHeight(self)` (0x395350): real vtable slot 11 implementation.
    fn fake_screen_height(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_screen_height),
                ssx3_ee::s13::f_00395350__generated,
            );
        }
        let v = next_ret(c, P_H_N, P_H_RETS);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031BE50),
                fake_sin_cos,
                prev_cell(fake_sin_cos),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040D588),
                fake_tanf,
                prev_cell(fake_tanf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00376938),
                fake_set_scissor,
                prev_cell(fake_set_scissor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update_view,
                prev_cell(fake_update_view),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395330),
                fake_screen_width,
                prev_cell(fake_screen_width),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395350),
                fake_screen_height,
                prev_cell(fake_screen_height),
            );
        });
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        zero_stack(c);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn setup_perspective(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x37_6c58, 0x0037_6c58);
        c.bus.write32(P_W_N, 0);
        c.bus.write32(P_H_N, 0);

        let rets = (seed / 12) % 3;
        let widths = match rets {
            0 => [0x280u32, 0x140, 0x280],
            1 => [0x8000_0280, 0x1000_0140, 0x8000_0280],
            _ => [0x0000_0280, 0x1000_0140, 0x8000_0280],
        };
        let heights = match rets {
            0 => [0x1e0u32, 0x0f0, 0x1e0],
            1 => [0x8000_01e0, 0x1000_00f0, 0x8000_01e0],
            _ => [0x8000_01e0, 0x0000_00f0, 0x1000_01e0],
        };
        for i in 0..3u32 {
            c.bus.write32(P_W_RETS + 4 * i, widths[i as usize]);
            c.bus.write32(P_H_RETS + 4 * i, heights[i as usize]);
        }

        fill(c, &mut r, P_G, 0x8000 / 4);
        fill(c, &mut r, P_DISPLAY, 0x100 / 4);
        for (off, val) in PERSP_CONSTS {
            c.bus.write32(GAME_GP.wrapping_sub(off), val);
        }

        let delta_w = [0i16, 4, -4, 0x7ffc, i16::MIN][((seed / 7) % 5) as usize];
        let delta_h = [0i16, -4, 4, i16::MIN, 0x7ffc][((seed / 11) % 5) as usize];
        c.bus.write16(P_DISPLAY + VIEW_SLOT_WIDTH, delta_w as u16);
        c.bus
            .write32(P_DISPLAY + VIEW_SLOT_WIDTH + VIEW_SLOT_FN, GET_SCREEN_WIDTH);
        c.bus.write16(P_DISPLAY + VIEW_SLOT_HEIGHT, delta_h as u16);
        c.bus.write32(
            P_DISPLAY + VIEW_SLOT_HEIGHT + VIEW_SLOT_FN,
            GET_SCREEN_HEIGHT,
        );

        let idx = seed % 3;
        c.bus.write32(P_G + GM_VIEW_TABLE, P_DISPLAY);
        c.bus.write32(P_G + GM_CURRENT_VIEW, idx);
        let mode = if seed % 3 == 0 {
            MODE_LARGE
        } else {
            0x10 + (seed % 4)
        };
        c.bus.write32(P_G + GM_MODE, mode);

        let edge = seed % 5 == 0;
        let mk = |r: &mut Rng, lo: f32, hi: f32| -> u32 {
            if edge {
                r.edge_f32()
            } else {
                (lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)).to_bits()
            }
        };
        let view = P_G + GM_VIEWS + idx * VIEW_STRIDE;
        c.bus.write32(view + VIEW_X, mk(&mut r, -64.0, 64.0));
        c.bus.write32(view + VIEW_Y, mk(&mut r, -64.0, 64.0));
        c.bus.write32(view + VIEW_W, mk(&mut r, 1.0, 640.0));
        c.bus.write32(view + VIEW_H, mk(&mut r, 1.0, 480.0));
        c.bus.write32(view + VIEW_DEPTH, mk(&mut r, 0.0, 4.0));

        let clamp = [0u32, 2, 3, 0xffff_ffff][((seed / 3) % 4) as usize];
        c.bus.write32(P_G + GM_CLAMP_MODE, clamp);
        c.bus.write32(P_G + GM_CLAMP_SX, mk(&mut r, 0.5, 1.5));
        c.bus.write32(P_G + GM_CLAMP_SY, mk(&mut r, 0.5, 1.5));

        c.f[12] = mk(&mut r, 0.2, 2.5);
        c.f[13] = mk(&mut r, 0.05, 20.0);
        c.f[14] = mk(&mut r, 50.0, 20000.0);
        c.f[15] = r.edge_f32();
        c.g[A0][0] = high_bits(&mut r, seed) | P_G as u64;
    }

    // --- PS2GraphicsMan_SetPerspective. ------------------------------------------------------
    // Branches reached over 180 seeds:
    // - mode == 0x31 (large depth constants) and mode != 0x31 (small constants);
    // - clamp mode 0/2 (scaled), 3 and 0xffffffff (not scaled), at both clamp checks;
    // - both fast and unsigned-halving paths of every conversion site: raw height/width
    //   (first pair), width/height shifted by 8 (middle pair), raw width/height (last pair),
    //   via the three return classes (all fast, all slow, mixed);
    // - positive, negative and extreme view-table deltas, view indices 0..2, high-bit
    //   incoming `g`, edge and ordinary rectangles/depths/fov/near/far, and the
    //   Math_SinCos/tanf/SetScissorClamped calls with their float arguments.
    // Not reached: callee unwinds (the fixture never sets an unwind index) and event delivery
    // (no cycles are charged; nothing waits).
    #[test]
    fn ps2_graphics_man_set_perspective_boundary() {
        install_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_00376c58__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_graphics_man_set_perspective(c);
        }
        fakes::boundary(old_entry, new_entry, 180, &|c, seed| {
            setup_perspective(c, seed);
        });
    }

    fn setup_blend(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x38_6bd0, 0x0038_6bd0);
        c.bus.write32(BL_G + GM_OUT_BUFFER, BL_DEFAULT_OUT);
        let edge = seed % 7 == 0;
        for k in 0..0x80u32 {
            let v = if edge {
                r.edge_f32()
            } else {
                (r.next_u32() as f32 / u32::MAX as f32 * 4.0 - 2.0).to_bits()
            };
            c.bus.write32(BL_BONES + 4 * k, v);
        }
        fill(c, &mut r, BL_OUT, 0x400 / 4);
        fill(c, &mut r, BL_DEFAULT_OUT, 0x400 / 4);
        for b in 0..4u32 {
            let n = match ((seed / 5 + b) % 7) as u32 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => 0xffff_ffff,
                _ => r.next_u32() % 5,
            };
            c.bus.write32(BL_BLENDS + 12 * b, n);
            c.bus.write32(BL_BLENDS + 12 * b + 4, BL_INFS + 0x10 * b);
            for i in 0..4u32 {
                let inf = BL_INFS + 0x10 * b + 4 * i;
                let w = match ((seed / 11 + b * 3 + i) % 6) as u32 {
                    0 => 0x8000u16,
                    1 => 0,
                    2 => 0xffff,
                    _ => (r.next_u32() % 401) as u16,
                };
                c.bus.write16(inf, w);
                c.bus.write8(inf + 2, (r.next_u32() % 8) as u8);
                c.bus.write8(inf + 3, r.next_u32() as u8);
            }
        }
        let out_full = match seed % 5 {
            0 => 0u64,
            1 => (0xdead_beefu64 << 32) | BL_OUT as u64,
            2 => (0xffff_ffffu64 << 32) | BL_OUT as u64,
            3 => sx(BL_OUT),
            _ => ((r.next_u32() as u64) << 32) | BL_OUT as u64,
        };
        let count = match seed % 6 {
            0 => 0u64,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            _ => match (seed / 6) % 4 {
                0 => 0xffff_ffff_ffff_ffff,
                1 => 0xffff_ffff_ffff_fffe,
                2 => 0x8000_0000_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            },
        };
        c.g[A0][0] = high_bits(&mut r, seed) | BL_G as u64;
        c.g[A1][0] = sx(BL_BONES);
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = sx(BL_BLENDS);
        c.g[T0][0] = count;
        c.g[T1][0] = out_full;
    }

    // --- PS2GraphicsMan_v111. ----------------------------------------------------------------
    // Branches reached over 120 seeds:
    // - count <= 0 and negative full 64-bit counts (skip the loop);
    // - blend counts 1..4 and 0 (the first influence is always applied; counts 0/1 have no
    //   extra-influence loop, 2..4 apply 1..3 more, a negative influence count also skips);
    // - null `out` (manager default at +0x13e8) and explicit `out` with noncanonical high bits;
    // - weights spanning negative/zero/positive/0xffff and edge/ordinary bone matrices;
    // - event checks are not reached (60 Hz fixtures charge no cycles).
    #[test]
    fn ps2_graphics_man_blend_bone_matrices_boundary() {
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_00386bd0__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_graphics_man_blend_bone_matrices(c);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            120,
            &|c, seed| setup_blend(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    fn setup_irradiance(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x38_9308, 0x0038_9308);
        let edge = seed % 4 == 0;
        let word = |r: &mut Rng| -> u32 {
            if edge {
                r.edge_f32()
            } else {
                (r.next_u32() as f32 / u32::MAX as f32 * 8.0 - 4.0).to_bits()
            }
        };
        for k in 0..0x30u32 {
            c.bus.write32(IR_SH + 4 * k, word(&mut r));
        }
        for k in 0..3u32 {
            c.bus.write32(IR_RGB + 4 * k, word(&mut r));
        }
        if seed % 3 == 0 {
            for (off, val) in SH_CONSTS {
                c.bus.write32(GAME_GP.wrapping_sub(off), val);
            }
        } else {
            for (off, _) in SH_CONSTS {
                c.bus.write32(GAME_GP.wrapping_sub(off), word(&mut r));
            }
        }
        c.g[A0][0] = high_bits(&mut r, seed) | IR_SH as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | IR_RGB as u64;
        c.f[12] = word(&mut r);
        c.f[13] = word(&mut r);
        c.f[14] = word(&mut r);
        c.f[15] = word(&mut r);
    }

    // --- Irradiance_AddDirectionalScaled. ----------------------------------------------------
    // Branches reached over 64 seeds: all three colour-channel iterations (continuing after
    // channels 0 and 1, exiting after channel 2), edge and ordinary floats for rgb/scale/
    // direction/SH coefficients, and both real and random `gp` basis constants. The event
    // back-edge check is not reached (no cycles are charged).
    #[test]
    fn irradiance_add_directional_scaled_boundary() {
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_00389308__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_irradiance_add_directional_scaled(c);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            64,
            &|c, seed| setup_irradiance(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    fn setup_clip(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x37_dbe8, 0x0037_dbe8);
        fill(c, &mut r, C_G, 0x6ba0 / 4);
        fill(c, &mut r, C_P, 4);
        c.bus.write64(C_RESULT, 0);
        c.bus.write32(
            C_G + GM_CLIP_VALID,
            if seed % 3 == 0 { 0 } else { 1 + seed % 7 },
        );
        let class = seed % 12;
        if class == 11 {
            for i in 0..16u32 {
                let v = if seed % 24 == 23 {
                    r.edge_f32()
                } else {
                    (r.next_u32() as f32 / u32::MAX as f32 * 4.0 - 2.0).to_bits()
                };
                c.bus.write32(C_G + CLIP_MATRIX + 4 * i, v);
            }
            for i in 0..4u32 {
                c.bus.write32(C_P + 4 * i, r.edge_f32());
            }
            for (off, sign) in [
                (CLIP_MIN_X, -1.0f32),
                (CLIP_MAX_X, 1.0),
                (CLIP_MIN_Y, -1.0),
                (CLIP_MAX_Y, 1.0),
                (CLIP_MIN_Z, -1.0),
                (CLIP_MAX_Z, 1.0),
            ] {
                let v = if edge_mix(&mut r, seed) {
                    r.edge_f32()
                } else {
                    sign.to_bits()
                };
                c.bus.write32(C_G + off, v);
            }
        } else {
            let mut identity = [0u32; 16];
            for i in 0..4u32 {
                identity[5 * i as usize] = 0x3f80_0000;
            }
            for i in 0..16u32 {
                c.bus
                    .write32(C_G + CLIP_MATRIX + 4 * i, identity[i as usize]);
            }
            let p: [f32; 4] = match class {
                0 => [0.0, 0.0, 0.0, 1.0],
                1 => [-2.0, 0.0, 0.0, 1.0],
                2 => [2.0, 0.0, 0.0, 1.0],
                3 => [0.0, -2.0, 0.0, 1.0],
                4 => [0.0, 2.0, 0.0, 1.0],
                5 => [0.0, 0.0, 2.0, 1.0],
                6 => [0.0, 0.0, -2.0, 1.0],
                7 => [0.0, 0.0, 2.0, -1.0],
                8 => [-2.0, 2.0, 2.0, -1.0],
                9 => [-2.0, -2.0, 2.0, 1.0],
                _ => [2.0, 2.0, -2.0, 1.0],
            };
            for i in 0..4u32 {
                c.bus.write32(C_P + 4 * i, p[i as usize].to_bits());
            }
            let bounds = [(-1.0f32).to_bits(), 1.0f32.to_bits()];
            c.bus.write32(C_G + CLIP_MIN_X, bounds[0]);
            c.bus.write32(C_G + CLIP_MAX_X, bounds[1]);
            c.bus.write32(C_G + CLIP_MIN_Y, bounds[0]);
            c.bus.write32(C_G + CLIP_MAX_Y, bounds[1]);
            c.bus.write32(C_G + CLIP_MIN_Z, bounds[0]);
            c.bus.write32(C_G + CLIP_MAX_Z, bounds[1]);
        }
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        let g_high = high_bits(&mut r, seed);
        let p_high = high_bits(&mut r, seed / 3);
        c.g[A0][0] = g_high | C_G as u64;
        c.g[A1][0] = p_high | C_P as u64;
    }

    fn edge_mix(r: &mut Rng, seed: u32) -> bool {
        (seed / 12) % 2 == 1 && r.next_u32() != 0
    }

    // --- PS2GraphicsMan_v91. -----------------------------------------------------------------
    // Branches reached over 96 seeds:
    // - stale (`self+0x6b90 == 0`, calling UpdateViewMatrices through the wrapper) and fresh
    //   view matrices;
    // - inside, each single bound (x below/above, y below/above, z above/below), behind the eye
    //   (`1/w < 0`, flipping with 0x2f) combined with x/y bits, and random/edge matrix, point
    //   and bounds inputs. The returned outcode is stored in `C_RESULT` for the RAM diff.
    #[test]
    fn ps2_graphics_man_clip_code_boundary() {
        install_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_0037dbe8__generated(c);
            c.bus.write64(C_RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_graphics_man_clip_code(c);
            c.bus.write64(C_RESULT, c.g[V0][0]);
        }
        fakes::boundary(old_entry, new_entry, 96, &|c, seed| {
            setup_clip(c, seed);
        });
    }
}
