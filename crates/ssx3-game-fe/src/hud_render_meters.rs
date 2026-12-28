//! n45 list F, part P1 of the typed `cOVStateHUD1P_Render` (0x1ec3f8): the item arms that draw the
//! meter bars (A1/A2, items 5 and 6), the score block (A3, item 7: the points, the leaderboard,
//! the goal and the opponent's lead) and the position-panel burst (A4, item 8). The entry
//! (`hud_render.rs`) owns the context ([`HudRender`], [`Item`]) and the shared helpers; these
//! functions are the item loop's `match` arms, each with its gate (the arm draws nothing when its
//! flag test fails, as the old body jumped to the loop end).
//!
//! The old arms kept their vectors, colours, text buffers and the name/ordinal rows in the
//! render function's stack frame; here they are Rust values. A vector a register-level callee
//! reads through a pointer (the meter bar's colour, the rectangle's position/size/colour, the
//! panel's two scales, the text of a draw) is written into scratch lent to that one call
//! ([`lend`]); nothing a callee writes is read back. `sprintf` of `%d` / `+%d` / `GOAL: %d`,
//! `strcpy` of a three-letter name and `Font_MeasureText` of a one-letter ordinal are owned
//! (`format!`, a byte copy, `text_draw::measure_bytes_value`). Calls into code that is still
//! register-level go through [`call_stack`] / [`draw_text_elem`] with the registers the old body
//! set. Floats go through `FpuF32`. Cycle charges, saved registers and the old frame are absent.

use crate::call::Unwound;
use crate::festatesskip_2 as sk;
use crate::hud_elements::{elem_colour_value, elem_position_value, elem_scale_value};
use crate::hud_render::{
    HudRender, Item, Res, TextElem, call_stack, colour_at, draw_text_elem, elem, font_colour,
    font_offset, font_scale, lerp_colour, pulse, set_layer,
};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;
use ssx3_game_base::font::read_font;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::hud::{Hud1P, read_hud};
use ssx3_game_base::race::{Ai, GameModule, read_metrix, read_rider};
use ssx3_game_base::wscript_state::{read_wscript_man, the_wscript_man};
use ssx3_game_render::text_draw::measure_bytes_value;

// ---------------------------------------------------------------------------------------------
// The register-level callees these arms reach.

pub const HUD_DRAW_METER_BAR: u32 = 0x0021_d1a0;
pub const HUD_DRAW_RECT: u32 = 0x001f_1338;
pub const HUD_DRAW_POSITION_PANEL: u32 = 0x0021_ed48;
pub const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;
pub const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
pub const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
pub const BE_GET_RIDER_DISPLAY_NAME: u32 = 0x0014_ee58;

/// `.rodata`: the three ordinal suffix pointers ("ST", "ND", "RD") and the opponent label.
pub const SUFFIX_TABLE: u32 = 0x0046_eb40;
pub const OPPONENT_LABEL: u64 = 0x0046_eb60;

/// `.bss` colour constants the arms pick from.
pub mod colours {
    pub const METER_GLOW: u32 = 0x004c_84a8;
    pub const BAR_LOW: u32 = 0x004c_84c8;
    pub const BAR_MID: u32 = 0x004c_84e8;
    pub const BAR_HIGH: u32 = 0x004c_8508;
    pub const SCORE_PULSE: u32 = 0x004c_8528;
    pub const LEADERBOARD_ROW: u32 = 0x004c_8628;
    pub const GOAL: u32 = 0x004c_8708;
    pub const LEAD_BEHIND_FAR: u32 = 0x004c_8888;
    pub const LEAD_BEHIND: u32 = 0x004c_88a8;
    pub const LEAD_AHEAD: u32 = 0x004c_88c8;
}

/// `cOVStateHUD1P` fields these arms read (the HUD font, the leaderboard rows, the row's tail).
mod hud {
    pub const FONT: u32 = 0x42c;
}

/// The three leaderboard rows (0x18 bytes each, from `this + 0x3dc`).
mod row {
    pub const BASE: u32 = 0x3dc;
    pub const STRIDE: u32 = 0x18;
    pub const COUNT: u32 = 3;
}

