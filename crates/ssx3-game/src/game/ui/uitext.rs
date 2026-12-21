//! `src/ui/uitext.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::VSlot;
use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x003a_05e8, ui_text_render, "UIText_Render"),
    (0x003a_1588, cuitextscroll_render, "cUITextScroll_Render"),
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// UIText_SetWideString / UIPairFlags_ctor / MPEG2_picture_temporal_scalable_extension.

// ---------------------------------------------------------------------------
// UI text.

// ---------------------------------------------------------------------------
// UI text.

// ---------------------------------------------------------------------------
// Text scroll.

// ---------------------------------------------------------------------------
// `UIText_GetTextSize` (0x003a1030).
//
// `void UIText::GetTextSize(self, V2* out)`: return the measured text size,
// from the layout object when it is available and from the font otherwise.

// ---------------------------------------------------------------------------
// 0x003a13e0 cUITextScroll_HandleInput
// ---------------------------------------------------------------------------

// ------------------------------------------------------------ UIText_Render

/// `cUIText` fields read by `UIText_Render`.
pub(crate) const UI_TEXT_RENDER_VTABLE: u32 = 0x08;

/// Flags word: bit 2 "string built", bit 3 "ignore the off colour", bit 5
/// "highlight allowed"; byte +0x15 bits 0..4: the draw layer.
pub(crate) const UI_TEXT_RENDER_FLAGS14: u32 = 0x14;

pub(crate) const UI_TEXT_RENDER_COLOR: u32 = 0x1c;

pub(crate) const UI_TEXT_RENDER_X: u32 = 0x44;

pub(crate) const UI_TEXT_RENDER_Y: u32 = 0x48;

pub(crate) const UI_TEXT_RENDER_SCALE_X: u32 = 0x50;

pub(crate) const UI_TEXT_RENDER_SCALE_Y: u32 = 0x54;

pub(crate) const UI_TEXT_RENDER_OWNER: u32 = 0x5c;

pub(crate) const UI_TEXT_RENDER_WIDTH: u32 = 0x60;

/// Flags: bit 2 shadow, bit 4 highlighted, bit 5 off, bit 6 formatted lines.
pub(crate) const UI_TEXT_RENDER_FLAGS: u32 = 0x74;

pub(crate) const UI_TEXT_RENDER_SHADOW_COLOR: u32 = 0x78;

pub(crate) const UI_TEXT_RENDER_HI_COLOR: u32 = 0x88;

pub(crate) const UI_TEXT_RENDER_OFF_COLOR: u32 = 0x98;

pub(crate) const UI_TEXT_RENDER_NUM_LINES: u32 = 0xa8;

pub(crate) const UI_TEXT_RENDER_LINES: u32 = 0xac;

pub(crate) const UI_TEXT_RENDER_STR: u32 = 0xb4;

/// `sFont` fields.
pub(crate) const UI_TEXT_RENDER_FONT_HEIGHT: u32 = 0x14;

pub(crate) const UI_TEXT_RENDER_FONT_SHADOW_OFS: u32 = 0x28;

pub(crate) const UI_TEXT_RENDER_FONT_SCALE: u32 = 0x30;

pub(crate) const UI_TEXT_RENDER_FONT_CUR: u32 = 0x38;

pub(crate) const UI_TEXT_RENDER_FONT_COLOR: u32 = 0x40;

pub(crate) const UI_TEXT_RENDER_FONT_SHADOW_COLOR: u32 = 0x50;

/// `D_00508750`: the 0x400-char wide string of 'W's measuring a box.
pub(crate) const UI_TEXT_RENDER_W_BUF: u32 = 0x0050_8750;

/// `gp - 0x854`: the graphics manager (`GrMan`).
pub(crate) const UI_TEXT_RENDER_GRMAN_GP: u32 = 0x854;

/// `gp + 0x2970` (`D_004A5A60`): the default shadow offset.
pub(crate) const UI_TEXT_RENDER_SHADOW_OFS_GP: u32 = 0x2970;

pub(crate) const UI_TEXT_RENDER_GET_FONT: Callee = Callee {
    addr: 0x003a_04f0,
    f: ee::s13::f_003a04f0,
};

pub(crate) const UI_TEXT_RENDER_GET_CHAR_WIDTH: Callee = Callee {
    addr: 0x0039_2ba8,
    f: ee::s13::f_00392ba8,
};

pub(crate) const UI_TEXT_RENDER_APPLY_ALIGNMENT: Callee = Callee {
    addr: 0x0039_feb8,
    f: ee::s13::f_0039feb8,
};

pub(crate) const UI_TEXT_RENDER_USTR_LEN: u32 = 0x003d_bca0;

pub(crate) const UI_TEXT_RENDER_OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;

pub(crate) const UI_TEXT_RENDER_USTR_SPRINTF_ASCII_FMT: u32 = 0x002c_2718;

pub(crate) const UI_TEXT_RENDER_FONT_MEASURE: u32 = 0x0039_21f0;

pub(crate) const UI_TEXT_RENDER_FONT_PRINT: u32 = 0x0039_1e30;

pub(crate) const UI_TEXT_RENDER_EA_MEM_FREE: u32 = 0x0031_7e98;

/// Bit `n` of a word, as the `sra; andi 1` pair leaves it.
#[inline]
pub(crate) fn ui_text_render_bit(w: u64, n: u32) -> u64 {
    ((w as u32 >> n) & 1) as u64
}

/// Copy 16 bytes (two unaligned doublewords through registers `r0`, `r1`:
/// `ldl/ldr` both, then `sdl/sdr` both).
pub(crate) fn ui_text_render_copy16(c: &mut Cpu, r0: usize, r1: usize, src: u32, dst: u32) {
    c.g[r0][0] = Addr(src).read_u64_unaligned(c);
    c.g[r1][0] = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let v = c.g[r0][0];
    Addr(dst).write_u64_unaligned(c, v);
    let v = c.g[r1][0];
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, v);
}

/// `void cUIText_render2D(cUIText* self, float x, float y)` (0x3a05e8):
/// draws a UI text element at its position plus (x, y). Rebuilds the string
/// first (vtable slot 16) unless it is already built; if the owner's
/// override flag (bit 27) is set, fills the 'W' buffer to measure the box
/// width. Then sets the font scale, the colour (highlight, off or normal),
/// the shadow and the draw layer, and draws each line (measure, align,
/// print), advancing y by the font height plus 3. A formatted text with
/// several lines is formatted into a temporary buffer and drawn once.
pub fn ui_text_render(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0xf0);
        frame.save(c, S1, 0xc0);
        frame.save_fpr(c, 21, 0xe8);
        c.g[S1][0] = c.g[A0][0];
        frame.save_fpr(c, 20, 0xe0);
        c.f[21] = c.f[13];
        frame.save(c, S0, 0xd0);
        frame.save(c, S2, 0xb0);
        frame.save(c, S3, 0xa0);
        frame.save(c, S4, 0x90);
        frame.save(c, S5, 0x80);
        frame.save(c, S6, 0x70);
        frame.save_ra(c, 0x60);
        c.f[20] = c.f[12];
        ui_text_render_body(c, frame)?;
        c.cycles += 11;
        frame.restore(c, S1, 0xc0);
        frame.restore(c, S2, 0xb0);
        frame.restore(c, S3, 0xa0);
        frame.restore(c, S4, 0x90);
        frame.restore(c, S5, 0x80);
        frame.restore(c, S6, 0x70);
        frame.restore_ra(c, 0x60);
        frame.restore_fpr(c, 21, 0xe8);
        frame.restore_fpr(c, 20, 0xe0);
        frame.close(c);
        Ok(())
    })
}

