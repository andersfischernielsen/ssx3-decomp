//! `cOVStateHUD1P_Render` (0x1ec3f8), part P4: the wobble, pip, multiplier, banner, collect,
//! panel-row, recovered, hint-fill and money item arms (A17..A26, map 1.3, old body
//! `ovstatehud.rs` L5726..6791) and the second half of the message tail (net-wait countdown,
//! time left, the two HUD indicators; entry 0x1f0bc8, L8818..9375).
//!
//! Every arm takes the render context (`HudRender`, the old frame words 0x320..0x350 and
//! `f25..f29`) and the item (`Item`); only the arms that the old body lets write the context
//! (`banner`, `collect`, `panel_row`, `recovered`, `hint_fill`) take it mutably. The vectors,
//! colours and sizes the old arms kept in their frame (`sp+0x30..0x2ff`) are Rust values; a
//! buffer is lent (`scratch`, written right before the one call that reads it) only where a
//! register-level callee takes a pointer. The element getters, the alignment, the font measure,
//! `sprintf`, the string hash, the wobble text and `FE_FormatMoney` are owned cores and make no
//! guest call. The held callees (`HUD_DrawTextElem(W)`, `HUD_DrawTextLerp`, `HUD_DrawTimeElem`,
//! the pip meter, the position panel, the string table's virtual call) go through the helpers
//! of `hud_render` / [`call`] with every register and stack word the old body set.
//!
//! The tail's epilogue (the render-state pop) belongs to the entry function: `message_tail_b`
//! ends where the old body jumps to 0x1f1068.

use crate::call::Unwound;
use crate::festates_4::hud_get_elem_color_rotated_value;
use crate::festatesskip::hud_draw_wobble_text;
use crate::festatesskip_2::{at, call, gp_float, gp_word, rd, with_stack};
use crate::hud_elements::{
    align_elem_position_value, elem_colour_value, elem_position_value, elem_scale_value,
};
use crate::hud_render::{
    HudRender, Item, Res, TextElem, TextLerp, call_stack, colour_at, draw_elem_sprite,
    draw_text_elem, draw_text_lerp, elem, font_colour, font_offset, font_scale, pulse, set_layer,
    sprintf_text,
};
use crate::messagecenter::format_money;
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use crate::ui_boundaries::str_hash;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;
use ssx3_game_base::font::read_font;
use ssx3_game_base::hud::{HudRiderInfo, read_hud};
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_render::text_draw::measure_text_value;
use ssx3_game_sys::printf::Arg;

const ONE: FpuF32 = FpuF32::ONE;
const ZERO: FpuF32 = FpuF32::ZERO;
/// `2.0f`: the font offset the arms restore.
const TWO: FpuF32 = FpuF32(0x4000_0000);
/// `0.5f`.
const HALF: FpuF32 = FpuF32(0x3f00_0000);
/// `10.0f`: the fade-in rate of the countdown.
const TEN: FpuF32 = FpuF32(0x4120_0000);

// ---------------------------------------------------------------------------------------------
// Callees that stay register-level.

const HUD_DRAW_TIME_ELEM: u32 = 0x001f_16c0;
const HUD_DRAW_TEXT_ELEM_W: u32 = 0x001f_22e8;
const HUD_DRAW_PIP_METER: u32 = 0x0021_f338;
const HUD_DRAW_POSITION_PANEL: u32 = 0x0021_ed48;

/// The indicator flags (`render_flags`; bit 4: the time element, bit 0x80000: the sprite).
/// The time element's alpha is `time_alert_anim_frame`, the sprite's `flash_icon_phase`, the
/// sprite's texture `gen_tex_elem[INDICATOR_TEXTURE]` (`this + 0x4a4`) and the time element's
/// four words `time_hour..time_sec_frac`.
const INDICATOR_TEXTURE: usize = 4;

