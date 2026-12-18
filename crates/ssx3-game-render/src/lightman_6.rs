//! `lightman_6` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-lightman-6`): the colour-filter packet emitter and pass renderer, the font
//! style constructor, the current-block flush and the visual-effects test update.
//!
//! The graphics manager, the colour-filter table (`+0x6ca4`, 24-byte entries), the view
//! rectangle entries (`+0x59b0`, 8 bytes each), the scissor (`+0x5900`), the Z/texture pages
//! (`+0x5a80`/`+0x5a84`), the view method table (`+0x10d8`) and the texture-manager pointer
//! (`+0x18f4`) stay in guest RAM at their real layouts, reached through the named offsets
//! below. Calls into code that is still register-level go through `call_full`/`gcall` by
//! address with whole 64-bit argument lanes and keep the old return values (`v0`) where the
//! old bodies leave them live.
//!
//! `PS2GraphicsMan_EmitColorFilterPacket` reproduces the packet qwords' exact 64-bit shifts
//! and sign-extension order (including the `lw`-sign-extended geometry/filter words and the
//! two 0x40/0x20-byte strip loops); FPU scaling and `cvt.w.s` conversions run on [`FpuF32`].
//! `PS2GraphicsMan_RenderColorFilter` keeps the old 0x70-byte scratch frame for the 4-byte
//! packet-handle cell passed to the now-native `EmitColorFilterPacket`'s explicit `u64**`
//! cursor argument and read back for `SprStream_EndBlockAligned`; the order of the
//! `*handle = end` store and the `self + 0x18f4` load is preserved for aliases. `FontStyle_ctor`
//! writes the same 8-byte fields with `sdl`/`sdr` order via the unaligned store helper, so
//! 4-mod-8 object bases match.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart
//! from the colour-filter handle cell), FPU/LO/HI scratch leftovers, stale argument registers
//! for callees that ignore them, and event back-edge delivery timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `SprStream_BeginBlock(stream, handle, -1, 0)` (0x0038_f460).
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlock(self, size, flags)` (0x0038_f598).
const SPR_STREAM_END_BLOCK: u32 = 0x0038_f598;
/// `SprStream_EndBlockAligned(stream, handle, 4)` (0x0038_f668).
const SPR_STREAM_END_BLOCK_ALIGNED: u32 = 0x0038_f668;
/// `PS2GraphicsMan_ResetColorFilter(self, index)` (0x0039_0458).
const PS2_GRAPHICS_MAN_RESET_COLOR_FILTER: u32 = 0x0039_0458;
/// `PS2GraphicsMan_EmitColorFilterPacket(self, idx, cursor)` (0x0039_05e8, same unit).
const PS2_GRAPHICS_MAN_EMIT_COLOR_FILTER_PACKET: u32 = 0x0039_05e8;
/// `TexMan_EmitPath3Window(texMan, pkt)` (0x0036_8138).
const TEX_MAN_EMIT_PATH3_WINDOW: u32 = 0x0036_8138;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `gp + 0x1384`: `D_004A4474`, the scratchpad command stream.
const GP_STREAM: u32 = 0x1384;
/// `gp + 0x14e8`: colour-filter enable word.
const GP_COLOR_FILTER_ENABLE: u32 = 0x14e8;
/// `gp + 0x14ec`: colour-filter reset word.
const GP_COLOR_FILTER_RESET: u32 = 0x14ec;

/// `cPS2GraphicsMan` fields.
const GM_COLOR_FILTERS: u32 = 0x6ca4;
const COLOR_FILTER_STRIDE: u32 = 0x18;
const GM_RECTS: u32 = 0x59b0;
const RECT_STRIDE: u32 = 8;
const RECT_X: u32 = 0x0;
const RECT_Y: u32 = 0x2;
const RECT_W: u32 = 0x4;
const RECT_H: u32 = 0x6;
const GM_ZBUF_PAGE: u32 = 0x5a80;
const GM_DRAW_FBP: u32 = 0x5a84;
const GM_VIEW_TABLE: u32 = 0x10d8;
const GM_SCISSOR: u32 = 0x5900;
const GM_TEX_MAN: u32 = 0x18f4;

/// View method-table entry `{ i16 delta; i16; u32 fn }`: width is slot 10 (`+0x50`), height is
/// slot 11 (`+0x58`).
const VIEW_SLOT_WIDTH: u32 = 0x50;
const VIEW_SLOT_HEIGHT: u32 = 0x58;
const VIEW_SLOT_FN: u32 = 4;

/// `FontStyle` fields (`0x68`-byte block).
const FONT_ZERO: u32 = 0x28;
const FONT_ONE_V2: u32 = 0x30;
const FONT_ONE_V2_COPY: u32 = 0x38;
const FONT_ONE_V4: u32 = 0x40;
const FONT_ONE_ONE_ZERO_V4: u32 = 0x50;
const FONT_ZERO_V4: u32 = 0x58;
const FONT_NO_FONT: u32 = 0x60;
const FONT_FLAG: u32 = 0x64;

/// `SprStream` fields read by `SprStream_EndCurrentBlock`.
const STREAM_BLOCK: u32 = 0x0c;
const STREAM_BLOCK_SIZES: u32 = 0x2c;

/// Colour-filter loop back-edge heads.
const FILTER_STRIP_LOOP_HEAD: u32 = 0x0039_0970;
const FILTER_BLEND_LOOP_HEAD: u32 = 0x0039_0a70;

const SCALE_127_5: FpuF32 = FpuF32(0x42ff_0000);
const COLOR_PACK_ONE: u64 = 0x3f80_0000_8000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    crate::call::call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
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

/// Call the view vtable slot `slot` (`self->vt + slot`) with the adjusted receiver, as the old
/// body's fresh `lw`/`lh`/`lw` sequence does.
fn view_call(c: &mut Cpu, this: u32, slot: u32) -> R<u32> {
    let vt = c.lw(this.wrapping_add(GM_VIEW_TABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let target = c.lw(vt.wrapping_add(slot + VIEW_SLOT_FN)) as u32;
    let recv = this.wrapping_add(delta);
    gcall(c, target, [recv])
}

// --- PS2GraphicsMan_EmitColorFilterPacket (0x003905e8). ----------------------------------------

/// `void PS2GraphicsMan_EmitColorFilterPacket(self, idx, u64** cursor)` (0x3905e8): append the
/// colour-filter packet to `*cursor` and update `*cursor`. Returns the old body's live `v0`
/// (the sign-extended scissor width word shifted left 16).
pub fn ps2_graphics_man_emit_color_filter_packet(
    c: &mut Cpu,
    this: u32,
    idx: u32,
    cursor: u32,
) -> R<u64> {
    let filter = this
        .wrapping_add(GM_COLOR_FILTERS)
        .wrapping_add(idx.wrapping_mul(COLOR_FILTER_STRIDE));
    let fbp = c.lw(this.wrapping_add(GM_DRAW_FBP)) as u32;
    let zbp = c.lw(this.wrapping_add(GM_ZBUF_PAGE)) as u32;
    let red = (FpuF32(rd32(c, filter.wrapping_add(0x0c))) * SCALE_127_5).to_i32();
    let green = (FpuF32(rd32(c, filter.wrapping_add(0x10))) * SCALE_127_5).to_i32();
    let blue = (FpuF32(rd32(c, filter.wrapping_add(0x14))) * SCALE_127_5).to_i32();

    let rect = this
        .wrapping_add(GM_RECTS)
        .wrapping_add(idx.wrapping_mul(RECT_STRIDE));
    let h = c.lhu(rect.wrapping_add(RECT_H)) as u32;
    let w = c.lhu(rect.wrapping_add(RECT_W)) as u32;
    let x = c.lhu(rect.wrapping_add(RECT_X)) as u32;
    let y = c.lhu(rect.wrapping_add(RECT_Y)) as u32;

    let half_w = (0x1000u32.wrapping_sub(w) as i32) / 2;
    let half_h = (0x1000u32.wrapping_sub(h) as i32) / 2;
    let fp = sx(((half_w as u32).wrapping_add(x)) << 4);
    let s7 = sx(((half_h as u32).wrapping_add(y)) << 4);
    let strips = w >> 5;
    let bottom = sx(y.wrapping_add(h));
    let red64 = sx(red as u32);
    let green64 = sx(green as u32);
    let blue64 = sx(blue as u32);
    let has_colour = red > 0 || green > 0 || blue > 0;

    // Packet header (b_3909c4).
    let mut p = (c.lw(cursor) as u32).wrapping_add(0x10);
    let v1_terms = sx(strips.wrapping_shl(1).wrapping_add(3));
    let product = sx((v1_terms as u32).wrapping_mul(has_colour as u32));
    let v0_count = sx(strips.wrapping_shl(2).wrapping_add(0x0a));
    let count_word = v0_count.wrapping_add(product);
    let header0 = count_word | (0x8000u64 << 45);
    c.sd(p.wrapping_add(0x08), 0x0e);
    c.sd(p, header0);

    // First width query (slot 10).
    let ret1 = view_call(c, this, VIEW_SLOT_WIDTH)?;
    let p4 = (fbp as u64) | (((ret1 >> 6) as u64) << 16);
    let zbp_word = ((zbp | 0x0100_0000) as u64) | (0x8000u64 << 17);
    let xw_word = sx(x.wrapping_add(w).wrapping_sub(1));
    let yh_word = sx(y.wrapping_add(h).wrapping_sub(1));
    let region = (x as u64) | (xw_word << 16) | ((y as u64) << 32) | (yh_word << 48);
    let p40 = fp | (((s7 as u32) as u64) << 32);

    c.sd(p.wrapping_add(0x10), p4);
    c.sd(p.wrapping_add(0x30), 0x0003_0000);
    c.sd(p.wrapping_add(0x50), region);
    c.sd(p.wrapping_add(0x18), 0x4c);
    c.sd(p.wrapping_add(0x20), zbp_word);
    c.sd(p.wrapping_add(0x28), 0x4e);
    c.sd(p.wrapping_add(0x38), 0x47);
    c.sd(p.wrapping_add(0x40), p40);
    c.sd(p.wrapping_add(0x48), 0x18);
    c.sd(p.wrapping_add(0x58), 0x40);
    c.sd(p.wrapping_add(0x60), 0x05);
    c.sd(p.wrapping_add(0x68), 0x08);
    c.sd(p.wrapping_add(0x78), 0x14);
    c.sd(p.wrapping_add(0x70), 0);

    // Second width query (slot 10).
    let ret2 = view_call(c, this, VIEW_SLOT_WIDTH)?;
    let p80 = ((((fbp as u32) << 5) as u64) | (((ret2 >> 6) as u64) << 14)) | (0xd500u64 << 19);
    let f0 = sx((FpuF32(rd32(c, filter)) * SCALE_127_5).to_i32() as u32);
    let f1 = sx((FpuF32(rd32(c, filter.wrapping_add(0x04))) * SCALE_127_5).to_i32() as u32);
    let f2 = sx((FpuF32(rd32(c, filter.wrapping_add(0x08))) * SCALE_127_5).to_i32() as u32);
    let colour2 = f0 | (f1 << 8) | (f2 << 16) | COLOR_PACK_ONE;
    c.sd(p.wrapping_add(0x90), 0x116);
    c.sd(p.wrapping_add(0x98), 0);
    c.sd(p.wrapping_add(0x80), p80);
    c.sd(p.wrapping_add(0x88), 0x06);
    c.sd(p.wrapping_add(0xa8), 0x01);
    c.sd(p.wrapping_add(0xa0), colour2);
    p = p.wrapping_add(0xb0);

    if strips != 0 {
        let x16 = sx((x as u32) << 4);
        let y16 = sx((y as u32) << 4);
        let t1_0 = sx((x16 as u32).wrapping_add(8));
        let t7 = sx((y16 as u32).wrapping_add(8)) << 16;
        let bottom16 = sx((bottom as u32) << 4);
        let a0_src = sx((s7 as u32).wrapping_add(y16 as u32));
        let a1_src = sx((s7 as u32).wrapping_add(bottom16 as u32));
        let v0_x200 = sx((x16 as u32).wrapping_add(0x200));
        let s4 = a0_src << 16;
        let s1 = a1_src << 16;
        let v1_b8 = sx((bottom16 as u32).wrapping_add(8));
        let t6 = v1_b8 << 16;
        let a2_0 = sx((x16 as u32).wrapping_add(fp as u32));
        let t2_0 = sx((v0_x200 as u32).wrapping_add(fp as u32));
        let a3_0 = sx((x16 as u32).wrapping_add(0x208));
        let t5 = 3u64;
        let t3 = 5u64;
        let t4 = 0xffffu64 << 32;
        let mut t1 = t1_0;
        let mut t2 = t2_0;
        let mut a2 = a2_0;
        let mut a3 = a3_0;
        let mut count = strips;
        loop {
            let v1_word = (a2 | s4) | t4;
            let a0_word = (t2 | s1) | t4;
            let v0_word = t1 | t7;
            let a1_word = a3 | t6;
            c.sd(p, v0_word);
            a3 = sx((a3 as u32).wrapping_add(0x200));
            c.sd(p.wrapping_add(0x10), v1_word);
            t1 = sx((t1 as u32).wrapping_add(0x200));
            c.sd(p.wrapping_add(0x20), a1_word);
            t2 = sx((t2 as u32).wrapping_add(0x200));
            c.sd(p.wrapping_add(0x30), a0_word);
            a2 = sx((a2 as u32).wrapping_add(0x200));
            c.sd(p.wrapping_add(0x08), t5);
            count = count.wrapping_sub(1);
            c.sd(p.wrapping_add(0x18), t3);
            c.sd(p.wrapping_add(0x28), t5);
            c.sd(p.wrapping_add(0x38), t3);
            let more = count != 0;
            p = p.wrapping_add(0x40);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FILTER_STRIP_LOOP_HEAD);
            }
        }
    }

    if has_colour {
        let colour = (red64 | (green64 << 8) | (blue64 << 16)) | COLOR_PACK_ONE;
        c.sd(p, 0x48);
        c.sd(p.wrapping_add(0x08), 0x42);
        c.sd(p.wrapping_add(0x10), 0x46);
        c.sd(p.wrapping_add(0x20), colour);
        c.sd(p.wrapping_add(0x28), 0x01);
        c.sd(p.wrapping_add(0x18), 0);
        p = p.wrapping_add(0x30);
        if strips != 0 {
            let x16 = sx((x as u32) << 4);
            let y16 = sx((y as u32) << 4);
            let bottom16 = sx((bottom as u32) << 4);
            let v1_b = sx((s7 as u32).wrapping_add(bottom16 as u32));
            let v0_y = sx((s7 as u32).wrapping_add(y16 as u32));
            let t0_b = v1_b << 16;
            let s0_b = v0_y << 16;
            let t1_b = 0xffffu64 << 32;
            let v0_x200 = sx((x16 as u32).wrapping_add(0x200));
            let a3_b = 5u64;
            let mut a0_b = sx((x16 as u32).wrapping_add(fp as u32));
            let mut a1_b = sx((v0_x200 as u32).wrapping_add(fp as u32));
            let mut cnt = strips;
            loop {
                let v0_word = (a0_b | s0_b) | t1_b;
                let v1_word = (a1_b | t0_b) | t1_b;
                c.sd(p, v0_word);
                a1_b = sx((a1_b as u32).wrapping_add(0x200));
                c.sd(p.wrapping_add(0x10), v1_word);
                a0_b = sx((a0_b as u32).wrapping_add(0x200));
                c.sd(p.wrapping_add(0x08), a3_b);
                cnt = cnt.wrapping_sub(1);
                c.sd(p.wrapping_add(0x18), a3_b);
                let more = cnt != 0;
                p = p.wrapping_add(0x20);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, FILTER_BLEND_LOOP_HEAD);
                }
            }
        }
    }

    // Final frame/z/scissor block and the closing tag.
    let buf = c.lw(cursor) as u32;
    let diff = p.wrapping_sub(buf) as i32;
    let sign = (diff as u32) >> 31;
    let q1 = diff >> 3;
    let q2 = q1.wrapping_add(sign as i32);
    let q3 = q2 >> 1;
    let q4 = q3.wrapping_sub(1);
    let tag = sx(q4 as u32) | 0x1000_0000u64;
    c.sd(buf, tag);
    let buf2 = c.lw(cursor) as u32;
    c.sd(buf2.wrapping_add(8), 0);
    c.sd(p, 0x1000_0004);
    c.sd(p.wrapping_add(0x10), 0x1000_0000_0000_8003);
    c.sd(p.wrapping_add(0x18), 0x0e);
    c.sd(p.wrapping_add(0x08), 0);

    let fbp3 = c.lw(this.wrapping_add(GM_DRAW_FBP)) as u32;
    let ret3 = view_call(c, this, VIEW_SLOT_WIDTH)?;
    let p20 = (fbp3 as u64) | (((ret3 >> 6) as u64) << 16);
    c.sd(p.wrapping_add(0x28), 0x4c);
    c.sd(p.wrapping_add(0x20), p20);

    let ret4 = view_call(c, this, VIEW_SLOT_WIDTH)?;
    let s0 = sx(((0x1000u32.wrapping_sub(ret4)) >> 1).wrapping_shl(4));
    let ret5 = view_call(c, this, VIEW_SLOT_HEIGHT)?;
    let s1 = sx((((0x1000u32.wrapping_sub(ret5)) >> 1).wrapping_shl(4)) as u32);
    c.sd(p.wrapping_add(0x38), 0x18);
    let p30 = s0 | (((s1 as u32) as u64) << 32);
    c.sd(p.wrapping_add(0x30), p30);

    let sx0 = c.lhu(this.wrapping_add(GM_SCISSOR)) as u32;
    let sy0 = c.lhu(this.wrapping_add(GM_SCISSOR + 2)) as u32;
    let sw = c.lhu(this.wrapping_add(GM_SCISSOR + 4)) as u32;
    let sh = c.lhu(this.wrapping_add(GM_SCISSOR + 6)) as u32;
    let x_sum = sx(sx0.wrapping_sub(1).wrapping_add(sw));
    let v0_ret = sx(sx0.wrapping_sub(1).wrapping_add(sw)) << 16;
    let y_sum = sx(sy0.wrapping_sub(1).wrapping_add(sh));
    let region2 = (sx0 as u64) | (x_sum << 16) | ((sy0 as u64) << 32) | (y_sum << 48);
    c.sd(p.wrapping_add(0x48), 0x40);
    c.sd(p.wrapping_add(0x40), region2);
    p = p.wrapping_add(0x50);
    c.sw(cursor, p as u64);
    Ok(v0_ret)
}

// --- PS2GraphicsMan_RenderColorFilter (0x003904a0). --------------------------------------------

/// `void PS2GraphicsMan_RenderColorFilter(gs, i, pkt, handle_ptr)` (0x3904a0): when the filter
/// is enabled (and reset when requested), compare the 24-byte filter entry with (1, 1, 1, 0, 0,
/// 0); unless it matches, start a stream block with `*handle_ptr`, emit the filter packet
/// through a 4-byte stack cell, end the block, store the new handle into `*handle_ptr` and call
/// `TexMan_EmitPath3Window(self + 0x18f4, pkt)`.
pub fn ps2_graphics_man_render_color_filter(
    c: &mut Cpu,
    gs: u64,
    idx: u64,
    pkt: u64,
    handle: u64,
) -> R<()> {
    let gs_lo = gs as u32;
    let idx_lo = idx as u32;
    let handle_lo = handle as u32;
    with_frame(c, 0x70, |c, frame| -> R<()> {
        let gp = c.g[GP][0] as u32;
        if c.lw(gp.wrapping_add(GP_COLOR_FILTER_ENABLE)) == 0 {
            return Ok(());
        }
        if c.lw(gp.wrapping_add(GP_COLOR_FILTER_RESET)) != 0 {
            let _ = call_full(
                c,
                PS2_GRAPHICS_MAN_RESET_COLOR_FILTER,
                [gs, idx, pkt, handle, 0, 0, 0, 0],
            )?;
        }
        let entry = gs_lo
            .wrapping_add(GM_COLOR_FILTERS)
            .wrapping_add(idx_lo.wrapping_mul(COLOR_FILTER_STRIDE));
        let stream = c.lw(gp.wrapping_add(GP_STREAM));
        let one = FpuF32::ONE;
        let zero = FpuF32::ZERO;
        let matches = FpuF32(rd32(c, entry)).eq_s(one)
            && FpuF32(rd32(c, entry.wrapping_add(0x04))).eq_s(one)
            && FpuF32(rd32(c, entry.wrapping_add(0x08))).eq_s(one)
            && FpuF32(rd32(c, entry.wrapping_add(0x0c))).eq_s(zero)
            && FpuF32(rd32(c, entry.wrapping_add(0x10))).eq_s(zero)
            && FpuF32(rd32(c, entry.wrapping_add(0x14))).eq_s(zero);
        if matches {
            return Ok(());
        }
        let handle_word = c.lw(handle_lo);
        let _ = call_full(
            c,
            SPR_STREAM_BEGIN_BLOCK,
            [stream, handle_word, u64::MAX, 0, 0, 0, 0, 0],
        )?;
        let begin_ret = c.g[V0][0];
        c.sw(frame, begin_ret);
        let _ = call_full(
            c,
            PS2_GRAPHICS_MAN_EMIT_COLOR_FILTER_PACKET,
            [gs, idx, sx(frame) as u64, 0, 0, 0, 0, 0],
        )?;
        let handle_cell = c.lw(frame);
        let _ = call_full(
            c,
            SPR_STREAM_END_BLOCK_ALIGNED,
            [stream, handle_cell, 4, 0, 0, 0, 0, 0],
        )?;
        let end_word = c.g[V0][0];
        c.sw(handle_lo, end_word);
        let tex_man = c.lw(gs_lo.wrapping_add(GM_TEX_MAN));
        let _ = call_full(
            c,
            TEX_MAN_EMIT_PATH3_WINDOW,
            [tex_man, pkt, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(())
    })
}

// --- FontStyle_ctor (0x00391508). --------------------------------------------------------------

/// `FontStyle* FontStyle_ctor(FontStyle* self)` (0x391508): fill the 0x68-byte style block and
/// return `self` in `v0`.
pub fn font_style_ctor(c: &mut Cpu, this: u64) -> u64 {
    let p = this as u32;
    let one_two = 0x3f80_0000_3f80_0000u64;
    Addr(p.wrapping_add(FONT_ZERO)).write_u64_unaligned(c, 0);
    Addr(p.wrapping_add(FONT_ONE_V2)).write_u64_unaligned(c, one_two);
    Addr(p.wrapping_add(FONT_ONE_V2_COPY)).write_u64_unaligned(c, one_two);
    Addr(p.wrapping_add(FONT_ONE_V4)).write_u64_unaligned(c, one_two);
    Addr(p.wrapping_add(FONT_ONE_V4 + 8)).write_u64_unaligned(c, one_two);
    Addr(p.wrapping_add(FONT_ONE_ONE_ZERO_V4)).write_u64_unaligned(c, 0x3f80_0000);
    Addr(p.wrapping_add(FONT_ZERO_V4)).write_u64_unaligned(c, 0);
    c.sw(p.wrapping_add(FONT_NO_FONT), 0xffff_ffff);
    c.sw(p, 0);
    c.sw(p.wrapping_add(4), 0);
    c.sw(p.wrapping_add(8), 0);
    c.sw(p.wrapping_add(0x14), 0);
    c.sw(p.wrapping_add(0x0c), 0);
    c.sw(p.wrapping_add(0x10), 0);
    c.sb(p.wrapping_add(FONT_FLAG), 0);
    this
}

// --- VfxVisualEffectsTest_Update (0x0038f7f8). -------------------------------------------------

/// `void VfxVisualEffectsTest_Update(void)` (0x38f7f8): empty leaf.
pub fn vfx_visual_effects_test_update(c: &mut Cpu) {
    let _ = c;
}

// --- SprStream_EndCurrentBlock (0x0038f560). ---------------------------------------------------

/// `void SprStream_EndCurrentBlock(stream, flags)` (0x38f560): flush `sizes[block] << 4` through
/// `SprStream_EndBlock(stream, size, flags)` and keep its whole 64-bit `v0`.
pub fn sprstream_end_current_block(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    let stream_lo = this as u32;
    let block = rd32(c, stream_lo.wrapping_add(STREAM_BLOCK));
    let slot = stream_lo.wrapping_add(block.wrapping_shl(2));
    let size = sx(rd32(c, slot.wrapping_add(STREAM_BLOCK_SIZES)).wrapping_shl(4));
    call_full(c, SPR_STREAM_END_BLOCK, [this, size, flags, 0, 0, 0, 0, 0])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_emit_color_filter_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_emit_color_filter_packet(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_ps2_graphics_man_render_color_filter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        ps2_graphics_man_render_color_filter(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_font_style_ctor(c: &mut Cpu) {
    let v = font_style_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    c.pc = c.g[RA][0] as u32;
}

fn a_vfx_visual_effects_test_update(c: &mut Cpu) {
    vfx_visual_effects_test_update(c);
    c.pc = c.g[RA][0] as u32;
}

fn a_sprstream_end_current_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sprstream_end_current_block(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0039_05e8,
        a_ps2_graphics_man_emit_color_filter_packet,
        "PS2GraphicsMan_EmitColorFilterPacket",
    ),
    (0x0039_1508, a_font_style_ctor, "FontStyle_ctor"),
    (
        0x0038_f560,
        a_sprstream_end_current_block,
        "SprStream_EndCurrentBlock",
    ),
    (
        0x0038_f7f8,
        a_vfx_visual_effects_test_update,
        "VfxVisualEffectsTest_Update",
    ),
    (
        0x0039_04a0,
        a_ps2_graphics_man_render_color_filter,
        "PS2GraphicsMan_RenderColorFilter",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `lightman_6`).
    const GATE: u32 = DATA + 0x3890;
    const MAGIC: u32 = 0x5e25_001a;

    /// Private fixture range: `DATA + 0xd4_0000 .. DATA + 0xd8_0000`.
    const F: u32 = DATA + 0xd4_0000;
    const RESULT: u32 = F;

    const ENTRY_EMIT: u32 = 0x0039_05e8;
    const ENTRY_FONT: u32 = 0x0039_1508;
    const ENTRY_SPR: u32 = 0x0038_f560;
    const ENTRY_VFX: u32 = 0x0038_f7f8;
    const ENTRY_FILTER: u32 = 0x0039_04a0;

    // EmitColorFilterPacket fixture.
    const EMIT_SELF: u32 = F + 0x1000;
    const EMIT_VT: u32 = F + 0x8000;
    const EMIT_CURSOR: u32 = F + 0x8100;
    const EMIT_BUF: u32 = F + 0x1_0000;

    // FontStyle fixture.
    const FONT_OBJ: u32 = F + 0x1000;

    // EndCurrentBlock fixture.
    const SPR_STREAM: u32 = F + 0x2000;
    const SPR_CFG: u32 = F + 0x3000;

    // RenderColorFilter fixture.
    const FILTER_GS: u32 = F + 0x1000;
    const FILTER_HANDLE: u32 = F + 0x8100;
    const FILTER_CFG: u32 = F + 0x8200;

    const CFG_BEGIN_RET: u32 = 0x00;
    const CFG_EMIT_CELL: u32 = 0x08;
    const CFG_END_RET: u32 = 0x10;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, 0);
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

    // --- Gated fakes. -------------------------------------------------------------------------

    fn install_spr_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F598),
            fake_spr_stream_end_block,
            prev_cell(fake_spr_stream_end_block),
        );
    }

    fn install_filter_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00390458),
            fake_reset_color_filter,
            prev_cell(fake_reset_color_filter),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F460),
            fake_begin_block,
            prev_cell(fake_begin_block),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003905E8),
            fake_emit_filter_packet,
            prev_cell(fake_emit_filter_packet),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F668),
            fake_end_block_aligned,
            prev_cell(fake_end_block_aligned),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00368138),
            fake_emit_path3_window,
            prev_cell(fake_emit_path3_window),
        );
    }

    fn fake_spr_stream_end_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_stream_end_block),
                ssx3_ee::s12::f_0038f598__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let v = c.bus.read64(SPR_CFG);
        fakes::fake(c, SPR_STREAM_END_BLOCK, ra);
        if c.pc != ra {
            return;
        }
        c.g[V0][0] = v;
    }

    fn fake_reset_color_filter(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_color_filter),
                ssx3_ee::s12::f_00390458__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, PS2_GRAPHICS_MAN_RESET_COLOR_FILTER, ra);
    }

    fn fake_begin_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_begin_block),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let v = c.bus.read64(FILTER_CFG + CFG_BEGIN_RET);
        fakes::fake(c, SPR_STREAM_BEGIN_BLOCK, ra);
        if c.pc != ra {
            return;
        }
        c.g[V0][0] = v;
    }

    fn fake_emit_filter_packet(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_emit_filter_packet),
                ssx3_ee::s12::f_003905e8__generated,
            );
        }
        let cursor = c.g[A2][0] as u32;
        let cell = c.bus.read32(FILTER_CFG + CFG_EMIT_CELL);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, PS2_GRAPHICS_MAN_EMIT_COLOR_FILTER_PACKET, ra);
        if c.pc != ra {
            return;
        }
        c.bus.write32(cursor, cell);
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
        let v = c.bus.read64(FILTER_CFG + CFG_END_RET);
        fakes::fake(c, SPR_STREAM_END_BLOCK_ALIGNED, ra);
        if c.pc != ra {
            return;
        }
        c.g[V0][0] = v;
    }

    fn fake_emit_path3_window(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_emit_path3_window),
                ssx3_ee::s12::f_00368138__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, TEX_MAN_EMIT_PATH3_WINDOW, ra);
    }

    // --- PS2GraphicsMan_EmitColorFilterPacket. ------------------------------------------------
    // Branches: colour components positive/zero/negative (no-colour skip, each of red/green/blue
    // positive, mixed signs, and negative values in the packed colour word); strips = w >> 5 == 0
    // (both strip loops skipped) and 1..31; the two 0x40/0x20-byte loops; the four width queries
    // (slot 10) and height query (slot 58) with zero, positive, negative and edge returns; scissor
    // values including zero (wrap); the old final scissor `v0` is returned and compared in RESULT.
    // Not reached: events due at the loop back-edges (60 Hz fixture). No branch unreachable.

    pair!(
        old_emit_color_filter_packet,
        new_emit_color_filter_packet,
        ssx3_ee::s12::f_003905e8__generated,
        a_ps2_graphics_man_emit_color_filter_packet
    );

    #[test]
    fn ps2_graphics_man_emit_color_filter_packet_boundary() {
        fakes::boundary(
            old_emit_color_filter_packet,
            new_emit_color_filter_packet,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_EMIT);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, EMIT_SELF, 0x7000 / 4);
                fill(c, &mut r, EMIT_VT, 0x100 / 4);
                fill(c, &mut r, EMIT_BUF, 0x8000 / 4);
                let idx = seed % 4;
                let rect = EMIT_SELF
                    .wrapping_add(GM_RECTS)
                    .wrapping_add(idx.wrapping_mul(RECT_STRIDE));
                let x = match (seed / 3) % 5 {
                    0 => 0,
                    1 => 0xffff,
                    2 => (r.next_u32() & 0xffff) as u16,
                    _ => r.next_u32() as u16,
                };
                let y = match (seed / 5) % 5 {
                    0 => 0,
                    1 => 0xffff,
                    2 => 0x8000,
                    _ => r.next_u32() as u16,
                };
                let h = match (seed / 7) % 4 {
                    0 => 0,
                    1 => 0xffff,
                    _ => r.next_u32() as u16,
                };
                let w = match seed % 8 {
                    0 => 0,
                    1 => 31,
                    2 => 32,
                    3 => 63,
                    4 => 64,
                    5 => 0x100,
                    6 => 0x1ff,
                    _ => r.next_u32() & 0x3ff,
                };
                put16(c, rect + RECT_X, x);
                put16(c, rect + RECT_Y, y);
                put16(c, rect + RECT_W, w as u16);
                put16(c, rect + RECT_H, h);
                let pos = [0.5f32, 0.004, 1.0, 0.0, -0.3, -2.0];
                let mode = seed % 7;
                let col = |k: u32| -> u32 {
                    match mode {
                        0 => pos[3],
                        1 => {
                            if k == 0 {
                                pos[0]
                            } else {
                                pos[4]
                            }
                        }
                        2 => {
                            if k == 1 {
                                pos[2]
                            } else {
                                pos[4]
                            }
                        }
                        3 => {
                            if k == 2 {
                                pos[1]
                            } else {
                                pos[4]
                            }
                        }
                        4 => {
                            if k == 2 {
                                pos[5]
                            } else {
                                pos[3]
                            }
                        }
                        5 => match k {
                            0 => pos[0],
                            1 => pos[1],
                            2 => pos[4],
                            _ => pos[3],
                        },
                        _ => pos[((k + seed) as usize) % pos.len()],
                    }
                    .to_bits()
                };
                let entry = EMIT_SELF
                    .wrapping_add(GM_COLOR_FILTERS)
                    .wrapping_add(idx.wrapping_mul(COLOR_FILTER_STRIDE));
                for k in 0..3u32 {
                    let v = match (seed + 7 * k) % 5 {
                        0 => 0u32,
                        1 => 0xbf80_0000u32,
                        2 => r.next_u32() & 0x3fff_ffff,
                        3 => r.edge_f32(),
                        _ => r.next_u32(),
                    };
                    put32(c, entry + 4 * k, v);
                }
                for k in 0..3u32 {
                    put32(c, entry + 0x0c + 4 * k, col(k));
                }
                put32(c, EMIT_SELF + GM_ZBUF_PAGE, r.next_u32());
                put32(c, EMIT_SELF + GM_DRAW_FBP, r.next_u32());
                for k in 0..4u32 {
                    let v = match (seed / 11 + k) % 4 {
                        0 => 0u16,
                        1 => 0xffffu16,
                        _ => r.next_u32() as u16,
                    };
                    put16(c, EMIT_SELF + GM_SCISSOR + 2 * k, v);
                }
                let delta50 = match (seed / 13) % 6 {
                    0 => 0u16,
                    1 => 4u16,
                    2 => (-4i16) as u16,
                    3 => 0x7ffcu16,
                    4 => i16::MIN as u16,
                    _ => (r.next_u32() as i16 & !3) as u16,
                };
                let delta58 = match (seed / 17) % 6 {
                    0 => 0u16,
                    1 => 8u16,
                    2 => (-8i16) as u16,
                    3 => 0x7ff4u16,
                    4 => i16::MIN as u16,
                    _ => (r.next_u32() as i16 & !3) as u16,
                };
                put16(c, EMIT_VT + VIEW_SLOT_WIDTH, delta50);
                put32(c, EMIT_VT + VIEW_SLOT_WIDTH + VIEW_SLOT_FN, fakes::FAKE);
                put16(c, EMIT_VT + VIEW_SLOT_HEIGHT, delta58);
                put32(
                    c,
                    EMIT_VT + VIEW_SLOT_HEIGHT + VIEW_SLOT_FN,
                    fakes::FAKE + 0x10,
                );
                put32(c, EMIT_SELF + GM_VIEW_TABLE, EMIT_VT);
                put32(c, EMIT_CURSOR, EMIT_BUF);
                c.g[A0][0] = high_bits(&mut r, seed) | EMIT_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | EMIT_CURSOR as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- FontStyle_ctor. ----------------------------------------------------------------------
    // Straight-line fill; 4-byte aligned object bases with mod-8 = 0 and 4 exercise the
    // old ldl/ldr/sdl/sdr pairs; the whole 64-bit `self` is returned in RESULT.

    pair!(
        old_font_style_ctor,
        new_font_style_ctor,
        ssx3_ee::s12::f_00391508__generated,
        a_font_style_ctor
    );

    #[test]
    fn font_style_ctor_boundary() {
        fakes::boundary_mapped(
            old_font_style_ctor,
            new_font_style_ctor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FONT);
                fill(c, &mut r, FONT_OBJ - 0x40, 0x180 / 4);
                let align = ((seed % 8) * 4) as u32;
                c.g[A0][0] = high_bits(&mut r, seed) | (FONT_OBJ + align) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VfxVisualEffectsTest_Update. ---------------------------------------------------------
    // Straight-line leaf (no calls, no writes); boundary_mapped with the kernel map and no skips.

    pair_void!(
        old_vfx_visual_effects_test_update,
        new_vfx_visual_effects_test_update,
        ssx3_ee::s12::f_0038f7f8__generated,
        a_vfx_visual_effects_test_update
    );

    #[test]
    fn vfx_visual_effects_test_update_boundary() {
        fakes::boundary_mapped(
            old_vfx_visual_effects_test_update,
            new_vfx_visual_effects_test_update,
            32,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY_VFX);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SprStream_EndCurrentBlock. -----------------------------------------------------------
    // Branches: none. Index values include 0, positive, negative and high-bit values whose
    // low 32-bit shift points back into the stream table; size entries include zero, high-bit
    // and random words; whole 64-bit `self`/`flags` lanes and whole `v0` from EndBlock compared.

    pair!(
        old_sprstream_end_current_block,
        new_sprstream_end_current_block,
        ssx3_ee::s12::f_0038f560__generated,
        a_sprstream_end_current_block
    );

    #[test]
    fn sprstream_end_current_block_boundary() {
        install_spr_fakes();
        fakes::boundary(
            old_sprstream_end_current_block,
            new_sprstream_end_current_block,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SPR);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, SPR_STREAM - 0x40, 0x200 / 4);
                let index = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    4 => -1i32,
                    5 => -4i32,
                    6 => 0x3fff_ffffu32 as i32,
                    _ => 0x4000_0001u32 as i32,
                };
                put32(c, SPR_STREAM + STREAM_BLOCK, index as u32);
                let block = SPR_STREAM.wrapping_add((index as u32).wrapping_shl(2));
                let size = match (seed / 8) % 6 {
                    0 => 0u32,
                    1 => 1u32,
                    2 => 0x0fff_ffffu32,
                    3 => 0x8000_0000u32,
                    4 => 0x1234_5678u32,
                    _ => r.next_u32(),
                };
                put32(c, block.wrapping_add(STREAM_BLOCK_SIZES), size);
                put64(c, SPR_CFG, high_bits(&mut r, seed) | (0x1234_5678u64));
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SPR_STREAM as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- PS2GraphicsMan_RenderColorFilter. ----------------------------------------------------
    // Branches: filter enable zero (early return) / non-zero; reset flag zero/non-zero; first
    // mismatch at each of the six comparisons and all six matching (early Done); the reset,
    // begin-block, emit-packet, end-block and path3 calls, with the emit fake writing the stack
    // cell back (sign-extended low word) and the end fake returning a whole 64-bit value stored
    // into `*handle`; handle pointer aliasing `self+0x18f4` on some seeds checks write-before-read;
    // whole 64-bit gs/idx/pkt/handle lanes forwarded to the reset call and pkt/gs to the later
    // calls. Not reached: unwinds through the fakes (boundary fakes return).

    pair_void!(
        old_render_color_filter,
        new_render_color_filter,
        ssx3_ee::s12::f_003904a0__generated,
        a_ps2_graphics_man_render_color_filter
    );

    #[test]
    fn ps2_graphics_man_render_color_filter_boundary() {
        install_filter_fakes();
        fakes::boundary(
            old_render_color_filter,
            new_render_color_filter,
            288,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FILTER);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, FILTER_GS, 0x7000 / 4);
                fill(c, &mut r, FILTER_HANDLE - 0x20, 0x60 / 4);
                fill(c, &mut r, FILTER_CFG, 0x40 / 4);
                let gp = GAME_GP;
                let enable = seed % 9 != 0;
                put32(c, gp.wrapping_add(GP_COLOR_FILTER_ENABLE), enable as u32);
                put32(
                    c,
                    gp.wrapping_add(GP_COLOR_FILTER_RESET),
                    ((seed / 2) % 2) as u32,
                );
                put32(c, gp.wrapping_add(GP_STREAM), r.next_u32());
                let i = (seed / 3) % 3;
                let fail = ((seed / 9) % 7) as u32;
                let entry = FILTER_GS
                    .wrapping_add(GM_COLOR_FILTERS)
                    .wrapping_add(i.wrapping_mul(COLOR_FILTER_STRIDE));
                for j in 0..6u32 {
                    let good = if j < 3 {
                        1.0f32.to_bits()
                    } else {
                        0.0f32.to_bits()
                    };
                    let bad = if j < 3 {
                        2.0f32.to_bits()
                    } else {
                        0.5f32.to_bits()
                    };
                    let v = if j < fail {
                        good
                    } else if j == fail && fail < 6 {
                        bad
                    } else {
                        r.next_u32()
                    };
                    put32(c, entry + 4 * j, v);
                }
                let alias = seed % 11 == 0;
                let handle_ptr = if alias {
                    FILTER_GS.wrapping_add(GM_TEX_MAN)
                } else {
                    FILTER_HANDLE
                };
                put32(c, handle_ptr, r.next_u32());
                put64(c, FILTER_CFG + CFG_BEGIN_RET, full64(&mut r));
                put32(c, FILTER_CFG + CFG_EMIT_CELL, r.next_u32());
                put64(c, FILTER_CFG + CFG_END_RET, full64(&mut r));
                let pkt = high_bits(&mut r, seed / 3) | (F + 0x1_8000) as u64;
                c.g[A0][0] = high_bits(&mut r, seed) | FILTER_GS as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | i as u64;
                c.g[A2][0] = pkt;
                c.g[A3][0] = high_bits(&mut r, seed / 5) | handle_ptr as u64;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }
}