/// Everything between the prologue and the epilogue (every exit has
/// restored `s0` already).
pub(crate) fn ui_text_render_body(c: &mut Cpu, frame: Frame) -> Flow {
    let this = |c: &Cpu| Addr(c.g[S1][0] as u32);
    let font = |c: &Cpu| Addr(c.g[S0][0] as u32);

    // Rebuild the string unless it is there and built.
    c.g[V0][0] = this(c).off(UI_TEXT_RENDER_STR).lw(c);
    let mut built = false;
    if c.g[V0][0] != 0 {
        c.cycles += 5;
        let flags = this(c).off(UI_TEXT_RENDER_FLAGS14).lw(c);
        c.g[V0][0] = ui_text_render_bit(flags, 2);
        built = c.g[V0][0] != 0;
    }
    if !built {
        c.cycles += 6;
        let vt = this(c).off(UI_TEXT_RENDER_VTABLE).lw(c);
        c.g[V0][0] = vt;
        let slot = VSlot::read(c, vt, 0x80);
        c.g[V1][0] = slot.func;
        c.g[A0][0] = slot.this(c.g[S1][0]);
        call_ptr(c, slot.func as u32, 0x003a_0650)?;
    }
    c.g[V0][0] = this(c).off(UI_TEXT_RENDER_OWNER).lw(c);

    // The owner's override: fill the 'W' buffer to the box width.
    c.cycles += 5;
    c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0xd0).lw(c);
    c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x10).lw(c);
    c.g[S4][0] = Addr(c.g[A0][0] as u32).off(0x10).lw(c);
    'measure: {
        if c.g[S4][0] == 0 {
            break 'measure;
        }
        c.cycles += 5;
        let ov = Addr(c.g[S4][0] as u32).lw(c);
        c.g[V0][0] = ui_text_render_bit(ov, 27);
        if c.g[V0][0] == 0 {
            break 'measure;
        }
        c.cycles += 4;
        c.g[A0][0] = c.g[S1][0];
        UI_TEXT_RENDER_GET_FONT.call(c, 0x003a_0684)?;
        c.g[A0][0] = c.g[V0][0];
        if c.g[V0][0] == 0 {
            c.cycles += 1;
            frame.restore(c, S0, 0xd0);
            return Ok(());
        }
        c.cycles += 12;
        c.g[A1][0] = 0x57;
        UI_TEXT_RENDER_GET_CHAR_WIDTH.call(c, 0x003a_0694)?;
        let scale_x = this(c).off(UI_TEXT_RENDER_SCALE_X).read_fpu(c);
        c.g[A0][0] = 0;
        let width = this(c).off(UI_TEXT_RENDER_WIDTH).read_fpu(c);
        let char_w = FpuF32(c.f[0]) * scale_x;
        let q = width.div(char_w);
        let n = q.to_i32();
        c.f[2] = scale_x.0;
        c.f[1] = q.0;
        c.f[0] = n as u32;
        c.g[A1][0] = sx(n as u32);
        c.g[V0][0] = (n < 1024) as u64;
        c.g[V1][0] = 0x51_0000;
        if n < 1024 {
            c.cycles += 2;
            c.g[V0][0] = sx(UI_TEXT_RENDER_W_BUF);
            if n > 0 {
                c.cycles += 3;
                c.g[A2][0] = 0x57;
                c.g[A0][0] = c.g[A1][0];
                loop {
                    c.cycles += 7;
                    let w = c.g[A2][0];
                    Addr(c.g[V0][0] as u32).sh(c, w);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(2));
                    if c.g[A0][0] == 0 {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x003a_06d0);
                    }
                }
                c.cycles += 1;
                c.g[A0][0] = c.g[A1][0];
            }
        }
        c.cycles += 5;
        c.g[V1][0] = sx(UI_TEXT_RENDER_W_BUF);
        c.g[V0][0] = sx(((c.g[A0][0] as u32) << 1).wrapping_add(UI_TEXT_RENDER_W_BUF));
        Addr(c.g[V0][0] as u32).sh(c, 0);
    }
    c.g[V0][0] = this(c).off(UI_TEXT_RENDER_STR).lw(c);

    c.cycles += 2;
    frame.restore(c, S0, 0xd0);
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    c.cycles += 5;
    c.g[A0][0] = c.g[S1][0];
    UI_TEXT_RENDER_GET_FONT.call(c, 0x003a_0714)?;
    c.g[S0][0] = c.g[V0][0];
    if c.g[S0][0] == 0 {
        frame.restore(c, S0, 0xd0);
        return Ok(());
    }

    // Font scale: s = (sx, sy) kept at sp+0.
    c.cycles += 16;
    let spa = sp(c);
    let scale_x = this(c).off(UI_TEXT_RENDER_SCALE_X).read_fpu(c);
    let scale_y = this(c).off(UI_TEXT_RENDER_SCALE_Y).read_fpu(c);
    Addr(spa).write_fpu(c, scale_x);
    Addr(spa + 4).write_fpu(c, scale_y);
    let font_sx = font(c).off(UI_TEXT_RENDER_FONT_SCALE).read_fpu(c);
    let font_sy = font(c).off(UI_TEXT_RENDER_FONT_SCALE + 4).read_fpu(c);
    let cur_x = font_sx * scale_x;
    font(c).off(UI_TEXT_RENDER_FONT_CUR).write_fpu(c, cur_x);
    let s_y = Addr(spa + 4).read_fpu(c);
    let cur_y = font_sy * s_y;
    font(c).off(UI_TEXT_RENDER_FONT_CUR + 4).write_fpu(c, cur_y);
    c.f[3] = scale_x.0;
    c.f[1] = s_y.0;
    c.f[0] = cur_x.0;
    c.f[2] = cur_y.0;

    // Colour: highlight, off or normal.
    let flags14 = this(c).off(UI_TEXT_RENDER_FLAGS14).lw(c);
    c.g[V0][0] = ui_text_render_bit(flags14, 5);
    'color: {
        if c.g[V0][0] != 0 {
            c.cycles += 5;
            let flags = this(c).off(UI_TEXT_RENDER_FLAGS).lw(c);
            c.g[V0][0] = ui_text_render_bit(flags, 4);
            if c.g[V0][0] != 0 {
                c.cycles += 10;
                let (src, dst) = (
                    this(c).off(UI_TEXT_RENDER_HI_COLOR).0,
                    font(c).off(UI_TEXT_RENDER_FONT_COLOR).0,
                );
                ui_text_render_copy16(c, V0, V1, src, dst);
                break 'color;
            }
        }
        c.cycles += 4;
        let flags14 = this(c).off(UI_TEXT_RENDER_FLAGS14).lw(c);
        c.g[V0][0] = ui_text_render_bit(flags14, 3);
        if c.g[V0][0] == 0 {
            c.cycles += 5;
            let flags = this(c).off(UI_TEXT_RENDER_FLAGS).lw(c);
            c.g[V0][0] = ui_text_render_bit(flags, 5);
            if c.g[V0][0] != 0 {
                c.cycles += 10;
                let (src, dst) = (
                    this(c).off(UI_TEXT_RENDER_OFF_COLOR).0,
                    font(c).off(UI_TEXT_RENDER_FONT_COLOR).0,
                );
                ui_text_render_copy16(c, A3, T0, src, dst);
                break 'color;
            }
        }
        c.cycles += 9;
        let (src, dst) = (
            this(c).off(UI_TEXT_RENDER_COLOR).0,
            font(c).off(UI_TEXT_RENDER_FONT_COLOR).0,
        );
        ui_text_render_copy16(c, A0, A1, src, dst);
    }

    // Shadow: the shadow colour with the text's red, and the default offset.
    let flags = this(c).off(UI_TEXT_RENDER_FLAGS).lw(c);
    c.cycles += 4;
    c.g[V0][0] = ui_text_render_bit(flags, 2);
    let gp = c.g[GP][0] as u32;
    if c.g[V0][0] == 0 {
        Addr(spa + 0x10).sw(c, 0);
        c.cycles += 6;
        Addr(spa + 0x14).sw(c, 0);
        c.g[V0][0] = Addr(spa + 0x10).read_u64_unaligned(c);
        let zero = c.g[V0][0];
        let dst = font(c).off(UI_TEXT_RENDER_FONT_SHADOW_OFS);
        dst.write_u64_unaligned(c, zero);
    } else {
        c.cycles += 24;
        let red = this(c).off(UI_TEXT_RENDER_COLOR).read_fpu(c);
        c.f[0] = red.0;
        let src = this(c).off(UI_TEXT_RENDER_SHADOW_COLOR).0;
        ui_text_render_copy16(c, V0, V1, src, spa + 0x10);
        Addr(spa + 0x10).write_fpu(c, red);
        let dst = font(c).off(UI_TEXT_RENDER_FONT_SHADOW_COLOR).0;
        ui_text_render_copy16(c, A3, T0, spa + 0x10, dst);
        c.g[A0][0] = Addr(gp.wrapping_add(UI_TEXT_RENDER_SHADOW_OFS_GP)).read_u64_unaligned(c);
        let ofs = c.g[A0][0];
        let dst = font(c).off(UI_TEXT_RENDER_FONT_SHADOW_OFS);
        dst.write_u64_unaligned(c, ofs);
    }
    c.g[V1][0] = Addr(gp.wrapping_sub(UI_TEXT_RENDER_GRMAN_GP)).lw(c);

    // Draw layer (bits 5..9 of the draw state) and the start position.
    c.cycles += 21;
    c.g[A1][0] = 0xffff_ffff_ffff_fc1f;
    let layer = this(c).off(UI_TEXT_RENDER_FLAGS14 + 1).lbu(c);
    c.g[S2][0] = 0;
    c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0xe84).lw(c);
    let state = Addr(c.g[A0][0] as u32).off(8).lw(c);
    c.g[V0][0] = (((layer & 0x1f) + 9) << 5) & 0x3e0;
    c.g[V1][0] = (state & c.g[A1][0]) | c.g[V0][0];
    let v = c.g[V1][0];
    Addr(c.g[A0][0] as u32).off(8).sw(c, v);
    Addr(spa + 0x18).sw(c, 0);
    let pos_x = this(c).off(UI_TEXT_RENDER_X).read_fpu(c) + FpuF32(c.f[20]);
    let y = this(c).off(UI_TEXT_RENDER_Y).read_fpu(c);
    c.g[V0][0] = this(c).off(UI_TEXT_RENDER_NUM_LINES).lw(c);
    let pos_y = y + FpuF32(c.f[21]);
    c.f[0] = pos_x.0;
    c.f[1] = pos_y.0;
    Addr(spa + 0x10).write_fpu(c, pos_x);
    Addr(spa + 0x14).write_fpu(c, pos_y);
    if (c.g[V0][0] as i64) <= 0 {
        c.cycles += 1;
        frame.restore(c, S0, 0xd0);
        return Ok(());
    }
    c.cycles += 4;
    c.g[AT][0] = 0x4040_0000;
    c.f[20] = 0x4040_0000; // 3.0: the line gap
    c.g[S5][0] = 0x49_0000;
    c.g[S6][0] = 0x4a_0000;

    loop {
        // The line: the string for line 0, else lines[i].
        c.cycles += 2;
        let i = c.g[S2][0] as u32;
        c.g[V0][0] = sx(i << 2);
        if i == 0 {
            c.cycles += 1;
            c.g[S3][0] = this(c).off(UI_TEXT_RENDER_STR).lw(c);
        } else {
            c.cycles += 4;
            c.g[V1][0] = this(c).off(UI_TEXT_RENDER_LINES).lw(c);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[S3][0] = Addr(c.g[V0][0] as u32).lw(c);
        }
        c.cycles += 2;
        if c.g[S4][0] != 0 {
            c.cycles += 5;
            let ov = Addr(c.g[S4][0] as u32).lw(c);
            let over = ui_text_render_bit(ov, 27) != 0;
            c.g[V0][0] = 0x51_0000;
            if over {
                c.cycles += 1;
                c.g[S3][0] = sx(UI_TEXT_RENDER_W_BUF);
            }
            c.cycles += 1;
        }
        let flags = this(c).off(UI_TEXT_RENDER_FLAGS).lw(c);
        c.cycles += 4;
        c.g[V0][0] = ui_text_render_bit(flags, 6);
        c.f[12] = Addr(spa).read_u32(c);
        let formatted = if c.g[V0][0] == 0 {
            c.cycles += 1;
            false
        } else {
            c.cycles += 4;
            let lines = this(c).off(UI_TEXT_RENDER_NUM_LINES).lw(c);
            c.g[V0][0] = ((lines as i64) < 2) as u64;
            c.g[V0][0] == 0
        };

        if formatted {
            // Format the line into a temporary buffer, draw it, done.
            c.cycles += 57;
            c.g[A0][0] = c.g[S3][0];
            call_ptr(c, UI_TEXT_RENDER_USTR_LEN, 0x003a_0960)?;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(5));
            c.g[A3][0] = 0;
            c.g[A1][0] = sx((c.g[S5][0] as u32).wrapping_add(0x4078));
            c.g[A0][0] = sx((c.g[V0][0] as u32) << 1);
            c.g[A2][0] = 0x100;
            call_ptr(c, UI_TEXT_RENDER_OPERATOR_NEW_NAMED, 0x003a_0978)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x47b0));
            c.g[A2][0] = c.g[S3][0];
            c.g[A0][0] = c.g[S2][0];
            call_ptr(c, UI_TEXT_RENDER_USTR_SPRINTF_ASCII_FMT, 0x003a_098c)?;
            let spa = sp(c);
            c.f[12] = Addr(spa).read_u32(c);
            c.g[A2][0] = sx(spa + 0x20);
            c.f[13] = Addr(spa + 4).read_u32(c);
            c.g[A3][0] = 0;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[S2][0];
            call_ptr(c, UI_TEXT_RENDER_FONT_MEASURE, 0x003a_09a8)?;
            ui_text_render_align(c, 0x40, 0x003a_09f8)?;
            ui_text_render_print(c, 0x40, S2, 0x003a_0a34)?;
            frame.restore(c, S0, 0xd0);
            if c.g[S2][0] != 0 {
                c.cycles += 4;
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, UI_TEXT_RENDER_EA_MEM_FREE, 0x003a_0a44)?;
                frame.restore(c, S0, 0xd0);
            }
            return Ok(());
        }

        c.g[A2][0] = sx(spa + 0x20);
        c.cycles += 45;
        c.f[13] = Addr(spa + 4).read_u32(c);
        c.g[A3][0] = 0;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S3][0];
        call_ptr(c, UI_TEXT_RENDER_FONT_MEASURE, 0x003a_0a64)?;
        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(1));
        ui_text_render_align(c, 0x50, 0x003a_0ab8)?;
        ui_text_render_print(c, 0x50, S3, 0x003a_0af4)?;
        c.g[V0][0] = this(c).off(UI_TEXT_RENDER_NUM_LINES).lw(c);
        c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
        if c.g[V0][0] == 0 {
            c.cycles += 1;
            frame.restore(c, S0, 0xd0);
            return Ok(());
        }
        if event_due(c) {
            deliver_event_here(c, 0x003a_08f8);
        }
    }
}

