//! `cOVStateHUD1P_Render` (0x1ec3f8), part P5: the after-items block, run once per meter after
//! the item loop (map 1.4, old body `ovstatehud.rs` L6819..8352, entry 0x1efad4).
//!
//! In order: the banner text, the control hint, the boost meter (sprite, glow panels, the two
//! meter bars, the position panels and the icon text), the rider indicator, the speedometer, the
//! speed-boost sprite, the progress meter, the collected count and the mission texts (status,
//! goal, count, height and the trick name's wrapped lines). Everything it keeps across the old
//! body's blocks is a Rust value: the vectors and colours the old frame held at `sp+0x50..0x2ff`
//! are locals here; a buffer is lent (`with_stack`, filled by this code, read by exactly one
//! callee) only where a register-level callee takes a pointer. The element getters, the
//! alignment, the measure, the line break, the trick name and the printf are owned cores and
//! make no guest call.
//!
//! The context (`HudRender`) is only read: the old body's frame words 0x320..0x350 and f25..f29
//! are inputs of this block, and no register-level callee here changes them.
//!
//! Held frontier (reported to the orchestrator): `HUD_DrawMeterBar` (0x21d1a0) writes its
//! rectangle through a pointer and this block reads it back (twice, for the glow panels). The
//! owned core `ssx3_game_misc::misc_6::hud_draw_meter_bar_value` lives in a crate that depends
//! on this one, so the call goes by address with a lent 16-byte rectangle ([`draw_meter_bar`]).
//! Replace that one function when the core is reachable.

use crate::festatesskip_2::{
    FONT_DRAW_TEXT, HUD_DRAW_SPRITE, ONE, TWO, at, call, gp_float, gp_word, rdf, sub, with_stack,
};
use crate::hud_elements;
use crate::hud_render::{
    HudRender, Res, TextElem, call_stack, draw_elem_sprite, draw_text_elem, elem, font_colour,
    font_offset, font_scale, pulse, set_layer, sprintf_text,
};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;
use ssx3_game_base::font::read_font;
use ssx3_game_base::hud::{Hud1P, read_hud};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::wscript_state::{GP_WSCRIPT_MAN, read_wscript_man};
use ssx3_game_render::font_2::font_find_line_break_value;
use ssx3_game_render::text_draw::measure_bytes_value;
use ssx3_game_seg::seg_14b10::trick_build_name_value;
use ssx3_game_sys::printf::Arg;

// ---------------------------------------------------------------------------------------------
// Callees that stay register-level.

const HUD_DRAW_CONTROL_HINT: u32 = 0x0021_d9a0;
const HUD_DRAW_STRETCHED_PANEL: u32 = 0x0021_e7e0;
const HUD_DRAW_METER_BAR: u32 = 0x0021_d1a0;
const HUD_DRAW_POSITION_PANEL: u32 = 0x0021_ed48;
const HUD_DRAW_ICON_TEXT: u32 = 0x001e_95a0;
const HUD_DRAW_RIDER_INDICATOR: u32 = 0x0021_e1b0;
const HUD_DRAW_SPEEDOMETER: u32 = 0x0022_00c0;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const PROGRESS_METER: u32 = 0x0020_eda0;
const PROGRESS_METER_MP: u32 = 0x0020_fb40;
const COLLECTED_COUNT: u32 = 0x0021_f9b0;
const MISSION_STATUS: u32 = 0x0021_fd38;
const GET_HUD_TARGET_HEIGHT: u32 = 0x0030_9ba8;
const HUD_ALIGN_X: u32 = 0x0021_e750;
const HUD_ALIGN_Y: u32 = 0x0021_e7a8;

/// `cWScriptMan::MissionTrick` (`tTrickNameDef`, 8 bytes), read in place by
/// `trick_build_name_value`.
const MISSION_TRICK: u32 = 0x38;

/// `cOVStateHUD1P` fields.
mod hud {
    /// The icon-text object.
    pub const ICON_TEXT: u32 = 0x560;
}

