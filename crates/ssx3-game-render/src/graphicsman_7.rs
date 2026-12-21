//! `graphicsman_7` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-graphicsman-7`): the two scratchpad-stream sprite emitters,
//! `PS2GraphicsMan_EmitBlurDownsample` (0x0036b9d8) and `PS2GraphicsMan_EmitBlendedFill`
//! (0x0036c188).
//!
//! Both write GIF packets (`SprStream_BeginBlock` / `SprStream_EndBlockAligned` on the
//! stream at `gp+0x1384`) and advance the caller's handle word at their original points,
//! after each end-block call. The packets, the graphics manager's z-buffer word
//! (`self+0x5a80`), the caller's stack arguments (blur's `w`, `h`, offset, passes and
//! handle) and the stream stay in guest RAM at their real layouts, reached through the
//! named offsets below; the calls into the still-register-level stream routines stay
//! `gcall` calls by address with their original arguments so call logs match.
//!
//! Floats: the one float operation, `alpha / passes` in `EmitBlurDownsample` (`mov.s`,
//! `cvt.s.w`, `div.s`, `cvt.w.s`, `mfc1`), runs on [`FpuF32`] in the old order.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU
//! and GPR scratch leftovers, stale argument registers for the stream routines that
//! ignore them (the end-block call's `a3`), and event back-edge delivery timing (native
//! code charges no cycles; the 60 Hz boundary fixtures never make an event due). Kernel
//! services: none.