/// After measuring the line into the rect at sp+0x20: the box size
/// (rect.x1, sy * height * font scale y) at sp+0x30, a copy of the pen
/// position (sp+0x10) at `p` (sp-relative), and `UIObject_ApplyAlignment
/// (self, &p, &size)`.
pub(crate) fn ui_text_render_align(c: &mut Cpu, p: u32, ret: u32) -> Flow {
    let spa = sp(c);
    let font = Addr(c.g[S0][0] as u32);
    let height = FpuF32::from_i32(font.off(UI_TEXT_RENDER_FONT_HEIGHT).read_u32(c) as i32);
    let font_sy = font.off(UI_TEXT_RENDER_FONT_SCALE + 4).read_fpu(c);
    let sy = Addr(c.g[S1][0] as u32)
        .off(UI_TEXT_RENDER_SCALE_Y)
        .read_fpu(c);
    c.g[A1][0] = sx(spa + p);
    let x1 = Addr(spa + 0x28).read_fpu(c);
    c.g[A0][0] = c.g[S1][0];
    let line_h = height * font_sy;
    Addr(spa + 0x38).sw(c, 0);
    Addr(spa + 0x30).write_fpu(c, x1);
    let size_y = sy * line_h;
    Addr(spa + 0x34).write_fpu(c, size_y);
    c.f[1] = line_h.0;
    c.f[3] = font_sy.0;
    c.f[2] = x1.0;
    c.f[0] = size_y.0;
    c.g[A3][0] = Addr(spa + 0x10).read_u64_unaligned(c);
    c.g[T0][0] = Addr(spa + 0x18).lw(c);
    let pos = c.g[A3][0];
    Addr(spa + p).write_u64_unaligned(c, pos);
    let z = c.g[T0][0];
    Addr(spa + p + 8).sw(c, z);
    c.g[A2][0] = sx(spa + 0x30);
    UI_TEXT_RENDER_APPLY_ALIGNMENT.call(c, ret)
}

/// Advance the pen by `height * font scale y * s.y + 3` and print the
/// string in register `text` at the aligned position at `p` (sp-relative).
pub(crate) fn ui_text_render_print(c: &mut Cpu, p: u32, text: usize, ret: u32) -> Flow {
    let spa = sp(c);
    let font = Addr(c.g[S0][0] as u32);
    let height = FpuF32::from_i32(font.off(UI_TEXT_RENDER_FONT_HEIGHT).read_u32(c) as i32);
    let font_sy = font.off(UI_TEXT_RENDER_FONT_SCALE + 4).read_fpu(c);
    let s_y = Addr(spa + 4).read_fpu(c);
    c.g[A0][0] = c.g[S0][0];
    let pen_y = Addr(spa + 0x14).read_fpu(c);
    c.g[A1][0] = c.g[text][0];
    let step = height * font_sy;
    c.f[12] = Addr(spa + p).read_u32(c);
    c.f[13] = Addr(spa + p + 4).read_u32(c);
    let step = step * s_y + FpuF32(c.f[20]);
    let pen_y = pen_y + step;
    c.f[0] = step.0;
    c.f[1] = pen_y.0;
    c.f[2] = font_sy.0;
    c.f[3] = s_y.0;
    Addr(spa + 0x14).write_fpu(c, pen_y);
    call_ptr(c, UI_TEXT_RENDER_FONT_PRINT, ret)
}

pub(crate) mod oc445_callee {}

// ---------------------------------------------------------------------------
// Local helpers (register-relative loads, vtable calls).

/// `lw off(reg)`.
#[inline]
pub(crate) fn oc445_lw(c: &mut Cpu, base: usize, off: u32) -> u64 {
    Addr((c.g[base][0] as u32).wrapping_add(off)).lw(c)
}

/// `lh off(reg)`.
#[inline]
pub(crate) fn oc445_lh(c: &mut Cpu, base: usize, off: u32) -> u64 {
    Addr((c.g[base][0] as u32).wrapping_add(off)).lh(c)
}

/// `addiu`-style 32-bit add of a constant to a register, sign-extended.
#[inline]
pub(crate) fn oc445_add(c: &Cpu, reg: usize, k: u32) -> u64 {
    sx((c.g[reg][0] as u32).wrapping_add(k))
}

/// `addu a, b` of two registers, sign-extended.
#[inline]
pub(crate) fn oc445_addu(c: &Cpu, a: usize, b: usize) -> u64 {
    sx((c.g[a][0] as u32).wrapping_add(c.g[b][0] as u32))
}

/// A gcc 2.9x virtual call: `A0 = lh off(vt)`, `func = lw off+4(vt)`,
/// `A0 = obj + A0`, `jalr func` returning to `ret`. `vt`, `obj` and `func`
/// name registers.
pub(crate) fn oc445_vcall(
    c: &mut Cpu,
    vt: usize,
    obj: usize,
    off: u32,
    func: usize,
    ret: u32,
) -> Flow {
    c.g[A0][0] = oc445_lh(c, vt, off);
    c.g[func][0] = oc445_lw(c, vt, off + 4);
    let target = c.g[func][0] as u32;
    c.g[A0][0] = oc445_addu(c, obj, A0);
    call_ptr(c, target, ret)
}

// ---------------------------------------------------------------------------
// UIText_SetWideStringInternal / UIText_SetTextId.

pub(crate) mod oc1077_callee {}

// cUITextScroll field offsets.
#[allow(dead_code)]
pub(crate) const CUITEXTSCROLL_SCROLL: u32 = 0xb8;

#[allow(dead_code)]
pub(crate) const CUITEXTSCROLL_TOP: u32 = 0xc6;

#[allow(dead_code)]
pub(crate) const CUITEXTSCROLL_COUNT: u32 = 0xc8;