/// `HUDMeter` fields (the record at `this + 0x48 + i * 0x8c`).
mod meter {
    pub const RIDER: u32 = 0x44;
    pub const COLOUR: u32 = 0x54;
    pub const GLOW: u32 = 0x64;
}

/// Element indexes of the layout table.
const ELEM_BOOST_SPRITE: u32 = 3;
const ELEM_BAR_FILL: u32 = 4;
const ELEM_BAR_OVERFLOW: u32 = 5;
const ELEM_ICON_TEXT: u32 = 0x49;
const ELEM_SPEED_BOOST: u32 = 0x4f;
const ELEM_TRICK_NAME: u32 = 0x33;

/// Lent buffers start this far above the lent frame's `sp`: the callee's stack-argument words
/// live at `sp + 0..0x30` and must not overlap them.
const LENT: u32 = 0x40;

// ---------------------------------------------------------------------------------------------
// Small helpers.

/// A word of the typed HUD at `this`, sign-extended (guest bytes when none is adopted there).
fn hud_tex(c: &mut Cpu, this: u64, f: impl FnOnce(&Hud1P) -> u32) -> u64 {
    read_hud(c, this as u32, |h| sx(f(h)))
}

/// `hudFont` of the HUD at `this`.
fn hud_font(c: &mut Cpu, this: u64) -> u64 {
    hud_tex(c, this, |h| h.hud_font)
}

/// The typed HUD a meter lives in, with its rider slot: the meter is
/// `Hud1P::rider_info[slot]` (`hud + 0x48 + 0x8c * slot`). `None` for a meter anywhere else (or
/// in a HUD that is not adopted): its words are guest bytes.
fn meter_home(c: &mut Cpu, meter: u64) -> Option<(u32, usize)> {
    (0..2usize).find_map(|slot| {
        let hud = (meter as u32).wrapping_sub(0x48 + 0x8c * slot as u32);
        c.live_object::<Hud1P>(hud).map(|_| (hud, slot))
    })
}

/// The word of the meter record at byte offset `field` (the `meter::*` words), as raw bits.
fn meter_word(c: &mut Cpu, meter: u64, field: u32) -> u32 {
    match meter_home(c, meter) {
        Some((hud, slot)) => read_hud(c, hud, |h| {
            let info = &h.rider_info[slot];
            match field {
                meter::RIDER => info.curr_rank as u32,
                meter::COLOUR => info.uber_glow_colour[0].to_bits(),
                x if x == meter::COLOUR + 4 => info.uber_glow_colour[1].to_bits(),
                x if x == meter::COLOUR + 8 => info.uber_glow_colour[2].to_bits(),
                x if x == meter::COLOUR + 12 => info.uber_glow_colour[3].to_bits(),
                meter::GLOW => info.uber_glow_frame.to_bits(),
                _ => panic!("HUDMeter has no typed word at {field:#x}"),
            }
        }),
        None => c.lwu(at(meter, field)) as u32,
    }
}

/// `lwc1 meter+field`.
fn meter_float(c: &mut Cpu, meter: u64, field: u32) -> FpuF32 {
    FpuF32(meter_word(c, meter, field))
}

/// Write floats to guest memory from `address` on.
fn put(c: &mut Cpu, address: u32, floats: &[FpuF32]) {
    for (i, value) in floats.iter().enumerate() {
        c.sw(address.wrapping_add(4 * i as u32), u64::from(value.0));
    }
}

/// `HUD_AlignElemPos` with an explicit scale: where an element with this position, size and
/// scale starts (x, y). `screen` is the HUD object, `x` the meter index word.
#[allow(clippy::too_many_arguments)]
fn align(
    c: &mut Cpu,
    hud: u64,
    pos: [FpuF32; 2],
    size: [FpuF32; 2],
    scale: [FpuF32; 2],
    h: u64,
    v: u64,
    x: u64,
) -> Res<[FpuF32; 2]> {
    hud_elements::align_elem_position_value(c, pos, size, scale, hud, x, h, v)
}

