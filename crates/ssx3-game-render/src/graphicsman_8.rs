//! `graphicsman_8` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-graphicsman-8`): the bloom-composite packet emitter, the linear-path and
//! scaled-acceleration emitter-descriptor setters, the spline vertex-strip renderer, the texture
//! reference reset, and the Morton 8x8 encoder.
//!
//! The graphics manager, the emitter descriptors, the view method table and the packet stream
//! stay in guest RAM at their real layouts, reached through the named offsets below. Calls into
//! code that is still register-level stay `gcall`/`call_ptr` calls by address with the whole
//! 64-bit argument lanes where the old body forwards them (`RenderLineStrip`'s `n`). The spline
//! vertex buffer is typed-owned scratch in the old `0x410`-byte frame (grown for `n > 20`) and
//! lent to the single `RenderLineStrip` call (accepted Rule 4 bridge: written by typed code, one
//! call, never read back by the caller).
//!
//! Floats: the emitter descriptor setters use [`VuF32`] lane by lane in the old VU0 add/sub/mul
//! and `vdiv`/`mulq` order and [`FpuF32`] for the scalar `s * rate` multiply; the spline samples
//! its cubic in [`FpuF32`] (`mul.s`/`add.s`/`div.s`, `cvt.w.s`) and its matrix-vector product in
//! [`VuF32`] in the old `mula`/`madda`/`madda`/`madd` order, publishing the final
//! VF4..VF8/VF12/ACC leftovers through `ps2f::vu0_scratch` before the `RenderLineStrip` call.
//! `PS2GraphicsMan_EmitBloomComposite` reproduces the packet words' exact 64-bit shifts and
//! sign-extension order (including the `lw`-extended stack/object words).
//!
//! `PS2GraphicsMan_RenderDepthFog` (0x0036_ac00): the sequencing, the early-outs and the stream
//! blocks are typed; the packet cursor is a Rust value threaded through the owned cursor-in,
//! cursor-out cores of the three packet emitters (`..._clut_upload_value`, `..._z_copy_value`,
//! `..._blend_value`), so no cursor cell is lent.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the spline's typed-owned vertex scratch frame), stale argument registers for callees that
//! ignore them, FPU/VU0 register leftovers of the emitter setters and bloom composite, and event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due). Kernel services: none.