/// `HUDMeter` fields (`this + 0x48 + M * 0x8c`).
mod meter_at {
    /// 0 or 1: which player the opponent is not.
    pub const SIDE: u32 = 0x04;
    /// The glow fill (negative: no glow).
    pub const GLOW: u32 = 0x64;
    /// Nonzero: the goal text gets its colour.
    pub const GOAL_COLOURED: u32 = 0x74;
    /// The goal text's pulse timer (positive: pulsing).
    pub const GOAL_PULSE: u32 = 0x78;
    /// Points added to the item's value.
    pub const BONUS: u32 = 0x7c;
}

/// `HudElemDef` layer byte.
const ELEM_LAYER: u32 = 0x22;

/// Item 7 shows the score when either of these flags is set; the rest of its blocks have their own.
const F_SCORE: u64 = 0x402;
const F_SCORE_FROM_SCRIPT: u64 = 0x400;
const F_LEADERBOARD: u64 = 0x10;
const F_GOAL: u64 = 0x20;
const F_OPPONENT: u64 = 0x8000001;
/// Items 5, 6 and 8 draw only with this flag.
const F_METERS: u64 = 0x200000;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const TWO: FpuF32 = FpuF32(0x4000_0000);
const ONE: FpuF32 = FpuF32::ONE;

// ---------------------------------------------------------------------------------------------
// Helpers.

/// Stop with a message: a state the old body never reached.
fn halt(c: &mut Cpu, pc: u32, message: &str) -> Res<()> {
    (c.hooks.fatal)(c, pc, message);
    Err(Unwound)
}

/// The outgoing-argument room a lent buffer leaves at the bottom of the scratch (a call made
/// while a buffer is lent writes its stack arguments at `sp + 0 ..`).
const OUTGOING: u32 = 0x40;

/// Runs `f` with `bytes` of scratch (16-byte aligned) lent for the call it makes; the callee's
/// stack arguments go below it.
fn lend<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> Res<T>) -> Res<T> {
    sk::with_stack(c, bytes + OUTGOING, |c, base| f(c, base + OUTGOING))
}

/// Lends the floats `lanes` back to back; `f` gets the buffer's address.
fn lend_floats<T>(
    c: &mut Cpu,
    lanes: &[FpuF32],
    f: impl FnOnce(&mut Cpu, u32) -> Res<T>,
) -> Res<T> {
    let bytes = (4 * lanes.len() as u32 + 0xf) & !0xf;
    lend(c, bytes, |c, at| {
        for (i, lane) in lanes.iter().enumerate() {
            c.sw(at.wrapping_add(4 * i as u32), u64::from(lane.0));
        }
        f(c, at)
    })
}

/// Lends `text` as a NUL-terminated string; `f` gets its address (a whole register).
fn lend_text<T>(c: &mut Cpu, text: &[u8], f: impl FnOnce(&mut Cpu, u64) -> Res<T>) -> Res<T> {
    let bytes = (text.len() as u32 + 1 + 0xf) & !0xf;
    lend(c, bytes, |c, at| {
        for (i, byte) in text.iter().enumerate() {
            c.sb(at.wrapping_add(i as u32), u64::from(*byte));
        }
        c.sb(at.wrapping_add(text.len() as u32), 0);
        f(c, sx(at))
    })
}

/// The HUD font (`this + 0x42c`, `mpHUDFont`), read where the old body loaded it.
fn font_of(c: &mut Cpu, this: u64) -> u64 {
    debug_assert_eq!(hud::FONT, Hud1P::HUD_FONT);
    read_hud(c, this as u32, |h| sx(h.hud_font))
}

/// The slot of `meter` when it is `this`'s `rider_info[slot]` (`this + 0x48 + 0x8c * slot`); `None`
/// for a meter anywhere else (its words are guest bytes). `read_hud` itself falls back to the
/// bytes when no typed HUD lives at `this`.
fn meter_slot(this: u64, meter: u64) -> Option<usize> {
    (0..2usize)
        .find(|&slot| (meter as u32) == (this as u32).wrapping_add(0x48 + 0x8c * slot as u32))
}