/// `HUD_AlignX(this, align, flags; f12 = pos, f13 = size, f14 = scale)`: the answer in `f0`.
fn align_x(c: &mut Cpu, this: u64, align: u64, pos: FpuF32, size: FpuF32) -> Res<FpuF32> {
    call_stack(c, HUD_ALIGN_X, &[this, align, 0], &[pos, size, ONE], &[])?;
    Ok(FpuF32(c.f[0]))
}

/// `HUD_AlignY(this, align; f12 = pos, f13 = size, f14 = scale)`: the answer in `f0`.
fn align_y(c: &mut Cpu, this: u64, align: u64, pos: FpuF32, size: FpuF32) -> Res<FpuF32> {
    call_stack(c, HUD_ALIGN_Y, &[this, align], &[pos, size, ONE], &[])?;
    Ok(FpuF32(c.f[0]))
}

/// `HUD_DrawSprite(this, texture, pos*, size*, scale*, colour*)` with the four vectors lent for
/// the one call.
fn draw_sprite(
    c: &mut Cpu,
    this: u64,
    texture: u64,
    pos: [FpuF32; 2],
    size: [FpuF32; 2],
    scale: [FpuF32; 2],
    colour: [FpuF32; 4],
) -> Res<()> {
    with_stack(c, LENT + 0x40, |c, frame| {
        let (p, s, k, col) = (
            frame + LENT,
            frame + LENT + 0x10,
            frame + LENT + 0x20,
            frame + LENT + 0x30,
        );
        put(c, p, &pos);
        put(c, s, &size);
        put(c, k, &scale);
        put(c, col, &colour);
        call(
            c,
            HUD_DRAW_SPRITE,
            &[this, texture, sx(p), sx(s), sx(k), sx(col)],
        )
        .map(|_| ())
    })
}

/// The meter's colour (`meter + 0x54`, 16 bytes: the old body moved it with two `ldl/ldr` pairs).
fn meter_colour(c: &mut Cpu, meter: u64) -> [FpuF32; 4] {
    [
        meter_float(c, meter, meter::COLOUR),
        meter_float(c, meter, meter::COLOUR + 4),
        meter_float(c, meter, meter::COLOUR + 8),
        meter_float(c, meter, meter::COLOUR + 12),
    ]
}

/// `text` as a NUL-terminated string in scratch lent for the one call of `f`.
fn lend_text<T>(c: &mut Cpu, text: &[u8], f: impl FnOnce(&mut Cpu, u64) -> Res<T>) -> Res<T> {
    with_stack(c, LENT + text.len() as u32 + 0x10, |c, frame| {
        let base = frame + LENT;
        for (i, &byte) in text.iter().enumerate() {
            c.sb(base + i as u32, u64::from(byte));
        }
        c.sb(base + text.len() as u32, 0);
        f(c, sx(base))
    })
}

/// A HUD text line on the HUD font at element `idx`, the screen word 0 and no scale, offset or
/// colour (the mission texts).
fn hud_line(c: &mut Cpu, r: &HudRender, idx: u64, text: &[u8]) -> Res<()> {
    let font = hud_font(c, r.this);
    lend_text(c, text, |c, ptr| {
        draw_text_elem(
            c,
            r,
            &TextElem {
                font,
                idx,
                text: ptr,
                x: 0,
                scale: None,
                offset: None,
                colour: None,
                align: 0x7f,
                valign: 0x7f,
            },
        )
    })
}