/// `F & 0x4000000`: the trick-line group of items is drawn.
const FLAG_TRICKS: u64 = 0x400_0000;
/// `F & 0x200`: money instead of the trick name.
const FLAG_MONEY: u64 = 0x200;
/// `F & 0x100`: the money item.
const FLAG_MONEY_ITEM: u64 = 0x100;
/// `F & 0x100000`: the collect text.
const FLAG_COLLECT: u64 = 0x10_0000;
/// `F & 0x200000`: the panel row.
const FLAG_PANEL_ROW: u64 = 0x20_0000;

/// Element table slots (`layout + 0x24 * i`) and the fields of one element.
const ELEM_WOBBLE_END: u32 = 20;
const ELEM_ALIGN_H: u32 = 0x20;
const ELEM_ALIGN_V: u32 = 0x21;
const ELEM_LAYER: u32 = 0x22;
/// The element of the countdown number, its colour at `+0x990`.
const LAYOUT_COUNTDOWN_COLOUR: u32 = 0x990;
/// The indicator sprite's element index.
const ELEM_INDICATOR_SPRITE: u32 = 0x3d;

/// Format strings and texts in `.rodata`/`.data`.
const FMT_MULTIPLIER: u32 = 0x004a_22d8; // "X%s"
const FMT_COUNT: u32 = 0x004a_2138; // "%d"
const FMT_COLLECT: u32 = 0x0046_ebc0; // "Collect +%s"
const TEXT_RECOVERED: u64 = 0x0046_ebd0; // "RECOVERED!"
/// The banner texts of items 28..32 ("BIG AIR" and the four LONG ones).
const BANNERS: [u64; 5] = [
    0x004a_22e0,
    0x0046_eb80,
    0x0046_eb90,
    0x0046_eba0,
    0x0046_ebb0,
];
/// The string-table keys of the net messages.
const KEY_RESUMING: u32 = 0x0046_ec28; // "kT_OVRCMNResumingGame"
const KEY_TIME_LEFT: u32 = 0x0046_ec40; // "TimeLeft"
const KEY_WAIT_PLAYER: u32 = 0x0046_ec58; // "WaitPlayer"

/// `.bss` colours.
const COLOUR_MULTIPLIER: u32 = 0x004c_8608;
const COLOUR_MONEY: u32 = 0x004c_8528;
const COLOUR_TIME_ELEM: u32 = 0x004c_8688;
const COLOUR_SPRITE_DIM: u32 = 0x004c_8788;
const COLOUR_SPRITE_BRIGHT: u32 = 0x004c_87a8;

// ---------------------------------------------------------------------------------------------
// Helpers.

/// Run `f` with `bytes` of scratch below `sp`. The first 0x40 bytes under `sp` stay free: a call
/// made through the outgoing-argument area writes its stack words at `sp + 0..`, which must not
/// land on the scratch.
fn scratch<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> Res<T>) -> Res<T> {
    const OUTGOING: u32 = 0x40;
    with_stack(c, bytes + OUTGOING, |c, base| f(c, base + OUTGOING))
}

/// Lend `text` (NUL-terminated) to `f` as a guest string.
fn with_text<T>(c: &mut Cpu, text: &[u8], f: impl FnOnce(&mut Cpu, u64) -> Res<T>) -> Res<T> {
    let size = (text.len() as u32 + 1 + 0xf) & !0xf;
    scratch(c, size, |c, base| {
        for (i, byte) in text.iter().enumerate() {
            c.sb(base + i as u32, u64::from(*byte));
        }
        c.sb(base + text.len() as u32, 0);
        f(c, sx(base))
    })
}

/// Lend a float vector to `f` (stored at `base + 4 * i`).
fn with_floats<T>(
    c: &mut Cpu,
    lanes: &[FpuF32],
    f: impl FnOnce(&mut Cpu, u64) -> Res<T>,
) -> Res<T> {
    scratch(c, 0x10 * lanes.len().div_ceil(4) as u32, |c, base| {
        for (i, lane) in lanes.iter().enumerate() {
            c.sw(base + 4 * i as u32, u64::from(lane.0));
        }
        f(c, sx(base))
    })
}

/// `font = *(this + 0x42c)`, loaded at the point of use.
fn hud_font(c: &mut Cpu, r: &HudRender) -> u64 {
    read_hud(c, r.this as u32, |h| sx(h.hud_font))
}