use crate::abi::{arg, farg, set_ret};
use crate::call::{gcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{GP, RA, SP};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `SprStream_BeginBlock(stream, handle, -1, 0)` (0x0038f460).
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlockAligned(stream, end, 4)` (0x0038f668).
const SPR_STREAM_END_BLOCK_ALIGNED: u32 = 0x0038_f668;

// --- Guest globals, fields and packet constants. -----------------------------------------------

/// The scratchpad stream pointer (`gp+0x1384`).
const GP_STREAM: u32 = 0x1384;
/// The graphics manager's z-buffer base word (`self+0x5a80`).
const GM_ZBUFFER: u32 = 0x5a80;

/// GIF tag `CNT` (command primitive, low bits added by the caller).
const CNT: u64 = 0x1000_0000;
/// GIF tag bit 60 (`0x8000 << 45`) used on the second header tag.
const NREG1: u64 = 0x1000_0000_0000_0000;
/// The z-buffer register word's uncached/base bit (`0x8000 << 17`).
const ZBUF_BASE: u64 = 0x1_0000_0000;
/// High fixed bits of the frame-register word.
const FRAME_HIGH: u64 = 0xff00_0000_0100_0000;
/// `0x3f80000080000000`: the alpha/colour vertex word's high dword and top bit.
const COLOUR_HIGH: u64 = 0x3f80_0000_8000_0000;
/// `0x3f80000080000000` is also the grey vertex word's fixed part.
const GREY_HIGH: u64 = 0x3f80_0000_8000_0000;
/// `0xd502 << 19`: the texture-register word's fixed high bits.
const TEX_FIXED: u64 = 0xd502_u64 << 19;
/// `0x80 << 32 | 0x68`: the texture-size word.
const TEX_SIZE: u64 = (0x80_u64 << 32) | 0x68;
/// `0x116`: the blur header block's frame-register command word.
const HEADER_TAG_BLUR: u64 = 0x116;
/// `0x146`: the blended-fill header block's frame-register command word.
const HEADER_TAG_FILL: u64 = 0x146;
/// `0x156`: the blur pass 1 trailer command word.
const BLUR_TRAILER: u64 = 0x156;
/// Vertex tag 3 (`0xe`-style coordinates) and tag 5 (packed vertex).
const VERTEX_TAG3: u64 = 3;
const VERTEX_TAG5: u64 = 5;

/// Blur pass loop heads (the generated bodies' event back-edge targets).
const BLUR_PASS1_HEAD: u32 = 0x0036_bd38;
const BLUR_PASS2_HEAD: u32 = 0x0036_be70;
const BLUR_PASS3_HEAD: u32 = 0x0036_bf90;
const BLUR_PASS4_HEAD: u32 = 0x0036_c0a8;
/// Fill strip loop head.
const FILL_LOOP_HEAD: u32 = 0x0036_c328;

// --- Helpers. ----------------------------------------------------------------------------------

/// Signed 32-bit division by 32, rounded toward zero (`(x < 0 ? x + 31 : x) >> 5`).
#[inline]
fn div32(x: i32) -> i32 {
    (if x < 0 { x.wrapping_add(31) } else { x }) >> 5
}

/// `max(1, x / 64)` rounded toward zero, a width in 64-pixel units.
#[inline]
fn units64(x: i32) -> i32 {
    let u = (if x < 0 { x.wrapping_add(0x3f) } else { x }) >> 6;
    if u > 0 {
        u
    } else {
        1
    }
}

/// Signed 32-bit divide (`Cpu::div`): quotient only, with the hardware special cases.
#[inline]
fn idiv(n: i32, d: i32) -> i32 {
    if d == 0 {
        if n < 0 {
            1
        } else {
            -1
        }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    }
}

/// `step(a, off)`: 32-bit add or subtract, sign-extended.
#[inline]
fn step_i32(a: i32, off: i32, add: bool) -> i32 {
    if add {
        a.wrapping_add(off)
    } else {
        a.wrapping_sub(off)
    }
}

/// The inputs of one blur strip pass (the old helper's stack slots and flags).
struct BlurPass {
    n: i32,
    fp: i32,
    du: i32,
    u0: i32,
    v0: i32,
    v1_s: i32,
    offset: i32,
    dh: i32,
    setup_add: bool,
    body_add: bool,
    head: u32,
}

/// Emit one blur pass's `n` strips of 4 GIF primitives (0x40 bytes each) at `p`, returning
/// the advanced cursor. The strip coordinates are the old VU-less integer arithmetic:
/// `t6 = du << 9`, `acc` and `x1` step, and each strip's packed vertices use the setup
/// `v0`/`v1_s` ± offset in the high 16 bits and `u0 + div << 0` ± offset in the low 32.
fn blur_strips(c: &mut Cpu, mut p: u32, pass: &BlurPass) -> u32 {
    let height16 = sx((pass.dh as u32).wrapping_shl(4));
    let hh = height16 << 16;
    let u_setup = step_i32(pass.v0, pass.offset, pass.setup_add);
    let v_setup = step_i32(pass.v1_s, pass.offset, pass.setup_add);
    let uv0 = sx(u_setup as u32) << 16;
    let uv1 = sx(v_setup as u32) << 16;
    let t6 = pass.du.wrapping_shl(9);

    let mut cnt = pass.n;
    let mut t0 = 0x200i32;
    let mut a3 = 0i32;
    let mut acc = 0i32;
    loop {
        let a2 = t0.wrapping_add(0x200);
        let product = t0.wrapping_mul(pass.du);
        let lo1 = idiv(acc, pass.fp);
        let x0 = pass.u0.wrapping_add(lo1);
        let x0_word = sx(step_i32(x0, pass.offset, pass.body_add) as u32) | uv0;
        let data1 = sx(a3 as u32);
        let lo2 = idiv(product, pass.fp);
        let x1 = pass.u0.wrapping_add(lo2);
        let x1_word = sx(step_i32(x1, pass.offset, pass.body_add) as u32) | uv1;
        let y_word = sx(t0 as u32) | hh;

        c.bus.write64(p.wrapping_add(0x10), data1);
        c.bus.write64(p.wrapping_add(0x08), VERTEX_TAG3);
        c.bus.write64(p.wrapping_add(0x18), VERTEX_TAG5);
        c.bus.write64(p.wrapping_add(0x28), VERTEX_TAG3);
        c.bus.write64(p.wrapping_add(0x38), VERTEX_TAG5);
        c.bus.write64(p.wrapping_add(0x30), y_word);
        c.bus.write64(p, x0_word);
        c.bus.write64(p.wrapping_add(0x20), x1_word);

        acc = acc.wrapping_add(t6);
        a3 = a3.wrapping_add(0x200);
        t0 = if a2 < pass.fp { a2 } else { pass.fp };
        cnt = cnt.wrapping_sub(1);
        let more = cnt != 0;
        p = p.wrapping_add(0x40);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, pass.head);
        }
    }
    p
}

// --- PS2GraphicsMan_EmitBlurDownsample (0x36b9d8). ---------------------------------------------

/// `void PS2GraphicsMan_EmitBlurDownsample(self, src, srcW, x, y, w, h, dst, dw, dh,
/// offset, passes, &handle)` (0x36b9d8; `f12` = scale). Writes a header block and up to
/// four blur passes of 32-pixel sprite strips into the scratchpad stream. `passes`
/// selects the number of passes (1 = (-off,-off); 2 adds (+off,+off); 3 adds
/// (+off,-off); 4 adds (-off,+off)). Each block's next handle is stored to `*handle`
/// right after its `SprStream_EndBlockAligned` call. Returns the last handle word.
#[allow(clippy::too_many_arguments)]
pub fn ps2_graphics_man_emit_blur_downsample(
    c: &mut Cpu,
    self_: u32,
    src: u32,
    src_w: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    dst: u32,
    dw: u32,
    dh: u32,
    offset: u32,
    passes: u32,
    handle_ptr: u32,
    scale: FpuF32,
) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let stream = c.lw(gp.wrapping_add(GP_STREAM)) as u32;
    let zbp = c.lw(self_.wrapping_add(GM_ZBUFFER));
    let handle_buf = c.lw(handle_ptr) as u32;

    let src_i = src as i32;
    let src_w_i = src_w as i32;
    let x_i = x as i32;
    let y_i = y as i32;
    let w_i = w as i32;
    let h_i = h as i32;
    let dst_i = dst as i32;
    let dw_i = dw as i32;
    let dh_i = dh as i32;
    let offset_i = offset as i32;
    let passes_i = passes as i32;

    let blur_plus8 = offset_i.wrapping_add(8);
    let blur_minus8 = offset_i.wrapping_sub(8);
    let x_plus_w = x_i.wrapping_add(w_i);
    let y_plus_h = y_i.wrapping_add(h_i);
    let u0 = (x_i.wrapping_shl(4)).wrapping_add(blur_plus8);
    let u1_s = ((x_plus_w as u32).wrapping_shl(4) as i32).wrapping_sub(blur_minus8);
    let du = u1_s.wrapping_sub(u0);
    let v0 = (y_i.wrapping_shl(4)).wrapping_add(blur_plus8);
    let v1_s = ((y_plus_h as u32).wrapping_shl(4) as i32).wrapping_sub(blur_minus8);
    let n = div32(dw_i);
    let fp = dw_i.wrapping_shl(4);
    let fbw = units64(dw_i);
    let tbw = units64(src_w_i);
    let g = scale.div(FpuF32::from_i32(passes_i)).to_i32();
    let t2 = n.wrapping_mul(passes_i.wrapping_shl(2));
    let grey_word = {
        let g = sx(g as u32);
        g | (g << 8) | (g << 16) | COLOUR_HIGH
    };
    let xyuv = (sx(x_i as u32) << 4)
        | (sx(x_plus_w.wrapping_sub(1) as u32) << 14)
        | 0xa
        | (sx(y_i as u32) << 24)
        | (sx(y_plus_h.wrapping_sub(1) as u32) << 34);
    let frame_dims =
        (sx(dw_i.wrapping_sub(1) as u32) << 16) | (sx(dh_i.wrapping_sub(1) as u32) << 48);
    let tex = sx(src_i as u32) | (sx(tbw as u32) << 14) | TEX_FIXED;

    let p = gcall(
        c,
        SPR_STREAM_BEGIN_BLOCK,
        [stream, handle_buf, 0xffff_ffff, 0],
    )?;
    c.bus.write64(p, sx(t2.wrapping_add(0xe) as u32) | CNT);
    c.bus.write64(p.wrapping_add(0x08), 0);
    c.bus.write64(
        p.wrapping_add(0x10),
        sx(t2.wrapping_add(0xd) as u32) | NREG1,
    );
    c.bus.write64(p.wrapping_add(0x18), 0xe);
    c.bus.write64(
        p.wrapping_add(0x20),
        sx((dst_i >> 5) as u32) | (sx(fbw as u32) << 16) | FRAME_HIGH,
    );
    c.bus.write64(p.wrapping_add(0x28), 0x4c);
    c.bus
        .write64(p.wrapping_add(0x30), zbp | 0x100_0000 | ZBUF_BASE);
    c.bus.write64(p.wrapping_add(0x38), 0x4e);
    c.bus.write64(p.wrapping_add(0x40), 0x30000);
    c.bus.write64(p.wrapping_add(0x48), 0x47);
    c.bus.write64(p.wrapping_add(0x50), 0);
    c.bus.write64(p.wrapping_add(0x58), 0x18);
    c.bus.write64(p.wrapping_add(0x60), TEX_SIZE);
    c.bus.write64(p.wrapping_add(0x68), 0x42);
    c.bus.write64(p.wrapping_add(0x70), 0);
    c.bus.write64(p.wrapping_add(0x78), 0x3f);
    c.bus.write64(p.wrapping_add(0x80), frame_dims);
    c.bus.write64(p.wrapping_add(0x88), 0x40);
    c.bus.write64(p.wrapping_add(0x90), 0x60);
    c.bus.write64(p.wrapping_add(0x98), 0x14);
    c.bus.write64(p.wrapping_add(0xa0), tex);
    c.bus.write64(p.wrapping_add(0xa8), 6);
    c.bus.write64(p.wrapping_add(0xb0), xyuv);
    c.bus.write64(p.wrapping_add(0xb8), 8);
    c.bus.write64(p.wrapping_add(0xc0), HEADER_TAG_BLUR);
    c.bus.write64(p.wrapping_add(0xc8), 0);
    c.bus.write64(p.wrapping_add(0xd0), grey_word);
    c.bus.write64(p.wrapping_add(0xd8), 1);

    let mut last = gcall(
        c,
        SPR_STREAM_END_BLOCK_ALIGNED,
        [stream, p.wrapping_add(0xe0), 4],
    )?;
    c.sw(handle_ptr, last as u64);

    // Pass 1: (-off, -off).
    let mut block = gcall(c, SPR_STREAM_BEGIN_BLOCK, [stream, last, 0xffff_ffff, 0])?;
    if n > 0 {
        block = blur_strips(
            c,
            block,
            &BlurPass {
                n,
                fp,
                du,
                u0,
                v0,
                v1_s,
                offset: offset_i,
                dh: dh_i,
                setup_add: false,
                body_add: false,
                head: BLUR_PASS1_HEAD,
            },
        );
    }
    c.bus.write64(block, BLUR_TRAILER);
    c.bus.write64(block.wrapping_add(0x08), 0);
    last = gcall(
        c,
        SPR_STREAM_END_BLOCK_ALIGNED,
        [stream, block.wrapping_add(0x10), 4],
    )?;
    c.sw(handle_ptr, last as u64);

    if passes_i >= 2 {
        // Pass 2: (+off, +off).
        let mut block = gcall(c, SPR_STREAM_BEGIN_BLOCK, [stream, last, 0xffff_ffff, 0])?;
        let stop_after = passes_i < 3;
        if n > 0 {
            block = blur_strips(
                c,
                block,
                &BlurPass {
                    n,
                    fp,
                    du,
                    u0,
                    v0,
                    v1_s,
                    offset: offset_i,
                    dh: dh_i,
                    setup_add: true,
                    body_add: true,
                    head: BLUR_PASS2_HEAD,
                },
            );
        }
        last = gcall(c, SPR_STREAM_END_BLOCK_ALIGNED, [stream, block, 4])?;
        c.sw(handle_ptr, last as u64);

        if !stop_after {
            // Pass 3: (+off, -off).
            let mut block = gcall(c, SPR_STREAM_BEGIN_BLOCK, [stream, last, 0xffff_ffff, 0])?;
            let stop_after = passes_i < 4;
            if n > 0 {
                block = blur_strips(
                    c,
                    block,
                    &BlurPass {
                        n,
                        fp,
                        du,
                        u0,
                        v0,
                        v1_s,
                        offset: offset_i,
                        dh: dh_i,
                        setup_add: false,
                        body_add: true,
                        head: BLUR_PASS3_HEAD,
                    },
                );
            }
            last = gcall(c, SPR_STREAM_END_BLOCK_ALIGNED, [stream, block, 4])?;
            c.sw(handle_ptr, last as u64);

            if !stop_after {
                // Pass 4: (-off, +off).
                let mut block = gcall(c, SPR_STREAM_BEGIN_BLOCK, [stream, last, 0xffff_ffff, 0])?;
                if n > 0 {
                    block = blur_strips(
                        c,
                        block,
                        &BlurPass {
                            n,
                            fp,
                            du,
                            u0,
                            v0,
                            v1_s,
                            offset: offset_i,
                            dh: dh_i,
                            setup_add: true,
                            body_add: false,
                            head: BLUR_PASS4_HEAD,
                        },
                    );
                }
                last = gcall(c, SPR_STREAM_END_BLOCK_ALIGNED, [stream, block, 4])?;
                c.sw(handle_ptr, last as u64);
            }
        }
    }

    // The old body leaves the `passes < 2` compare result in `v0` when it stops
    // after pass 1; otherwise the last end-block answer survives the epilogue.
    Ok(if passes_i < 2 { 1 } else { last })
}

// --- PS2GraphicsMan_EmitBlendedFill (0x36c188). -----------------------------------------------

/// `void PS2GraphicsMan_EmitBlendedFill(gm, fbp, w, y, grey, alpha, &handle)` (0x36c188):
/// writes one stream block with the grey/alpha blend header and `w / 32` two-vertex
/// sprite strips, ending with `SprStream_EndBlockAligned`; stores the next block handle
/// in `*handle` and returns it. The incoming `a0` and `t3` are ignored.
pub fn ps2_graphics_man_emit_blended_fill(
    c: &mut Cpu,
    fbp: u32,
    w: u32,
    y: u32,
    grey: u32,
    alpha: u32,
    handle_ptr: u32,
) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let stream = c.lw(gp.wrapping_add(GP_STREAM)) as u32;
    let handle_buf = c.lw(handle_ptr) as u32;

    let fbp_i = fbp as i32;
    let w_i = w as i32;
    let y_i = y as i32;
    let m = div32(w_i);
    let step = idiv(w_i, m).wrapping_shl(4);
    let grey_u = sx(grey as u32);
    let grey_word = grey_u | (grey_u << 8) | (grey_u << 16) | GREY_HIGH;

    let p = gcall(
        c,
        SPR_STREAM_BEGIN_BLOCK,
        [stream, handle_buf, 0xffff_ffff, 0],
    )?;
    c.bus
        .write64(p, sx(m.wrapping_shl(1).wrapping_add(7) as u32) | CNT);
    c.bus.write64(p.wrapping_add(0x08), 0);
    c.bus.write64(
        p.wrapping_add(0x10),
        sx(m.wrapping_shl(1).wrapping_add(6) as u32) | NREG1,
    );
    c.bus.write64(p.wrapping_add(0x18), 0xe);
    c.bus.write64(
        p.wrapping_add(0x20),
        sx((fbp_i >> 5) as u32) | (sx(units64(w_i) as u32) << 16) | FRAME_HIGH,
    );
    c.bus.write64(p.wrapping_add(0x28), 0x4c);
    c.bus.write64(p.wrapping_add(0x30), 0);
    c.bus.write64(p.wrapping_add(0x38), 0x18);
    c.bus
        .write64(p.wrapping_add(0x40), ((alpha as u64) << 32) | 0xa1);
    c.bus.write64(p.wrapping_add(0x48), 0x42);
    c.bus.write64(p.wrapping_add(0x50), 0);
    c.bus.write64(p.wrapping_add(0x58), 0x3f);
    c.bus.write64(p.wrapping_add(0x60), HEADER_TAG_FILL);
    c.bus.write64(p.wrapping_add(0x68), 0);
    c.bus.write64(p.wrapping_add(0x70), grey_word);
    c.bus.write64(p.wrapping_add(0x78), 1);

    let mut end = p.wrapping_add(0x80);
    if m > 0 {
        let y_word = sx((y_i.wrapping_shl(4)) as u32) << 16;
        let mut a2 = 0i32;
        let mut a1 = step;
        let mut remaining = m;
        loop {
            c.bus.write64(end, sx(a2 as u32));
            c.bus.write64(end.wrapping_add(0x08), VERTEX_TAG5);
            c.bus
                .write64(end.wrapping_add(0x10), sx(a1 as u32) | y_word);
            c.bus.write64(end.wrapping_add(0x18), VERTEX_TAG5);
            a2 = a2.wrapping_add(step);
            a1 = a1.wrapping_add(step);
            end = end.wrapping_add(0x20);
            remaining = remaining.wrapping_sub(1);
            if remaining == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FILL_LOOP_HEAD);
            }
        }
    }

    let next = gcall(c, SPR_STREAM_END_BLOCK_ALIGNED, [stream, end, 4])?;
    c.sw(handle_ptr, next as u64);
    Ok(next)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// A caller stack argument word at `sp + off` (the old body's `lw`).