/// `HUD_DrawMeterBar(this, layout, elem, style, seg, colour*, M, rect*; f12 fill, f13 sx, f14
/// sy)`: the rectangle the callee reports (`x, y, w, h`). The colour is lent; the rectangle is
/// the held frontier (see the module comment).
fn draw_meter_bar(
    c: &mut Cpu,
    r: &HudRender,
    index: u64,
    style: u64,
    colour: [FpuF32; 4],
    scale_x: FpuF32,
) -> Res<[FpuF32; 4]> {
    with_stack(c, LENT + 0x20, |c, frame| {
        let (colour_ptr, rect_ptr) = (frame + LENT, frame + LENT + 0x10);
        put(c, colour_ptr, &colour);
        call_stack(
            c,
            HUD_DRAW_METER_BAR,
            &[
                r.this,
                r.layout,
                index,
                style,
                r.seg,
                sx(colour_ptr),
                r.m,
                sx(rect_ptr),
            ],
            &[ONE, scale_x, ONE],
            &[],
        )?;
        Ok([
            rdf(c, u64::from(rect_ptr), 0),
            rdf(c, u64::from(rect_ptr), 4),
            rdf(c, u64::from(rect_ptr), 8),
            rdf(c, u64::from(rect_ptr), 12),
        ])
    })
}

/// The glow's `HUD_DrawStretchedPanel(this, colour*, pos*, size*; f12 = meter.glow, f13..f16)`
/// on the draw layer `layer`: the meter's colour, the position and the size are lent copies.
fn glow_panel(
    c: &mut Cpu,
    r: &HudRender,
    layer: u64,
    pos: [FpuF32; 2],
    size: [FpuF32; 2],
    tail: [FpuF32; 4],
) -> Res<()> {
    set_layer(c, layer);
    let colour = meter_colour(c, r.meter);
    with_stack(c, LENT + 0x30, |c, frame| {
        let (colour_ptr, pos_ptr, size_ptr) =
            (frame + LENT, frame + LENT + 0x10, frame + LENT + 0x20);
        put(c, colour_ptr, &colour);
        put(c, pos_ptr, &pos);
        put(c, size_ptr, &size);
        let glow = meter_float(c, r.meter, meter::GLOW);
        call_stack(
            c,
            HUD_DRAW_STRETCHED_PANEL,
            &[r.this, sx(colour_ptr), sx(pos_ptr), sx(size_ptr)],
            &[glow, tail[0], tail[1], tail[2], tail[3]],
            &[],
        )
        .map(|_| ())
    })
}

/// `HUD_DrawPositionPanel(this, layout, meter, M, place, scale*, background*, 0, [0])`: the
/// scale is a fresh (1, 1) per call, the callee scales it in place.
fn position_panel(c: &mut Cpu, r: &HudRender, place: u64) -> Res<()> {
    with_stack(c, LENT + 0x20, |c, frame| {
        let (scale_ptr, unit_ptr) = (frame + LENT, frame + LENT + 0x10);
        put(c, scale_ptr, &[ONE, ONE]);
        put(c, unit_ptr, &[ONE, ONE]);
        call_stack(
            c,
            HUD_DRAW_POSITION_PANEL,
            &[
                r.this,
                r.layout,
                r.meter,
                r.m,
                place,
                sx(scale_ptr),
                sx(unit_ptr),
                0,
            ],
            &[],
            &[0],
        )
        .map(|_| ())
    })
}

// ---------------------------------------------------------------------------------------------
// The block.

/// The after-items block of `cOVStateHUD1P_Render` for the current meter (0x1efad4): nothing
/// when the options are hidden. The context is only read.
pub fn after_items(c: &mut Cpu, r: &mut HudRender) -> Res<()> {
    let r: &HudRender = r;
    if r.options_hidden {
        return Ok(());
    }
    let flags = r.flags as u32;
    banner(c, r)?;
    control_hint(c, r)?;
    if flags & 0x0020_0000 != 0 {
        boost_meter(c, r)?;
    }
    if flags & 1 != 0 {
        let rider = meter_word(c, r.meter, meter::RIDER) as i32;
        if rider >= 0 {
            call(
                c,
                HUD_DRAW_RIDER_INDICATOR,
                &[r.this, r.layout, r.meter, r.m],
            )?;
        }
    }
    if flags & 0x8000 != 0 {
        call(c, HUD_DRAW_SPEEDOMETER, &[r.this, r.layout, r.player, r.m])?;
    }
    if flags & 0x1000_0000 != 0 {
        speed_boost_sprite(c, r)?;
    }
    progress_meter(c, r)?;
    if flags & 0x80 != 0 {
        call_stack(
            c,
            COLLECTED_COUNT,
            &[r.this, r.layout, r.player, r.m],
            &[r.collect_t],
            &[],
        )?;
    }
    if flags & 0x0040_3c00 != 0 {
        mission_texts(c, r)?;
    }
    Ok(())
}

