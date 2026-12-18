//! `particle_31` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-31`): `Renderer_SetDisplayRegs`.
//!
//! The graphics manager stays in guest RAM at its original layout (named offsets below), and the
//! GS state packet at `0x004f_fcc0` is written through its uncached alias `0x304f_fcc0` exactly as
//! the old body wrote it. Calls into the already-installed native owners `Dma_SendGifNormal`
//! (`particle_10`) and `__fixunssfdi` (`particle_10`) are direct Rust calls.
//!
//! Floats: the screen offset scaling of DISPLAY1 uses [`FpuF32`] in the old instruction order
//! (`mul_s`/`add_s`/`sub_s`); the unsigned int to float conversions of the filter RGB channels use
//! the old sign-check branch (`cvt.s.w` plus `add.s` for the high-bit case); the clamp uses the
//! old `cvt.w.s` truncation result. `__fixunssfdi` runs through the native owner.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, register
//! scratch leftovers, the `sysnc` sync instruction (`Sync_382AF0`), and event back-edge delivery
//! timing beyond the old loop heads (native code charges no cycles). Kernel services: none.
//! Hardware waits (VIF1/GIF/FROM_SPR channel busy, VIF1 status, GS CSR mode, VSync) are bounded
//! scanline waits that deliver due events at the old loop heads and halt after about a second.

use crate::abi::{arg, arg64};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::particle_10::{dma_send_gif_normal, fixunssfdi};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::RA, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Hardware and packet locations. ------------------------------------------------------------

const GS_PMODE: u32 = 0x1200_0000;
const GS_SMODE2: u32 = 0x1200_0020;
const GS_DISPFB1: u32 = 0x1200_0070;
const GS_DISPLAY1: u32 = 0x1200_0080;
const GS_BGCOLOR: u32 = 0x1200_00e0;
const GS_CSR: u32 = 0x1200_1000;

const VIF1_CHCR: u32 = 0x1000_9000;
const GIF_CHCR: u32 = 0x1000_a000;
const SPR_FROM_CHCR: u32 = 0x1000_d000;
const VIF1_STAT: u32 = 0x1000_3c00;

const DMA_CHCR_STR: u32 = 0x100;
const VIF1_STAT_MASK: u32 = 0x1f00_0003;
const GS_CSR_MODE_MASK: u64 = 0xc000;
const GS_CSR_MODE_VALUE: u64 = 0x4000;
const GS_CSR_VSINT: u64 = 8;

const PACKET_BASE: u32 = 0x004f_fcc0;
const PACKET_UNCACHED: u32 = 0x304f_fcc0;
const PMODE_DEFAULT: u64 = 0xff20;
const DMA_FLAGS: u32 = 6;

// --- Loop heads (event delivery points in the old body). ---------------------------------------

const HEAD_VIF1_IDLE: u32 = 0x0038_2b90;
const HEAD_GIF_IDLE: u32 = 0x0038_2bb8;
const HEAD_SPR_IDLE: u32 = 0x0038_2be0;
const HEAD_VIF1_STAT: u32 = 0x0038_2c08;
const HEAD_CSR_MODE: u32 = 0x0038_2c30;
const HEAD_VSYNC: u32 = 0x0038_2c78;
const HEAD_BLUR_LOOP: u32 = 0x0038_3298;
const HEAD_CLEAR_LOOP: u32 = 0x0038_3620;

const HSYNC_CYCLES: u64 = 294_912_000 * 1001 / 60_000 / 263;
const MAX_WAIT_ROUNDS: u32 = 0x4000;

// --- `PS2GraphicsMan` / `sGsFlip_382AF0` fields. ------------------------------------------------

const GM_SCREEN_OFFSET_X: u32 = 0x00;
const GM_SCREEN_OFFSET_Y: u32 = 0x04;
const GM_FORCE_DISPLAY_FLIP: u32 = 0x0f44;
const GM_SCISSOR_X: u32 = 0x5900;
const GM_SCISSOR_Y: u32 = 0x5902;
const GM_SCISSOR_W: u32 = 0x5904;
const GM_SCISSOR_H: u32 = 0x5906;
const GM_DITHER: u32 = 0x59d0;
const GM_DIMX: u32 = 0x59e0;
const GM_BLIT_TO_DISPLAY: u32 = 0x59e8;
const GM_BRIGHTNESS_R: u32 = 0x59ec;
const GM_BRIGHTNESS_G: u32 = 0x59f0;
const GM_BRIGHTNESS_B: u32 = 0x59f4;
const GM_BRIGHTNESS_A: u32 = 0x59f8;
const GM_BRIGHTNESS: u32 = 0x59fc;
const GM_FB_WIDTH: u32 = 0x5a30;
const GM_FB_HEIGHT: u32 = 0x5a34;
const GM_DISPLAY_PSM: u32 = 0x5a38;
const GM_DRAW_PSM: u32 = 0x5a3c;
const GM_Z_PSM: u32 = 0x5a40;
const GM_INTERLACE: u32 = 0x5a44;
const GM_FFMD: u32 = 0x5a46;
const GM_PROGRESSIVE: u32 = 0x5a4c;
const GM_FBW: u32 = 0x5a50;
const GM_DISP_W: u32 = 0x5a54;
const GM_DISP_H: u32 = 0x5a58;
const GM_DISP_FBW: u32 = 0x5a5c;
const GM_MAGV: u32 = 0x5a60;
const GM_MAGH: u32 = 0x5a64;
const GM_FLIP_COUNT: u32 = 0x5a74;
const GM_FBP0: u32 = 0x5a78;
const GM_FBP1: u32 = 0x5a7c;
const GM_ZBP: u32 = 0x5a80;
const GM_DRAW_FBP: u32 = 0x5a84;
const GM_DISP_FBP: u32 = 0x5a88;
const GM_CLEAR_COLOR: u32 = 0x6ae0;