/// `void cUITextScroll_Render(cUITextScroll* self, float x, float y)`
/// (0x3a1588): sets up the font (scale, shadow colour, draw layer), then
/// draws the visible lines from `top`: each in the normal or the selection
/// colour, aligned, advancing by the line height; finally updates the
/// attached scroll bar with `SetRange(top, rows, count)`.
pub fn cuitextscroll_render(c: &mut Cpu) {
    guest(c, |c| {
        'b_3a15dc: {
            c.cycles += 16;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xd0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc8));
            c.g[S1][0] = c.g[A0][0];
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.mov_s(21, 13);
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
            c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 2) as u32);
            c.g[V0][0] = c.g[V0][0] & 0x1;
            let t = c.g[V0][0] != 0u64;
            c.mov_s(20, 12);
            if t {
                break 'b_3a15dc;
            } else {
                c.cycles += 5;
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x80));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x003a15dc);
                c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x003a15dc)?;
                break 'b_3a15dc;
            }
        }
        'b_3a189c: {
            c.cycles += 5;
            c.g[RA][0] = sx(0x003a15e4);
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x003a12d0, 0x003a15e4)?;
            c.g[S2][0] = c.g[V0][0];
            let t = c.g[S2][0] == 0u64;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
            if t {
                break 'b_3a189c;
            } else {
                'b_3a16b8: {
                    'b_3a16a0: {
                        c.cycles += 16;
                        c.lwc1(3, (c.g[S1][0] as u32).wrapping_add(0x50));
                        c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x54));
                        c.swc1(3, c.g[SP][0] as u32);
                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x30));
                        c.lwc1(2, (c.g[S2][0] as u32).wrapping_add(0x34));
                        c.mul_s(0, 0, 3);
                        c.swc1(0, (c.g[S2][0] as u32).wrapping_add(0x38));
                        c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.mul_s(2, 2, 1);
                        c.swc1(2, (c.g[S2][0] as u32).wrapping_add(0x3c));
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x74));
                        c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 3) as u32);
                        c.g[V0][0] = c.g[V0][0] & 0x1;
                        if c.g[V0][0] == 0u64 {
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), 0u64);
                            break 'b_3a16a0;
                        } else {
                            c.cycles += 28;
                            c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x1c));
                            c.ldl(2, (c.g[S1][0] as u32).wrapping_add(0x7f));
                            c.ldr(2, (c.g[S1][0] as u32).wrapping_add(0x78));
                            c.ldl(3, (c.g[S1][0] as u32).wrapping_add(0x87));
                            c.ldr(3, (c.g[S1][0] as u32).wrapping_add(0x80));
                            c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x17));
                            c.sdr(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                            c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x1f));
                            c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x18));
                            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                            c.g[AT][0] = 0x40000000;
                            c.mtc1(1, 1);
                            c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x17));
                            c.ldr(7, (c.g[SP][0] as u32).wrapping_add(0x10));
                            c.ldl(8, (c.g[SP][0] as u32).wrapping_add(0x1f));
                            c.ldr(8, (c.g[SP][0] as u32).wrapping_add(0x18));
                            c.sdl(7, (c.g[S2][0] as u32).wrapping_add(0x57));
                            c.sdr(7, (c.g[S2][0] as u32).wrapping_add(0x50));
                            c.sdl(8, (c.g[S2][0] as u32).wrapping_add(0x5f));
                            c.sdr(8, (c.g[S2][0] as u32).wrapping_add(0x58));
                            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x24));
                            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x20));
                            c.ldl(4, (c.g[SP][0] as u32).wrapping_add(0x27));
                            c.ldr(4, (c.g[SP][0] as u32).wrapping_add(0x20));
                            c.sdl(4, (c.g[S2][0] as u32).wrapping_add(0x2f));
                            c.sdr(4, (c.g[S2][0] as u32).wrapping_add(0x28));
                            let t = true;
                            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                            if t {
                                break 'b_3a16b8;
                            } else {
                                break 'b_3a16a0;
                            }
                        }
                    }
                    c.cycles += 6;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14), 0u64);
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x17));
                    c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sdl(2, (c.g[S2][0] as u32).wrapping_add(0x2f));
                    c.sdr(2, (c.g[S2][0] as u32).wrapping_add(0x28));
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                    break 'b_3a16b8;
                }
                'b_3a1884: {
                    'b_3a1880: {
                        c.cycles += 35;
                        c.g[A1][0] = 0xfffffffffffffc1f;
                        c.g[V0][0] = c.lbu((c.g[S1][0] as u32).wrapping_add(0x15));
                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xe84));
                        c.g[V0][0] = c.g[V0][0] & 0x1f;
                        c.g[AT][0] = 0x40400000;
                        c.mtc1(1, 4);
                        c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x9));
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 5);
                        c.g[V0][0] = c.g[V0][0] & 0x3e0;
                        c.g[V1][0] = c.g[V1][0] & c.g[A1][0];
                        c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                        c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x18), 0u64);
                        c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x44));
                        c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x48));
                        c.add_s(0, 0, 20);
                        c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x54));
                        c.add_s(1, 1, 21);
                        c.lwc1(3, (c.g[S1][0] as u32).wrapping_add(0x64));
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x14));
                        c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x14));
                        c.cvt_s_w(0, 0);
                        c.lwc1(1, (c.g[S2][0] as u32).wrapping_add(0x34));
                        c.mul_s(0, 0, 1);
                        c.mul_s(2, 2, 0);
                        c.add_s(20, 2, 4);
                        c.div_s(3, 3, 20);
                        c.cvt_w_s(0, 3);
                        c.mfc1(2, 0);
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                        c.g[S4][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                        let t = (c.g[S4][0] as i64) <= 0;
                        c.g[S3][0] = 0u64;
                        if t {
                            break 'b_3a1880;
                        } else {
                            c.cycles += 1;
                            c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc6));
                            'l_3a1748: loop {
                                c.cycles += 6;
                                c.g[V1][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc8));
                                c.g[V0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add(c.g[S3][0] as u32));
                                c.g[A0][0] = c.g[V0][0] & 0xffff;
                                c.g[V1][0] = (c.g[A0][0] < c.g[V1][0]) as u64;
                                if c.g[V1][0] == 0u64 {
                                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xb8));
                                    break 'b_3a1884;
                                } else {
                                    'b_3a17c8: {
                                        'b_3a17a4: {
                                            c.cycles += 4;
                                            c.g[V0][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0x74));
                                            c.g[V0][0] = c.g[V0][0] & 0x1;
                                            let t = c.g[V0][0] == 0u64;

                                            if t {
                                                break 'b_3a17a4;
                                            } else {
                                                c.cycles += 3;
                                                c.g[V0][0] =
                                                    c.lhu((c.g[S1][0] as u32).wrapping_add(0xc4));
                                                let t = c.g[A0][0] != c.g[V0][0];

                                                if t {
                                                    break 'b_3a17a4;
                                                } else {
                                                    c.cycles += 10;
                                                    c.ldl(
                                                        2,
                                                        (c.g[S1][0] as u32).wrapping_add(0xaf),
                                                    );
                                                    c.ldr(
                                                        2,
                                                        (c.g[S1][0] as u32).wrapping_add(0xa8),
                                                    );
                                                    c.ldl(
                                                        3,
                                                        (c.g[S1][0] as u32).wrapping_add(0xb7),
                                                    );
                                                    c.ldr(
                                                        3,
                                                        (c.g[S1][0] as u32).wrapping_add(0xb0),
                                                    );
                                                    c.sdl(
                                                        2,
                                                        (c.g[S2][0] as u32).wrapping_add(0x47),
                                                    );
                                                    c.sdr(
                                                        2,
                                                        (c.g[S2][0] as u32).wrapping_add(0x40),
                                                    );
                                                    c.sdl(
                                                        3,
                                                        (c.g[S2][0] as u32).wrapping_add(0x4f),
                                                    );
                                                    c.sdr(
                                                        3,
                                                        (c.g[S2][0] as u32).wrapping_add(0x48),
                                                    );
                                                    let t = true;
                                                    c.g[V0][0] = c.lhu(
                                                        (c.g[S1][0] as u32).wrapping_add(0xc6),
                                                    );
                                                    if t {
                                                        break 'b_3a17c8;
                                                    } else {
                                                        break 'b_3a17a4;
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 9;
                                        c.ldl(7, (c.g[S1][0] as u32).wrapping_add(0x23));
                                        c.ldr(7, (c.g[S1][0] as u32).wrapping_add(0x1c));
                                        c.ldl(8, (c.g[S1][0] as u32).wrapping_add(0x2b));
                                        c.ldr(8, (c.g[S1][0] as u32).wrapping_add(0x24));
                                        c.sdl(7, (c.g[S2][0] as u32).wrapping_add(0x47));
                                        c.sdr(7, (c.g[S2][0] as u32).wrapping_add(0x40));
                                        c.sdl(8, (c.g[S2][0] as u32).wrapping_add(0x4f));
                                        c.sdr(8, (c.g[S2][0] as u32).wrapping_add(0x48));
                                        c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc6));
                                        break 'b_3a17c8;
                                    }
                                    c.cycles += 46;
                                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xbc));
                                    c.g[A3][0] = 0u64;
                                    c.g[V0][0] =
                                        sx((c.g[S3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.lwc1(13, (c.g[S1][0] as u32).wrapping_add(0x54));
                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                    c.lwc1(12, (c.g[S1][0] as u32).wrapping_add(0x50));
                                    c.g[V0][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[A0][0] = c.g[S2][0];
                                    c.g[S0][0] = c.lw(c.g[V0][0] as u32);
                                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                    c.g[RA][0] = sx(0x003a17fc);
                                    c.g[A1][0] = c.g[S0][0];
                                    call_ptr(c, 0x003921f0, 0x003a17fc)?;
                                    c.lwc1(1, (c.g[S2][0] as u32).wrapping_add(0x14));
                                    c.cvt_s_w(1, 1);
                                    c.lwc1(3, (c.g[S2][0] as u32).wrapping_add(0x34));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x54));
                                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x38));
                                    c.g[A0][0] = c.g[S1][0];
                                    c.mul_s(1, 1, 3);
                                    c.sw((c.g[SP][0] as u32).wrapping_add(0x48), 0u64);
                                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x40));
                                    c.mul_s(0, 0, 1);
                                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x44));
                                    c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x17));
                                    c.ldr(7, (c.g[SP][0] as u32).wrapping_add(0x10));
                                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18));
                                    c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x57));
                                    c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0x50));
                                    c.sw((c.g[SP][0] as u32).wrapping_add(0x58), c.g[T0][0]);
                                    c.g[RA][0] = sx(0x003a184c);
                                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                                    call_ptr(c, 0x0039feb8, 0x003a184c)?;
                                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x14));
                                    c.g[A1][0] = c.g[S0][0];
                                    c.lwc1(13, (c.g[S1][0] as u32).wrapping_add(0xcc));
                                    c.g[A0][0] = c.g[S2][0];
                                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
                                    c.add_s(0, 0, 20);
                                    c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x50));
                                    c.add_s(13, 1, 13);
                                    c.g[RA][0] = sx(0x003a1874);
                                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x14));
                                    call_ptr(c, 0x00391e30, 0x003a1874)?;
                                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[S4][0] as i64)) as u64;
                                    if c.g[V0][0] != 0u64 {
                                        c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc6));
                                        if event_due(c) {
                                            deliver_event_here(c, 0x003a1748);
                                        }
                                        continue 'l_3a1748;
                                    } else {
                                        break 'b_3a1880;
                                    }
                                }
                            }
                        }
                    }
                    c.cycles += 1;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xb8));
                    break 'b_3a1884;
                }
                'b_3a1898: {
                    c.cycles += 2;
                    let t = c.g[A0][0] == 0u64;
                    c.g[A2][0] = c.g[S4][0];
                    if t {
                        break 'b_3a1898;
                    } else {
                        c.cycles += 3;
                        c.g[A3][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc8));
                        c.g[RA][0] = sx(0x003a1898);
                        c.g[A1][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc6));
                        call_ptr(c, 0x0039da20, 0x003a1898)?;
                        break 'b_3a1898;
                    }
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                break 'b_3a189c;
            }
        }
        c.cycles += 9;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0xc8));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
        c.pc = t;
        Ok(())
    })
}