/// 1. The banner of the big tricks ("BIG AIR", "LONG RAIL", ...), alone on the screen only.
fn banner(c: &mut Cpu, r: &HudRender) -> Res<()> {
    if r.banner as u32 == 0 || r.players != 1 || (r.flags as u32) & 0x0400_0000 == 0 {
        return Ok(());
    }
    let font = hud_tex(c, r.this, |h| h.fe_font);
    draw_text_elem(
        c,
        r,
        &TextElem {
            font,
            idx: 0,
            text: r.banner,
            x: r.m,
            scale: None,
            offset: None,
            colour: None,
            align: 0x7f,
            valign: 0x7f,
        },
    )
}

/// 2. The control hint: pulsing for the first 0.3, fading out between 0.3 and 0.5.
fn control_hint(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let hint = r.hint_t;
    if !FpuF32::ZERO.le(hint) {
        return Ok(());
    }
    let mut grow = ONE;
    let limit = gp_float(c, -0x5600);
    if hint.lt(limit) {
        let x = hint * gp_float(c, -0x55fc);
        grow = pulse(c, x, -0x55f8, -0x55f4, -0x55f0);
    }
    let mut alpha = ONE;
    let gone = gp_float(c, -0x55ec);
    if gone.lt(hint) {
        alpha = FpuF32::ZERO;
    } else {
        let fade = gp_float(c, -0x55e8);
        if fade.lt(hint) {
            alpha = ONE - (hint - fade) * gp_float(c, -0x55e4);
        }
    }
    let icon = if r.recovered {
        0
    } else {
        u64::from((r.flags as u32) & 0x0100_0000 != 0)
    };
    with_stack(c, LENT + 0x10, |c, frame| {
        let scale_ptr = frame + LENT;
        put(c, scale_ptr, &[grow, grow]);
        call_stack(
            c,
            HUD_DRAW_CONTROL_HINT,
            &[r.this, r.layout, r.seg2, r.m, icon, sx(scale_ptr)],
            &[r.hint_fill, alpha],
            &[],
        )
        .map(|_| ())
    })
}