#[inline]
fn stack_word(c: &mut Cpu, sp: u32, off: u32) -> u32 {
    c.lw(sp.wrapping_add(off)) as u32
}

fn a_ps2_graphics_man_emit_blur_downsample(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let dw = stack_word(c, sp, 0x00);
    let dh = stack_word(c, sp, 0x08);
    let offset = stack_word(c, sp, 0x10);
    let passes = stack_word(c, sp, 0x18);
    let handle_ptr = stack_word(c, sp, 0x20);
    let r = ps2_graphics_man_emit_blur_downsample(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
        arg(c, 7),
        dw,
        dh,
        offset,
        passes,
        handle_ptr,
        farg(c, 0),
    );
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_emit_blended_fill(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_emit_blended_fill(
        c,
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
    );
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0036_b9d8,
        a_ps2_graphics_man_emit_blur_downsample,
        "PS2GraphicsMan_EmitBlurDownsample",
    ),
    (
        0x0036_c188,
        a_ps2_graphics_man_emit_blended_fill,
        "PS2GraphicsMan_EmitBlendedFill",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP, SP as TEST_SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, SP as SP_REG, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row
    /// `graphicsman_7`).
    const GATE: u32 = DATA + 0x3800;
    const MAGIC: u32 = 0x5e25_0011;

    const ENTRY_BLUR: u32 = 0x0036_b9d8;
    const ENTRY_FILL: u32 = 0x0036_c188;

    /// This module's private fixture block, inside `DATA + 0xb0_0000 .. DATA + 0xb4_0000`.
    const F: u32 = DATA + 0xb0_0000;
    const RESULT: u32 = F;
    const CALL_COUNTER: u32 = F + 0x10;
    const SELF: u32 = F + 0x100;
    const HANDLE: u32 = F + 0x200;
    const STREAM: u32 = F + 0x300;

    /// Advance the fixture's fake-call counter (both sides see the same call sequence).
    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CALL_COUNTER);
        c.bus.write32(CALL_COUNTER, n.wrapping_add(1));
        n
    }

    /// `SprStream_BeginBlock` gated fake: returns a block pointer in this module's private
    /// fixture range, unique per block (calls alternate Begin, End).
    fn fake_begin_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_begin_block),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        let n = next_call(c);
        let block = F + 0x2000 + ((n / 2) % 16) * 0x400;
        c.g[V0][0] = sx(block);
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SprStream_EndBlockAligned` gated fake: returns the next handle word.
    fn fake_end_block_aligned(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_end_block_aligned),
                ssx3_ee::s12::f_0038f668__generated,
            );
        }
        let n = next_call(c);
        let next = F + 0x800 + ((n / 2) % 16) * 8;
        c.g[V0][0] = sx(next);
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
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
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[SP_REG][0] = sx(TEST_SP);
        c.bus.write64(RESULT, 0);
        c.bus.write32(CALL_COUNTER, 0);
        c.bus.write32(GATE, MAGIC);
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(GAME_GP + GP_STREAM, STREAM);
        r
    }

    /// Boundary pair: run the generated twin or the typed adapter, then publish `v0` so
    /// the RAM comparison includes the function's live return word.
    fn old_blur(c: &mut Cpu) {
        ssx3_ee::s12::f_0036b9d8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_blur(c: &mut Cpu) {
        a_ps2_graphics_man_emit_blur_downsample(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn old_fill(c: &mut Cpu) {
        ssx3_ee::s12::f_0036c188__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_fill(c: &mut Cpu) {
        a_ps2_graphics_man_emit_blended_fill(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// `PS2GraphicsMan_EmitBlurDownsample`: 96 seeds (12 `dw` classes x 8 `passes`
    /// values) cover:
    /// - `dw` classes 0, 31, 32, 64, 100, 256, -40, 128, 33, 1..31 (n <= 0 early skip),
    ///   and 257: every `div32` branch and strip-count 0, 1, 2, 3, 4, 8, plus negative;
    /// - `passes` values 0, 1, 2, 3, 4, 5, 4, 3: pass1-only stop, pass2 stop, pass3 stop,
    ///   all four passes, and the `div.s` by zero path (0);
    /// - offset 0, negative and positive; `src_w` positive, negative and 0x80000000;
    ///   `x`/`y`/`w`/`h`/`dst` random signed words; `scale` edge patterns and random
    ///   floats; the z-buffer word and initial `*handle` vary with the seed; every
    ///   stream call is faked in boundary mode. Not reached: the per-strip event
    ///   back-edge delivery (native code charges no cycles).
    #[test]
    fn ps2_graphics_man_emit_blur_downsample_boundary() {
        install_fakes();
        const PASSES: [u32; 8] = [0, 1, 2, 3, 4, 5, 4, 3];
        fakes::boundary(old_blur, new_blur, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_BLUR);
            let dw_class = seed % 12;
            let passes = PASSES[((seed / 12) % 8) as usize];
            let dw: u32 = match dw_class {
                0 => 0,
                1 => 31,
                2 => 32,
                3 => 64,
                4 => 100,
                5 => 256,
                6 => (-40i32) as u32,
                7 => 128,
                8 => 33,
                9 => 1 + r.next_u32() % 31,
                10 => 257,
                _ => 1 + r.next_u32() % 256,
            };
            let dh = r.next_u32();
            let offset = match (seed / 24) % 3 {
                0 => 0,
                1 => (r.next_u32() % 16).wrapping_neg(),
                _ => r.next_u32() % 16,
            };
            let src_w = match seed % 9 {
                0 => 0xffff_ffff,
                1 => 0x8000_0000,
                2 => 0,
                _ => r.next_u32(),
            };
            let src = r.next_u32();
            let x = r.next_u32();
            let y = r.next_u32();
            let w = r.next_u32();
            let h = r.next_u32();
            let dst = r.next_u32();
            let scale = if seed % 5 == 0 {
                r.edge_f32()
            } else {
                r.f32(255.0)
            };

            c.bus.write32(SELF + GM_ZBUFFER, r.next_u32());
            c.bus.write32(HANDLE, F + 0x500 + 4 * (r.next_u32() % 8));
            c.bus.write32(TEST_SP, dw);
            c.bus.write32(TEST_SP + 0x08, dh);
            c.bus.write32(TEST_SP + 0x10, offset);
            c.bus.write32(TEST_SP + 0x18, passes);
            c.bus.write32(TEST_SP + 0x20, HANDLE);

            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(src);
            c.g[A2][0] = sx(src_w);
            c.g[A3][0] = sx(x);
            c.g[T0][0] = sx(y);
            c.g[T1][0] = sx(w);
            c.g[T2][0] = sx(h);
            c.g[T3][0] = sx(dst);
            c.f[12] = scale;
        });
    }

    /// `PS2GraphicsMan_EmitBlendedFill`: 100 seeds (10 `w` classes x 10 variations)
    /// cover:
    /// - `w` classes 0, 31, 32, 63, 64, 100, 256, -40, -1, and 1..31 random: `div32`'s
    ///   negative and nonnegative branches, zero strip count (`m <= 0`) and strip loops
    ///   of 1, 2, 3, 8 columns;
    /// - `fbp` zero/negative/positive, `y` signed words, `grey` 0, 1, 0x12, 0x7f, 0xff
    ///   and 0x80000000, `alpha` 0, 1, 0xff, 0x80000000 and random; one BeginBlock and one
    ///   EndBlock call per seed. Not reached: the strip-loop event back-edge delivery
    ///   (native code charges no cycles).
    #[test]
    fn ps2_graphics_man_emit_blended_fill_boundary() {
        install_fakes();
        fakes::boundary(old_fill, new_fill, 100, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FILL);
            let w = match seed % 10 {
                0 => 0,
                1 => 31,
                2 => 32,
                3 => 63,
                4 => 64,
                5 => 100,
                6 => 256,
                7 => (-40i32) as u32,
                8 => (-1i32) as u32,
                _ => 1 + r.next_u32() % 31,
            };
            let fbp = match seed % 5 {
                0 => 0,
                1 => 0x8000_0000,
                2 => r.next_u32(),
                _ => r.next_u32() & 0x7fff_ffff,
            };
            let y = r.next_u32();
            let grey = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 0x12,
                3 => 0x7f,
                4 => 0xff,
                5 => 0x8000_0000,
                _ => r.next_u32(),
            };
            let alpha = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0xff,
                3 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(HANDLE, F + 0x500 + 4 * (r.next_u32() % 8));
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(fbp);
            c.g[A2][0] = sx(w);
            c.g[A3][0] = sx(y);
            c.g[T0][0] = sx(grey);
            c.g[T1][0] = sx(alpha);
            c.g[T2][0] = sx(HANDLE);
        });
    }
}
