//! n45 list F, part P2 of the typed `cOVStateHUD1P_Render` (0x1ec3f8): the item arms that draw
//! sprites and lerped text (A5..A12) and the first half of the message tail (the countdown
//! digits, message 8 and "MISSION SUCCESS").
//!
//! | arm | item kinds | old body (`ovstatehud.rs`, `c_ov_state_hud1p_render`) |
//! |---|---|---|
//! | A5 [`wrapped`] | 0 | block 0x1ed8fc |
//! | A6 [`bonus_line`] | 14 | 0x1ed938 (+ shared 0x1ef59c) |
//! | A7 [`time_bonus`] | 41, 42 | 0x1ed990 |
//! | A8 [`bonus_points`] | 43 | 0x1edc6c |
//! | A9..A11 [`style_sprite`] | 44, 51, 50 | 0x1edf30, 0x1ee020, 0x1ee110 |
//! | A12 [`trick_lerp`] | 35, 36 | 0x1ee200 |
//! | [`message_tail_a`] | message 0x50, 8, 0x3a | 0x1f07f0..0x1f0bc4 |
//!
//! Every arm tests its own gate first (the old body jumped to the loop end when it failed) and
//! draws through the helpers of [`crate::hud_render`]. The vectors the old frame held (position,
//! size, scale, colour, the sprintf buffers) are Rust values; a vector a register-level callee
//! reads through a pointer (`HUD_DrawTime`, `HUD_DrawPipMeter`, `HUD_DrawSprite`,
//! `Font_DrawTextCentered`) is written into scratch lent to that one call. Nothing a callee
//! wrote is read back from the stack except through the owned rectangle of
//! [`draw_text_lerp_rect`]. The text of A8 is formatted in Rust (`%d` and `+%d` of one `int`).
//! Cycle charges and the old frame are absent.
//!
//! Floats follow the old op order through [`FpuF32`] (they reach guest memory and callees).

use crate::festatesskip_2::{gp_float, gp_word, rd};
use crate::hud_elements::{
    align_elem_position_value, elem_colour_value, elem_position_value, elem_scale_value,
    elem_size_value,
};
use crate::hud_render::{
    HudRender, Item, Res, TextElem, TextLerp, call_stack, colour_at, draw_elem_sprite,
    draw_text_elem, draw_text_lerp_rect, elem, font_colour, font_offset, font_scale, pulse,
    set_layer,
};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;
use ssx3_game_base::hud::{Hud1P, read_hud};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;

// ---------------------------------------------------------------------------------------------
// What the old body called and read.

const HUD_DRAW_WRAPPED_TEXT: u32 = 0x001f_2aa0;
const HUD_DRAW_TIME: u32 = 0x001f_1840;
const HUD_DRAW_SPRITE: u32 = 0x001f_1190;
const HUD_DRAW_PIP_METER: u32 = 0x0021_f338;
const FONT_DRAW_TEXT_CENTERED: u32 = 0x0039_2908;
const FE_FORMAT_MONEY: u32 = 0x0019_8af0;

/// `cOVStateHUD1P` fields these arms read.
mod hud_at {
    pub const MESSAGE_ID: u32 = 0x3c4;
    /// The money the "mission success" line shows.
    pub const MESSAGE_PARAM: u32 = 0x3c8;
    /// The wide HUD font.
    pub const FONT_WIDE: u32 = 0x428;
    /// The HUD font.
    pub const FONT: u32 = 0x42c;
    /// The countdown digit textures: `DIGIT_TEXTURES + 4 * digit`.
    pub const DIGIT_TEXTURES: u32 = 0x434;
    pub const TEXTURE_IMAGE_12: u32 = 0x498;
    pub const TEXTURE_BONUS_A: u32 = 0x4ac;
    pub const TEXTURE_BONUS_B: u32 = 0x4b0;
    pub const TEXTURE_IMAGE_76: u32 = 0x4f4;
    pub const TEXTURE_IMAGE_78: u32 = 0x4f8;
}

/// The object chain of the countdown: `*(*(APP + 0x84) + 0xc) + 0x1c`.
mod race_at {
    /// `*(APP + 0x84)`: the game module.
    pub const GAME: u32 = 0x84;
}