/// 3. The boost meter (`F & 0x200000`): the glowing sprite, its two stretched panels, the two
///    bars, the position panels up to the ninth and the icon text.
fn boost_meter(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let flags = r.flags as u32;
    let this = r.this;
    let glow = FpuF32::ZERO.le(meter_float(c, r.meter, meter::GLOW));
    // The layer below the second bar's (the glow panels draw behind the bars).
    let panel_layer = c.lb(at(r.layout, 0xd6)).wrapping_sub(1);
    let sprite = elem(r, ELEM_BOOST_SPRITE);
    let pos = hud_elements::elem_position_value(c, sprite as u32);
    let texture = hud_tex(c, this, |h| h.sphere_elem);
    let mut size = hud_elements::elem_size_value(c, sprite as u32, texture as u32);
    let colour = if glow {
        let colour = meter_colour(c, r.meter);
        let level = meter_float(c, r.meter, meter::GLOW);
        size[0] = if level.lt(ONE) {
            size[0] * level
        } else {
            size[0] * (TWO - level)
        };
        colour
    } else {
        hud_elements::elem_colour_value(c, sprite as u32)
    };
    let h = c.lb(at(sprite, 0x20));
    let v = c.lb(at(sprite, 0x21));
    let aligned = align(c, this, pos, size, [ONE, ONE], h, v, r.m)?;
    let sprite_layer = c.lb(at(sprite, 0x22));
    set_layer(c, sprite_layer);
    let texture = hud_tex(c, this, |h| h.sphere_elem);
    draw_sprite(c, this, texture, aligned, size, [ONE, ONE], colour)?;

    // The glow panel is a little larger than the sprite.
    let grow = gp_float(c, -0x55e0);
    let widen = gp_float(c, -0x55dc);
    let panel_pos = [aligned[0] - grow, aligned[1] - grow];
    let panel_size = [size[0] + widen, size[1] + widen];
    if FpuF32::ZERO.le(meter_float(c, r.meter, meter::GLOW)) {
        let tail = [ONE, ONE, gp_float(c, -0x55d8), gp_float(c, -0x55d4)];
        glow_panel(c, r, panel_layer, panel_pos, panel_size, tail)?;
    }

    // Bar 1: the fill.
    let colour = if glow {
        meter_colour(c, r.meter)
    } else {
        hud_elements::elem_colour_value(c, elem(r, ELEM_BAR_FILL) as u32)
    };
    let rect = draw_meter_bar(c, r, u64::from(ELEM_BAR_FILL), 0, colour, r.pulse)?;
    if FpuF32::ZERO.le(meter_float(c, r.meter, meter::GLOW)) {
        let tail = [
            gp_float(c, -0x55d0),
            gp_float(c, -0x55cc),
            gp_float(c, -0x55c8),
            gp_float(c, -0x55c4),
        ];
        glow_panel(
            c,
            r,
            panel_layer,
            [rect[0], rect[1]],
            [rect[2], rect[3]],
            tail,
        )?;
    }

    // Bar 2: the overflow.
    let (colour, style) = if glow {
        (meter_colour(c, r.meter), 3)
    } else {
        (
            hud_elements::elem_colour_value(c, elem(r, ELEM_BAR_OVERFLOW) as u32),
            1,
        )
    };
    let rect = draw_meter_bar(c, r, u64::from(ELEM_BAR_OVERFLOW), style, colour, r.pulse)?;
    if FpuF32::ZERO.le(meter_float(c, r.meter, meter::GLOW)) {
        let tail = [
            gp_float(c, -0x55c0),
            gp_float(c, -0x55bc),
            gp_float(c, -0x55b8),
            gp_float(c, -0x55b4),
        ];
        glow_panel(
            c,
            r,
            panel_layer,
            [rect[0], rect[1]],
            [rect[2], rect[3]],
            tail,
        )?;
    }

    // The empty places of the position panel (nine in all) from the row on: the whole word says
    // whether there are any, its signed low byte is the first of them.
    if (r.panel_row as i32) < 9 {
        let font = hud_font(c, this);
        font_offset(c, font, FpuF32::ZERO, FpuF32::ZERO);
        for place in i64::from(r.panel_row as u8 as i8)..9 {
            position_panel(c, r, place as u64)?;
        }
        let font = hud_font(c, this);
        font_offset(c, font, TWO, TWO);
    }

    // The icon text.
    if flags & 0x0300_0000 == 0x0300_0000 {
        let icon = elem(r, ELEM_ICON_TEXT);
        let pos = hud_elements::elem_position_value(c, icon as u32);
        let scale = hud_elements::elem_scale_value(c, icon as u32);
        let colour = hud_elements::elem_colour_value(c, icon as u32);
        let ax = c.lb(at(r.layout, 0xa64));
        let ay = c.lb(at(r.layout, 0xa65));
        with_stack(c, LENT + 0x30, |c, frame| {
            let (p, s, col) = (frame + LENT, frame + LENT + 0x10, frame + LENT + 0x20);
            put(c, p, &pos);
            put(c, s, &scale);
            put(c, col, &colour);
            call(
                c,
                HUD_DRAW_ICON_TEXT,
                &[sub(this, hud::ICON_TEXT), sx(p), sx(s), sx(col), ax, ay],
            )
            .map(|_| ())
        })?;
    }
    Ok(())
}