/// `meter.player_id` (`+0x04`, `lw`).
fn meter_side(c: &mut Cpu, r: &HudRender) -> u64 {
    match meter_slot(r.this, r.meter) {
        Some(slot) => read_hud(
            c,
            r.this as u32,
            |h| sx(h.rider_info[slot].player_id as u32),
        ),
        None => c.lw(sk::at(r.meter, meter_at::SIDE)),
    }
}

/// `meter.uber_glow_frame` (`+0x64`, `lwc1`): the glow fill.
fn meter_glow(c: &mut Cpu, r: &HudRender) -> FpuF32 {
    match meter_slot(r.this, r.meter) {
        Some(slot) => read_hud(c, r.this as u32, |h| {
            FpuF32(h.rider_info[slot].uber_glow_frame.to_bits())
        }),
        None => sk::rdf(c, r.meter, meter_at::GLOW),
    }
}

/// `meter.beat_point_challenge` (`+0x74`, `lw`).
fn meter_goal_coloured(c: &mut Cpu, r: &HudRender) -> u64 {
    match meter_slot(r.this, r.meter) {
        Some(slot) => read_hud(c, r.this as u32, |h| {
            sx(h.rider_info[slot].beat_point_challenge as u32)
        }),
        None => sk::rd(c, r.meter, meter_at::GOAL_COLOURED),
    }
}

/// `meter.point_challenge_success_anim_frame` (`+0x78`, `lwc1`): the goal pulse timer.
fn meter_goal_pulse(c: &mut Cpu, r: &HudRender) -> FpuF32 {
    match meter_slot(r.this, r.meter) {
        Some(slot) => read_hud(c, r.this as u32, |h| {
            FpuF32(
                h.rider_info[slot]
                    .point_challenge_success_anim_frame
                    .to_bits(),
            )
        }),
        None => sk::rdf(c, r.meter, meter_at::GOAL_PULSE),
    }
}

/// `meter.point_offset` (`+0x7c`, `lw`): the points added to the item's value.
fn meter_bonus(c: &mut Cpu, r: &HudRender) -> u64 {
    match meter_slot(r.this, r.meter) {
        Some(slot) => read_hud(c, r.this as u32, |h| {
            sx(h.rider_info[slot].point_offset as u32)
        }),
        None => sk::rd(c, r.meter, meter_at::BONUS),
    }
}

/// `mSlopeStylePlaceInfo[k].aiIndex` (`this + 0x3ec + 0x18 * k`, `lw`): a leaderboard row's rider.
fn row_rider(c: &mut Cpu, this: u64, k: u32) -> u64 {
    read_hud(c, this as u32, |h| {
        let place = match k {
            0 => &h.slope_style_place_0,
            1 => &h.slope_style_place_1,
            _ => &h.slope_style_place_2,
        };
        sx(place.ai_index as u32)
    })
}

/// `mSlopeStylePlaceInfo[k].scoreOffsetX` (`this + 0x3f0 + 0x18 * k`, `lwc1`).
fn row_offset_x(c: &mut Cpu, this: u64, k: u32) -> FpuF32 {
    read_hud(c, this as u32, |h| {
        let place = match k {
            0 => &h.slope_style_place_0,
            1 => &h.slope_style_place_1,
            _ => &h.slope_style_place_2,
        };
        FpuF32(place.score_offset_x.to_bits())
    })
}

/// `mMaxScoreTextWidth` (`this + 0x424`, `lwc1`): the row strip's x slack.
fn row_pad(c: &mut Cpu, this: u64) -> FpuF32 {
    read_hud(c, this as u32, |h| FpuF32(h.max_score_text_width.to_bits()))
}

/// The element's layer byte (`lb`, sign-extended).
fn elem_layer(c: &mut Cpu, element: u64) -> u64 {
    c.lb(sk::at(element, ELEM_LAYER))
}

/// A `HUD_DrawTextElem` of the HUD font with no scale, offset or colour and the element's own
/// alignment.
fn text_elem(font: u64, idx: u64, text: u64, x: u64) -> TextElem {
    TextElem {
        font,
        idx,
        text,
        x,
        scale: None,
        offset: None,
        colour: None,
        align: 0x7f,
        valign: 0x7f,
    }
}