use crate::abi::{arg, arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::with_particle_emitter;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `SprStream_BeginBlock(stream, handle, -1, 0)` (0x0038_f460).
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlockAligned(stream, end, 4)` (0x0038_f668).
const SPR_STREAM_END_BLOCK_ALIGNED: u32 = 0x0038_f668;
/// `PS2GraphicsMan_ResetDepthFogParams(self, idx)` (0x0036_aba0).
const RESET_DEPTH_FOG_PARAMS: u32 = 0x0036_aba0;
/// `PS2GraphicsMan_BuildDepthFogClut(self, mat, idx)` (0x0036_a428).
const BUILD_DEPTH_FOG_CLUT: u32 = 0x0036_a428;
/// `VramHeap_Alloc(heap, size, max, 0, 0, 1)` (0x0036_6ce0) and `VramHeap_FreeBlock` (0x0036_63d8).
const VRAM_HEAP_ALLOC: u32 = 0x0036_6ce0;
const VRAM_HEAP_FREE_BLOCK: u32 = 0x0036_63d8;
/// `TexMan_EmitPath3Window(texMan, flag)` (0x0036_8138).
const TEX_MAN_EMIT_PATH3_WINDOW: u32 = 0x0036_8138;
/// `Morton_Spread8(uint x)` (0x0036_a3b0).
const MORTON_SPREAD8: u32 = 0x0036_a3b0;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `gp + 0x1384`: `D_004A4474`, the scratchpad command stream.
const GP_STREAM: u32 = 0x1384;

/// Depth-fog state: the enabled and params-dirty flags (`gp+0x1234`/`gp+0x1238`), the per-view
/// entry table (`self+0x6c64`, 32 bytes each, `w` at +0xc and `z` at +8), the matrix blocks, the
/// texture manager at `self+0x18f4` (VRAM heap at +0x1f60, record table pointer at +0x3f50, 0x1c
/// bytes per record), the frame-buffer pages (`self+0x5a80`/`0x5a84`) and view slot 11 (height).
const GP_DEPTH_FOG_ENABLED: u32 = 0x1234;
const GP_DEPTH_FOG_DIRTY: u32 = 0x1238;
const FOG_ENTRIES: u32 = 0x6c64;
const FOG_MATRICES: u32 = 0x0050_7b80;
const GM_TEX_MAN: u32 = 0x18f4;
const TEX_MAN_VRAM_HEAP: u32 = 0x1f60;
const TEX_MAN_RECORDS: u32 = 0x3f50;
const GM_FB_PAGE: u32 = 0x5a84;
const VIEW_HEIGHT_SLOT: u32 = 0x58; // slot 11

/// `D_004FF120`: the constant acceleration/GS-state quadword.
const ZERO_ACCEL: u32 = 0x004f_f120;

/// `PS2GraphicsMan` / view fields.
const GM_ZBUF_PAGE: u32 = 0x5a80;
const GM_VIEW_TABLE: u32 = 0x10d8;
const VIEW_WIDTH_SLOT: u32 = 0x50; // slot 10: `{ i16 delta; i16; u32 fn }`
const GM_LINE_STRIP_SLOT: u32 = 0x248; // slot 73: `RenderLineStrip`

/// `Emitter` / `EmitterDesc` descriptor fields.
#[cfg(test)]
const EMITTER_ACCEL_SCALE: u32 = 0x0c;
#[cfg(test)]
const EMITTER_RATE: u32 = 0x4c;
#[cfg(test)]
const EMITTER_ACCEL: u32 = 0xe0;

/// Spline vertex layout: `st[3]` at +0, padding at +0xc, `rgba[4]` at +0x10, `pos` at +0x20.
const VERTEX_SIZE: u32 = 0x30;
const SPLINE_FRAME_BYTES: u32 = 0x410;
const SPLINE_VERTS_OFFSET: u32 = 0x10;
const COLOR_SCALE_128: u32 = 0x4300_0000;
const ONE_BITS: u32 = 0x3f80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    std::array::from_fn(|i| a[i] - b[i])
}

#[inline]
fn vmul(a: V4, s: VuF32) -> V4 {
    std::array::from_fn(|i| a[i] * s)
}

#[inline]
fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn read_mat(c: &mut Cpu, at: u32) -> Mat4 {
    [
        rdq(c, at),
        rdq(c, at.wrapping_add(0x10)),
        rdq(c, at.wrapping_add(0x20)),
        rdq(c, at.wrapping_add(0x30)),
    ]
}

/// The old `mula`/`madda`/`madda`/`madd` matrix-vector product: returns the four-lane result
/// and the accumulator after the first three terms.
fn mat_vec(m: &Mat4, v: V4) -> (V4, V4) {
    let mut out = [VuF32::ZERO; 4];
    let mut acc = [VuF32::ZERO; 4];
    for l in 0..4 {
        let a0 = m[0][l] * v[0];
        let a1 = VuF32::madd(a0, m[1][l], v[1]);
        let a2 = VuF32::madd(a1, m[2][l], v[2]);
        acc[l] = a2;
        out[l] = VuF32::madd(a2, m[3][l], v[3]);
    }
    (out, acc)
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
/// lowered when `f` unwinds (the old prologue/epilogue).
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

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- PS2GraphicsMan_EmitBloomComposite (0x0036c398). ------------------------------------------

/// `void PS2GraphicsMan_EmitBloomComposite(self, tbp, w, h, fbp, x, y, tw, th, gray, alpha,
/// handle*)` (0x36c398): emit the bloom composite packet into the stream. The width query is the
/// view method at slot 10 (`self->vt[10]`), called once for the zero-width case and twice
/// otherwise; the packet header carries the frame page, texture base, rectangle and grey/alpha
/// words, followed by `n = tw / 32` 0x40-byte sprite-pair entries.
pub fn ps2_graphics_man_emit_bloom_composite(
    c: &mut Cpu,
    this: u32,
    tbp: u32,
    w_full: u64,
    h: u32,
    fbp: u32,
    x_full: u64,
    y: u32,
    tw_full: u64,
    th: u32,
    gray: u32,
    alpha: u32,
    handle: u32,
) -> R<()> {
    with_frame(c, 0xd0, |c, _| {
        // n = tw / 32 (the old signed 64-bit guard picks the +31 correction for negatives).
        let mut v1 = sx((tw_full as u32).wrapping_add(0x1f));
        if (tw_full as i64) > -1 {
            v1 = tw_full;
        }
        let n_full = sx((((v1 as u32) as i32) >> 5) as u32);
        let n_u32 = n_full as u32;

        // frame = fbp >> 5, sign-extended into the 64-bit frame word.
        let mut frame = sx(((fbp as i32) >> 5) as u32);

        // step = (int)(w / n) << 4; the old signed 32-bit divide leaves the quotient in LO.
        let (q, _r) = crate::abi::div(c, w_full as u32, n_full as u32);
        let step64 = sx(q.wrapping_shl(4));

        let stream32 = c.bus.read32((c.g[GP][0] as u32).wrapping_add(GP_STREAM));
        let zbp64 = c.lw(this.wrapping_add(GM_ZBUF_PAGE));
        let handle_word = c.lw(handle);

        // SprStream_BeginBlock(stream, *handle, -1, 0) -> packet base.
        let base = gcall(
            c,
            SPR_STREAM_BEGIN_BLOCK,
            [stream32, handle_word as u32, 0xffff_ffff, 0],
        )?;

        let n_shift = sx(n_u32.wrapping_shl(2));
        let word0 = sx((n_shift as u32).wrapping_add(0xd)) | 0x1000_0000u64;
        let word2 = sx((n_shift as u32).wrapping_add(0xc)) | (0x8000u64 << 45);
        c.bus.write64(base, word0);
        c.bus.write64(base.wrapping_add(0x08), 0);
        c.bus.write64(base.wrapping_add(0x10), word2);
        c.bus.write64(base.wrapping_add(0x18), 0xe);

        // Width query (view slot 10), performed before the frame word is stored.
        let mut vt = c.lw(this.wrapping_add(GM_VIEW_TABLE)) as u32;
        let mut delta = c.lh(vt.wrapping_add(VIEW_WIDTH_SLOT)) as u32;
        let mut target = c.lw(vt.wrapping_add(VIEW_WIDTH_SLOT + 4)) as u32;
        let mut this_adj = this.wrapping_add(delta);
        let w1 = gcall(c, target, [this_adj])?;
        if (w1 >> 6) == 0 {
            frame |= 0xff00_0000_0101_0000u64;
        } else {
            vt = c.lw(this.wrapping_add(GM_VIEW_TABLE)) as u32;
            delta = c.lh(vt.wrapping_add(VIEW_WIDTH_SLOT)) as u32;
            target = c.lw(vt.wrapping_add(VIEW_WIDTH_SLOT + 4)) as u32;
            this_adj = this.wrapping_add(delta);
            let w2 = gcall(c, target, [this_adj])?;
            frame = (frame | (((w2 >> 6) as u64) << 16)) | 0xff00_0000_0100_0000u64;
        }

        // Packet header words (0x20..0xd8); the word arithmetic keeps the old 64-bit
        // sign-extension exactly (lw-extended arguments and object fields).
        let w_low = w_full as u32;
        let mut v1_w = sx(w_low.wrapping_add(0x3f));
        if (w_full as i64) > -1 {
            v1_w = w_full;
        }
        let y64 = sx(y);
        let tbw64 = sx((((v1_w as u32) as i32) >> 6) as u32);
        let gray64 = sx(gray);
        let mut t0 = if (tbw64 as i64) > 0 { tbw64 } else { 1 };

        let mut t1 = (gray64 << 8) | gray64;
        let th64 = sx(th);
        let mut a0 = sx((x_full as u32).wrapping_add(tw_full as u32));
        let y_th = sx((y64 as u32).wrapping_add(th64 as u32));
        let a0_xtw = sx((a0 as u32).wrapping_sub(1));
        a0 = x_full | (a0_xtw << 16);
        let h64 = sx(h);
        t0 <<= 14;
        let alpha64 = sx(alpha);
        let mut t2 = sx(h.wrapping_sub(1));
        let mut a1 = zbp64 | 0x0100_0000u64;
        let v0_gray16 = gray64 << 16;
        t2 <<= 34;
        t1 |= v0_gray16;
        let a2_gray24 = gray64 << 24;
        let v0_y32 = y64 << 32;
        t1 |= a2_gray24;
        let v1_yth = y_th;
        a0 |= v0_y32;
        let tbp64 = sx(tbp);
        let a2_const = 0xd502u64 << 19;
        let mut a3 = sx((v1_yth as u32).wrapping_sub(1));
        t0 |= tbp64;
        t2 |= 0x0a;
        a1 |= 0x8000u64 << 17;
        t0 |= a2_const;
        let mut t3 = alpha64 << 32;
        a3 <<= 48;
        let t5_w = sx(w_low.wrapping_sub(1));
        t3 |= 0x29;
        a0 |= a3;
        let mut t5 = t5_w << 14;
        t5 |= t2;
        t1 |= 0xfe00u64 << 46;

        c.bus.write64(base.wrapping_add(0x20), frame);
        c.bus.write64(base.wrapping_add(0x28), 0x4c);
        c.bus.write64(base.wrapping_add(0x30), a1);
        c.bus.write64(base.wrapping_add(0x38), 0x4e);
        c.bus.write64(base.wrapping_add(0x40), 0x30000);
        c.bus.write64(base.wrapping_add(0x48), 0x47);
        c.bus.write64(base.wrapping_add(0x50), 0);
        c.bus.write64(base.wrapping_add(0x58), 0x18);
        c.bus.write64(base.wrapping_add(0x60), t3);
        c.bus.write64(base.wrapping_add(0x68), 0x42);
        c.bus.write64(base.wrapping_add(0x70), 0);
        c.bus.write64(base.wrapping_add(0x78), 0x3f);
        c.bus.write64(base.wrapping_add(0x80), a0);
        c.bus.write64(base.wrapping_add(0x88), 0x40);
        c.bus.write64(base.wrapping_add(0x90), 0x60);
        c.bus.write64(base.wrapping_add(0x98), 0x14);
        c.bus.write64(base.wrapping_add(0xa0), t0);
        c.bus.write64(base.wrapping_add(0xa8), 0x06);
        c.bus.write64(base.wrapping_add(0xb0), t5);
        c.bus.write64(base.wrapping_add(0xb8), 0x08);
        c.bus.write64(base.wrapping_add(0xc0), 0x156);
        c.bus.write64(base.wrapping_add(0xc8), 0);
        c.bus.write64(base.wrapping_add(0xd0), t1);
        c.bus.write64(base.wrapping_add(0xd8), 0x01);

        let mut cursor = base.wrapping_add(0xe0);
        if (n_full as i64) > 0 {
            let mut count = n_full;
            let mut t9 = sx((x_full as u32).wrapping_shl(4));
            let mut t8 = sx((step64 as u32).wrapping_add(8));
            let mut u0: u64 = 8;
            let v0_y4 = sx((y64 as u32).wrapping_shl(4));
            let v1_h4 = sx((h64 as u32).wrapping_shl(4));
            let a0_yth4 = sx((y_th as u32).wrapping_shl(4));
            let t2_row = v0_y4 << 16;
            let a3_row = v1_h4 << 16;
            let t3_row = a0_yth4 << 16;
            loop {
                let a0_word = t8 | a3_row;
                let v0_word = t9 | t2_row;
                c.bus.write64(cursor.wrapping_add(0x20), a0_word);
                let v1_x = sx((t9 as u32).wrapping_add(0x200));
                c.bus.write64(cursor.wrapping_add(0x10), v0_word);
                let a1_word = v1_x | t3_row;
                t9 = v1_x;
                c.bus.write64(cursor, u0);
                count = sx((count as u32).wrapping_sub(1));
                c.bus.write64(cursor.wrapping_add(0x30), a1_word);
                t8 = sx((t8 as u32).wrapping_add(step64 as u32));
                c.bus.write64(cursor.wrapping_add(0x08), 3);
                u0 = sx((u0 as u32).wrapping_add(step64 as u32));
                c.bus.write64(cursor.wrapping_add(0x18), 5);
                c.bus.write64(cursor.wrapping_add(0x28), 3);
                c.bus.write64(cursor.wrapping_add(0x38), 5);
                let more = count != 0;
                cursor = cursor.wrapping_add(0x40);
                if !more {
                    break;
                }
            }
        }

        let end_ret = gcall(c, SPR_STREAM_END_BLOCK_ALIGNED, [stream32, cursor, 4])?;
        c.sw(handle, end_ret as u64);
        Ok(())
    })
}

// --- Emitter_SetDescLinearPath (0x0036ce80). ---------------------------------------------------

/// `void Emitter_SetDescLinearPath(Emitter* self, Vec4* a, Vec4* b)` (0x36ce80): store
/// `2a - b` at `+0xb0`, `b - a` at `+0xc0` (both inputs re-read after the `+0xb0` store) and the
/// constant quad at `D_004FF120` at `+0xd0`. The adapter reads the inputs through `peek_span`
/// and, where `a`/`b` is the `+0xb0` quad itself, hands the core the re-read values.
pub fn emitter_set_desc_linear_path(c: &mut Cpu, this: u32, a: u32, b: u32) {
    let va = c.peek_span(a, 16, |c| rdq(c, a));
    let vb = c.peek_span(b, 16, |c| rdq(c, b));
    let coeff_b0 = vsub(vmul(va, VuF32(0x4000_0000)), vb);
    // The re-read after the `+0xb0` store sees the new value where an input is that quad.
    let b0_quad = this.wrapping_add(0xb0) & !15;
    let va2 = if a & !15 == b0_quad { coeff_b0 } else { va };
    let vb2 = if b & !15 == b0_quad { coeff_b0 } else { vb };
    linear_path_with(c, this, va, vb, va2, vb2);
}

/// Value core of `Emitter_SetDescLinearPath` on the `ParticleEmitter` at `d`: `x0 = 2a - b`,
/// `xr0 = b - a`, `xr1` = the constant quad.
pub fn linear_path(c: &mut Cpu, d: u32, a: [f32; 4], b: [f32; 4]) {
    let (a, b) = (f32_to_v4(a), f32_to_v4(b));
    linear_path_with(c, d, a, b, a, b);
}

fn linear_path_with(c: &mut Cpu, d: u32, a: V4, b: V4, a2: V4, b2: V4) {
    let x0 = vsub(vmul(a, VuF32(0x4000_0000)), b);
    let xr0 = vsub(b2, a2);
    let q = c.bus.read128(ZERO_ACCEL);
    with_particle_emitter(c, d, |e| {
        e.x0 = v4_to_f32(x0);
        e.xr0 = v4_to_f32(xr0);
        e.xr1 = [
            f32::from_bits(q as u32),
            f32::from_bits((q >> 32) as u32),
            f32::from_bits((q >> 64) as u32),
            f32::from_bits((q >> 96) as u32),
        ];
    });
}

// --- Emitter_SetDescAccelScaled (0x0036cfa8). --------------------------------------------------

/// `void Emitter_SetDescAccelScaled(Emitter* self, Vec4* v, float s)` (0x36cfa8): store
/// `(v * self.+0xC) / (s * self.+0x4C)` at `+0xe0` through the old VU0 `mul`/`vdiv`/`mulq`
/// sequence.
pub fn emitter_set_desc_accel_scaled(c: &mut Cpu, this: u32, v: u32, s: FpuF32) {
    let vv = c.peek_span(v, 16, |c| rdq(c, v));
    accel_scaled(c, this, v4_to_f32(vv), f32::from_bits(s.0));
}

/// Value core of `Emitter_SetDescAccelScaled` on the `ParticleEmitter` at `d`:
/// `xi = (v * time_step) / (s * damp)`.
pub fn accel_scaled(c: &mut Cpu, d: u32, v: [f32; 4], s: f32) {
    let vv = f32_to_v4(v);
    let s = FpuF32(s.to_bits());
    with_particle_emitter(c, d, |e| {
        let scaled = vmul(vv, VuF32(e.time_step.to_bits()));
        let denom = s * FpuF32(e.damp.to_bits());
        let q = VuF32::div(VuF32::ONE, VuF32(denom.0));
        e.xi = v4_to_f32(vmul(scaled, q));
    });
}

fn f32_to_v4(v: [f32; 4]) -> V4 {
    v.map(|x| VuF32(x.to_bits()))
}

fn v4_to_f32(v: V4) -> [f32; 4] {
    v.map(|x| f32::from_bits(x.0))
}

// --- cGraphicsMan_RenderSpline (0x0036a048). ---------------------------------------------------

/// `void cGraphicsMan_RenderSpline(self, BezMat* m, float* color, int n)` (0x36a048): sample
/// the cubic Bezier `m` at `n` evenly spaced parameters into `n` 0x30-byte vertices (colour from
/// `color * 128`, `st = (0, 0, 1)`, position from the matrix product) and pass them to the
/// view's `RenderLineStrip` (slot 73 at `self->vt + 0x248`/`0x24c`).
pub fn c_graphics_man_render_spline(c: &mut Cpu, this: u32, mtx: u32, color: u32, n: u64) -> R<()> {
    let n_f = FpuF32::from_i32(n as u32 as i32);
    let step = FpuF32::ONE.div(n_f - FpuF32::ONE);
    let scale = FpuF32(COLOR_SCALE_128);
    let col0 = FpuF32(c.bus.read32(color)) * scale;
    let col1 = FpuF32(c.bus.read32(color.wrapping_add(0x04))) * scale;
    let col2 = FpuF32(c.bus.read32(color.wrapping_add(0x08))) * scale;
    let col3 = FpuF32(c.bus.read32(color.wrapping_add(0x0c))) * scale;
    let rgba0 = col1.to_i32() as u32;
    let rgba1 = col2.to_i32() as u32;
    let rgba2 = col3.to_i32() as u32;
    let rgba3 = col0.to_i32() as u32;

    let mut verts: Vec<[u32; 12]> = Vec::new();
    let mut last_vu: Option<(V4, Mat4, V4, V4)> = None;
    if (n as i64) > 0 {
        let mut remaining = n;
        let mut t = FpuF32::ZERO;
        loop {
            let t2 = t * t;
            let t3 = t * t2;
            let next_t = t + step;
            let u = [VuF32(t3.0), VuF32(t2.0), VuF32(t.0), VuF32::ONE];
            let rows = read_mat(c, mtx);
            let (pos, acc) = mat_vec(&rows, u);
            let mut v = [0u32; 12];
            v[0] = 0;
            v[1] = 0;
            v[2] = ONE_BITS;
            v[3] = 0;
            v[4] = rgba0;
            v[5] = rgba1;
            v[6] = rgba2;
            v[7] = rgba3;
            v[8] = pos[0].0;
            v[9] = pos[1].0;
            v[10] = pos[2].0;
            v[11] = pos[3].0;
            verts.push(v);
            last_vu = Some((u, rows, pos, acc));
            t = next_t;
            remaining = sx((remaining as u32).wrapping_sub(1));
            if remaining == 0 {
                break;
            }
        }
    }

    let bytes = SPLINE_FRAME_BYTES
        .max(SPLINE_VERTS_OFFSET.saturating_add((verts.len() as u32).saturating_mul(VERTEX_SIZE)));
    with_frame(c, bytes, |c, frame| -> R<()> {
        let verts_ptr = frame.wrapping_add(SPLINE_VERTS_OFFSET);
        for (i, v) in verts.iter().enumerate() {
            let base = verts_ptr.wrapping_add((i as u32).wrapping_mul(VERTEX_SIZE));
            for (j, w) in v.iter().enumerate() {
                c.bus.write32(base.wrapping_add(4 * j as u32), *w);
            }
        }
        // The old loop's last VU0 matrix block leaves VF4..VF8/VF12/ACC behind.
        if let Some((u, rows, pos, acc)) = last_vu {
            vu0_scratch::set_vf(c, 4, 0b1111, as_vec4(rows[0]));
            vu0_scratch::set_vf(c, 5, 0b1111, as_vec4(rows[1]));
            vu0_scratch::set_vf(c, 6, 0b1111, as_vec4(rows[2]));
            vu0_scratch::set_vf(c, 7, 0b1111, as_vec4(rows[3]));
            vu0_scratch::set_vf(c, 8, 0b1111, as_vec4(u));
            vu0_scratch::set_vf(c, 12, 0b1111, as_vec4(pos));
            vu0_scratch::set_acc(c, 0b1111, as_vec4(acc));
        }
        let vt = c.lw(this.wrapping_add(GM_VIEW_TABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(GM_LINE_STRIP_SLOT)) as u32;
        let target = c.lw(vt.wrapping_add(GM_LINE_STRIP_SLOT + 4)) as u32;
        let a0 = sx(this.wrapping_add(delta));
        let mut regs = [0u64; 8];
        regs[0] = a0;
        regs[1] = n;
        regs[2] = sx(verts_ptr);
        regs[3] = 0;
        call_full(c, target, regs)?;
        Ok(())
    })
}

// --- GraphicsMan_AcquireTextureRef (0x0036a1b0). -----------------------------------------------

/// `void GraphicsMan_AcquireTextureRef(void*, TextureRef* out)` (0x36a1b0): store `(0, -1)` at
/// `out` (`out[0] = 0`, `out[1] = 0xffffffff`) and leave `-1` in `v0`.
pub fn graphics_man_acquire_texture_ref(c: &mut Cpu, out: u32) -> u64 {
    c.sw(out, 0);
    c.sw(out.wrapping_add(4), 0xffff_ffff_ffff_ffff);
    0xffff_ffff_ffff_ffff
}

// --- Morton_Encode8x8 (0x36a3e0). --------------------------------------------------------------

/// `int Morton_Encode8x8(unsigned short even, unsigned short odd)` (0x36a3e0):
/// `Morton_Spread8(even) | (Morton_Spread8(odd) << 1)`.
pub fn morton_encode_8x8(c: &mut Cpu, even: u64, odd: u64) -> R<u32> {
    with_frame(c, 0x30, |c, _| {
        let even = (even & 0xffff) as u32;
        let odd = (odd & 0xffff) as u32;
        let lo = gcall(c, MORTON_SPREAD8, [even])?;
        let hi = gcall(c, MORTON_SPREAD8, [odd])?;
        Ok(lo | hi.wrapping_shl(1))
    })
}

// --- PS2GraphicsMan_RenderDepthFog (0x0036ac00). -----------------------------------------------

/// `void RenderDepthFog(PS2GraphicsMan* self, int idx, int flag, int* handle)` (0x0036_ac00):
/// rebuild the fog colour table, then emit three stream blocks (palette upload, depth copy,
/// blend), each started at `*handle` and ending in the new `*handle`, around one VRAM heap
/// allocation; finish with the path-3 window.
pub fn ps2_graphics_man_render_depth_fog(
    c: &mut Cpu,
    this_full: u64,
    idx_full: u64,
    flag_full: u64,
    handle: u32,
) -> R<()> {
    let this = this_full as u32;
    let idx = idx_full as u32;
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_DEPTH_FOG_ENABLED)) as u32 == 0 {
        return Ok(());
    }
    if c.lw(gp.wrapping_add(GP_DEPTH_FOG_DIRTY)) as u32 != 0 {
        call_full(
            c,
            RESET_DEPTH_FOG_PARAMS,
            [this_full, idx_full, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let entry = this.wrapping_add(idx << 5).wrapping_add(FOG_ENTRIES);
    let w = FpuF32(c.lw(entry.wrapping_add(0xc)) as u32);
    if w.eq_s(FpuF32(0)) && c.lw(entry.wrapping_add(8)) as u32 != 0 {
        return Ok(());
    }
    let mat = (idx << 10).wrapping_add(FOG_MATRICES);
    call_full(
        c,
        BUILD_DEPTH_FOG_CLUT,
        [this_full, sx(mat), idx_full, 0, 0, 0, 0, 0],
    )?;
    let stream = c.lw(gp.wrapping_add(GP_STREAM)) as u32;
    let tex_man = |c: &mut Cpu| c.lw(this.wrapping_add(GM_TEX_MAN)) as u32;
    // Begin a block at the whole 64-bit lane `at`; the block's first packet is the cursor.
    let begin = |c: &mut Cpu, at: u64| -> R<u32> {
        let pkt = call_full(
            c,
            SPR_STREAM_BEGIN_BLOCK,
            [sx(stream), at, u64::MAX, 0, 0, 0, 0, 0],
        )?;
        Ok(pkt as u32)
    };
    // End the block at `cursor`; `*handle` takes (and returns) the aligned end.
    let end = |c: &mut Cpu, cursor: u32| -> R<u64> {
        let at = call_full(
            c,
            SPR_STREAM_END_BLOCK_ALIGNED,
            [sx(stream), sx(cursor), 4, 0, 0, 0, 0, 0],
        )?;
        c.sw(handle, at);
        Ok(at)
    };
    let start = c.lw(handle);
    let cursor = begin(c, start)?;
    let heap = tex_man(c).wrapping_add(TEX_MAN_VRAM_HEAP);
    let slot_full = call_full(
        c,
        VRAM_HEAP_ALLOC,
        [sx(heap), 0x400, 0x7fff_ffff, 0, 0, 1, 0, 0],
    )?;
    let slot = slot_full as u32;
    let tm = tex_man(c);
    let table = c.lw(tm.wrapping_add(TEX_MAN_RECORDS)) as u32;
    let rec = table.wrapping_add(0x1cu32.wrapping_mul(slot));
    let clut_base = |c: &mut Cpu| (c.lw(rec) as u32 as i32 >> 8) as u32;
    let base = clut_base(c);
    let cursor =
        crate::graphicsman::ps2_graphics_man_emit_depth_fog_clut_upload_value(c, mat, base, cursor);
    let at = end(c, cursor)?;
    let cursor = begin(c, at)?;
    let vt = c.lw(this.wrapping_add(GM_VIEW_TABLE)) as u32;
    let zbp = c.lw(this.wrapping_add(GM_ZBUF_PAGE)) as u32;
    let delta = c.lh(vt.wrapping_add(VIEW_HEIGHT_SLOT)) as u32;
    let height_fn = c.lw(vt.wrapping_add(VIEW_HEIGHT_SLOT + 4)) as u32;
    let fbp = c.lw(this.wrapping_add(GM_FB_PAGE));
    let height = call_full(
        c,
        height_fn,
        [sx(this.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let cursor = crate::graphicsman_5::ps2_graphics_man_emit_depth_fog_z_copy_value(
        c,
        this,
        idx,
        zbp,
        fbp,
        (height as u32) << 1,
        cursor,
    )?;
    let at = end(c, cursor)?;
    let cursor = begin(c, at)?;
    let base = clut_base(c);
    let (cursor, _) = crate::graphicsman_6::ps2_graphics_man_emit_depth_fog_blend_value(
        c, this, idx, base, cursor,
    )?;
    end(c, cursor)?;
    let tm = tex_man(c);
    call_full(
        c,
        VRAM_HEAP_FREE_BLOCK,
        [
            sx(tm.wrapping_add(TEX_MAN_VRAM_HEAP)),
            slot_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let tm = tex_man(c);
    call_full(
        c,
        TEX_MAN_EMIT_PATH3_WINDOW,
        [sx(tm), flag_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_emit_bloom_composite(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let th = c.lw(sp) as u32;
    let gray = c.lw(sp.wrapping_add(0x08)) as u32;
    let alpha = c.lw(sp.wrapping_add(0x10)) as u32;
    let handle = c.lw(sp.wrapping_add(0x18)) as u32;
    let r = ps2_graphics_man_emit_bloom_composite(
        c,
        arg(c, 0),
        arg(c, 1),
        arg64(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg64(c, 5),
        arg(c, 6),
        arg64(c, 7),
        th,
        gray,
        alpha,
        handle,
    );
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_render_depth_fog(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_render_depth_fog(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_emitter_set_desc_linear_path(c: &mut Cpu) {
    emitter_set_desc_linear_path(c, arg(c, 0), arg(c, 1), arg(c, 2));
    c.pc = c.g[RA][0] as u32;
}

fn a_emitter_set_desc_accel_scaled(c: &mut Cpu) {
    emitter_set_desc_accel_scaled(c, arg(c, 0), arg(c, 1), farg(c, 0));
    c.pc = c.g[RA][0] as u32;
}

fn a_c_graphics_man_render_spline(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_graphics_man_render_spline(c, arg(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_graphics_man_acquire_texture_ref(c: &mut Cpu) {
    let v = graphics_man_acquire_texture_ref(c, arg(c, 1));
    c.g[V0][0] = v;
    c.pc = c.g[RA][0] as u32;
}

fn a_morton_encode_8x8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = morton_encode_8x8(c, arg64(c, 0), arg64(c, 1)) {
        c.g[V0][0] = sx(v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0036_ac00,
        a_ps2_graphics_man_render_depth_fog,
        "PS2GraphicsMan_RenderDepthFog",
    ),
    (
        0x0036_c398,
        a_ps2_graphics_man_emit_bloom_composite,
        "PS2GraphicsMan_EmitBloomComposite",
    ),
    (
        0x0036_ce80,
        a_emitter_set_desc_linear_path,
        "Emitter_SetDescLinearPath",
    ),
    (
        0x0036_cfa8,
        a_emitter_set_desc_accel_scaled,
        "Emitter_SetDescAccelScaled",
    ),
    (
        0x0036_a048,
        a_c_graphics_man_render_spline,
        "cGraphicsMan_RenderSpline",
    ),
    (
        0x0036_a1b0,
        a_graphics_man_acquire_texture_ref,
        "GraphicsMan_AcquireTextureRef",
    ),
    (0x0036_a3e0, a_morton_encode_8x8, "Morton_Encode8x8"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `graphicsman_8`).
    const GATE: u32 = DATA + 0x3810;
    const MAGIC: u32 = 0x5e25_0012;

    /// Private fixture range: `DATA + 0xb4_0000 .. DATA + 0xb8_0000`.
    const F: u32 = DATA + 0xb4_0000;
    const RESULT: u32 = F;

    const ENTRY_BLOOM: u32 = 0x0036_c398;
    const ENTRY_LINEAR: u32 = 0x0036_ce80;
    const ENTRY_ACCEL: u32 = 0x0036_cfa8;
    const ENTRY_SPLINE: u32 = 0x0036_a048;
    const ENTRY_ACQUIRE: u32 = 0x0036_a1b0;
    const ENTRY_MORTON: u32 = 0x0036_a3e0;

    // Bloom-composite fixture addresses.
    const GM: u32 = F + 0x1000;
    const VT: u32 = F + 0x8000;
    const PACKET: u32 = F + 0x1_0000;
    const HANDLE: u32 = F + 0x2_0000;
    const HANDLE_RET: u32 = F + 0x2_0010;
    const WIDTH_CELL: u32 = F + 0x2_0020;
    const STREAM_PTR: u32 = F + 0x2_0030;

    // Emitter/acquire fixture addresses.
    const LIN_SELF: u32 = F + 0x3000;
    const LIN_A: u32 = F + 0x3200;
    const LIN_B: u32 = F + 0x3210;
    const ACC_SELF: u32 = F + 0x4000;
    const ACC_V: u32 = F + 0x4200;
    const SPL_SELF: u32 = F + 0x5000;
    const SPL_VT: u32 = F + 0x8000;
    const SPL_MAT: u32 = F + 0x9000;
    const SPL_COLOR: u32 = F + 0x9100;
    const ACQ_BUF: u32 = F + 0xa000;
    const STACK_SP: u32 = crate::difftest::SP;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, 0);
        c.bus.write64(RESULT, 0);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- PS2GraphicsMan_EmitBloomComposite. ---------------------------------------------------

    fn fake_begin_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_begin_block),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SPR_STREAM_BEGIN_BLOCK, ra);
        c.g[V0][0] = PACKET as u64;
    }

    fn fake_end_block_aligned(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_end_block_aligned),
                ssx3_ee::s12::f_0038f668__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SPR_STREAM_END_BLOCK_ALIGNED, ra);
        c.g[V0][0] = c.bus.read64(HANDLE_RET);
    }

    fn bloom_miss_hook(c: &mut Cpu, target: u32) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fake_call(c, target);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        c.g[V0][0] = c.bus.read32(WIDTH_CELL) as u64;
    }

    fn install_bloom_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F460),
            fake_begin_block,
            prev_cell(fake_begin_block),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F668),
            fake_end_block_aligned,
            prev_cell(fake_end_block_aligned),
        );
    }

    // Branches reached over the 128 seeds:
    // - `n = tw / 32`: `tw` >= 0, `tw = -1/-32/-33` (rounding correction), noncanonical high
    //   halves selecting the other sign path, and the n <= 0 skip vs the n > 0 loop (1..4
    //   iterations);
    // - `w / 64` high-word sign path (`w_full > -1` true vs false), `tbw <= 0` fallback and
    //   positive `tbw`, including a noncanonical high half that changes the result;
    // - width query `width >> 6 == 0` (zero-width frame constant, one call) and != 0 (second
    //   width call, frame with `fbw << 16`), with width 0, 1, 63, 64, 65, -1, 0x80000000 and
    //   random;
    // - the signed `vtable` slot delta (0, ±0x20, 0x100) and negative `gray`/`zbp` sign
    //   extensions in the 64-bit packet words.
    // No branch unreachable; the dead `FP == 0` branch in the generated body has identical arms.
    pair_void!(
        old_emit_bloom_composite,
        new_emit_bloom_composite,
        ssx3_ee::s12::f_0036c398__generated,
        a_ps2_graphics_man_emit_bloom_composite
    );

    #[test]
    fn ps2_graphics_man_emit_bloom_composite_boundary() {
        install_bloom_fakes();
        fakes::boundary_mapped(
            old_emit_bloom_composite,
            new_emit_bloom_composite,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_BLOOM);
                c.bus.write32(GATE, MAGIC);
                c.hooks.miss = bloom_miss_hook;
                fill(c, &mut r, GM, 0x5b00 / 4);
                fill(c, &mut r, VT, 0x80 / 4);
                fill(c, &mut r, PACKET, 0x2000 / 4);
                fill(c, &mut r, HANDLE, 0x100 / 4);
                c.bus.write32(GAME_GP.wrapping_add(GP_STREAM), STREAM_PTR);
                c.bus.write32(GM.wrapping_add(GM_VIEW_TABLE), VT);
                c.bus.write32(GM.wrapping_add(GM_ZBUF_PAGE), r.next_u32());
                let delta = match (seed / 3) % 4 {
                    0 => 0u16,
                    1 => 0x20u16,
                    2 => (-0x20i16) as u16,
                    _ => 0x100u16,
                };
                c.bus.write16(VT.wrapping_add(VIEW_WIDTH_SLOT), delta);
                c.bus
                    .write32(VT.wrapping_add(VIEW_WIDTH_SLOT + 4), fakes::FAKE);
                let width = match (seed / 2) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 63,
                    3 => 64,
                    4 => 65,
                    5 => 0xffff_ffff,
                    6 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(WIDTH_CELL, width);
                let tw_full = match seed % 12 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 31u64,
                    3 => 32u64,
                    4 => 64u64,
                    5 => 96u64,
                    6 => 0xffff_ffff_ffff_ffffu64,
                    7 => (-33i64) as u64,
                    8 => (-32i64) as u64,
                    9 => 0xffff_ffff_0000_0001u64,
                    10 => 0x0000_0007_0000_0002u64,
                    _ => (r.next_u32() % 160) as u64,
                };
                let w_full = match (seed / 12) % 8 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 63u64,
                    3 => 64u64,
                    4 => 0xffff_ffff_0000_0041u64,
                    5 => (-64i64) as u64,
                    6 => 0x0000_0005_0000_0040u64,
                    _ => r.next_u32() as u64,
                };
                let x_full = full64(&mut r);
                let tbp = r.next_u32();
                let h = r.next_u32();
                let fbp = r.next_u32();
                let y = r.next_u32();
                let th = r.next_u32();
                let gray = r.next_u32();
                let alpha = r.next_u32();
                c.bus.write32(HANDLE, r.next_u32());
                c.bus.write64(HANDLE_RET, full64(&mut r));
                c.bus.write32(STACK_SP, th);
                c.bus.write32(STACK_SP.wrapping_add(0x08), gray);
                c.bus.write32(STACK_SP.wrapping_add(0x10), alpha);
                c.bus.write32(STACK_SP.wrapping_add(0x18), HANDLE);
                c.g[A0][0] = high_bits(&mut r, seed) | GM as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | tbp as u64;
                c.g[A2][0] = w_full;
                c.g[A3][0] = high_bits(&mut r, seed / 3) | h as u64;
                c.g[T0][0] = high_bits(&mut r, seed / 5) | fbp as u64;
                c.g[T1][0] = x_full;
                c.g[T2][0] = high_bits(&mut r, seed / 7) | y as u64;
                c.g[T3][0] = tw_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_SetDescLinearPath. -----------------------------------------------------------
    // Branches: none (straight-line VU sub/mul/sub and constant copy); the alias classes point
    // b/a at the `+0xb0`/`+0xc0`/`+0xd0` destinations so the old read-before/after-store order
    // changes the result, and pointers carry irrelevant high halves.

    pair_void!(
        old_set_desc_linear_path,
        new_set_desc_linear_path,
        ssx3_ee::s12::f_0036ce80__generated,
        a_emitter_set_desc_linear_path
    );

    #[test]
    fn emitter_set_desc_linear_path_boundary() {
        fakes::boundary_mapped(
            old_set_desc_linear_path,
            new_set_desc_linear_path,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_LINEAR);
                for i in 0..(0x120u32 / 4) {
                    c.bus.write32(LIN_SELF + 4 * i, r.edge_f32());
                }
                for i in 0..8u32 {
                    c.bus.write32(LIN_A + 4 * i, r.edge_f32());
                }
                for i in 0..4u32 {
                    c.bus.write32(ZERO_ACCEL.wrapping_add(4 * i), r.next_u32());
                }
                let (mut pa, mut pb) = (LIN_A, LIN_B);
                match seed % 8 {
                    0 => {}
                    1 => pa = LIN_SELF + 0xb0,
                    2 => pb = LIN_SELF + 0xb0,
                    3 => pa = LIN_SELF + 0xc0,
                    4 => pb = LIN_SELF + 0xc0,
                    5 => pb = LIN_SELF + 0xd0,
                    6 => {
                        pa = LIN_SELF + 0xb0;
                        pb = LIN_SELF + 0xb0;
                    }
                    _ => {
                        pa = LIN_SELF + 0xe0;
                        pb = LIN_SELF + 0xa0;
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | LIN_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | pa as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | pb as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_SetDescAccelScaled. ----------------------------------------------------------
    // Branches: none (VU mul, FPU mul_s, VU vdiv/mulq); scale/rate/s cover edge floats and the
    // last quarter aliases `v` onto the destination / the rate field so the old read-before-write
    // order is checked.

    pair_void!(
        old_set_desc_accel_scaled,
        new_set_desc_accel_scaled,
        ssx3_ee::s12::f_0036cfa8__generated,
        a_emitter_set_desc_accel_scaled
    );

    #[test]
    fn emitter_set_desc_accel_scaled_boundary() {
        fakes::boundary_mapped(
            old_set_desc_accel_scaled,
            new_set_desc_accel_scaled,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ACCEL);
                for i in 0..(0x120u32 / 4) {
                    c.bus.write32(ACC_SELF + 4 * i, r.edge_f32());
                }
                c.bus
                    .write32(ACC_SELF.wrapping_add(EMITTER_ACCEL_SCALE), r.edge_f32());
                c.bus
                    .write32(ACC_SELF.wrapping_add(EMITTER_RATE), r.edge_f32());
                for i in 0..4u32 {
                    c.bus.write32(ACC_V + 4 * i, r.edge_f32());
                }
                let mut pv = ACC_V;
                match (seed / 4) % 4 {
                    0 => {}
                    1 => pv = ACC_SELF + EMITTER_ACCEL,
                    2 => pv = ACC_SELF + 0x40,
                    _ => pv = ACC_SELF,
                }
                c.g[A0][0] = high_bits(&mut r, seed) | ACC_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | pv as u64;
                c.f[12] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cGraphicsMan_RenderSpline. -----------------------------------------------------------
    // Branches reached over the 72 seeds: `n <= 0` (skips the vertex loop, still calls with the
    // stack pointer) and `n > 0` with 1..7 iterations (loop back-edge taken and final break);
    // noncanonical high halves on `n` (positive guard with small low count, negative guard) are
    // forwarded whole in `a1`; vtable slot delta 0/±0x20/0x100; edge floats for the matrix and
    // colour (including the `n == 1` zero step denominator). The real `RenderLineStrip` target
    // is represented by `FAKE` through the machine's miss hook (logged identically on both
    // sides); the last iteration's VF4..VF8/VF12/ACC leftovers are published for later readers
    // through `vu0_scratch` (the boundary oracle does not compare VU state).

    pair_void!(
        old_c_graphics_man_render_spline,
        new_c_graphics_man_render_spline,
        ssx3_ee::s12::f_0036a048__generated,
        a_c_graphics_man_render_spline
    );

    #[test]
    fn c_graphics_man_render_spline_boundary() {
        fakes::boundary_mapped(
            old_c_graphics_man_render_spline,
            new_c_graphics_man_render_spline,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SPLINE);
                fill(c, &mut r, SPL_VT, 0x300 / 4);
                for i in 0..16u32 {
                    c.bus.write32(SPL_MAT + 4 * i, r.edge_f32());
                }
                for i in 0..4u32 {
                    c.bus.write32(SPL_COLOR + 4 * i, r.edge_f32());
                }
                let delta = match (seed / 3) % 4 {
                    0 => 0u16,
                    1 => 0x20u16,
                    2 => (-0x20i16) as u16,
                    _ => 0x100u16,
                };
                c.bus
                    .write16(SPL_VT.wrapping_add(GM_LINE_STRIP_SLOT), delta);
                c.bus
                    .write32(SPL_VT.wrapping_add(GM_LINE_STRIP_SLOT + 4), fakes::FAKE);
                c.bus.write32(SPL_SELF.wrapping_add(GM_VIEW_TABLE), SPL_VT);
                let n: u64 = match seed % 9 {
                    0 => 0,
                    1 => (-1i64) as u64,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => 0xffff_ffff_0000_0002u64,
                    7 => 0x0000_0007_0000_0003u64,
                    _ => (seed / 9) as u64,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | SPL_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | SPL_MAT as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | SPL_COLOR as u64;
                c.g[A3][0] = n;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GraphicsMan_AcquireTextureRef. -------------------------------------------------------
    // Branches: none (two stores and the live `-1` return); `out` varies over aligned words in
    // the buffer and the pointer carries ignored high halves; neighbouring words are prefilled.

    pair!(
        old_acquire_texture_ref,
        new_acquire_texture_ref,
        ssx3_ee::s12::f_0036a1b0__generated,
        a_graphics_man_acquire_texture_ref
    );

    #[test]
    fn graphics_man_acquire_texture_ref_boundary() {
        fakes::boundary_mapped(
            old_acquire_texture_ref,
            new_acquire_texture_ref,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ACQUIRE);
                fill(c, &mut r, ACQ_BUF, 0x40 / 4);
                let out = ACQ_BUF + 4 * (seed % 8);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | out as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Morton_Encode8x8. --------------------------------------------------------------------
    // Leaf calls two `Morton_Spread8`s through their real generated body; inputs carry full
    // 64-bit values (only the low 16 bits are masked and low 8 bits spread); high halves and
    // `f12`/`f13` are preserved in the call logs.

    pair!(
        old_morton_encode_8x8,
        new_morton_encode_8x8,
        ssx3_ee::s12::f_0036a3e0__generated,
        a_morton_encode_8x8
    );

    #[test]
    fn morton_encode_8x8_boundary() {
        fakes::boundary_mapped(
            old_morton_encode_8x8,
            new_morton_encode_8x8,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_MORTON);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_RenderDepthFog. -------------------------------------------------------
    // The stream, heap and path-3 callees are gated fakes that log their arguments; the three packet
    // emitters run for real on both sides (the old body through the generated code, the typed body
    // through their cursor cores), so the packets and the cursors threaded between the blocks are
    // compared as RAM. Branches: fog disabled; params-dirty reset call; entry weight zero (+0.0,
    // -0.0) with a zero/nonzero `z` (return / continue), nonzero and NaN weights; the clut base
    // from the record word (signed shift), the slot from the heap fake, dirty upper lanes of
    // `self`/`idx`/`flag`, and view slot deltas 0/+-0x20.

    const DF_GM: u32 = F + 0x2_4000;
    const DF_TEX: u32 = F + 0x3_0000;
    const DF_RECS: u32 = F + 0x3_4000;
    const DF_VT: u32 = F + 0x3_6000;
    const DF_SLOT: u32 = F + 0x3_7000;

    fn df_gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    /// Log the call; the heap allocation answers the slot fixture.
    fn df_fake(c: &mut Cpu, target: u32, _cell_reg: Option<usize>) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if target == VRAM_HEAP_ALLOC {
            c.g[V0][0] = c.bus.read64(DF_SLOT);
        }
    }

    /// The three packet emitters run for real on both sides (the typed body calls their cursor
    /// cores): their entries are not compared.
    fn df_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0036_aa60 | 0x0036_ae20 | 0x0036_b158 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    macro_rules! df_fakes {
        ($($name:ident $slot:ident $gen:ident $target:expr, $reg:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if !df_gated(c) {
                        return fall_back(c, prev_cell($name), ssx3_ee::s12::$gen);
                    }
                    df_fake(c, $target, $reg);
                }
            )*
            fn install_df_fakes() {
                install_bloom_fakes();
                $(
                    hook(addr_of_mut!(ssx3_ee::s12::$slot), $name, prev_cell($name));
                )*
            }
        };
    }

    df_fakes! {
        df_reset OVERRIDE_0036ABA0 f_0036aba0__generated RESET_DEPTH_FOG_PARAMS, None;
        df_build OVERRIDE_0036A428 f_0036a428__generated BUILD_DEPTH_FOG_CLUT, None;
        df_alloc OVERRIDE_00366CE0 f_00366ce0__generated VRAM_HEAP_ALLOC, None;
        df_free OVERRIDE_003663D8 f_003663d8__generated VRAM_HEAP_FREE_BLOCK, None;
        df_path3 OVERRIDE_00368138 f_00368138__generated TEX_MAN_EMIT_PATH3_WINDOW, None;
    }

    pair_void!(
        old_render_depth_fog,
        new_render_depth_fog,
        ssx3_ee::s12::f_0036ac00__generated,
        a_ps2_graphics_man_render_depth_fog
    );

    #[test]
    fn ps2_graphics_man_render_depth_fog_boundary() {
        install_df_fakes();
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0036_ac00);
            c.bus.write32(GATE, MAGIC);
            c.hooks.miss = bloom_miss_hook;
            fill(c, &mut r, DF_GM, 0x7000 / 4);
            fill(c, &mut r, DF_TEX, 0x4000 / 4);
            fill(c, &mut r, DF_RECS, 0x200 / 4);
            fill(c, &mut r, DF_VT, 0x80 / 4);
            fill(c, &mut r, HANDLE, 0x100 / 4);
            c.bus
                .write32(GAME_GP + GP_DEPTH_FOG_ENABLED, (seed % 11 != 0) as u32);
            c.bus
                .write32(GAME_GP + GP_DEPTH_FOG_DIRTY, (seed % 3 == 0) as u32);
            c.bus.write32(GAME_GP + GP_STREAM, STREAM_PTR);
            c.bus.write32(DF_GM + GM_TEX_MAN, DF_TEX);
            c.bus.write32(DF_TEX + TEX_MAN_RECORDS, DF_RECS);
            c.bus.write32(DF_GM + GM_VIEW_TABLE, DF_VT);
            let delta = [0u16, 0x20, (-0x20i16) as u16][(seed / 3 % 3) as usize];
            c.bus.write16(DF_VT + VIEW_HEIGHT_SLOT, delta);
            c.bus.write32(DF_VT + VIEW_HEIGHT_SLOT + 4, fakes::FAKE);
            c.bus.write32(WIDTH_CELL, r.next_u32());
            c.bus.write64(HANDLE_RET, full64(&mut r));
            c.bus.write64(
                DF_SLOT,
                [0u64, 1, 3, 0xffff_ffff_0000_0002][(seed % 4) as usize],
            );
            let idx = (seed / 5) % 4;
            let entry = DF_GM + (idx << 5) + FOG_ENTRIES;
            // `self` is a fixture block, so the entry lies inside it.
            let weight = [0u32, 0x8000_0000, 0x3f80_0000, 0x7fc0_0000][(seed / 7 % 4) as usize];
            c.bus.write32(entry + 0xc, weight);
            c.bus
                .write32(entry + 8, if seed % 5 == 0 { 0 } else { r.next_u32() | 1 });
            for k in 0..4u32 {
                c.bus.write32(DF_RECS + 0x1c * k, r.next_u32());
            }
            // Bounded packet loops: the frame size, the view rectangles and the scissor.
            c.bus.write32(DF_GM + 0x5a30, r.next_u32() % 65);
            c.bus.write32(DF_GM + 0x5a34, r.next_u32() % 600);
            for v in 0..4u32 {
                c.bus
                    .write16(DF_GM + 0x59b0 + 8 * v + 4, (r.next_u32() % 129) as u16);
            }
            c.bus.write16(DF_VT + 0x50, delta);
            c.bus.write32(DF_VT + 0x54, fakes::FAKE);
            c.bus.write32(HANDLE, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | DF_GM as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = HANDLE as u64;
        };
        let (old, typed) = (old_render_depth_fog, new_render_depth_fog);
        fakes::boundary_mapped(old, typed, 160, &setup, df_map, &[]);
        // Seed 18 is enabled, dirty and has a weight, so it makes all 23 calls: twelve of its own
        // (reset, CLUT, three blocks begun and ended, heap block taken and freed, height, path 3)
        // and eleven inside the packet emitters. Each of them in turn does not come back. The
        // handle holds what the blocks ended so far left in it.
        let full = |c: &mut Cpu, _: u32| setup(c, 18);
        fakes::boundary_mapped_every_stop(old, typed, 23, &full, df_map, &[]);
    }
}