/// `*(gp - 0x848)`: the application.
const GP_APP: i32 = -0x848;

/// The `MESSAGE_ID` values of the tail.
const MESSAGE_COUNTDOWN: i64 = 0x50;
const MESSAGE_EIGHT: i64 = 8;
const MESSAGE_SUCCESS: i64 = 0x3a;

/// `.bss` colours: the time bonus (kind 41), and the negative / positive points colours.
const COLOUR_TIME: u32 = 0x004c_87e8;
const COLOUR_NEGATIVE: u32 = 0x004c_8888;
const COLOUR_POSITIVE: u32 = 0x004c_88c8;

/// "MISSION SUCCESS" (.rodata).
const TEXT_MISSION_SUCCESS: u64 = 0x0046_ec18;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const TWO: FpuF32 = FpuF32(0x4000_0000);
const TEN: FpuF32 = FpuF32(0x4120_0000);

// ---------------------------------------------------------------------------------------------
// Small helpers.

/// `lw base+offset`, sign-extended.
fn word(c: &mut Cpu, base: u64, offset: u32) -> u64 {
    c.lw((base as u32).wrapping_add(offset))
}

/// The word of the typed HUD at byte offset `offset` (a `hud_at` field), sign-extended like the
/// `lw` it replaces; the guest bytes when no typed HUD lives at `this`.
fn hud_word(c: &mut Cpu, this: u64, offset: u32) -> u64 {
    read_hud(c, this as u32, |h| {
        let value = match offset {
            0x3c4 => h.event_state_hfx as u32,
            0x3c8 => h.event_state_data as u32,
            0x428 => h.fe_font,
            0x42c => h.hud_font,
            0x434..=0x443 => h.countdown_elements[((offset - 0x434) / 4) as usize],
            0x444..=0x45b => h.num_white[((offset - 0x444) / 4) as usize],
            0x45c..=0x46b => h.num_ordinal[((offset - 0x45c) / 4) as usize],
            0x494..=0x4fb => h.gen_tex_elem[((offset - 0x494) / 4) as usize],
            _ => panic!("HUD field at {offset:#x} is not a word these arms read"),
        };
        sx(value)
    })
}

/// `lwc1`-bits of `mEventStateFrame` (`MESSAGE_TIMER`).
fn message_timer(c: &mut Cpu, this: u64) -> FpuF32 {
    read_hud(c, this as u32, |h| FpuF32(h.event_state_frame.to_bits()))
}

/// `mRenderCenterAreaDisplay` of the rider panel `meter` (`this + 0x48 + 0x8c * slot`, `+0x88`):
/// from the typed HUD that holds it, else the guest bytes.
fn center_area_display(c: &mut Cpu, meter: u64) -> i64 {
    let home = (0..2usize).find_map(|slot| {
        let hud = (meter as u32).wrapping_sub(0x48 + 0x8c * slot as u32);
        c.live_object::<Hud1P>(hud).map(|_| (hud, slot))
    });
    match home {
        Some((hud, slot)) => read_hud(c, hud, |h| {
            i64::from(h.rider_info[slot].render_center_area_display)
        }),
        None => word(c, meter, 0x88) as i64,
    }
}

/// A sign-extended `int` as a whole register.
fn int(value: i32) -> u64 {
    value as i64 as u64
}

/// Store floats one after the other at `at`.
fn put(c: &mut Cpu, at: u32, values: &[FpuF32]) {
    for (i, v) in values.iter().enumerate() {
        c.sw(at.wrapping_add(4 * i as u32), u64::from(v.0));
    }
}

/// A guest call with all eight register words (the lanes the old body did not set are zero),
/// the float arguments from `f12` and the stack words at `sp+0, 8, ...`.
fn bridge(c: &mut Cpu, target: u32, regs: [u64; 8], fregs: &[FpuF32], stack: &[u64]) -> Res<u64> {
    call_stack(c, target, &regs, fregs, stack)
}