// ---------------------------------------------------------------------------------------------
// A1, A2: the meter bars (items 5 and 6).

/// The bar colour of item 6 by its progress `t`: the three steps with a blend between each pair.
fn heat_colour(c: &mut Cpu, t: FpuF32) -> [FpuF32; 4] {
    if t.le(sk::gp_float(c, -0x56f8)) {
        return colour_at(c, colours::BAR_LOW);
    }
    if t.lt(sk::gp_float(c, -0x56f4)) {
        let k =
            ((t - sk::gp_float(c, -0x56f0)) + sk::gp_float(c, -0x56ec)) * sk::gp_float(c, -0x56e8);
        let (a, b) = (
            colour_at(c, colours::BAR_LOW),
            colour_at(c, colours::BAR_MID),
        );
        return lerp_colour(a, b, k);
    }
    if t.le(sk::gp_float(c, -0x56e4)) {
        return colour_at(c, colours::BAR_MID);
    }
    if t.lt(sk::gp_float(c, -0x56e0)) {
        let k =
            ((t - sk::gp_float(c, -0x56dc)) + sk::gp_float(c, -0x56d8)) * sk::gp_float(c, -0x56d4);
        let (a, b) = (
            colour_at(c, colours::BAR_MID),
            colour_at(c, colours::BAR_HIGH),
        );
        return lerp_colour(a, b, k);
    }
    colour_at(c, colours::BAR_HIGH)
}

/// Items 5 (`kind` 5, element 7, style 4) and 6 (`kind` 6, element 6, style 2): one meter bar,
/// filled to the item's progress. The bar's colour is the glow colour while the meter glows
/// (`meter.f64 >= 0`), else the element's (item 5) or the progress-dependent one (item 6).
/// Gate: the meter flag.
pub fn meter_bar(c: &mut Cpu, r: &mut HudRender, it: &Item, kind: u32) -> Res<()> {
    let r = &*r;
    if r.flags & F_METERS == 0 {
        return Ok(());
    }
    let (element, style) = match kind {
        5 => (7u32, 4u64),
        6 => (6u32, 2u64),
        _ => return halt(c, 0x001e_ccb8, "meter_bar: not a meter bar item"),
    };
    let glow = FpuF32::ZERO.le(meter_glow(c, r));
    let colour = if glow {
        colour_at(c, colours::METER_GLOW)
    } else if kind == 5 {
        let e = elem(r, element);
        elem_colour_value(c, e as u32)
    } else {
        heat_colour(c, it.t)
    };
    lend_floats(c, &colour, |c, at| {
        let regs = [
            r.this,
            r.layout,
            u64::from(element),
            style,
            r.seg,
            sx(at),
            r.m,
            0,
        ];
        call_stack(c, HUD_DRAW_METER_BAR, &regs, &[it.t, r.pulse, ONE], &[])?;
        Ok(())
    })
}

// ---------------------------------------------------------------------------------------------
// A3: the score block (item 7).

/// The points shown: the item's value plus the meter's bonus, or the script's number.
fn score_value(c: &mut Cpu, r: &HudRender, it: &Item) -> i32 {
    let bonus = meter_bonus(c, r) as i32;
    let value = (it.value as i32).wrapping_add(bonus);
    if r.flags & F_SCORE_FROM_SCRIPT == 0 {
        return value;
    }
    let script = the_wscript_man(c);
    read_wscript_man(c, script, |m| m.mission_points)
}