/// `font = *(this + 0x428)`: the wide font.
fn wide_font(c: &mut Cpu, r: &HudRender) -> u64 {
    read_hud(c, r.this as u32, |h| sx(h.fe_font))
}

/// The meter's rider panel (`this + 0x48 + 0x8c * m`), read through the typed HUD. The meter
/// index is 0 or 1 whenever an item draws.
fn meter_info<T>(c: &mut Cpu, r: &HudRender, f: impl FnOnce(&HudRiderInfo) -> T) -> T {
    read_hud(c, r.this as u32, |h| f(&h.rider_info[r.m as usize & 1]))
}

/// A plain text element: scale, offset and colour as given, the alignment words 0x7f.
#[allow(clippy::too_many_arguments)]
fn text_line(
    c: &mut Cpu,
    r: &HudRender,
    font: u64,
    idx: u64,
    text: u64,
    scale: Option<[FpuF32; 2]>,
    colour: Option<[FpuF32; 4]>,
) -> Res<()> {
    draw_text_elem(
        c,
        r,
        &TextElem {
            font,
            idx,
            text,
            x: r.m,
            scale,
            offset: None,
            colour,
            align: 0x7f,
            valign: 0x7f,
        },
    )
}

/// `lb` of an element byte, sign-extended into a register.
fn elem_byte(c: &mut Cpu, element: u64, field: u32) -> u64 {
    c.lb(at(element, field))
}

/// The VU0 blend `(b - a) * t + a` of two colours in the rotated lane order. The old body leaves
/// the three vectors in `vf3` (the scaled difference), `vf4` (`a`) and `vf5` (the blend).
fn vu_blend(c: &mut Cpu, a: [FpuF32; 4], b: [FpuF32; 4], t: FpuF32) -> [FpuF32; 4] {
    let lane = |f: FpuF32| VuF32(f.0);
    let a4 = a.map(lane);
    let b4 = b.map(lane);
    let factor = lane(t);
    let mut scaled = [VuF32::ZERO; 4];
    let mut blend = [VuF32::ZERO; 4];
    for i in 0..4 {
        scaled[i] = (b4[i] - a4[i]) * factor;
        blend[i] = scaled[i] + a4[i];
    }
    let vec = |v: [VuF32; 4]| Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    };
    vu0_scratch::set_vf(c, 3, 0b1111, vec(scaled));
    vu0_scratch::set_vf(c, 4, 0b1111, vec(a4));
    vu0_scratch::set_vf(c, 5, 0b1111, vec(blend));
    blend.map(|v| FpuF32(v.0))
}

// ---------------------------------------------------------------------------------------------
// A17: the wobbling trick text (kinds 37, 39 and 40).