/// Lend `text` (NUL-terminated) to one callee.
fn lend_text<T>(c: &mut Cpu, text: &[u8], f: impl FnOnce(&mut Cpu, u32) -> Res<T>) -> Res<T> {
    lend(c, text.len() as u32 + 1, |c, at| {
        for (i, byte) in text.iter().enumerate() {
            c.sb(at + i as u32, u64::from(*byte));
        }
        c.sb(at + text.len() as u32, 0);
        f(c, at)
    })
}

/// The squared-sine bounce of the time bonuses: `t < 0.5` (`f22 < 0.5`) pulses `2 * t`, later
/// the factor is 1.
fn bonus_pulse(c: &mut Cpu, t: FpuF32, k1: i32, k2: i32, amp: i32) -> FpuF32 {
    if t.lt(HALF) {
        pulse(c, t + t, k1, k2, amp)
    } else {
        FpuF32::ONE
    }
}

/// The text of a draw at the middle of the aligned sprite's bottom edge: `x = aligned.x +
/// size.x * 0.5`, `y = aligned.y + size.y`.
fn bottom_middle(aligned: [FpuF32; 2], size: [FpuF32; 2]) -> [FpuF32; 2] {
    [aligned[0] + size[0] * HALF, aligned[1] + size[1]]
}

/// A scale times a constant (both lanes).
fn scaled(scale: [FpuF32; 2], k: FpuF32) -> [FpuF32; 2] {
    [scale[0] * k, scale[1] * k]
}

// ---------------------------------------------------------------------------------------------
// A5, A6.

/// A5 (kind 0, 0x1ed8fc): `F & 0x4000`: the item's text, wrapped, in the wide font.
pub fn wrapped(c: &mut Cpu, r: &HudRender, it: &Item) -> Res<()> {
    if r.flags & 0x4000 == 0 {
        return Ok(());
    }
    let font = hud_word(c, r.this, hud_at::FONT_WIDE);
    bridge(
        c,
        HUD_DRAW_WRAPPED_TEXT,
        [r.this, font, r.layout, 0x1d, it.text, r.m, 0, 0],
        &[],
        &[],
    )?;
    Ok(())
}

/// A6 (kind 14, 0x1ed938): one player and `F & 0x4000000`: the item's text (element 0x46) in the
/// wide font.
pub fn bonus_line(c: &mut Cpu, r: &HudRender, it: &Item) -> Res<()> {
    if r.players != 1 || r.flags & 0x400_0000 == 0 {
        return Ok(());
    }
    let font = hud_word(c, r.this, hud_at::FONT_WIDE);
    draw_text_elem(
        c,
        r,
        &TextElem {
            font,
            idx: 0x46,
            text: it.text,
            x: r.m,
            scale: None,
            offset: None,
            colour: None,
            align: 0x7f,
            valign: 0x7f,
        },
    )
}

// ---------------------------------------------------------------------------------------------
// A7, A8.

/// A7 (kinds 41 and 42, 0x1ed990): `F & 4` during the countdown message: the bouncing sprite of
/// the bonus and its time (`h:m:s`, sign flag 4 for a gain, 2 for a loss) at its bottom middle.
pub fn time_bonus(c: &mut Cpu, r: &HudRender, it: &Item, kind: u32) -> Res<()> {
    if r.flags & 4 == 0 {
        return Ok(());
    }
    if hud_word(c, r.this, hud_at::MESSAGE_ID) as i64 != MESSAGE_COUNTDOWN {
        return Ok(());
    }
    let p = bonus_pulse(c, it.t, -0x56b4, -0x56b0, -0x56ac);
    let value = it.value as i32;
    // Kind 42 (0x2a) has its own element and texture and a colour by the sign.
    let (index, texture, colour_at_address) = if kind == 0x2a {
        let texture = hud_word(c, r.this, hud_at::TEXTURE_BONUS_A);
        let colour = if value < 0 {
            COLOUR_NEGATIVE
        } else {
            COLOUR_POSITIVE
        };
        (0x40, texture, colour)
    } else {
        let texture = hud_word(c, r.this, hud_at::TEXTURE_BONUS_B);
        (0x41, texture, COLOUR_TIME)
    };
    let colour = colour_at(c, colour_at_address);
    let (aligned, size, scale) = draw_elem_sprite(c, r, index, texture, r.m, Some(p), None)?;

    let (seconds_total, flag) = if value >= 0 {
        (value, 4u64)
    } else {
        (value.wrapping_neg(), 2u64)
    };
    let (hours, rest) = (seconds_total / 3600, seconds_total % 3600);
    let (minutes, seconds) = (rest / 60, rest % 60);
    let at_text = bottom_middle(aligned, size);
    let k = gp_float(c, -0x56a8);
    let time_scale = scaled(scale, k);
    lend(c, 0x20, |c, place| {
        put(c, place, &at_text);
        put(c, place + 8, &time_scale);
        put(c, place + 0x10, &colour);
        bridge(
            c,
            HUD_DRAW_TIME,
            [
                r.this,
                int(hours),
                int(minutes),
                int(seconds),
                0,
                flag,
                sx(place),
                sx(place + 8),
            ],
            &[],
            &[sx(place + 0x10), 0, u64::MAX, 0],
        )?;
        Ok(())
    })
}