/// The leaderboard (flag 0x10): three rows of "name or ordinal" at the element-0x17 place, each
/// on a dark strip.
fn leaderboard(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let this = r.this;
    let e17 = elem(r, 0x17);
    let suffixes = [0, 1, 2].map(|k| c.bus.read32(SUFFIX_TABLE + 4 * k));
    let pos = elem_position_value(c, e17 as u32);
    let scale = elem_scale_value(c, e17 as u32);
    let font = font_of(c, this);
    let (glyph_height, base_y) =
        read_font(c, font as u32, |f| (f.max_char_height, f.base_scale[1]));
    let font_height = FpuF32::from_i32(glyph_height);
    let line = (font_height * FpuF32::from_f32(base_y)) * scale[1];
    let colour = elem_colour_value(c, e17 as u32);
    let font = font_of(c, this);
    font_colour(c, font, colour);
    font_scale(c, font, scale);
    let x0 = pos[0] + scale[0] * sk::gp_float(c, -0x56d0);

    // The three column headings: the rows' texts at the shared x and the running y.
    let mut y = pos[1];
    for k in 0..row::COUNT {
        let stride = row::STRIDE * k;
        let layer = elem_layer(c, e17);
        set_layer(c, layer);
        let x = x0 + row_offset_x(c, this, k);
        let font = font_of(c, this);
        let text = sk::sub(this, row::BASE + stride);
        call_stack(c, FONT_DRAW_TEXT, &[font, text], &[x, y], &[])?;
        y = y + line;
    }

    // The rows.
    let half = [scale[0] * HALF, scale[1] * HALF];
    let (x, mut y) = (pos[0], pos[1]);
    for k in 0..row::COUNT {
        if (row_rider(c, this, k) as i64) < 0 {
            // The ordinal: its digit, then its suffix in half size after it.
            let layer = elem_layer(c, e17);
            set_layer(c, layer);
            let digit = [b'1' + k as u8];
            let font = font_of(c, this);
            font_scale(c, font, scale);
            lend_text(c, &digit, |c, text| {
                let font = font_of(c, this);
                call_stack(c, FONT_DRAW_TEXT, &[font, text], &[x, y], &[])?;
                Ok(())
            })?;
            let font = font_of(c, this);
            let measure_scale = read_font(c, font as u32, |f| f.scale).map(FpuF32::from_f32);
            let width = measure_bytes_value(c, font as u32, &digit, false, measure_scale).1;
            let font = font_of(c, this);
            font_scale(c, font, half);
            let at_x = (x + ONE) + width;
            let at_y = y + sk::gp_float(c, -0x56cc);
            let font = font_of(c, this);
            call_stack(
                c,
                FONT_DRAW_TEXT,
                &[font, sx(suffixes[k as usize])],
                &[at_x, at_y],
                &[],
            )?;
        } else {
            // The name: the rider's display name cut to three letters, on its strip.
            let layer = elem_layer(c, e17);
            set_layer(c, layer);
            let font = font_of(c, this);
            font_scale(c, font, scale);
            let instance = call_stack(c, BE_LIBRARY_GET_INSTANCE, &[], &[], &[])?;
            let interface = call_stack(c, BE_LIBRARY_GET_INTERFACE, &[instance, 2], &[], &[])?;
            let rider = row_rider(c, this, k);
            let name = call_stack(c, BE_GET_RIDER_DISPLAY_NAME, &[interface, rider], &[], &[])?;
            let mut label = Vec::new();
            for i in 0..3u32 {
                let byte = c.bus.read8((name as u32).wrapping_add(i));
                if byte == 0 {
                    break;
                }
                label.push(byte);
            }
            lend_text(c, &label, |c, text| {
                let font = font_of(c, this);
                call_stack(c, FONT_DRAW_TEXT, &[font, text], &[x, y], &[])?;
                Ok(())
            })?;
            let pad = row_pad(c, this);
            let size = [(x0 - x) + pad, line];
            let strip = colour_at(c, colours::LEADERBOARD_ROW);
            let layer = elem_layer(c, e17).wrapping_sub(1);
            set_layer(c, layer);
            let lanes = [
                x, y, size[0], size[1], ONE, ONE, strip[0], strip[1], strip[2], strip[3],
            ];
            lend_floats(c, &lanes, |c, at| {
                let regs = [this, sx(at), sx(at + 8), sx(at + 0x10), sx(at + 0x18)];
                call_stack(c, HUD_DRAW_RECT, &regs, &[], &[])?;
                Ok(())
            })?;
        }
        y = y + line;
    }
    Ok(())
}