/// A17 (kinds 37, 39, 40; gate `F & 0x4000000`): the item's text, drawn character by character
/// with a wobble, sliding from its element (`0x27 -> 0xd`, `0x28 -> 0xe`, else `0x13`) to the
/// element 20 along `t * t`, its colour and scale lerped by `t`.
pub fn wobble(c: &mut Cpu, r: &HudRender, it: &Item, kind: u32) -> Res<()> {
    if r.flags & FLAG_TRICKS == 0 {
        return Ok(());
    }
    let start = elem(
        r,
        match kind {
            0x27 => 0xd,
            0x28 => 0xe,
            _ => 0x13,
        },
    );
    let end = elem(r, ELEM_WOBBLE_END);
    let face = hud_font(c, r);
    font_offset(c, face, ZERO, ZERO);
    let t = it.t;
    let q = t * t;
    let from = elem_position_value(c, start as u32);
    let to = elem_position_value(c, end as u32);
    let face = hud_font(c, r);
    let scale = read_font(c, face as u32, |f| f.scale.map(FpuF32::from_f32));
    let text = it.text as u32;
    let width = measure_text_value(c, face as u32, text, false, scale).1;
    let size = [width, ZERO];
    let unit = [ONE, ONE];
    let (h, v) = (
        elem_byte(c, start, ELEM_ALIGN_H),
        elem_byte(c, start, ELEM_ALIGN_V),
    );
    let a = align_elem_position_value(c, from, size, unit, r.this, r.m, h, v)?;
    let (h, v) = (
        elem_byte(c, end, ELEM_ALIGN_H),
        elem_byte(c, end, ELEM_ALIGN_V),
    );
    let b = align_elem_position_value(c, to, size, unit, r.this, r.m, h, v)?;
    let pen = [(b[0] - a[0]) * q + a[0], (b[1] - a[1]) * q + a[1]];
    let from_colour = hud_get_elem_color_rotated_value(c, start);
    let to_colour = hud_get_elem_color_rotated_value(c, end);
    let blend = vu_blend(c, from_colour, to_colour, t);
    let face = hud_font(c, r);
    font_colour(c, face, [blend[3], blend[0], blend[1], blend[2]]);
    let s0 = elem_scale_value(c, start as u32);
    let s1 = elem_scale_value(c, end as u32);
    let scale = [s0[0] + (s1[0] - s0[0]) * t, s0[1] + (s1[1] - s0[1]) * t];
    font_scale(c, face, scale);
    let layer = elem_byte(c, start, ELEM_LAYER);
    set_layer(c, layer);
    let face = hud_font(c, r);
    hud_draw_wobble_text(c, r.this, it.text, face, t, pen[0], pen[1])?;
    let face = hud_font(c, r);
    font_offset(c, face, TWO, TWO);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// A18, A19: the pips and the multiplier.

/// A18 (gate `F & 0x4000000`): the item's text and the pip meter next to it; the pips pulse
/// while the meter's timer (`meter + 0x70`) has not run out.
pub fn pips(c: &mut Cpu, r: &HudRender, it: &Item) -> Res<()> {
    if r.flags & FLAG_TRICKS == 0 {
        return Ok(());
    }
    let face = hud_font(c, r);
    let timer = meter_info(c, r, |m| {
        FpuF32(m.potential_trick_level_change_anim_frame.to_bits())
    });
    let size = if ZERO.le(timer) {
        let p = pulse(c, timer, -0x562c, -0x5628, -0x5624);
        [p, p]
    } else {
        [ONE, ONE]
    };
    text_line(c, r, face, 0x12, it.text, None, None)?;
    with_floats(c, &size, |c, pointer| {
        call_stack(
            c,
            HUD_DRAW_PIP_METER,
            &[r.this, r.layout, it.count as u64, r.m, 0, pointer],
            &[ONE],
            &[],
        )
        .map(|_| ())
    })
}

/// A19 (gate `F & 0x4000000`): "X<text>", pulsing in its own colour while `t < 1`.
pub fn multiplier(c: &mut Cpu, r: &HudRender, it: &Item) -> Res<()> {
    if r.flags & FLAG_TRICKS == 0 {
        return Ok(());
    }
    let line = sprintf_text(c, FMT_MULTIPLIER, &[Arg::GuestStr(it.text as u32)]);
    let (scale, colour) = if it.t.lt(ONE) {
        let colour = colour_at(c, COLOUR_MULTIPLIER);
        let p = pulse(c, it.t, -0x5620, -0x561c, -0x5618);
        (Some([p, p]), Some(colour))
    } else {
        (None, None)
    };
    let face = hud_font(c, r);
    with_text(c, &line, |c, text| {
        text_line(c, r, face, 0x1c, text, scale, colour)
    })
}

// ---------------------------------------------------------------------------------------------
// A20..A24: the arms that write the context.

/// A20 (kinds 28..32): the banner text the after-items block draws.
pub fn banner(_c: &mut Cpu, r: &mut HudRender, _it: &Item, kind: u32) -> Res<()> {
    r.banner = BANNERS[(kind - 28) as usize];
    Ok(())
}

/// A21: `collect_t = t`, and "Collect +<money>" while the meter's mode (`meter + 0x88`) is 3
/// (gate `F & 0x100000`).
pub fn collect(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
    r.collect_t = it.t;
    if r.flags & FLAG_COLLECT == 0 || meter_info(c, r, |m| m.render_center_area_display) != 3 {
        return Ok(());
    }
    let money = format_money(c, it.value as u64)?;
    let line = sprintf_text(c, FMT_COLLECT, &[Arg::GuestStr(money as u32)]);
    let face = hud_font(c, r);
    let r = &*r;
    with_text(c, &line, |c, text| {
        text_line(c, r, face, 1, text, None, None)
    })
}

/// A22 (gate `F & 0x200000`, skipped for a negative `meter + 0x68`): draws the position panel of
/// each row from `panel_row` (a signed byte) up to `panel_row + count` and leaves the end as the
/// new panel row.
pub fn panel_row(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
    if r.flags & FLAG_PANEL_ROW == 0 {
        return Ok(());
    }
    let level = meter_info(c, r, |m| FpuF32(m.uber_spin_frame.to_bits()));
    if level.lt(ZERO) {
        return Ok(());
    }
    let face = hud_font(c, r);
    font_offset(c, face, ZERO, ZERO);
    let first = i64::from(r.panel_row as u8 as i8);
    let end = i64::from((r.panel_row as u32).wrapping_add(it.count as u32) as i32);
    let k = level - HALF;
    let k = k + k;
    let size = [ONE * k, ONE];
    if first < end {
        let mut row = (r.panel_row as u32) << 24;
        let mut place = first;
        let mut rounds = 0u32;
        loop {
            with_floats(c, &size, |c, size_pointer| {
                with_floats(c, &[ONE, ONE], |c, unit_pointer| {
                    call_stack(
                        c,
                        HUD_DRAW_POSITION_PANEL,
                        &[
                            r.this,
                            r.layout,
                            r.meter,
                            r.m,
                            place as u64,
                            unit_pointer,
                            size_pointer,
                            1,
                        ],
                        &[],
                        &[0],
                    )
                    .map(|_| ())
                })
            })?;
            row = row.wrapping_add(0x0100_0000);
            place = i64::from((row as i32) >> 24);
            if place >= end {
                break;
            }
            rounds += 1;
            if rounds > 256 {
                // A signed byte never reaches an end past 127: the old loop never ended either.
                c.fatal(
                    0x001e_f6a4,
                    "HUD panel row: the row counter never reaches the end",
                );
                return Err(Unwound);
            }
        }
    }
    r.panel_row = sx(end as u32);
    let face = hud_font(c, r);
    font_offset(c, face, TWO, TWO);
    Ok(())
}

/// A23: "RECOVERED!" on the wide font, then the hint timer takes `t`, the recovered flag is set
/// and the hint fill restarts at 1.
pub fn recovered(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
    let face = wide_font(c, r);
    text_line(c, r, face, 0x35, TEXT_RECOVERED, None, None)?;
    r.hint_t = it.t;
    r.recovered = true;
    r.hint_fill = ONE;
    Ok(())
}

/// A24: while the hint timer is negative (no hint running) the fill takes `t` and the timer
/// starts at 0.
pub fn hint_fill(_c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
    if r.hint_t.lt(ZERO) {
        r.hint_fill = it.t;
        r.hint_t = ZERO;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// A25, A26: the money items.

/// A25 (gate `F & 0x100`): the amount as text; pulsing in the money colour once the item's timer
/// (`f27`) is not negative.
pub fn money(c: &mut Cpu, r: &HudRender, it: &Item) -> Res<()> {
    if r.flags & FLAG_MONEY_ITEM == 0 {
        return Ok(());
    }
    let face = hud_font(c, r);
    if r.item24_t.lt(ZERO) {
        let text = format_money(c, it.value as u64)?;
        text_line(c, r, face, 0x38, text, None, None)
    } else {
        let colour = colour_at(c, COLOUR_MONEY);
        let text = format_money(c, it.value as u64)?;
        text_line(
            c,
            r,
            face,
            0x38,
            text,
            Some([r.pulse, r.pulse]),
            Some(colour),
        )
    }
}

/// A26 (gate `F & 0x4000000` and `F & 0x200`): the amount lerped between elements 0x12 and
/// 0x38 by `t`, pulsing in the money colour until `t` reaches the threshold.
pub fn money_lerp(c: &mut Cpu, r: &HudRender, it: &Item) -> Res<()> {
    if r.flags & FLAG_TRICKS == 0 || r.flags & FLAG_MONEY == 0 {
        return Ok(());
    }
    let face = hud_font(c, r);
    font_offset(c, face, ZERO, ZERO);
    let threshold = gp_float(c, -0x5614);
    let (scale, colour) = if threshold.le(it.t) {
        (None, None)
    } else {
        let colour = colour_at(c, COLOUR_MONEY);
        let x = it.t * gp_float(c, -0x5610);
        let p = pulse(c, x, -0x560c, -0x5608, -0x5604);
        (Some([p, p]), Some(colour))
    };
    let text = format_money(c, it.value as u64)?;
    draw_text_lerp(
        c,
        r,
        &TextLerp {
            font: face,
            i1: 0x12,
            i2: 0x38,
            text,
            x: r.m,
            scale,
            t: it.t,
            offset: None,
            colour,
            align: 0x7f,
            valign: 0x7f,
        },
    )?;
    let face = hud_font(c, r);
    font_offset(c, face, TWO, TWO);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The message tail, second half (0x1f0bc8).

/// The localised string of `key` (a string-table key in guest memory): the table's virtual
/// lookup through `APP + 0x8c`, keyed by the string's hash. Answers the text pointer.
fn get_string(c: &mut Cpu, key: u32) -> Res<u64> {
    let app = gp_word(c, -0x848);
    let table = rd(c, app, 0x8c);
    let vtable = rd(c, table, 4);
    let delta = c.lh(at(vtable, 0x20));
    let object = sx(at(table, 0).wrapping_add(delta as u32));
    let hash = str_hash(c, key);
    let lookup = rd(c, vtable, 0x24);
    call(c, lookup as u32, &[object, sx(hash)])
}

/// The network wait's countdown: the seconds left as a number that fades in and out, under the
/// "resuming game" text.
fn resume_countdown(c: &mut Cpu, r: &HudRender, frames: i32) -> Res<()> {
    let seconds = (frames - 1) / 60 + 1;
    let u = FpuF32::from_i32(frames % 60) * gp_float(c, -0x5578);
    let alpha = if u.lt(gp_float(c, -0x5574)) {
        u * TEN
    } else {
        let fade_start = gp_float(c, -0x5570);
        if fade_start.lt(u) {
            ONE - (u - fade_start) * gp_float(c, -0x556c)
        } else {
            ONE
        }
    };
    let mut colour = elem_colour_value(c, (r.layout as u32).wrapping_add(LAYOUT_COUNTDOWN_COLOUR));
    colour[0] = colour[0] * alpha;
    let grow = u * gp_float(c, -0x5568) + gp_float(c, -0x5564);
    let number = sprintf_text(c, FMT_COUNT, &[Arg::Int(seconds as u64)]);
    let text = get_string(c, KEY_RESUMING)?;
    let wide = wide_font(c, r);
    call_stack(
        c,
        HUD_DRAW_TEXT_ELEM_W,
        &[r.this, wide, r.layout, 0x43, text, 0, 0, 0],
        &[],
        &[0, 0, 0x7f, 0x7f],
    )?;
    let wide = wide_font(c, r);
    // The old call at 0x1f0d70 passes x 0 (`t1`), not the meter index.
    with_text(c, &number, |c, text| {
        draw_text_elem(
            c,
            r,
            &TextElem {
                font: wide,
                idx: 0x44,
                text,
                x: 0,
                scale: Some([grow, grow]),
                offset: None,
                colour: Some(colour),
                align: 0x7f,
                valign: 0x7f,
            },
        )
    })
}

/// The time left in the net game as "mm:ss" under "TimeLeft" (or "WaitPlayer" while a listed
/// rider's timer runs and its wait word is set).
fn time_left(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let app = gp_word(c, -0x848);
    let game = rd(c, app, 0x84);
    let ai = c.read_object::<GameModule, _>(game as u32, |g| g.ai);
    let (left, riders) = c.read_object::<Ai, _>(ai, |a| (a.end_of_race_timer, a.riders));
    if left <= 0 {
        return Ok(());
    }
    let seconds = (FpuF32::from_i32(left) * gp_float(c, -0x5560)).to_i32();
    let (minutes, rest) = (seconds / 60, seconds % 60);
    let mut text = get_string(c, KEY_TIME_LEFT)?;
    for rider in riders.into_iter().take(2) {
        let (time, local) = read_rider(c, rider, |r| (r.finish_time.to_bits(), r.is_local));
        if ZERO.le(FpuF32(time)) && local != 0 {
            text = get_string(c, KEY_WAIT_PLAYER)?;
            break;
        }
    }
    let wide = wide_font(c, r);
    call_stack(
        c,
        HUD_DRAW_TEXT_ELEM_W,
        &[r.this, wide, r.layout, 0x47, text, 0, 0, 0],
        &[],
        &[0, 0, 0x7f, 0x7f],
    )?;
    call_stack(
        c,
        HUD_DRAW_TIME_ELEM,
        &[
            r.this,
            0,
            sx(minutes as u32),
            sx(rest as u32),
            0,
            0,
            r.layout,
            0x48,
        ],
        &[],
        &[0, 0, 0, 0],
    )
    .map(|_| ())
}

/// The HUD's two indicators: the time element (flag 4) and the indicator sprite (flag 0x80000).
fn indicators(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let flags = read_hud(c, r.this as u32, |h| sx(h.render_flags));
    if flags & 4 != 0 {
        let alpha = read_hud(c, r.this as u32, |h| {
            FpuF32(h.time_alert_anim_frame.to_bits())
        });
        let colour = colour_at(c, COLOUR_TIME_ELEM);
        let words = read_hud(c, r.this as u32, |h| {
            [h.time_hour, h.time_min, h.time_sec, h.time_sec_frac].map(|w| sx(w as u32))
        });
        let bright = HALF.le(alpha);
        with_floats(c, &colour, |c, pointer| {
            call_stack(
                c,
                HUD_DRAW_TIME_ELEM,
                &[
                    r.this,
                    words[0],
                    words[1],
                    words[2],
                    words[3],
                    (flags >> 3) & 1,
                    r.layout,
                    0x1a,
                ],
                &[],
                &[0, 0, 0, if bright { pointer } else { 0 }],
            )
            .map(|_| ())
        })?;
    }
    let flags = read_hud(c, r.this as u32, |h| sx(h.render_flags));
    if flags & 0x8_0000 == 0 {
        return Ok(());
    }
    let alpha = read_hud(c, r.this as u32, |h| FpuF32(h.flash_icon_phase.to_bits()));
    let colour = if HALF.lt(alpha) {
        colour_at(c, COLOUR_SPRITE_BRIGHT)
    } else {
        colour_at(c, COLOUR_SPRITE_DIM)
    };
    let texture = read_hud(c, r.this as u32, |h| sx(h.gen_tex_elem[INDICATOR_TEXTURE]));
    draw_elem_sprite(c, r, ELEM_INDICATOR_SPRITE, texture, 0, None, Some(colour)).map(|_| ())
}

/// The message tail from 0x1f0bc8 (no message id matched): the network wait's countdown and the
/// time left (only in a net game), then, unless the options are hidden, the two indicators.
/// The render-state pop that follows belongs to the entry function.
pub fn message_tail_b(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let net = gp_word(c, -0x204);
    if net != 0 {
        let frames = rd(c, net, 0x3fc) as i32;
        if frames > 0 {
            resume_countdown(c, r, frames)?;
        }
        time_left(c, r)?;
    }
    if r.options_hidden {
        return Ok(());
    }
    indicators(c, r)
}

// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud_render::tests::{ArmSetup, arm_boundary};

    // Arm-entry tests on the shared kit of `hud_render::tests`: the old body entered at the arm's
    // block with the frame the loop head leaves, against the arm followed by the typed loop end,
    // meter end, message tail and epilogue. The kit runs `HUD_DrawTextElem(W)`, `HUD_DrawTextLerp`,
    // `HUD_DrawWobbleText`, `HUD_AlignElemPos` and `FE_FormatMoney` real on the old side (entries
    // dropped), folds the getters, measures, `sprintf` and `StrHash`, and journals the rest.
    // The context outputs (panel row, recovered, banner) are compared by the kit.
    //
    // Branches reached (the kit's seeds pick them; flags are random so each gate is on and off;
    // `seed % 4 == 3` unwinds one call; `t`, the meter words and the context floats come from
    // the kit's tables): every arm's gate on and off, A17's three kinds (start elements 0x13,
    // 0xd, 0xe), A20's five banners, A22's negative-level skip and loop, A25's plain and pulsing
    // branches (item-24 timer negative or not), A26 above and below the threshold.
    // Not covered by an arm-entry oracle: `hint_t`, `hint_fill` and `collect_t` (the old frame's
    // f26/f28/f29 are restored by its epilogue); the whole-function test covers their readers.
    // The tail (`message_tail_b`) is covered by the kit's `no_arm_entry_boundary` (net object
    // absent) and by E's whole-function test (net frames and time left); it has no entry test of
    // its own because the kit's fixture fixes the net word at zero.

    macro_rules! arm_test {
        ($name:ident, $entry:expr, $kinds:expr, $part:expr, $seeds:expr) => {
            #[test]
            fn $name() {
                static SETUP: ArmSetup = ArmSetup {
                    entry: $entry,
                    kinds: $kinds,
                    after_items: false,
                };
                fn part(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
                    ($part)(c, r, it)
                }
                arm_boundary(&SETUP, part, $seeds);
            }
        };
    }

    arm_test!(
        wobble_arm_boundary,
        0x001e_f084,
        &[37, 39, 40],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| wobble(c, &*r, it, it.kind),
        200
    );
    arm_test!(
        pips_arm_boundary,
        0x001e_f374,
        &[1],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| pips(c, &*r, it),
        160
    );
    arm_test!(
        multiplier_arm_boundary,
        0x001e_f468,
        &[4],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| multiplier(c, &*r, it),
        160
    );
    arm_test!(
        banner_28_arm_boundary,
        0x001e_f5ac,
        &[28],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| banner(c, r, it, it.kind),
        24
    );
    arm_test!(
        banner_29_arm_boundary,
        0x001e_f5c4,
        &[29],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| banner(c, r, it, it.kind),
        24
    );
    arm_test!(
        banner_30_arm_boundary,
        0x001e_f5dc,
        &[30],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| banner(c, r, it, it.kind),
        24
    );
    arm_test!(
        banner_31_arm_boundary,
        0x001e_f5f4,
        &[31],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| banner(c, r, it, it.kind),
        24
    );
    arm_test!(
        banner_32_arm_boundary,
        0x001e_f60c,
        &[32],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| banner(c, r, it, it.kind),
        24
    );
    arm_test!(
        collect_arm_boundary,
        0x001e_f624,
        &[49],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| collect(c, r, it),
        160
    );
    arm_test!(
        panel_row_arm_boundary,
        0x001e_f6a4,
        &[10],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| panel_row(c, r, it),
        256
    );
    arm_test!(
        recovered_arm_boundary,
        0x001e_f7d0,
        &[33],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| recovered(c, r, it),
        64
    );
    arm_test!(
        hint_fill_arm_boundary,
        0x001e_f82c,
        &[11],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| hint_fill(c, r, it),
        32
    );
    arm_test!(
        money_arm_boundary,
        0x001e_f850,
        &[25],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| money(c, &*r, it),
        160
    );
    arm_test!(
        money_lerp_arm_boundary,
        0x001e_f924,
        &[46, 47],
        |c: &mut Cpu, r: &mut HudRender, it: &Item| money_lerp(c, &*r, it),
        160
    );
}