/// A8 (kind 43, 0x1edc6c): `F & 2` during the countdown message: the bouncing sprite and the
/// points (`%d` in the loss colour, `+%d` otherwise) centred on its bottom edge.
pub fn bonus_points(c: &mut Cpu, r: &HudRender, it: &Item) -> Res<()> {
    if r.flags & 2 == 0 {
        return Ok(());
    }
    if hud_word(c, r.this, hud_at::MESSAGE_ID) as i64 != MESSAGE_COUNTDOWN {
        return Ok(());
    }
    let p = bonus_pulse(c, it.t, -0x56a4, -0x56a0, -0x569c);
    let texture = hud_word(c, r.this, hud_at::TEXTURE_BONUS_A);
    let (aligned, size, scale) = draw_elem_sprite(c, r, 0x40, texture, r.m, Some(p), None)?;

    let [x, y] = bottom_middle(aligned, size);
    let k = gp_float(c, -0x5698);
    let text_scale = scaled(scale, k);
    let value = it.value as i32;
    let (colour_address, text) = if value < 0 {
        (COLOUR_POSITIVE, format!("{value}"))
    } else {
        (COLOUR_NEGATIVE, format!("+{value}"))
    };
    let colour = colour_at(c, colour_address);

    let font = hud_word(c, r.this, hud_at::FONT);
    font_scale(c, font, text_scale);
    let font = hud_word(c, r.this, hud_at::FONT);
    font_colour(c, font, colour);
    let font = hud_word(c, r.this, hud_at::FONT);
    lend_text(c, text.as_bytes(), |c, at| {
        bridge(
            c,
            FONT_DRAW_TEXT_CENTERED,
            [font, sx(at), 0, 0, 0, 0, 0, 0],
            &[x, y],
            &[],
        )
        .map(|_| ())
    })?;
    let font = hud_word(c, r.this, hud_at::FONT);
    font_scale(c, font, [FpuF32::ONE, FpuF32::ONE]);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// A9..A11, A12.

/// A9 (kind 44), A10 (kind 51) and A11 (kind 50): `F & 0x100000` and the meter's style: one
/// standard sprite (element, texture) at its place.
pub fn style_sprite(c: &mut Cpu, r: &HudRender, _it: &Item, kind: u32) -> Res<()> {
    let (style, index, texture_offset) = match kind {
        44 => (6, 12, hud_at::TEXTURE_IMAGE_12),
        51 => (4, 78, hud_at::TEXTURE_IMAGE_78),
        50 => (5, 76, hud_at::TEXTURE_IMAGE_76),
        _ => {
            (c.hooks.fatal)(
                c,
                0x001e_df30,
                "HUD style sprite: item kind is not 44, 50 or 51",
            );
            return Err(crate::call::Unwound);
        }
    };
    if r.flags & 0x10_0000 == 0 {
        return Ok(());
    }
    if center_area_display(c, r.meter) != style {
        return Ok(());
    }
    let texture = hud_word(c, r.this, texture_offset);
    draw_elem_sprite(c, r, index, texture, r.m, None, None)?;
    Ok(())
}

/// A12 (kinds 35 and 36, 0x1ee200): `F & 0x4000000` and not `F & 0x200`: the item's text lerped
/// in (element 0x15, or 0x16 for kind 36; a bouncing scale and the lerp colour before
/// `t = 0.207`), then the pips on the rectangle the text took.
pub fn trick_lerp(c: &mut Cpu, r: &HudRender, it: &Item, kind: u32) -> Res<()> {
    if r.flags & 0x400_0000 == 0 || r.flags & 0x200 != 0 {
        return Ok(());
    }
    let font = hud_word(c, r.this, hud_at::FONT);
    font_offset(c, font, FpuF32::ZERO, FpuF32::ZERO);
    let second = kind == 0x24;
    let first_index = if second { 0x16 } else { 0x15 };
    let from = gp_float(c, -0x5694);
    let mut p = FpuF32::ONE;
    let rect = if from.le(it.t) {
        let font = hud_word(c, r.this, hud_at::FONT);
        draw_text_lerp_rect(
            c,
            r,
            &TextLerp {
                font,
                i1: first_index,
                i2: 0x11,
                text: it.text,
                x: r.m,
                scale: None,
                t: it.t,
                offset: None,
                colour: None,
                align: 0x7f,
                valign: 0x7f,
            },
        )?
    } else {
        let x = it.t * gp_float(c, -0x5690);
        p = pulse(c, x, -0x568c, -0x5688, -0x5684);
        let colour = colour_at(c, if second { 0x004c_8548 } else { 0x004c_8528 });
        let font = hud_word(c, r.this, hud_at::FONT);
        draw_text_lerp_rect(
            c,
            r,
            &TextLerp {
                font,
                i1: first_index,
                i2: 0x11,
                text: it.text,
                x: r.m,
                scale: Some([p, p]),
                t: it.t,
                offset: None,
                colour: Some(colour),
                align: 0x7f,
                valign: 0x7f,
            },
        )?
    };

    // The pip meter's alpha: 0 past `t = 1`, `1 - t` while `0 < t`, else 1.
    let alpha = if FpuF32::ONE.lt(it.t) {
        FpuF32::ZERO
    } else if FpuF32::ZERO.lt(it.t) {
        FpuF32::ONE - it.t
    } else {
        FpuF32::ONE
    };
    let centre = [rect[0] + rect[2] * HALF, rect[1] + rect[3] * HALF];
    lend(c, 0x10, |c, place| -> Res<()> {
        put(c, place, &centre);
        put(c, place + 8, &[p, p]);
        bridge(
            c,
            HUD_DRAW_PIP_METER,
            [
                r.this,
                r.layout,
                it.count as u64,
                r.m,
                sx(place),
                sx(place + 8),
                0,
                0,
            ],
            &[alpha],
            &[],
        )?;
        Ok(())
    })?;
    let font = hud_word(c, r.this, hud_at::FONT);
    font_offset(c, font, TWO, TWO);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The message tail (first half).

/// The sprite of the countdown digits and of message 8: element `index`, its position, its size
/// (of `texture`) times `size_factor`, its scale, alignment to `this` with screen 0, the element
/// colour with the first lane set to `alpha`, the layer, `HUD_DrawSprite`.
fn faded_sprite(
    c: &mut Cpu,
    r: &HudRender,
    index: u32,
    texture: u64,
    size_factor: FpuF32,
    alpha: FpuF32,
) -> Res<()> {
    let element = elem(r, index) as u32;
    let position = elem_position_value(c, element);
    let size = elem_size_value(c, element, texture as u32);
    let scale = elem_scale_value(c, element);
    let size = [size[0] * size_factor, size[1] * size_factor];
    let horizontal = c.lb(element.wrapping_add(0x20));
    let vertical = c.lb(element.wrapping_add(0x21));
    let aligned =
        align_elem_position_value(c, position, size, scale, r.this, 0, horizontal, vertical)?;
    let mut colour = elem_colour_value(c, element);
    colour[0] = alpha;
    let layer = c.lb(element.wrapping_add(0x22));
    set_layer(c, layer);
    lend(c, 0x30, |c, place| {
        put(c, place, &aligned);
        put(c, place + 8, &size);
        put(c, place + 0x10, &scale);
        put(c, place + 0x20, &colour);
        bridge(
            c,
            HUD_DRAW_SPRITE,
            [
                r.this,
                texture,
                sx(place),
                sx(place + 8),
                sx(place + 0x10),
                sx(place + 0x20),
                0,
                0,
            ],
            &[],
            &[],
        )?;
        Ok(())
    })
}

/// The tail of the render function up to the network wait (old 0x1f07ec..0x1f0bc4): on
/// `MESSAGE_ID` 0x50 the countdown digit, on 8 its sprite, on 0x3a "MISSION SUCCESS" and the
/// money, else nothing.
pub fn message_tail_a(c: &mut Cpu, r: &HudRender) -> Res<()> {
    match hud_word(c, r.this, hud_at::MESSAGE_ID) as i64 {
        MESSAGE_COUNTDOWN => countdown(c, r),
        MESSAGE_EIGHT => message_eight(c, r),
        MESSAGE_SUCCESS => mission_success(c, r),
        _ => Ok(()),
    }
}

/// Message 0x50 (old 0x1f0a38): while frames are left, the digit of the seconds left (rounded
/// up) that fades in over the first tenth of a second and out over the last 0.4.
fn countdown(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let app = gp_word(c, GP_APP);
    let game = rd(c, app, race_at::GAME);
    let race = c.read_object::<GameModule, _>(game as u32, |g| g.ai);
    let frames = i64::from(c.read_object::<Ai, _>(race, |a| a.countdown_ticks_left));
    if frames <= 0 {
        return Ok(());
    }
    let frames = frames as i32;
    let (whole, rest) = (frames / 60, frames % 60);
    let digit = whole + i32::from(rest > 0);
    let u = FpuF32::from_i32(rest) * gp_float(c, -0x5590);
    let fade_in = gp_float(c, -0x558c);
    let alpha = if u.lt(fade_in) {
        u * TEN
    } else {
        let fade_from = gp_float(c, -0x5588);
        if fade_from.lt(u) {
            FpuF32::ONE - (u - fade_from) * gp_float(c, -0x5584)
        } else {
            FpuF32::ONE
        }
    };
    let texture = hud_word(
        c,
        r.this,
        hud_at::DIGIT_TEXTURES.wrapping_add((int(digit) as u32) << 2),
    );
    let grow = u * gp_float(c, -0x5580) + gp_float(c, -0x557c);
    faded_sprite(c, r, (digit + 8) as u32, texture, grow, alpha)
}

/// Message 8 (old 0x1f0814): element 8 with `hud + 0x434`, grown and faded with the timer.
fn message_eight(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let texture = hud_word(c, r.this, hud_at::DIGIT_TEXTURES);
    let from = gp_float(c, -0x55a8);
    let timer = message_timer(c, r.this);
    let grow = timer * from + gp_float(c, -0x55a4);
    let timer = message_timer(c, r.this);
    let alpha = FpuF32::ONE - (timer - from) * gp_float(c, -0x55a0);
    faded_sprite(c, r, 8, texture, grow, alpha)
}

/// Message 0x3a (old 0x1f0928): "MISSION SUCCESS" (element 0x3a) and, with money, its amount
/// (element 0x3b), grown with the timer and faded after 0.6.
fn mission_success(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let timer = message_timer(c, r.this);
    let from = gp_float(c, -0x559c);
    let mut alpha = FpuF32::ONE;
    if from.lt(timer) {
        alpha = FpuF32::ONE - (timer - from) * gp_float(c, -0x5598);
    }
    let grow = timer * from + gp_float(c, -0x5594);
    let mut colour = elem_colour_value(c, elem(r, 0x3a) as u32);
    colour[0] = colour[0] * alpha;
    let font = hud_word(c, r.this, hud_at::FONT);
    draw_text_elem(
        c,
        r,
        &TextElem {
            font,
            idx: 0x3a,
            text: TEXT_MISSION_SUCCESS,
            x: 0,
            scale: Some([grow, grow]),
            offset: None,
            colour: Some(colour),
            align: 0x7f,
            valign: 0x7f,
        },
    )?;
    let money = hud_word(c, r.this, hud_at::MESSAGE_PARAM);
    if (money as i64) <= 0 {
        return Ok(());
    }
    let mut colour = elem_colour_value(c, elem(r, 0x3b) as u32);
    colour[0] = colour[0] * alpha;
    let text = bridge(c, FE_FORMAT_MONEY, [money, 0, 0, 0, 0, 0, 0, 0], &[], &[])?;
    let font = hud_word(c, r.this, hud_at::FONT);
    draw_text_elem(
        c,
        r,
        &TextElem {
            font,
            idx: 0x3b,
            text,
            x: 0,
            scale: Some([grow, grow]),
            offset: None,
            colour: Some(colour),
            align: 0x7f,
            valign: 0x7f,
        },
    )
}

// Boundary tests, on the shared arm kit of `hud_render::tests` (`ArmSetup`, `fixture`,
// `arm_boundary`): the old body (`f_001ec3f8__generated`) is entered at the arm's block with the
// frame the loop head leaves, against the arm followed by `after_arm` on the typed side. The
// kit's fixture fixes `MESSAGE_ID` to 0, so A7, A8 and the tail (which draw only during messages
// 0x50, 8 and 0x3a) run through `run_with_message`: the same fixture and the same map as the
// kit's, with the message id set afterwards (the kit's `map`/`SKIP` are private, so they are
// repeated here).
//
// Branches reached (seeds pick them): the gate bits of `F` (random), kinds 35 and 36, 41 and 42,
// meter styles of the style sprites, item progress over the arms' thresholds, values of both
// signs, the message ids 0x50, 8, 0x3a and others with the countdown frames and money of the
// kit's world, unwinds after call `(seed / 4) % 12` for `seed % 4 == 3`.
// Not reached: the `style_sprite` halt for a foreign kind.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use crate::hud_render::tests::{
        ArmFn, ArmSetup, FRAME, THIS, arm_boundary, context_from_frame, fixture, sane_layouts,
        vfprintf_float_table,
    };
    use crate::hud_render::{after_arm, hud};
    use ssx3_ee_rt::cpu::reg::SP;
    use std::cell::Cell;

    macro_rules! kit_test {
        ($name:ident, $entry:expr, $kinds:expr, $seeds:expr, $arm:expr $(,)?) => {
            #[test]
            fn $name() {
                static SETUP: ArmSetup = ArmSetup {
                    entry: $entry,
                    kinds: $kinds,
                    after_items: false,
                };
                fn part(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
                    let arm: fn(&mut Cpu, &HudRender, &Item) -> Res<()> = $arm;
                    arm(c, r, it)
                }
                arm_boundary(&SETUP, part, $seeds);
            }
        };
    }

    kit_test!(
        wrapped_boundary,
        0x001e_d8fc,
        &[0],
        96,
        |c: &mut Cpu, r: &HudRender, it: &Item| wrapped(c, r, it),
    );
    kit_test!(
        bonus_line_boundary,
        0x001e_d938,
        &[14],
        96,
        |c: &mut Cpu, r: &HudRender, it: &Item| bonus_line(c, r, it),
    );
    kit_test!(
        style_sprite_44_boundary,
        0x001e_df30,
        &[44],
        96,
        |c: &mut Cpu, r: &HudRender, it: &Item| style_sprite(c, r, it, 44),
    );
    kit_test!(
        style_sprite_51_boundary,
        0x001e_e020,
        &[51],
        96,
        |c: &mut Cpu, r: &HudRender, it: &Item| style_sprite(c, r, it, 51),
    );
    kit_test!(
        style_sprite_50_boundary,
        0x001e_e110,
        &[50],
        96,
        |c: &mut Cpu, r: &HudRender, it: &Item| style_sprite(c, r, it, 50),
    );
    kit_test!(
        trick_lerp_boundary,
        0x001e_e200,
        &[35, 36],
        192,
        |c: &mut Cpu, r: &HudRender, it: &Item| trick_lerp(c, r, it, it.kind),
    );

    thread_local! {
        static RUN: Cell<Option<(&'static ArmSetup, ArmFn, &'static [u32])>> =
            const { Cell::new(None) };
    }

    /// The real-run entries of the kit's fixture leave the comparison (`HUD_AlignElemPos`, the
    /// text and wrapped-text draws, `HUD_DrawWobbleText`, `FE_FormatMoney`); the callees that take
    /// no floats get `f12`/`f13` residue cleared.
    fn map(_: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        if matches!(
            target,
            0x001f_10f8
                | 0x001f_1b30
                | 0x001f_22e8
                | 0x001f_1e28
                | 0x001f_2aa0
                | 0x001f_2db0
                | 0x001f_14b0
                | 0x0019_8af0
        ) {
            return fakes::Map::Drop(0);
        }
        let floats = matches!(
            target,
            0x0039_1cb0
                | 0x0039_1e30
                | 0x0039_2908
                | 0x0021_e7e0
                | 0x0021_e750
                | 0x0021_e7a8
                | 0x0021_d1a0
                | 0x0021_d9a0
                | 0x0021_f338
                | 0x0021_f9b0
                | 0x0020_eda0
                | 0x0020_fb40
                | 0x0022_0ad0
        );
        if floats {
            fakes::Map::Keep
        } else {
            let mut args = *call;
            args[5] = 0;
            args[6] = 0;
            fakes::Map::As(args)
        }
    }

    const SKIP: [std::ops::Range<u32>; 1] = [difftest::SP - 0x4000..difftest::SP - 0x1000];

    /// The kit's arm-entry boundary with `MESSAGE_ID` set from `ids` after the fixture.
    fn run_with_message(setup: &'static ArmSetup, part: ArmFn, ids: &'static [u32], seeds: u32) {
        RUN.with(|a| a.set(Some((setup, part, ids))));
        fn old(c: &mut Cpu) {
            let (setup, _, _) = RUN.with(|a| a.get()).expect("test set up");
            c.g[SP][0] = sx(FRAME);
            c.pc = setup.entry;
            ssx3_ee::s04::f_001ec3f8__generated(c);
        }
        fn typed(c: &mut Cpu) {
            let (_, part, _) = RUN.with(|a| a.get()).expect("test set up");
            let (mut r, it) = context_from_frame(c);
            if part(c, &mut r, &it)
                .and_then(|()| after_arm(c, &mut r, &it))
                .is_ok()
            {
                c.pc = difftest::RA;
            }
        }
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                fixture(c, seed, setup);
                if setup.entry == 0x001e_fac0 {
                    // The tail's texts: "MISSION SUCCESS" and the money format of
                    // `FE_FormatMoney` (with the C library state of its `sprintf`); on hash
                    // words the typed text draw halts on the unterminated text.
                    difftest::c_library(c);
                    difftest::put_c_str(c, TEXT_MISSION_SUCCESS as u32, "MISSION SUCCESS");
                    difftest::put_c_str(c, 0x004a_12c0, "%d");
                    vfprintf_float_table(c);
                    sane_layouts(c, seed);
                }
                let id = ids[(seed as usize * 5 + 1) % ids.len()];
                c.bus.write32(THIS + hud::MESSAGE_ID, id);
            },
            map,
            &SKIP,
        );
    }

    #[test]
    fn time_bonus_boundary() {
        static SETUP: ArmSetup = ArmSetup {
            entry: 0x001e_d990,
            kinds: &[41, 42],
            after_items: false,
        };
        fn part(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
            time_bonus(c, r, it, it.kind)
        }
        run_with_message(&SETUP, part, &[0x50, 0x50, 0x50, 0, 8], 192);
    }

    #[test]
    fn bonus_points_boundary() {
        static SETUP: ArmSetup = ArmSetup {
            entry: 0x001e_dc6c,
            kinds: &[43],
            after_items: false,
        };
        fn part(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
            bonus_points(c, r, it)
        }
        run_with_message(&SETUP, part, &[0x50, 0x50, 0x50, 0, 0x3a], 160);
    }

    /// The tail alone: the loop end of a kind without an arm, then the message switch.
    #[test]
    fn message_tail_a_boundary() {
        static SETUP: ArmSetup = ArmSetup {
            entry: 0x001e_fac0,
            kinds: &[9],
            after_items: false,
        };
        fn part(_: &mut Cpu, _: &mut HudRender, _: &Item) -> Res<()> {
            Ok(())
        }
        run_with_message(&SETUP, part, &[0x50, 0x50, 8, 0x3a, 0x3a, 0, 1], 192);
    }
}