/// The goal line (flag 0x20): "GOAL: n", pulsing while the meter's goal timer runs.
fn goal(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let app = sk::gp_word(c, -0x848);
    let goals = sk::rd(c, app, 0xc0);
    let target = read_game_mode_man(c, goals as u32, |m| m.point_target) as i32;
    let text = format!("GOAL: {target}");
    let timer = meter_goal_pulse(c, r);
    let scale = if FpuF32::ZERO.lt(timer) {
        let p = pulse(c, timer, -0x56c8, -0x56c4, -0x56c0);
        Some([p, p])
    } else {
        None
    };
    let coloured = meter_goal_coloured(c, r) != 0;
    let colour = coloured.then(|| colour_at(c, colours::GOAL));
    lend_text(c, text.as_bytes(), |c, text| {
        let font = font_of(c, r.this);
        let mut a = text_elem(font, 0x17, text, r.m);
        a.scale = scale;
        a.colour = colour;
        draw_text_elem(c, r, &a)
    })
}

/// The opponent's lead (flags 0x8000001): "OPPONENT" and the score difference in a colour that
/// says who is ahead.
fn opponent(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let app = sk::gp_word(c, -0x848);
    let game = sk::rd(c, app, 0x84) as u32;
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
    let (allocated, computer, players) =
        c.read_object::<Ai, _>(ai, |a| (a.players_allocated, a.computers[0], a.players));
    let other = if allocated < 2 {
        computer
    } else {
        let side = meter_side(c, r) as u32;
        let index = 1u32.wrapping_sub(side) as usize;
        match players.get(index) {
            Some(&other) => other,
            None => return halt(c, 0x001e_d5fc, "score: the opponent slot is not 0 or 1"),
        }
    };
    // The opponent's rider: the player's virtual base (`_vb$` word at `+0x18`).
    let rider = if other != 0 {
        ssx3_game_base::vbase::vbase(c, other.wrapping_add(0x18))
    } else {
        0
    };
    // The two riders' points (`totals.TotalPoints`, metrix `+0x198`).
    let their_screen = read_rider(c, rider, |x| x.metrix);
    let theirs = read_metrix(c, their_screen, |x| x.totals.total_points);
    let my_screen = read_rider(c, r.player as u32, |x| x.metrix);
    let mine = read_metrix(c, my_screen, |x| x.totals.total_points);
    let lead = theirs.wrapping_sub(mine);
    let colour = if lead < -5000 {
        colour_at(c, colours::LEAD_BEHIND_FAR)
    } else if lead > 0 {
        colour_at(c, colours::LEAD_AHEAD)
    } else {
        colour_at(c, colours::LEAD_BEHIND)
    };
    let font = font_of(c, r.this);
    let mut label = text_elem(font, 0x4a, OPPONENT_LABEL, r.m);
    label.colour = Some(colour);
    draw_text_elem(c, r, &label)?;
    let text = if lead < 0 {
        format!("{lead}")
    } else {
        format!("+{lead}")
    };
    lend_text(c, text.as_bytes(), |c, text| {
        let font = font_of(c, r.this);
        let mut a = text_elem(font, 0x4b, text, r.m);
        a.colour = Some(colour);
        draw_text_elem(c, r, &a)
    })
}