/// `void Render2D_DrawWipeQuad(Element* e, Rect* rect, Colour* col, int flags, float fill)`
/// (0x3a2220, `cTextureElement::render2`): draws the bottom `fill` fraction of
/// a texture element as one quad (rect.y/h and the v coordinate are cut by
/// `1 - fill`), tinted `col` (a * 128, rgb * 255 as ints per vertex); flag 4
/// draws it rotated by 90 degrees (`DrawQuadRot90`), else `DrawQuad`.
pub fn render2d_draw_wipe_quad(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 46;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xf0));
        c.g[AT][0] = 0x3f800000;
        c.mtc1(1, 2);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[RA][0]);
        c.ldl(2, (c.g[A1][0] as u32).wrapping_add(0x7));
        c.ldr(2, c.g[A1][0] as u32);
        c.ldl(3, (c.g[A1][0] as u32).wrapping_add(0xf));
        c.ldr(3, (c.g[A1][0] as u32).wrapping_add(0x8));
        c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
        c.sdr(2, c.g[SP][0] as u32);
        c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
        c.sub_s(12, 2, 12);
        c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
        c.ldl(2, (c.g[A2][0] as u32).wrapping_add(0x7));
        c.ldr(2, c.g[A2][0] as u32);
        c.ldl(5, (c.g[A2][0] as u32).wrapping_add(0xf));
        c.ldr(5, (c.g[A2][0] as u32).wrapping_add(0x8));
        c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x17));
        c.sdr(2, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0x1f));
        c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0x18));
        c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
        c.sub_s(2, 2, 12);
        c.g[A1][0] = c.lw(c.g[A0][0] as u32);
        c.g[A2][0] = c.g[SP][0];
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xe84));
        c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[V1][0] = 0x3;
        c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.sh((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A1][0]);
        c.g[V0][0] = 0xffffffffffffffff;
        c.lwc1(5, (c.g[A0][0] as u32).wrapping_add(0xc));
        c.lwc1(6, (c.g[A0][0] as u32).wrapping_add(0x18));
        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0xc));
        c.sub_s(4, 6, 5);
        c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
        c.mul_s(3, 12, 0);
        c.lwc1(8, (c.g[A0][0] as u32).wrapping_add(0x14));
        c.mul_s(0, 0, 2);
        c.lwc1(7, (c.g[A0][0] as u32).wrapping_add(0x10));
        c.mul_s(12, 12, 4);
        c.add_s(1, 1, 3);
        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc));
        c.add_s(5, 5, 12);
        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
        'l_3a22d8: loop {
            c.cycles += 7;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
            let t = c.g[V1][0] != c.g[V0][0];
            c.g[A0][0] = sx((c.g[T1][0] as u32).wrapping_add(0xc0));
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x003a22d8);
                }
                continue 'l_3a22d8;
            } else {
                c.cycles += 9;
                c.g[AT][0] = 0x43000000;
                c.mtc1(1, 4);
                c.g[A3][0] = c.g[A3][0] & 0x4;
                c.g[AT][0] = 0x437f0000;
                c.mtc1(1, 2);
                c.g[V1][0] = c.g[T1][0];
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 3);
                c.lwc1(0, c.g[T0][0] as u32);
                'l_3a2318: loop {
                    c.cycles += 20;
                    c.mul_s(0, 0, 4);
                    c.cvt_w_s(1, 0);
                    c.swc1(1, (c.g[V1][0] as u32).wrapping_add(0x1c));
                    c.lwc1(1, (c.g[T0][0] as u32).wrapping_add(0x4));
                    c.mul_s(1, 1, 2);
                    c.cvt_w_s(0, 1);
                    c.swc1(0, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.lwc1(0, (c.g[T0][0] as u32).wrapping_add(0x8));
                    c.mul_s(0, 0, 2);
                    c.cvt_w_s(1, 0);
                    c.swc1(1, (c.g[V1][0] as u32).wrapping_add(0x14));
                    c.lwc1(1, (c.g[T0][0] as u32).wrapping_add(0xc));
                    c.swc1(3, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.mul_s(1, 1, 2);
                    c.cvt_w_s(0, 1);
                    c.swc1(0, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    if c.g[V0][0] != 0u64 {
                        c.lwc1(0, c.g[T0][0] as u32);
                        if event_due(c) {
                            deliver_event_here(c, 0x003a2318);
                        }
                        continue 'l_3a2318;
                    } else {
                        'b_3a23b0: {
                            'b_3a23a0: {
                                c.cycles += 9;
                                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x54));
                                c.swc1(7, (c.g[SP][0] as u32).wrapping_add(0x80));
                                c.swc1(8, (c.g[SP][0] as u32).wrapping_add(0xb0));
                                c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0xb4));
                                c.swc1(7, (c.g[SP][0] as u32).wrapping_add(0x20));
                                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x24));
                                c.swc1(8, (c.g[SP][0] as u32).wrapping_add(0x50));
                                let t = c.g[A3][0] == 0u64;
                                c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x84));
                                if t {
                                    break 'b_3a23a0;
                                } else {
                                    c.cycles += 5;
                                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x844));
                                    c.g[A1][0] = c.g[T1][0];
                                    call_ptr(c, 0x0038e200, 0x003a2398)?;
                                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xe0));
                                    break 'b_3a23b0;
                                }
                            }
                            c.cycles += 4;
                            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x844));
                            c.g[A1][0] = c.g[T1][0];
                            call_ptr(c, 0x0038e118, 0x003a23ac)?;
                            c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xe0));
                            break 'b_3a23b0;
                        }
                        c.cycles += 2;
                        let t = c.g[RA][0] as u32;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.pc = t;
                        return Ok(());
                    }
                }
            }
        }
    })
}