// --- Helpers. ----------------------------------------------------------------------------------

/// One bounded wait round: advance to the next event (at most a scanline) and deliver due events
/// at `head`; halt after about a second of rounds.
fn wait_round(c: &mut Cpu, rounds: &mut u32, head: u32, what: &str) -> bool {
    *rounds += 1;
    if *rounds > MAX_WAIT_ROUNDS {
        c.fatal(head, what);
        return false;
    }
    let step = c.next_event.saturating_sub(c.cycles).clamp(1, HSYNC_CYCLES);
    c.cycles += step;
    if c.cycles >= c.next_event {
        deliver_event_here(c, head);
    }
    true
}

/// Wait while `probe` is true, letting the machine advance and events run.
fn wait_hw(c: &mut Cpu, head: u32, what: &str, mut probe: impl FnMut(&mut Cpu) -> bool) -> R<()> {
    let mut rounds = 0u32;
    while probe(c) {
        if !wait_round(c, &mut rounds, head, what) {
            return Err(Unwound);
        }
    }
    Ok(())
}

/// Signed 32-bit division with the EE's divide-by-zero and `MIN / -1` results.
fn sdiv(n: i32, d: i32) -> i32 {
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

/// Unsigned 32-bit division with the EE's divide-by-zero quotient.
fn udiv(n: u32, d: u32) -> u32 {
    if d == 0 {
        u32::MAX
    } else {
        n / d
    }
}

/// The old generated unsigned-`int` to float conversion (`cvt.s.w`, doubling the rounded-up half
/// when the top bit is set).
fn uint_to_float(v: u32) -> FpuF32 {
    if (v as i32) < 0 {
        let half = (v >> 1) | (v & 1);
        let f = FpuF32::from_i32(half as i32);
        f + f
    } else {
        FpuF32::from_i32(v as i32)
    }
}

/// `Clamp_382AF0((int)f, 0, 255)` on the old `cvt.w.s` truncation result.
fn clamp_channel(f: FpuF32) -> u64 {
    let v = f.to_i32();
    if v < 0 {
        0
    } else if v > 255 {
        255
    } else {
        v as u64
    }
}

/// The old `((width - 1) << 16) | ((height - 1) << 48)` word shared by the filter packet's
/// DISPFB1/DISPLAY1 pair, with the old sign-extended intermediate shifts.
fn disp_size_word(c: &mut Cpu, this: u32) -> u64 {
    let w = sx((c.lw(this.wrapping_add(GM_DISP_W)) as u32).wrapping_sub(1));
    let h = sx((c.lw(this.wrapping_add(GM_DISP_H)) as u32).wrapping_sub(1));
    ((w << 32) >> 16) | (h << 48)
}

/// The old `(0x800 - disp >> 1) << 4` viewport word pair for width/height.
fn half_viewport(c: &mut Cpu, this: u32) -> u64 {
    let w = c.lw(this.wrapping_add(GM_DISP_W)) as u32;
    let h = c.lw(this.wrapping_add(GM_DISP_H)) as u32;
    let hw = 0x800u32.wrapping_sub(w >> 1);
    let hh = 0x800u32.wrapping_sub(h >> 1);
    (hw.wrapping_shl(4) as u64) | ((hh.wrapping_shl(4) as u64) << 32)
}

/// The old `zbp | (zpsm - 0x30) << 24` display/Z-buffer word.
fn zbuf_word(c: &mut Cpu, this: u32, extra_bit: bool) -> u64 {
    let zpsm = c.lw(this.wrapping_add(GM_Z_PSM)) as u32;
    let zbp = c.lwu(this.wrapping_add(GM_ZBP));
    let word = zbp | ((zpsm.wrapping_sub(0x30) as u64) << 24);
    if extra_bit {
        word | (0x8000u64 << 17)
    } else {
        word
    }
}

/// The old main-packet FRAME word from the graphics manager's draw state.
fn frame_word(c: &mut Cpu, this: u32, high_ff: bool) -> u64 {
    let draw_fbp = c.lwu(this.wrapping_add(GM_DRAW_FBP));
    let fbw = c.lwu(this.wrapping_add(GM_FBW));
    let draw_psm = c.lwu(this.wrapping_add(GM_DRAW_PSM));
    let mut word = draw_fbp | (fbw << 16) | (draw_psm << 24);
    if high_ff {
        word |= 0xff00u64 << 48;
    }
    word
}

/// The old `(0x800 - fbWidth >> 1) << 4` pair used by the main packet's XYOFFSET words.
fn viewport_word(c: &mut Cpu, this: u32) -> u64 {
    let w = c.lw(this.wrapping_add(GM_FB_WIDTH)) as u32;
    let h = c.lw(this.wrapping_add(GM_FB_HEIGHT)) as u32;
    let vw = 0x800u32.wrapping_sub(w >> 1);
    let vh = 0x800u32.wrapping_sub(h >> 1);
    (vw.wrapping_shl(4) as u64) | ((vh.wrapping_shl(4) as u64) << 32)
}

/// The old scissor word from the four halfwords at `gm+0x5900`, re-read at each call.
fn scissor_word(c: &mut Cpu, this: u32) -> u64 {
    let x = c.lhu(this.wrapping_add(GM_SCISSOR_X)) as u32;
    let y = c.lhu(this.wrapping_add(GM_SCISSOR_Y)) as u32;
    let w = c.lhu(this.wrapping_add(GM_SCISSOR_W)) as u32;
    let h = c.lhu(this.wrapping_add(GM_SCISSOR_H)) as u32;
    let x_end = sx(x.wrapping_sub(1).wrapping_add(w));
    let y_end = sx(y.wrapping_sub(1).wrapping_add(h));
    (x as u64) | (x_end << 16) | ((y as u64) << 32) | (y_end << 48)
}

/// Advance `p` and pack one 64-bit word as the old packet loops did.
fn wr(c: &mut Cpu, p: u32, off: u32, v: u64) {
    c.sd(p.wrapping_add(off), v);
}

// --- The filter/blur copy packet. --------------------------------------------------------------

/// Build the optional filter copy pass at `p` (the old `if (self->blur)` arm) and return the
/// packet cursor after it.
fn build_blur_packet(c: &mut Cpu, this: u32, mut p: u32) -> u32 {
    wr(c, p, 0x00, 0x1000_0000_0000_000b);
    wr(c, p, 0x08, 0x0e);
    let disp_fbp = c.lwu(this.wrapping_add(GM_DISP_FBP));
    let disp_fbw = c.lwu(this.wrapping_add(GM_DISP_FBW));
    let display_psm = c.lwu(this.wrapping_add(GM_DISPLAY_PSM));
    wr(
        c,
        p,
        0x10,
        disp_fbp | (disp_fbw << 16) | (display_psm << 24) | (0xff00u64 << 48),
    );
    wr(c, p, 0x18, 0x4c);
    wr(c, p, 0x20, 0x61);
    wr(c, p, 0x28, 0x14);
    let draw_fbp = c.lw(this.wrapping_add(GM_DRAW_FBP)) as u32;
    let fbw = c.lwu(this.wrapping_add(GM_FBW));
    let draw_psm = c.lwu(this.wrapping_add(GM_DRAW_PSM));
    wr(
        c,
        p,
        0x30,
        ((draw_fbp << 5) as u64) | (fbw << 14) | (draw_psm << 20) | (0x9a00u64 << 18),
    );
    wr(c, p, 0x38, 6);
    wr(c, p, 0x40, (0x80u64 << 32) | 0x64);
    wr(c, p, 0x48, 0x42);
    wr(c, p, 0x50, 5);
    wr(c, p, 0x58, 8);
    let w = disp_size_word(c, this);
    wr(c, p, 0x60, w);
    wr(c, p, 0x68, 0x40);
    let w = disp_size_word(c, this);
    wr(c, p, 0x70, w);
    wr(c, p, 0x78, 0x41);
    let w = half_viewport(c, this);
    wr(c, p, 0x80, w);
    wr(c, p, 0x88, 0x18);
    let w = zbuf_word(c, this, true);
    wr(c, p, 0x90, w);
    wr(c, p, 0x98, 0x4e);
    wr(c, p, 0xa0, 0x30000);
    wr(c, p, 0xa8, 0x47);
    wr(c, p, 0xb0, 0);
    wr(c, p, 0xb8, 0x3f);
    wr(c, p, 0xc0, 0x2400_0000_0000_0001);
    wr(c, p, 0xc8, 0x10);
    let abe = if (c.lw(this.wrapping_add(GM_BRIGHTNESS_A)) as u32) != 0x80 {
        1u64
    } else {
        0
    };
    wr(c, p, 0xd0, 0x11e | (abe << 6));

    let brightness = FpuF32(c.bus.read32(this.wrapping_add(GM_BRIGHTNESS)));
    let r =
        clamp_channel(uint_to_float(c.lw(this.wrapping_add(GM_BRIGHTNESS_R)) as u32) * brightness);
    let g =
        clamp_channel(uint_to_float(c.lw(this.wrapping_add(GM_BRIGHTNESS_G)) as u32) * brightness);
    let b =
        clamp_channel(uint_to_float(c.lw(this.wrapping_add(GM_BRIGHTNESS_B)) as u32) * brightness);
    let blur_a = c.lwu(this.wrapping_add(GM_BRIGHTNESS_A));
    wr(
        c,
        p,
        0xd8,
        r | (g << 8) | (b << 16) | (blur_a << 24) | (0x3f80_0000u64 << 32),
    );

    let disp_w = c.lw(this.wrapping_add(GM_DISP_W)) as u32;
    let disp_h = c.lw(this.wrapping_add(GM_DISP_H)) as u32;
    let n = disp_w / 32;
    let left = sx((0u32.wrapping_sub(disp_w >> 1))
        .wrapping_shl(4)
        .wrapping_add(0x8000));
    let width = c.lw(this.wrapping_add(GM_FB_WIDTH)) as u32;
    let step = sx(udiv(width, n).wrapping_shl(4));
    let top = sx(0x8000u32.wrapping_sub((disp_h >> 1).wrapping_shl(4)));
    let progressive = c.lw(this.wrapping_add(GM_PROGRESSIVE)) != 0;
    let (u, x, y): (u64, u64, u64) = if progressive {
        (8, 0, 0)
    } else {
        (0, 0xffff_ffff_ffff_fff8, 0xffff_ffff_ffff_fff8)
    };
    wr(c, p, 0xe0, sx(n.wrapping_add(1)) | (0x8800u64 << 47));
    wr(c, p, 0xe8, 0x5353);
    p = p.wrapping_add(0xf0);

    let height = c.lw(this.wrapping_add(GM_FB_HEIGHT)) as u32;
    let y0 = sx((y as u32).wrapping_add(top as u32));
    let x0 = sx((x as u32).wrapping_add(left as u32));
    let height_m1 = height.wrapping_sub(1);
    let disp_h_m1 = disp_h.wrapping_sub(1);
    let vb = sx(height_m1.wrapping_shl(4).wrapping_add(8));
    let y1 = sx((y0 as u32).wrapping_add(disp_h_m1.wrapping_shl(4)));
    let v1 = sx((u as u32).wrapping_add(step as u32));
    let positive = (sx(n) as i64) > 0;
    if positive {
        let t6 = y0 << 16;
        let t5 = vb << 16;
        let t4 = y1 << 16;
        let t7 = 0x80000u64;
        let mut t1 = x0;
        let mut t0 = u;
        let mut t2 = v1;
        let mut remaining = sx(n);
        loop {
            let next_x = sx((t1 as u32).wrapping_add(0x200));
            let word0 = t0 | t7;
            let word1 = t1 | t6;
            let word2 = t2 | t5;
            let word3 = next_x | t4;
            c.sd(p, word0);
            c.sd(p.wrapping_add(0x08), word1);
            c.sd(p.wrapping_add(0x10), word2);
            c.sd(p.wrapping_add(0x18), word3);
            t1 = next_x;
            t0 = sx((t0 as u32).wrapping_add(step as u32));
            t2 = sx((t2 as u32).wrapping_add(step as u32));
            remaining = sx((remaining as u32).wrapping_sub(1));
            p = p.wrapping_add(0x20);
            if remaining != 0u64 {
                if event_due(c) {
                    deliver_event_here(c, HEAD_BLUR_LOOP);
                }
                continue;
            }
            break;
        }
    }

    let height = c.lw(this.wrapping_add(GM_FB_HEIGHT)) as u32;
    let disp_w = c.lw(this.wrapping_add(GM_DISP_W)) as u32;
    let disp_h = c.lw(this.wrapping_add(GM_DISP_H)) as u32;
    let h16m8 = height.wrapping_shl(4).wrapping_sub(8);
    wr(c, p, 0x00, u | ((h16m8 as u64) << 16));
    let left_u = (0u32.wrapping_sub(disp_w >> 1))
        .wrapping_shl(4)
        .wrapping_add(0x8000);
    let ytop_u = (disp_h >> 1).wrapping_shl(4).wrapping_add(0x7fe8);
    wr(
        c,
        p,
        0x08,
        (left_u as u64) | ((ytop_u as u64) << 16) | (0x8000u64 << 32),
    );
    let width = c.lw(this.wrapping_add(GM_FB_WIDTH)) as u32;
    wr(
        c,
        p,
        0x10,
        (width.wrapping_shl(4) as u64) | ((h16m8 as u64) << 16),
    );
    let right_u = (disp_w >> 1).wrapping_shl(4).wrapping_add(0x8000);
    let ybottom_u = (disp_h >> 1).wrapping_shl(4).wrapping_add(0x7ff8);
    wr(
        c,
        p,
        0x18,
        (right_u as u64) | ((ybottom_u as u64) << 16) | (0x8000u64 << 32),
    );
    p.wrapping_add(0x20)
}

// --- The draw context, brightness strips, clear and scissor packet. ----------------------------

/// Build the main draw packet, the clear strips, the final DIMX/SCISSOR tags and send it with
/// `Dma_SendGifNormal`, returning the old packet quadword count.
fn build_main_packet(c: &mut Cpu, this: u32, mut p: u32) -> R<u32> {
    wr(c, p, 0x00, 0x1000_0000_0000_8010);
    wr(c, p, 0x08, 0x0e);
    let w = frame_word(c, this, false);
    wr(c, p, 0x10, w);
    wr(c, p, 0x18, 0x4c);
    let w = frame_word(c, this, true);
    wr(c, p, 0x20, w);
    wr(c, p, 0x28, 0x4d);
    let w = zbuf_word(c, this, false);
    wr(c, p, 0x30, w);
    wr(c, p, 0x38, 0x4e);
    let w = zbuf_word(c, this, false);
    wr(c, p, 0x40, w);
    wr(c, p, 0x48, 0x4f);
    let w = viewport_word(c, this);
    wr(c, p, 0x50, w);
    wr(c, p, 0x58, 0x18);
    let w = viewport_word(c, this);
    wr(c, p, 0x60, w);
    wr(c, p, 0x68, 0x19);
    wr(c, p, 0x70, 0);
    wr(c, p, 0x78, 0x4a);
    wr(c, p, 0x80, 0);
    wr(c, p, 0x88, 0x4b);
    wr(c, p, 0x90, (0x80u64 << 32) | 0x80);
    wr(c, p, 0x98, 0x3b);
    wr(c, p, 0xa0, 1);
    wr(c, p, 0xa8, 0x1a);
    wr(c, p, 0xb0, 1);
    wr(c, p, 0xb8, 0x46);
    let w = c.lwu(this.wrapping_add(GM_DITHER));
    wr(c, p, 0xc0, w);
    wr(c, p, 0xc8, 0x45);
    let w = c.ld(this.wrapping_add(GM_DIMX));
    wr(c, p, 0xd0, w);
    wr(c, p, 0xd8, 0x44);
    wr(c, p, 0xe0, 0);
    wr(c, p, 0xe8, 0x49);
    wr(c, p, 0xf0, 0);
    wr(c, p, 0xf8, 0x22);
    wr(c, p, 0x100, 0);
    wr(c, p, 0x108, 0x3f);
    p = p.wrapping_add(0x110);

    let width = c.lw(this.wrapping_add(GM_FB_WIDTH)) as u32;
    let height = c.lw(this.wrapping_add(GM_FB_HEIGHT)) as u32;
    let strips = width >> 5;
    let tag = (((strips.wrapping_shl(1).wrapping_add(4)) | 0x8000) as u64) | (0x8000u64 << 45);
    wr(c, p, 0x00, tag);
    wr(c, p, 0x08, 0x0e);
    wr(c, p, 0x10, 0x30000);
    wr(c, p, 0x18, 0x47);
    wr(c, p, 0x20, 6);
    wr(c, p, 0x28, 0);
    let clear = c.lw(this.wrapping_add(GM_CLEAR_COLOR)) as u32;
    let clear_word = ((clear | 0x8000_0000) as u64) | (0xfe00u64 << 46);
    wr(c, p, 0x30, clear_word);
    wr(c, p, 0x38, 1);
    let top = 0x800u32.wrapping_sub(height >> 1);
    let y0 = sx(top.wrapping_shl(4));
    let y1 = sx(height.wrapping_add(top).wrapping_shl(4));
    let left = 0x800u32.wrapping_sub(width >> 1);
    let x = sx(left.wrapping_shl(4));
    p = p.wrapping_add(0x40);
    if strips != 0 {
        let t1 = y0 << 16;
        let a1 = y1 << 16;
        let mut a2 = x;
        let mut remaining = sx(strips);
        loop {
            let next_x = sx((a2 as u32).wrapping_add(0x200));
            c.sd(p, a2 | t1);
            c.sd(p.wrapping_add(0x10), next_x | a1);
            a2 = next_x;
            c.sd(p.wrapping_add(0x08), 5);
            remaining = sx((remaining as u32).wrapping_sub(1));
            c.sd(p.wrapping_add(0x18), 5);
            p = p.wrapping_add(0x20);
            if remaining != 0u64 {
                if event_due(c) {
                    deliver_event_here(c, HEAD_CLEAR_LOOP);
                }
                continue;
            }
            break;
        }
    }

    wr(c, p, 0x00, 0x500ad);
    wr(c, p, 0x08, 0x47);
    p = p.wrapping_add(0x10);
    wr(c, p, 0x00, 0x1000_0000_0000_8002);
    wr(c, p, 0x08, 0x0e);
    let w = scissor_word(c, this);
    wr(c, p, 0x10, w);
    wr(c, p, 0x18, 0x40);
    let w = scissor_word(c, this);
    wr(c, p, 0x20, w);
    wr(c, p, 0x28, 0x41);
    p = p.wrapping_add(0x30);

    let end = p & 0x0fff_ffff;
    Ok(end.wrapping_sub(PACKET_BASE) >> 4)
}

// --- Renderer_SetDisplayRegs (0x00382af0). -----------------------------------------------------

/// `void Renderer_SetDisplayRegs(cPS2GraphicsMan* self, int enable, int waitVsync)`
/// (0x00382af0): advance the flip counter, pick the draw/display buffers, wait for the DMA/GIF/GS
/// FIFOs and (optionally) VSync, program PMODE/SMODE2/DISPFB1/DISPLAY1/BGCOLOR, build the filter
/// copy pass and draw context/strip/clear/scissor packet at `0x004f_fcc0`, and send it with
/// `Dma_SendGifNormal`.
pub fn renderer_set_display_regs(c: &mut Cpu, this: u32, enable: u32, wait_vsync: bool) -> R<()> {
    let old_frame = c.lw(this.wrapping_add(GM_FLIP_COUNT)) as u32;
    let frame = old_frame.wrapping_add(1);
    c.sw(this.wrapping_add(GM_FLIP_COUNT), sx(frame));
    let skip_swap = c.lw(this.wrapping_add(GM_FORCE_DISPLAY_FLIP)) != 0;
    if skip_swap {
        c.sw(this.wrapping_add(GM_FORCE_DISPLAY_FLIP), 0);
    } else {
        let blur = c.lw(this.wrapping_add(GM_BLIT_TO_DISPLAY)) != 0;
        let buf0 = c.lw(this.wrapping_add(GM_FBP0)) as u32;
        let buf1 = c.lw(this.wrapping_add(GM_FBP1)) as u32;
        let (draw, disp) = if !blur && (frame & 1) == 0 {
            (buf1, buf0)
        } else {
            (buf0, buf1)
        };
        c.sw(this.wrapping_add(GM_DRAW_FBP), draw as u64);
        c.sw(this.wrapping_add(GM_DISP_FBP), disp as u64);
    }

    if (c.lw(VIF1_CHCR) as u32) & DMA_CHCR_STR != 0 {
        wait_hw(
            c,
            HEAD_VIF1_IDLE,
            "Renderer_SetDisplayRegs: VIF1 stays busy",
            |c| (c.lw(VIF1_CHCR) as u32) & DMA_CHCR_STR != 0,
        )?;
    }
    wait_hw(
        c,
        HEAD_GIF_IDLE,
        "Renderer_SetDisplayRegs: GIF stays busy",
        |c| (c.lw(GIF_CHCR) as u32) & DMA_CHCR_STR != 0,
    )?;
    wait_hw(
        c,
        HEAD_SPR_IDLE,
        "Renderer_SetDisplayRegs: SPR DMA stays busy",
        |c| (c.lw(SPR_FROM_CHCR) as u32) & DMA_CHCR_STR != 0,
    )?;
    wait_hw(
        c,
        HEAD_VIF1_STAT,
        "Renderer_SetDisplayRegs: VIF1 status stays busy",
        |c| (c.lw(VIF1_STAT) as u32) & VIF1_STAT_MASK != 0,
    )?;
    wait_hw(
        c,
        HEAD_CSR_MODE,
        "Renderer_SetDisplayRegs: GS CSR mode stays stuck",
        |c| (c.ld(GS_CSR) & GS_CSR_MODE_MASK) != GS_CSR_MODE_VALUE,
    )?;
    if wait_vsync {
        c.sd(GS_CSR, GS_CSR_VSINT);
        if (c.ld(GS_CSR) & GS_CSR_VSINT) == 0 {
            wait_hw(
                c,
                HEAD_VSYNC,
                "Renderer_SetDisplayRegs: VSync never arrives",
                |c| (c.ld(GS_CSR) & GS_CSR_VSINT) == 0,
            )?;
        }
        let _ = c.ld(GS_CSR);
    }

    c.sd(GS_PMODE, (enable as u64) | PMODE_DEFAULT);
    let interlace = c.lh(this.wrapping_add(GM_INTERLACE));
    let ffmd = c.lh(this.wrapping_add(GM_FFMD));
    c.sd(GS_SMODE2, interlace | (ffmd << 1));
    let disp_fbp = c.lwu(this.wrapping_add(GM_DISP_FBP));
    let disp_fbw = c.lwu(this.wrapping_add(GM_DISP_FBW));
    let display_psm = c.lwu(this.wrapping_add(GM_DISPLAY_PSM));
    c.sd(GS_DISPFB1, disp_fbp | (disp_fbw << 9) | (display_psm << 15));

    if c.lw(this.wrapping_add(GM_PROGRESSIVE)) != 0 {
        let disp_w = c.lw(this.wrapping_add(GM_DISP_W)) as u32;
        let disp_h = c.lw(this.wrapping_add(GM_DISP_H)) as u32;
        let off_x = FpuF32(c.bus.read32(this.wrapping_add(GM_SCREEN_OFFSET_X)));
        let off_y = FpuF32(c.bus.read32(this.wrapping_add(GM_SCREEN_OFFSET_Y)));
        let q = sdiv(1550, disp_w as i32) as u32;
        let two_y = off_y + off_y;
        let f_x = (off_x * FpuF32(0x4100_0000)) + FpuF32(0xc22c_0000);
        let f_y = FpuF32(0x4140_0000) - two_y;
        let dx = f_x.to_i32() as u32;
        let dy = f_y.to_i32() as u32;
        let mut word = sx(dx.wrapping_add(0x158)) | (sx(dy.wrapping_add(0x23)) << 12);
        word |= sx(q.wrapping_sub(1)) << 23;
        let prod = (disp_w as i32).wrapping_mul(q as i32) as u32;
        word |= sx(prod.wrapping_sub(1)) << 32;
        word |= sx(disp_h.wrapping_sub(1)) << 44;
        c.sd(GS_DISPLAY1, word);
    } else {
        let mul = if interlace != 0 && (ffmd ^ 1) == 0 {
            2u32
        } else {
            1u32
        };
        let off_x = FpuF32(c.bus.read32(this.wrapping_add(GM_SCREEN_OFFSET_X)));
        let off_y = FpuF32(c.bus.read32(this.wrapping_add(GM_SCREEN_OFFSET_Y)));
        let x_f = ((off_x * FpuF32(0x4100_0000)) + FpuF32(0x40a0_0000)) + FpuF32(0x441f_0000);
        let fx = fixunssfdi(c, x_f)?;
        let y_f = FpuF32(0x4248_0000) - (off_y + off_y);
        let fy = fixunssfdi(c, y_f)?;
        let mut word = fx | (fy << 12);
        let magh = c.lwu(this.wrapping_add(GM_MAGH));
        let magv = c.lwu(this.wrapping_add(GM_MAGV));
        word |= magh << 23;
        word |= magv << 27;
        let height = c.lw(this.wrapping_add(GM_FB_HEIGHT)) as u32;
        let hm1 = height.wrapping_sub(1);
        let prod = (hm1 as i32).wrapping_mul(mul as i32) as u32;
        word |= sx(prod) << 44;
        word |= 0xa000u64 << 28;
        c.sd(GS_DISPLAY1, word);
    }

    c.sd(GS_BGCOLOR, 0);
    let mut p = PACKET_UNCACHED;
    if c.lw(this.wrapping_add(GM_BLIT_TO_DISPLAY)) != 0 {
        p = build_blur_packet(c, this, p);
    }
    let qwc = build_main_packet(c, this, p)?;
    dma_send_gif_normal(c, PACKET_BASE as u64, qwc, DMA_FLAGS)?;
    Ok(())
}

// --- Adapter and table. ------------------------------------------------------------------------

fn a_renderer_set_display_regs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = renderer_set_display_regs(c, arg(c, 0), arg(c, 1), arg64(c, 2) != 0);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0038_2af0,
    a_renderer_set_display_regs,
    "Renderer_SetDisplayRegs",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_31`).
    const GATE: u32 = DATA + 0x3a80;
    const MAGIC: u32 = 0x5e25_0039;

    /// This module's private fixture range: `DATA + 0x150_0000 .. DATA + 0x154_0000`.
    const F: u32 = DATA + 0x150_0000;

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

    /// Event hook: the busy hardware seeded by the fixture clears at each wait's old loop head,
    /// and a VBlank raises CSR.VSINT at the VSync wait head.
    fn display_event(c: &mut Cpu) -> bool {
        if c.bus.read32(GATE) != MAGIC {
            return false;
        }
        let pc = c.pc & !1;
        let m = ssx3_ps2::platform::machine_of(&mut c.bus.plat);
        match pc {
            HEAD_VIF1_IDLE => m.hw.ch[1].chcr &= !DMA_CHCR_STR,
            HEAD_GIF_IDLE => m.hw.ch[2].chcr &= !DMA_CHCR_STR,
            HEAD_SPR_IDLE => m.hw.ch[8].chcr &= !DMA_CHCR_STR,
            HEAD_VSYNC => m.hw.gs.vblank(0),
            _ => {}
        }
        false
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0038_2af0, 0);
        c.hooks.event = display_event;
        c.next_event = 0;
        c.pc = 0x0038_2af0;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);

        let obj = F + 0x1000;
        fill(c, &mut r, obj, 0x5b00 / 4);
        c.bus.write32(obj + GM_CLEAR_COLOR, r.next_u32());
        c.bus
            .write32(obj + GM_FORCE_DISPLAY_FLIP, ((seed >> 4) & 1) as u32);
        c.bus.write32(obj + GM_FLIP_COUNT, ((seed >> 6) & 1) as u32);
        c.bus
            .write32(obj + GM_BLIT_TO_DISPLAY, ((seed >> 1) & 1) as u32);
        c.bus
            .write32(obj + GM_PROGRESSIVE, ((seed >> 2) & 1) as u32);
        c.bus.write16(obj + GM_INTERLACE, ((seed >> 4) & 1) as u16);
        c.bus.write16(obj + GM_FFMD, ((seed >> 5) & 1) as u16);
        let width = [640u32, 512, 320, 448, 16][(seed / 7 % 5) as usize];
        let height = [448u32, 224, 240][(seed / 5 % 3) as usize];
        let disp_w = [640u32, 512, 320, 448, 16][(seed / 3 % 5) as usize];
        let disp_h = [448u32, 224, 240][(seed / 11 % 3) as usize];
        c.bus.write32(obj + GM_FB_WIDTH, width);
        c.bus.write32(obj + GM_FB_HEIGHT, height);
        c.bus.write32(obj + GM_DISP_W, disp_w);
        c.bus.write32(obj + GM_DISP_H, disp_h);
        let (off_x, off_y) = if seed % 11 == 0 {
            (r.edge_f32(), r.edge_f32())
        } else {
            (r.f32(8.0), r.f32(8.0))
        };
        c.bus.write32(obj + GM_SCREEN_OFFSET_X, off_x);
        c.bus.write32(obj + GM_SCREEN_OFFSET_Y, off_y);
        let brightness = if seed % 13 == 0 {
            r.edge_f32()
        } else {
            r.f32(3.0)
        };
        c.bus.write32(obj + GM_BRIGHTNESS, brightness);
        let colours = [
            0x00u32,
            0x7f,
            0xff,
            0x8000_0000 | (seed & 0xff),
            0xffff_ff00 | (seed & 0xff),
            0xffff_ffff,
        ];
        c.bus
            .write32(obj + GM_BRIGHTNESS_R, colours[(seed % 6) as usize]);
        c.bus
            .write32(obj + GM_BRIGHTNESS_G, colours[(seed / 5 % 6) as usize]);
        c.bus
            .write32(obj + GM_BRIGHTNESS_B, colours[(seed / 7 % 6) as usize]);
        c.bus.write32(
            obj + GM_BRIGHTNESS_A,
            [0x80u32, 0x40, 0xff, 0x00][(seed / 3 % 4) as usize],
        );
        let m = ssx3_ps2::platform::machine_of(&mut c.bus.plat);
        if (seed / 8) % 5 == 0 {
            m.hw.ch[1].chcr = DMA_CHCR_STR;
        }
        if (seed / 16) % 5 == 1 {
            m.hw.ch[2].chcr = DMA_CHCR_STR;
        }
        if (seed / 24) % 5 == 2 {
            m.hw.ch[8].chcr = DMA_CHCR_STR;
        }
        c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
        c.g[A1][0] = full64(&mut r);
        let wait_vsync = (seed >> 3) & 1 != 0;
        c.g[A2][0] = if wait_vsync {
            match (seed / 8) % 3 {
                0 => 1 + (r.next_u32() as u64 % 3),
                1 => (1 + (r.next_u32() as u64 % 3)) << 32,
                _ => full64(&mut r) | 1,
            }
        } else {
            0
        };
        r
    }

    /// `Renderer_SetDisplayRegs` (0x00382af0): over 192 seeds the fixture reaches the flip-count
    /// increment; the skipSwap clear without buffer selection; both buffer selection arms;
    /// VIF1/GIF/FROM_SPR busy waits seeded and cleared by the event hook; the idle VIF1_STAT and
    /// CSR-mode predicates; VSync skipped and taken (CSR write, VBlank clears the wait, dummy
    /// read); PMODE/SMODE2/DISPFB1 and both progressive (signed quotient) and non-progressive
    /// (mul 1/2, both fixunssfdi calls, positive/negative/edge offsets) DISPLAY1 arms; BGCOLOR;
    /// the blur packet skipped and taken with every RGB unsigned-to-float sign branch, clamp
    /// low/mid/high, ABE bit, n > 0 strip loop and n == 0 skip, progressive/non-progressive
    /// start offsets; the main context packet, clear strips with strips > 0 loop and strips == 0
    /// skip, final DIMX/SCISSOR tags and the DMA send. Not reached: the VIF1_STAT wait body (the
    /// hardware read masks those bits and the FIFO is empty) and the CSR-mode wait body (the
    /// read-only CSR ID bits are always 0x4000), hardware wait timeouts, and the progressive
    /// zero-width no-op arm.
    #[test]
    fn renderer_set_display_regs_boundary() {
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_00382af0__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_renderer_set_display_regs(c);
        }
        fn map(c: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
            match rec[0] as u32 {
                // Already-installed native owners called directly by the typed body.
                0x0041_1340 | 0x0037_1940 => fakes::Map::Drop(0),
                _ => fakes::kernel_map(c, rec),
            }
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            192,
            &|c, seed| {
                prepare(c, seed);
            },
            map,
            &[],
        );
    }
}