/// Item 7: the score (the points, pulsing while item 24's pulse runs), then the leaderboard,
/// the goal and the opponent's lead as their flags ask. Gate: flags 0x402.
pub fn score(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
    let r = &*r;
    if r.flags & F_SCORE == 0 {
        return Ok(());
    }
    let points = format!("{}", score_value(c, r, it));
    let pulse_scale = (!r.item24_t.lt(FpuF32::ZERO)).then_some([r.pulse, r.pulse]);
    let colour = pulse_scale.map(|_| colour_at(c, colours::SCORE_PULSE));
    lend_text(c, points.as_bytes(), |c, text| {
        let font = font_of(c, r.this);
        let mut a = text_elem(font, 0x11, text, r.m);
        a.scale = pulse_scale;
        a.colour = colour;
        draw_text_elem(c, r, &a)
    })?;
    if r.flags & F_LEADERBOARD != 0 {
        leaderboard(c, r)?;
    }
    if r.flags & F_GOAL != 0 {
        goal(c, r)?;
    }
    if r.flags & F_OPPONENT == F_OPPONENT {
        opponent(c, r)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// A4: the position-panel burst (item 8).

/// Item 8: the position panels fill in one after another as the item's progress passes each ninth
/// of its run; the panel it is in swells (`(slice end - t) * 1.8 + 1`) and takes the second row
/// style. Panels are numbered from 0 here (not from `r.panel_row`), and `r.panel_row` ends as the
/// number drawn. The HUD font's offset is zero while they draw. Gate: the meter flag and a
/// nonzero panel count.
pub fn panel_burst(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
    if r.flags & F_METERS == 0 || it.count == 0 {
        return Ok(());
    }
    let this = r.this;
    let font = font_of(c, this);
    font_offset(c, font, FpuF32::ZERO, FpuF32::ZERO);
    if it.count > 0 && !it.t.lt(FpuF32::ZERO) {
        let step = sk::gp_float(c, -0x56bc);
        let swell = sk::gp_float(c, -0x56b8);
        let (mut lo, mut hi) = (FpuF32::ZERO, step);
        let mut place: i64 = 0;
        loop {
            let (scale, row) = if it.t.lt(hi) && lo.le(it.t) {
                let k = ((hi - it.t) * swell) + ONE;
                ([ONE * k, ONE * k], 2u64)
            } else {
                ([ONE, ONE], 0)
            };
            // The frame word is a 32-bit store of the next place; the panel gets this one.
            r.panel_row = sx((place as u32).wrapping_add(1));
            let lanes = [scale[0], scale[1], scale[0], scale[1]];
            lend_floats(c, &lanes, |c, at| {
                let regs = [
                    this,
                    r.layout,
                    r.meter,
                    r.m,
                    place as u64,
                    sx(at),
                    sx(at + 8),
                    2,
                ];
                call_stack(c, HUD_DRAW_POSITION_PANEL, &regs, &[], &[row])?;
                Ok(())
            })?;
            place = i64::from(r.panel_row as u8 as i8);
            if place >= it.count {
                break;
            }
            let carry_on = !it.t.lt(hi);
            lo = hi;
            hi = hi + step;
            if !carry_on {
                break;
            }
        }
    }
    let font = font_of(c, this);
    font_offset(c, font, TWO, TWO);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Arm-entry boundary tests on the entry file's arm kit (`hud_render::tests`): the generated
// `cOVStateHUD1P_Render` entered at the arm's block with the old frame built as the item loop
// leaves it, against the arm followed by what the old body does after it (`after_arm`). The
// kit's fixture draws the flags, items, progress values, meters, players and the AI at random per
// seed; the entry file's fakes and maps handle the text draws, the getters and the producers.
// Branches are those the kit's seeds reach: the meter flag set and clear, glow on and off,
// every colour step of item 6, the score's flags, ordinal and name rows, the goal and the
// opponent's lead, and the panel burst's counts and progress slices.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud_render::tests::{ArmSetup, arm_boundary};

    #[test]
    fn meter_bar_item_5_boundary() {
        static SETUP: ArmSetup = ArmSetup {
            entry: 0x001e_ccb8,
            kinds: &[5],
            after_items: false,
        };
        fn part(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
            meter_bar(c, r, it, 5)
        }
        arm_boundary(&SETUP, part, 160);
    }

    #[test]
    fn meter_bar_item_6_boundary() {
        static SETUP: ArmSetup = ArmSetup {
            entry: 0x001e_cd60,
            kinds: &[6],
            after_items: false,
        };
        fn part(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
            meter_bar(c, r, it, 6)
        }
        arm_boundary(&SETUP, part, 256);
    }

    #[test]
    fn score_boundary() {
        static SETUP: ArmSetup = ArmSetup {
            entry: 0x001e_cffc,
            kinds: &[7],
            after_items: false,
        };
        arm_boundary(&SETUP, score, 320);
    }

    #[test]
    fn panel_burst_boundary() {
        static SETUP: ArmSetup = ArmSetup {
            entry: 0x001e_d790,
            kinds: &[8],
            after_items: false,
        };
        arm_boundary(&SETUP, panel_burst, 256);
    }
}