/// 6. The speed-boost sprite (`F & 0x10000000`): the element's own scale, the colour's red
///    dimmed to a fifth while the player's two words are equal.
fn speed_boost_sprite(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let sprite = elem(r, ELEM_SPEED_BOOST);
    let mut colour = hud_elements::elem_colour_value(c, sprite as u32);
    let (fakie, goofy) = read_rider(c, r.player as u32, |x| {
        (x.is_riding_fakie, x.is_goofy_stance)
    });
    if fakie == goofy {
        colour[0] = colour[0] * gp_float(c, -0x55b0);
    }
    let texture = hud_tex(c, r.this, |h| h.switch_elem);
    draw_elem_sprite(c, r, ELEM_SPEED_BOOST, texture, r.m, None, Some(colour))?;
    Ok(())
}

/// 7. The progress meter: shown unless the global gate is set and the player's word is set and
///    the flag word's bit 6 is clear.
fn progress_meter(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let instance = call(c, BE_LIBRARY_GET_INSTANCE, &[])?;
    call(c, BE_LIBRARY_GET_INTERFACE, &[instance, 7])?;
    let gate = c.lw(0x0053_4b30);
    let show = if gate == 0 || read_rider(c, r.player as u32, |x| x.is_local) == 0 {
        true
    } else {
        (r.flags as u32 >> 6) & 1 != 0
    };
    if !show {
        return Ok(());
    }
    if r.players < 2 {
        call(c, PROGRESS_METER, &[sub(r.meter, 8), r.player])?;
    } else {
        let right_side = u64::from((r.m as u32 as i32) > 0);
        call(
            c,
            PROGRESS_METER_MP,
            &[sub(r.meter, 8), r.player, right_side],
        )?;
    }
    Ok(())
}

/// 9. The mission status, goal, count, height and the trick name (`F & 0x403c00`).
fn mission_texts(c: &mut Cpu, r: &HudRender) -> Res<()> {
    let flags = r.flags as u32;
    if flags & 0x0040_0000 != 0 {
        call(c, MISSION_STATUS, &[r.this, r.layout])?;
    }
    let script = gp_word(c, GP_WSCRIPT_MAN as i32);
    let man = script as u32;
    let mut idx = 0x30u64;
    if flags & 0x400 != 0 {
        let goal = read_wscript_man(c, man, |m| m.mission_points_goal);
        if goal >= 0 {
            let text = sprintf_text(c, 0x0046_ebe0, &[Arg::Int(goal as i64 as u64)]);
            hud_line(c, r, idx, &text)?;
            idx = 0x31;
        }
    }
    if flags & 0x800 != 0 {
        let (count, total) = read_wscript_man(c, man, |m| (m.mission_count, m.mission_count_max));
        let text = sprintf_text(
            c,
            0x0046_ebf0,
            &[Arg::Int(count as i64 as u64), Arg::Int(total as i64 as u64)],
        );
        hud_line(c, r, idx, &text)?;
        idx += 1;
    }
    if flags & 0x1000 != 0 {
        call(c, GET_HUD_TARGET_HEIGHT, &[script])?;
        let metres = FpuF32(c.f[0]) * gp_float(c, -0x55ac);
        let whole = metres.to_i32();
        let fraction =
            (metres - FpuF32::from_i32(whole)) * FpuF32(0x42c8_0000) + FpuF32(0x3f00_0000);
        let cents = fraction.to_i32();
        let text = sprintf_text(
            c,
            0x0046_ec00,
            &[Arg::Int(sx(whole as u32)), Arg::Int(sx(cents as u32))],
        );
        hud_line(c, r, idx, &text)?;
    }
    if flags & 0x2000 != 0 {
        trick_name(c, r, script)?;
    }
    Ok(())
}