/// `void Render2D_DrawSpriteXform(Element* e, Rect* rect, Colour* col, Xform* xf, int flags)`
/// (0x3a2a00, `cTextureElement::renderRot`): draws a texture element as one
/// quad through a transform; flags 1 and 2 swap the element's u and v pairs,
/// flag 4 draws the rotated quad (`DrawQuadRot90Xform`), else `DrawQuadXform`.
pub fn render2d_draw_sprite_xform(c: &mut Cpu) {
    guest(c, |c| {
        'b_3a2ad0: {
            c.cycles += 50;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x120));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x110), c.g[RA][0]);
            c.ldl(2, (c.g[A1][0] as u32).wrapping_add(0x7));
            c.ldr(2, c.g[A1][0] as u32);
            c.ldl(3, (c.g[A1][0] as u32).wrapping_add(0xf));
            c.ldr(3, (c.g[A1][0] as u32).wrapping_add(0x8));
            c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
            c.sdr(2, c.g[SP][0] as u32);
            c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
            c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
            c.g[T1][0] = c.g[A0][0];
            c.ldl(2, (c.g[A2][0] as u32).wrapping_add(0x7));
            c.ldr(2, c.g[A2][0] as u32);
            c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0xf));
            c.ldr(3, (c.g[A2][0] as u32).wrapping_add(0x8));
            c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0x17));
            c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x10));
            c.ldl(5, (c.g[A2][0] as u32).wrapping_add(0x1f));
            c.ldr(5, (c.g[A2][0] as u32).wrapping_add(0x18));
            c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x17));
            c.sdr(2, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x1f));
            c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x18));
            c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x27));
            c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0x2f));
            c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0x28));
            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x20));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[V0][0]);
            c.ldl(10, (c.g[A3][0] as u32).wrapping_add(0x7));
            c.ldr(10, c.g[A3][0] as u32);
            c.ldl(2, (c.g[A3][0] as u32).wrapping_add(0xf));
            c.ldr(2, (c.g[A3][0] as u32).wrapping_add(0x8));
            c.sdl(10, (c.g[SP][0] as u32).wrapping_add(0x47));
            c.sdr(10, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x4f));
            c.sdr(2, (c.g[SP][0] as u32).wrapping_add(0x48));
            c.g[A2][0] = c.g[SP][0];
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
            c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[V1][0] = c.lw(c.g[T1][0] as u32);
            c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xe84));
            c.g[A1][0] = c.g[T0][0] & 0x1;
            c.sh((c.g[V0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
            c.lwc1(6, (c.g[T1][0] as u32).wrapping_add(0xc));
            c.lwc1(4, (c.g[T1][0] as u32).wrapping_add(0x18));
            c.lwc1(5, (c.g[T1][0] as u32).wrapping_add(0x10));
            let t = c.g[A1][0] == 0u64;
            c.lwc1(3, (c.g[T1][0] as u32).wrapping_add(0x14));
            if t {
                break 'b_3a2ad0;
            } else {
                c.cycles += 2;
                c.mov_s(5, 3);
                c.lwc1(3, (c.g[T1][0] as u32).wrapping_add(0x10));
                break 'b_3a2ad0;
            }
        }
        'b_3a2ae4: {
            c.cycles += 3;
            c.g[V0][0] = c.g[T0][0] & 0x2;
            let t = c.g[V0][0] == 0u64;
            c.g[T0][0] = c.g[T0][0] & 0x4;
            if t {
                break 'b_3a2ae4;
            } else {
                c.cycles += 2;
                c.mov_s(6, 4);
                c.lwc1(4, (c.g[T1][0] as u32).wrapping_add(0xc));
                break 'b_3a2ae4;
            }
        }
        c.cycles += 3;
        c.g[V0][0] = 0x3;
        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[V1][0] = 0xffffffffffffffff;
        'l_3a2af0: loop {
            c.cycles += 7;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
            let t = c.g[V0][0] != c.g[V1][0];
            c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0xc0));
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x003a2af0);
                }
                continue 'l_3a2af0;
            } else {
                c.cycles += 9;
                c.g[AT][0] = 0x43000000;
                c.mtc1(1, 8);
                c.g[V1][0] = c.g[A1][0];
                c.g[AT][0] = 0x437f0000;
                c.mtc1(1, 2);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 7);
                c.lwc1(0, c.g[T2][0] as u32);
                'l_3a2b30: loop {
                    c.cycles += 20;
                    c.mul_s(0, 0, 8);
                    c.cvt_w_s(1, 0);
                    c.swc1(1, (c.g[V1][0] as u32).wrapping_add(0x1c));
                    c.lwc1(1, (c.g[T2][0] as u32).wrapping_add(0x4));
                    c.mul_s(1, 1, 2);
                    c.cvt_w_s(0, 1);
                    c.swc1(0, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.lwc1(0, (c.g[T2][0] as u32).wrapping_add(0x8));
                    c.mul_s(0, 0, 2);
                    c.cvt_w_s(1, 0);
                    c.swc1(1, (c.g[V1][0] as u32).wrapping_add(0x14));
                    c.lwc1(1, (c.g[T2][0] as u32).wrapping_add(0xc));
                    c.swc1(7, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.mul_s(1, 1, 2);
                    c.cvt_w_s(0, 1);
                    c.swc1(0, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    if c.g[V0][0] != 0u64 {
                        c.lwc1(0, c.g[T2][0] as u32);
                        if event_due(c) {
                            deliver_event_here(c, 0x003a2b30);
                        }
                        continue 'l_3a2b30;
                    } else {
                        'b_3a2bc0: {
                            'b_3a2bb4: {
                                c.cycles += 9;
                                c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x84));
                                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xb0));
                                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xe0));
                                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0xe4));
                                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x50));
                                c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x54));
                                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x80));
                                let t = c.g[T0][0] == 0u64;
                                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0xb4));
                                if t {
                                    break 'b_3a2bb4;
                                } else {
                                    c.cycles += 4;
                                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x844));
                                    call_ptr(c, 0x0038e468, 0x003a2bac)?;
                                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x110));
                                    break 'b_3a2bc0;
                                }
                            }
                            c.cycles += 3;
                            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x844));
                            call_ptr(c, 0x0038e2e8, 0x003a2bbc)?;
                            c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x110));
                            break 'b_3a2bc0;
                        }
                        c.cycles += 2;
                        let t = c.g[RA][0] as u32;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x120));
                        c.pc = t;
                        return Ok(());
                    }
                }
            }
        }
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::game::ealib::seg_2dcae8::tests::oc445_install_fakes;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // ------------------------------------------------------------- text scroll

    // -- 0x003a13e0 cUITextScroll_HandleInput ---------------------------

    use crate::difftest::GAME_GP;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    // ---------------------------------------------------- UIText_Render

    pub(crate) const UTR_THIS: u32 = DATA;

    pub(crate) const UTR_OWNER: u32 = DATA + 0x200;

    pub(crate) const UTR_P1: u32 = DATA + 0x300;

    pub(crate) const UTR_P2: u32 = DATA + 0x380;

    pub(crate) const UTR_OV: u32 = DATA + 0x400;

    pub(crate) const UTR_FONTS: u32 = DATA + 0x480;

    pub(crate) const UTR_FONT: u32 = DATA + 0x500;

    pub(crate) const UTR_GRMAN: u32 = DATA + 0x600;

    pub(crate) const UTR_STATE: u32 = DATA + 0x700;

    pub(crate) const UTR_DRAWER: u32 = DATA + 0x780;

    pub(crate) const UTR_STR: u32 = DATA + 0x800;

    pub(crate) const UTR_LINE_TABLE: u32 = DATA + 0x880;

    pub(crate) const UTR_LINES: u32 = DATA + 0x900;

    pub(crate) const UTR_VT: u32 = DATA + 0x1000;

    pub(crate) const UTR_GLYPHS: u32 = DATA + 0x2000;

    pub(crate) const UTR_BUF: u32 = DATA + 0x3000;

    /// Gate of the allocator/format/free fakes (+4: make the allocation fail).
    pub(crate) const UTR_CTRL: u32 = DATA + 0xf_f000;

    pub(crate) const UTR_MAGIC: u32 = 0x5554_5852;

    pub(crate) static UTR_PREV_NEW: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static UTR_PREV_FMT: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static UTR_PREV_FREE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn utr_fake(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, addr, ra);
        if addr == 0x0031_7e30 && c.pc == ra && c.bus.read32(UTR_CTRL + 4) != 0 {
            c.g[V0][0] = 0;
        }
    }

    pub(crate) fn utr_fake_new(c: &mut Cpu) {
        if c.bus.read32(UTR_CTRL) != UTR_MAGIC {
            return fakes::fall_back(c, &UTR_PREV_NEW, ee::s10::f_00317e30__generated);
        }
        utr_fake(c, 0x0031_7e30)
    }

    pub(crate) fn utr_fake_fmt(c: &mut Cpu) {
        if c.bus.read32(UTR_CTRL) != UTR_MAGIC {
            return fakes::fall_back(c, &UTR_PREV_FMT, ee::s08::f_002c2718__generated);
        }
        utr_fake(c, 0x002c_2718)
    }

    pub(crate) fn utr_fake_free(c: &mut Cpu) {
        if c.bus.read32(UTR_CTRL) != UTR_MAGIC {
            return fakes::fall_back(c, &UTR_PREV_FREE, ee::s10::f_00317e98__generated);
        }
        utr_fake(c, 0x0031_7e98)
    }

    pub(crate) fn utr_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            utr_fake_new,
            &UTR_PREV_NEW,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C2718),
            utr_fake_fmt,
            &UTR_PREV_FMT,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            utr_fake_free,
            &UTR_PREV_FREE,
        );
    }

    /// A short wide string of printable characters.
    pub(crate) fn utr_wide(c: &mut Cpu, r: &mut crate::difftest::Rng, at: u32, max: u32) {
        let n = r.next_u32() % (max + 1);
        for i in 0..n {
            c.bus
                .write16(at + 2 * i, (0x20 + r.next_u32() % 0x5f) as u16);
        }
        c.bus.write16(at + 2 * n, 0);
    }

    /// `UIText_Render` against the generated body: built/unbuilt string
    /// (vtable rebuild), the owner's 'W' override (box widths below 0,
    /// small, and past the 0x400 buffer), missing fonts, the three colour
    /// choices, shadow on/off, 0..3 lines and the formatted multi-line path
    /// (with a failing allocation). Font measuring, alignment and the 'W'
    /// width run real; the print's vtable call, the allocator, the format
    /// and the free are fakes.
    #[test]
    fn ui_text_render_matches() {
        utr_install_fakes();
        check(
            ee::s13::f_003a05e8__generated,
            ui_text_render,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3a_05e8, 6);
                c.pc = 0x003a_05e8;
                c.bus.write32(UTR_CTRL, UTR_MAGIC);
                c.bus.write32(UTR_CTRL + 4, (seed % 5 == 0) as u32);
                for i in 0..8 {
                    c.bus.write32(LOG_RESULTS + 4 * i, UTR_BUF);
                }
                // The formatted buffer holds a short string.
                utr_wide(c, &mut r, UTR_BUF, 4);
                let this = UTR_THIS;
                c.g[A0][0] = sx(this);
                c.f[12] = r.f32(300.0);
                c.f[13] = r.f32(300.0);
                for k in 0..0x30 {
                    c.bus.write32(this + 4 * k, r.next_u32());
                }
                // Rebuild vtable slot 16 (+0x80).
                c.bus.write32(this + 8, UTR_VT);
                c.bus.write16(UTR_VT + 0x80, (r.next_u32() as u16) & 0xfc);
                c.bus.write32(UTR_VT + 0x84, FAKE);
                c.bus.write32(
                    this + 0x50,
                    (0.5 + (r.next_u32() % 4) as f32 * 0.5).to_bits(),
                );
                c.bus.write32(this + 0x54, r.f32(2.0));
                c.bus.write32(this + 0x44, r.f32(200.0));
                c.bus.write32(this + 0x48, r.f32(200.0));
                // Box width: around zero, far past the 0x400 'W's, or small.
                let width = match seed % 7 {
                    0 => r.f32(50.0),
                    1 => 1.0e7f32.to_bits(),
                    _ => ((r.next_u32() % 400) as f32).to_bits(),
                };
                c.bus.write32(this + 0x60, width);
                c.bus.write32(this + 0x5c, UTR_OWNER);
                let lines = match seed % 9 {
                    0 => 0,
                    1 => -1i32 as u32,
                    n => 1 + n % 3,
                };
                c.bus.write32(this + 0xa8, lines);
                c.bus.write32(this + 0xac, UTR_LINE_TABLE);
                let has_str = seed % 11 != 0;
                c.bus
                    .write32(this + 0xb4, if has_str { UTR_STR } else { 0 });
                utr_wide(c, &mut r, UTR_STR, 6);
                for i in 0..4 {
                    let at = UTR_LINES + 0x40 * i;
                    c.bus.write32(UTR_LINE_TABLE + 4 * i, at);
                    utr_wide(c, &mut r, at, 6);
                }
                // Owner -> +0xd0 -> +0x10: the font list and the override flag.
                c.bus.write32(UTR_OWNER + 0xd0, UTR_P1);
                c.bus.write32(UTR_P1 + 0x10, UTR_P2);
                c.bus.write32(UTR_P2 + 8, UTR_FONTS);
                let ov = if seed % 3 == 0 { 0 } else { UTR_OV };
                c.bus.write32(UTR_P2 + 0x10, ov);
                c.bus.write32(UTR_OV, r.next_u32());
                let no_font = seed % 13 == 5;
                for i in 0..4 {
                    c.bus
                        .write32(UTR_FONTS + 12 * i + 0xc, if no_font { 0 } else { UTR_FONT });
                }
                // The font: glyphs ' '..'~', 12 bytes each.
                let font = UTR_FONT;
                for k in 0..0x18 {
                    c.bus.write32(font + 4 * k, r.next_u32());
                }
                c.bus.write32(font + 4, UTR_GLYPHS);
                c.bus.write32(font + 0xc, 0x20);
                c.bus.write32(font + 0x10, 0x7e);
                c.bus.write32(font + 0x14, 6 + r.next_u32() % 20);
                for k in [0x18, 0x1c, 0x20, 0x24, 0x30, 0x34] {
                    c.bus.write32(font + k, r.f32(3.0));
                }
                for g in 0..0x5f {
                    let at = UTR_GLYPHS + 12 * g;
                    for b in 0..12 {
                        c.bus.write8(at + b, (r.next_u32() % 24) as u8);
                    }
                }
                if seed % 17 == 3 {
                    // A zero-width 'W'.
                    c.bus.write8(UTR_GLYPHS + 12 * (0x57 - 0x20) + 8, 0);
                }
                // The graphics manager: draw state and the printer's vtable.
                c.bus.write32(GAME_GP - UI_TEXT_RENDER_GRMAN_GP, UTR_GRMAN);
                c.bus.write32(GAME_GP + 0x2a90, UTR_GRMAN);
                c.bus.write32(UTR_GRMAN + 0xe84, UTR_STATE);
                c.bus.write32(UTR_GRMAN + 0x10d8, UTR_DRAWER);
                c.bus.write32(UTR_STATE + 8, r.next_u32());
                c.bus
                    .write16(UTR_DRAWER + 0x288, (r.next_u32() as u16) & 0xfc);
                c.bus.write32(UTR_DRAWER + 0x28c, FAKE + 0x10);
                c.bus
                    .write32(GAME_GP + UI_TEXT_RENDER_SHADOW_OFS_GP, r.next_u32());
                c.bus
                    .write32(GAME_GP + UI_TEXT_RENDER_SHADOW_OFS_GP + 4, r.next_u32());
            },
        );
    }

    /// Gate word for this module's fakes (its own machine's RAM).
    pub(crate) const OC445_CTRL: u32 = DATA + 0xf_0000;

    pub(crate) const OC445_MAGIC: u32 = 0x0445_c0de;

    /// Count of `new` calls so far.
    pub(crate) const OC445_NEW_COUNT: u32 = OC445_CTRL + 4;

    /// Index of the next `UIScreen_CreateObject` result.
    pub(crate) const OC445_RESULT_NEXT: u32 = OC445_CTRL + 8;

    /// Open this test's fakes (both machines of a comparison get the gate).
    pub(crate) fn oc445_gate(c: &mut Cpu) {
        oc445_install_fakes();
        c.bus.write32(OC445_CTRL, OC445_MAGIC);
        c.bus.write32(OC445_NEW_COUNT, 0);
        c.bus.write32(OC445_RESULT_NEXT, 0);
    }

    pub(crate) const OC445_OBJ: u32 = DATA + 0x1000;

    pub(crate) use crate::game::ui::uiscreen::tests::OC1081_FONT_RESULT;

    pub(crate) use crate::game::ui::uiscreen::tests::oc1081_gate;
    pub(crate) use crate::game::ui::uiscreen::tests::oc1081_vtable;

    pub(crate) use crate::game::ui::uiscreen::tests::OC1081_SELF;
    pub(crate) use crate::game::ui::uiscreen::tests::OC1081_VT;

    pub(crate) const OC1081_FONT: u32 = DATA + 0x6000;

    pub(crate) const OC1081_GRMAN: u32 = DATA + 0x7000;

    pub(crate) const OC1081_STATE: u32 = DATA + 0x9000;

    pub(crate) const OC1081_SCROLLW: u32 = DATA + 0x9400;

    pub(crate) const OC1081_STRS: u32 = DATA + 0x9800;

    /// `cUITextScroll_Render`: with and without the pre-render call, no font,
    /// shadow on or off, selection colour, rows from none to a negative
    /// (wrapped) byte, lines cut by the count, with and without the scroll
    /// bar.
    #[test]
    fn cuitextscroll_render_matches() {
        fakes::covered(
            ee::s13::f_003a1588__generated,
            cuitextscroll_render,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3a1588, 12);
                oc1081_gate(c);
                oc1081_vtable(c, &mut r);
                let me = OC1081_SELF;
                for k in 0..0x40 {
                    c.bus.write32(me + 4 * k, r.next_u32());
                }
                c.bus.write32(me + 8, OC1081_VT);
                // Flags: bit 2 of +0x14 (skip the pre-render call), the layer byte.
                let f14 = (r.next_u32() & !(1 << 2)) | if seed % 3 == 0 { 1 << 2 } else { 0 };
                c.bus.write32(me + 0x14, f14);
                // +0x74: bit 0 selection colouring, bit 3 shadow.
                let f74 = (r.next_u32() & !9)
                    | if seed % 2 == 0 { 1 } else { 0 }
                    | if seed % 5 < 3 { 8 } else { 0 };
                c.bus.write32(me + 0x74, f74);
                c.bus
                    .write32(me + 0x50, (0.5 + (r.next_u32() % 4) as f32 * 0.5).to_bits());
                c.bus
                    .write32(me + 0x54, (0.5 + (r.next_u32() % 4) as f32 * 0.5).to_bits());
                c.bus.write32(me + 0x44, r.f32(200.0));
                c.bus.write32(me + 0x48, r.f32(200.0));
                c.bus.write32(me + 0xcc, r.f32(5.0));
                let height = match seed % 8 {
                    0 => 0.0f32,
                    1 => 3000.0,
                    2 => -50.0,
                    _ => 30.0 + (r.next_u32() % 250) as f32,
                };
                c.bus.write32(me + 0x64, height.to_bits());
                // Lines: top, count and current selection.
                let count = if seed % 10 == 4 {
                    0
                } else {
                    1 + r.next_u32() % 20
                };
                let top = r.next_u32() % 22;
                let cur = if seed % 4 == 1 {
                    top + r.next_u32() % 3
                } else {
                    r.next_u32() % 22
                };
                c.bus.write16(me + CUITEXTSCROLL_TOP, top as u16);
                c.bus.write16(me + CUITEXTSCROLL_COUNT, count as u16);
                c.bus.write16(me + 0xc4, cur as u16);
                c.bus.write32(me + 0xbc, OC1081_STRS);
                for k in 0..0x80 {
                    c.bus.write32(
                        OC1081_STRS + 4 * k,
                        DATA + 0x400 + 0x10 * (r.next_u32() % 40),
                    );
                }
                let scroll = if seed % 3 == 1 { 0 } else { OC1081_SCROLLW };
                c.bus.write32(me + CUITEXTSCROLL_SCROLL, scroll);
                // The font: none, or sizes in a plausible range.
                let font = if seed % 17 == 6 { 0 } else { OC1081_FONT };
                c.bus.write32(OC1081_FONT_RESULT, font);
                c.bus.write32(OC1081_FONT + 0x14, 6 + r.next_u32() % 20);
                c.bus.write32(OC1081_FONT + 0x30, r.f32(3.0));
                c.bus.write32(
                    OC1081_FONT + 0x34,
                    (0.5 + (r.next_u32() % 4) as f32 * 0.5).to_bits(),
                );
                for k in 0..0x30 {
                    c.bus.write32(OC1081_FONT + 0x38 + 4 * k, r.next_u32());
                }
                // The graphics manager and its draw-state word.
                c.bus
                    .write32(crate::difftest::GAME_GP - 0x854, OC1081_GRMAN);
                c.bus.write32(OC1081_GRMAN + 0xe84, OC1081_STATE);
                c.bus.write32(OC1081_STATE + 8, r.next_u32());
                // Floats on the stack the measure fake leaves untouched.
                let frame = c.g[SP][0] as u32 - 0xd0;
                for k in 0..0x30 {
                    c.bus.write32(frame + 4 * k, r.f32(100.0));
                }
                c.g[A0][0] = sx(me);
                c.f[12] = r.f32(100.0);
                c.f[13] = r.f32(100.0);
                c.pc = 0x003a_1588;
            },
        );
    }

    /// A gated fake: with its gate on, it logs the call and returns (the
    /// generated side and the port see the same call); with it off, it runs
    /// what the slot held before.

    /// Gate word of the oc1134 quad fakes (own RAM word, both sides get their own).
    pub(crate) const OC1134_CTRL: u32 = DATA + 0x2e_0000;

    pub(crate) const OC1134_MAGIC: u32 = 0x1134_c0de;

    /// Number of logged draw calls, then the records.
    pub(crate) const OC1134_LOG_N: u32 = OC1134_CTRL + 4;

    pub(crate) const OC1134_LOG: u32 = OC1134_CTRL + 0x100;

    pub(crate) const OC1134_ELEM: u32 = DATA + 0x1000;

    pub(crate) const OC1134_RECT: u32 = DATA + 0x1100;

    pub(crate) const OC1134_COL: u32 = DATA + 0x1200;

    pub(crate) const OC1134_XF: u32 = DATA + 0x1300;

    pub(crate) const OC1134_GRMAN: u32 = DATA + 0x2000;

    pub(crate) const OC1134_DRAWSTATE: u32 = DATA + 0x3000;

    pub(crate) static OC1134_PREV_QUAD: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1134_PREV_ROT: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1134_PREV_QUAD_XF: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1134_PREV_ROT_XF: AtomicUsize = AtomicUsize::new(0);

    /// A gated fake draw call: logs the vertex array, rect, colour and
    /// transform the caller built (the real callees read them), then the usual
    /// fake (which logs the registers and may unwind).
    pub(crate) fn oc1134_fake_draw(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(OC1134_LOG_N);
        c.bus.write32(OC1134_LOG_N, n + 1);
        let p = OC1134_LOG + (n % 8) * 0x200;
        let (a1, a2, a3) = (c.g[A1][0] as u32, c.g[A2][0] as u32, c.g[A3][0] as u32);
        for i in 0..48 {
            let w = c.bus.read32(a1 + 4 * i);
            c.bus.write32(p + 4 * i, w);
        }
        for i in 0..8 {
            let w = c.bus.read32(a2 + 4 * i);
            c.bus.write32(p + 0xc0 + 4 * i, w);
            let w = c.bus.read32(a3 + 4 * i);
            c.bus.write32(p + 0xe0 + 4 * i, w);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
    }

    pub(crate) fn oc1134_fake_quad(c: &mut Cpu) {
        if c.bus.read32(OC1134_CTRL) != OC1134_MAGIC {
            return fakes::fall_back(c, &OC1134_PREV_QUAD, ee::s12::f_0038e118__generated);
        }
        oc1134_fake_draw(c, 0x0038_e118)
    }

    pub(crate) fn oc1134_fake_rot(c: &mut Cpu) {
        if c.bus.read32(OC1134_CTRL) != OC1134_MAGIC {
            return fakes::fall_back(c, &OC1134_PREV_ROT, ee::s12::f_0038e200__generated);
        }
        oc1134_fake_draw(c, 0x0038_e200)
    }

    pub(crate) fn oc1134_fake_quad_xf(c: &mut Cpu) {
        if c.bus.read32(OC1134_CTRL) != OC1134_MAGIC {
            return fakes::fall_back(c, &OC1134_PREV_QUAD_XF, ee::s12::f_0038e2e8__generated);
        }
        oc1134_fake_draw(c, 0x0038_e2e8)
    }

    pub(crate) fn oc1134_fake_rot_xf(c: &mut Cpu) {
        if c.bus.read32(OC1134_CTRL) != OC1134_MAGIC {
            return fakes::fall_back(c, &OC1134_PREV_ROT_XF, ee::s12::f_0038e468__generated);
        }
        oc1134_fake_draw(c, 0x0038_e468)
    }

    pub(crate) fn oc1134_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E118),
            oc1134_fake_quad,
            &OC1134_PREV_QUAD,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E200),
            oc1134_fake_rot,
            &OC1134_PREV_ROT,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E2E8),
            oc1134_fake_quad_xf,
            &OC1134_PREV_QUAD_XF,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E468),
            oc1134_fake_rot_xf,
            &OC1134_PREV_ROT_XF,
        );
    }

    /// Element, rect, colour and transform data for the two sprite draws.
    pub(crate) fn oc1134_sprite_data(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let flt = |r: &mut Rng| {
            if seed % 5 == 0 {
                r.edge_f32()
            } else {
                r.f32(100.0)
            }
        };
        c.bus.write32(OC1134_CTRL, OC1134_MAGIC);
        c.bus.write32(OC1134_LOG_N, 0);
        c.bus.write32(GAME_GP.wrapping_sub(0x854), OC1134_GRMAN);
        c.bus.write32(OC1134_GRMAN + 0xe84, OC1134_DRAWSTATE);
        c.bus.write32(GAME_GP.wrapping_sub(0x844), r.next_u32());
        c.bus.write32(OC1134_ELEM, r.next_u32() & 0xffff);
        for off in [0xc, 0x10, 0x14, 0x18] {
            let v = flt(r);
            c.bus.write32(OC1134_ELEM + off, v);
        }
        for i in 0..4 {
            let v = flt(r);
            c.bus.write32(OC1134_RECT + 4 * i, v);
        }
        for i in 0..9 {
            let v = if i < 4 { r.f32(1.5) } else { r.next_u32() };
            c.bus.write32(OC1134_COL + 4 * i, v);
        }
        for i in 0..4 {
            let v = r.next_u32();
            c.bus.write32(OC1134_XF + 4 * i, v);
        }
        c.g[A0][0] = sx(OC1134_ELEM);
        c.g[A1][0] = sx(OC1134_RECT);
        c.g[A2][0] = sx(OC1134_COL);
    }

    pub(crate) fn oc1134_wipe_setup(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x3a_2220, 1);
        oc1134_install_fakes();
        oc1134_sprite_data(c, &mut r, seed);
        // Flags: bit 2 picks the rotated quad; the other bits and the upper
        // word are noise.
        let noise = if seed % 3 == 0 {
            0
        } else {
            r.next_u32() as u64 & !4
        };
        c.g[A3][0] = noise | if seed % 2 == 0 { 4 } else { 0 };
        let fills = [0.0f32, 0.25, 0.5, 1.0, 1.5, -0.5];
        c.f[12] = if seed % 7 == 0 {
            r.edge_f32()
        } else {
            fills[(seed / 2 % 6) as usize].to_bits()
        };
        c.pc = 0x003a_2220;
        r
    }

    /// `Render2D_DrawWipeQuad`: both quad kinds (flag 4), fill fractions from
    /// below 0 to above 1 and float edge cases; the draw calls unwind at
    /// chosen indices.
    #[test]
    fn render2d_draw_wipe_quad_matches() {
        fakes::covered(
            ee::s13::f_003a2220__generated,
            render2d_draw_wipe_quad,
            300,
            &|c, seed| {
                oc1134_wipe_setup(c, seed);
            },
        );
    }

    pub(crate) fn oc1134_xform_setup(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x3a_2a00, 1);
        oc1134_install_fakes();
        oc1134_sprite_data(c, &mut r, seed);
        c.g[A3][0] = sx(OC1134_XF);
        // Flags (t0): 1 swaps the u pair, 2 swaps the v pair, 4 rotates.
        let noise = if seed % 3 == 0 {
            0
        } else {
            r.next_u32() as u64 & !7
        };
        c.g[T0][0] = noise | (seed / 2 % 8) as u64;
        c.pc = 0x003a_2a00;
        r
    }

    /// `Render2D_DrawSpriteXform`: all eight flag combinations, plain and
    /// rotated quads, random rect, colour, transform; draw calls unwind.
    #[test]
    fn render2d_draw_sprite_xform_matches() {
        fakes::covered(
            ee::s13::f_003a2a00__generated,
            render2d_draw_sprite_xform,
            300,
            &|c, seed| {
                oc1134_xform_setup(c, seed);
            },
        );
    }

    pub(crate) use crate::game::sound::bankmonitor::tests::oc1569_mail;
    pub(crate) use crate::game::sound::bankmonitor::tests::oc1569_mail2;
    pub(crate) use crate::game::sound::bankmonitor::tests::OC1569_CTRL;
    pub(crate) use crate::game::sound::bankmonitor::tests::OC1569_MAGIC;

    /// The fake callee: logs like `fakes::fake_call` (and may unwind), then
    /// applies the forced results unless it unwound.
    pub(crate) fn oc1569_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let (a1, a2) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let forced = c.bus.read32(oc1569_mail(addr));
        let m2 = oc1569_mail2(addr);
        let (w0, w1, w2) = (c.bus.read32(m2), c.bus.read32(m2 + 4), c.bus.read32(m2 + 8));
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        if forced != 0 {
            c.g[V0][0] = sx(forced.wrapping_sub(3));
        }
        if addr == 0x0039_2c60 && w0 != 0 {
            c.f[0] = w0;
        }
        if addr == 0x002a_f2f0 {
            c.bus.write32(a1, w1);
            c.bus.write32(a2, w2);
        }
    }

    macro_rules! oc1569_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1569_CTRL) != OC1569_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc1569_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc1569_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc1569_fakes! {
        (oc1569_fake_3a12d0, OC1569_PREV_3A12D0, ee::s13::OVERRIDE_003A12D0, ee::s13::f_003a12d0__generated, 0x003a_12d0),
        (oc1569_fake_3a1bf8, OC1569_PREV_3A1BF8, ee::s13::OVERRIDE_003A1BF8, ee::s13::f_003a1bf8__generated, 0x003a_1bf8),
        (oc1569_fake_392c60, OC1569_PREV_392C60, ee::s13::OVERRIDE_00392C60, ee::s13::f_00392c60__generated, 0x0039_2c60),
        (oc1569_fake_317e30, OC1569_PREV_317E30, ee::s10::OVERRIDE_00317E30, ee::s10::f_00317e30__generated, 0x0031_7e30),
        (oc1569_fake_317e98, OC1569_PREV_317E98, ee::s10::OVERRIDE_00317E98, ee::s10::f_00317e98__generated, 0x0031_7e98),
        (oc1569_fake_3d5450, OC1569_PREV_3D5450, ee::s14::OVERRIDE_003D5450, ee::s14::f_003d5450__generated, 0x003d_5450),
        (oc1569_fake_3d5290, OC1569_PREV_3D5290, ee::s14::OVERRIDE_003D5290, ee::s14::f_003d5290__generated, 0x003d_5290),
        (oc1569_fake_3d4bb0, OC1569_PREV_3D4BB0, ee::s14::OVERRIDE_003D4BB0, ee::s14::f_003d4bb0__generated, 0x003d_4bb0),
        (oc1569_fake_2af2f0, OC1569_PREV_2AF2F0, ee::s08::OVERRIDE_002AF2F0, ee::s08::f_002af2f0__generated, 0x002a_f2f0),
        (oc1569_fake_3d1658, OC1569_PREV_3D1658, ee::s14::OVERRIDE_003D1658, ee::s14::f_003d1658__generated, 0x003d_1658),
    }
}