/// The trick name (`F & 0x2000`): the name of the manager's `MissionTrick` (a `tTrickNameDef`
/// the owned core reads in place, through a window on the typed manager), broken into lines of
/// the element's width and drawn centred on the element, one font line apart.
fn trick_name(c: &mut Cpu, r: &HudRender, script: u64) -> Res<()> {
    let this = r.this;
    let trick = at(script, MISSION_TRICK);
    let name = c
        .peek_span(trick, 8, |c| trick_build_name_value(c, trick))
        .bytes;
    let element = elem(r, ELEM_TRICK_NAME);
    let size = hud_elements::elem_size_value(c, element as u32, 0);
    let pos = hud_elements::elem_position_value(c, element as u32);
    let scale = hud_elements::elem_scale_value(c, element as u32);
    let font = hud_font(c, this);
    font_scale(c, font, scale);

    // The lines: each break is made on the text in guest memory (the owned core reads it there).
    let lines: Vec<Vec<u8>> = lend_text(c, &name, |c, text| {
        let mut lines = Vec::new();
        let mut rest = text;
        loop {
            let font = hud_font(c, this);
            let width = FpuF32::from_f32(read_font(c, font as u32, |f| f.scale[0]));
            let broken = font_find_line_break_value(c, font, rest, 0x32, width, size[0]);
            let end = broken
                .line
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(broken.line.len());
            lines.push(broken.line[..end].to_vec());
            if broken.next == 0 {
                return Ok(lines);
            }
            if lines.len() >= 0xff {
                (c.hooks.fatal)(c, 0x001f_0630, "trick name: more than 255 lines");
                return Err(crate::call::Unwound);
            }
            rest = broken.next;
        }
    })?;
    let count = lines.len() as u32;

    let colour = hud_elements::elem_colour_value(c, element as u32);
    let font = hud_font(c, this);
    font_colour(c, font, colour);
    let name_layer = c.lb(at(r.layout, 0x74e));
    set_layer(c, name_layer);
    let font = hud_font(c, this);
    let (glyph_height, base_y) =
        read_font(c, font as u32, |f| (f.max_char_height, f.base_scale[1]));
    let height = FpuF32::from_i32(glyph_height);
    let line_height = (height * FpuF32::from_f32(base_y)) * scale[1];
    let block = line_height * FpuF32::from_i32(count as i32);
    let valign = c.lb(at(r.layout, 0x74d));
    let mut y = align_y(c, this, valign, pos[1], block)?;
    let halign = c.lb(at(r.layout, 0x74c));
    for line in &lines {
        let font = hud_font(c, this);
        let measure_scale = read_font(c, font as u32, |f| f.scale).map(FpuF32::from_f32);
        let (_, width) = measure_bytes_value(c, font as u32, line, false, measure_scale);
        let x = align_x(c, this, halign, pos[0], width)?;
        let font = hud_font(c, this);
        lend_text(c, line, |c, text| {
            call_stack(c, FONT_DRAW_TEXT, &[font, text], &[x, y], &[]).map(|_| ())
        })?;
        y = y + line_height;
    }
    let font = hud_font(c, this);
    font_scale(c, font, [ONE, ONE]);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Boundary test, on the shared arm-entry kit of `hud_render::tests`: the old body entered at
// 0x1efad4 (`0x330` = 0) with the frame the item loop leaves, against `after_items` followed by
// the typed meter end (`end_meter`: the empty message tail and the state pop). The kit's world
// runs the text helpers, getters, measure, line break, trick name and printf real on the old side
// (their entries dropped) and fakes the rest, journalling what each reads; its seeds choose the
// frame flags (each gate bit of this block with probability 3/4), the panel row, `recovered`,
// the banner, `f25..f29`, players 1/2 and the meter index, and every third fake call changes
// state behind the caller's back. A seed reaches every sub-block of the block over the 256 runs.
// Not covered: more than five trick-name lines. Not reproduced: cycle charges, register residue.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud_render::Item;
    use crate::hud_render::tests::{ArmSetup, arm_boundary};

    #[test]
    fn after_items_arm_entry_matches() {
        static SETUP: ArmSetup = ArmSetup {
            entry: 0x001e_fad4,
            kinds: &[0x40],
            after_items: true,
        };
        fn part(c: &mut Cpu, r: &mut HudRender, _: &Item) -> Res<()> {
            after_items(c, r)
        }
        arm_boundary(&SETUP, part, 256);
    }
}
