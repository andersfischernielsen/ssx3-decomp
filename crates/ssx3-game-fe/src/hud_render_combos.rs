//! n45 list F, part P3 of the typed `cOVStateHUD1P_Render` (0x1ec3f8): the trick-text arms (A13
//! kind 38 and A14 kind 48, one function over `money`), the combo box (A15 kind 3) and the points
//! icon (A16 kind 2). Old body: `game/fe/ovstatehud.rs`, blocks 0x1ee46c, 0x1ee690, 0x1ee8a0 and
//! 0x1eee44 (L4430..5725); map: `target/gate/native/n45/hud/map.md` section 1.3.
//!
//! Every arm is a typed function over the entry's [`HudRender`] and the current [`Item`]; the
//! vectors and colours the old frame kept at `sp + 0x50..0x110` are Rust values. The rectangle
//! the two draw calls write back (read for the combo line, the icon size and its offset) is an
//! owned result (`draw_text_lerp_rect`, `draw_text_elem_rect`). Text produced by `sprintf` is an
//! owned byte vector lent to the one draw call that takes it. The sprite draw of the combo box
//! and the points icon calls `HUD_DrawSprite` by address with buffers lent for those calls.
//!
//! Floats go through `FpuF32` (the results reach guest memory and the draw calls); the `.lit4`
//! constants are read from their gp offsets at the old body's points, so the values are the
//! game's.

use crate::call::gcall;
use crate::festatesskip_2::{at, gp_float, with_stack};
use crate::hud_elements::{
    align_elem_position_value, elem_colour_value, elem_position_value, elem_scale_value,
    elem_size_value,
};
use crate::hud_render::{
    HudRender, Item, Res, TextElem, TextLerp, colour_at, draw_text_elem, draw_text_elem_rect,
    draw_text_lerp_rect, elem, font_offset, pulse, set_layer, sprintf_text,
};
use crate::messagecenter::format_money;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;
use ssx3_game_base::hud::read_hud;
use ssx3_game_sys::printf::Arg;

const ONE: FpuF32 = FpuF32::ONE;
const ZERO: FpuF32 = FpuF32::ZERO;
/// `2.0f` (the font offset the arms restore).
const TWO: FpuF32 = FpuF32(0x4000_0000);
/// `0.5f`.
const HALF: FpuF32 = FpuF32(0x3f00_0000);
/// `640.0f`: the HUD's width, for the mirrored side.
const SCREEN_W: FpuF32 = FpuF32(0x4420_0000);

/// `HUD_DrawSprite(this, texture, pos*, size*, scale*, colour*)`.
const HUD_DRAW_SPRITE: u32 = 0x001f_1190;

/// `this + 0x42c`: the HUD font.
const THIS_FONT: u32 = 0x42c;
/// The combo box's icon textures (`this + 0x4b8`: the box; the second sprite by parameter).
const THIS_TEX_COMBO_BOX: u32 = 0x4b8;
const THIS_TEX_POINTS: u32 = 0x4f0;

/// `F & 0x4000000`: the trick-line group of items is drawn.
const FLAG_TRICKS: u64 = 0x400_0000;
/// `F & 0x200`: money instead of the trick name (A13 draws without it, A14 with it).
const FLAG_MONEY: u64 = 0x200;

/// `.bss` colours the arms start from.
const COLOUR_TRICK_PULSE: u32 = 0x004c_8768;
const COLOUR_COMBO: u32 = 0x004c_8728;
const COLOUR_POINTS: u32 = 0x004c_8748;

/// Format strings and texts in `.rodata`/`.data`.
const FMT_S: u32 = 0x004a_22a0; // "%s"
const FMT_COUNT_X: u32 = 0x004a_22b0; // "%dX"
const FMT_PLUS_S: u32 = 0x004a_22c0; // "+%s"
const COMBO_TEXT: u64 = 0x004a_22c8; // "Combo"
const FMT_COUNT_X_COMBO: u32 = 0x0046_eb70; // "%dX Combo"

/// The element table's alignment, layer fields (`HudElemDef + 0x20..0x22`).
const ELEM_ALIGN_H: u32 = 0x20;
const ELEM_ALIGN_V: u32 = 0x21;
const ELEM_LAYER: u32 = 0x22;

/// The `gp`-relative constants of the two trick-text arms, in the order the old body loads them.
struct TrickConstants {
    /// The factor below which the item pulses (`f21`).
    threshold: i32,
    /// `t * rate` is the pulse's argument.
    rate: i32,
    k1: i32,
    k2: i32,
    amp: i32,
    /// The combo line is drawn while `t` is below this.
    until: i32,
    /// The combo line fades by `(t - threshold) * fade` from the threshold on.
    fade: i32,
}

/// A13 (`HUD_DrawTextLerp` of the trick name).
const NAME: TrickConstants = TrickConstants {
    threshold: -0x5680,
    rate: -0x567c,
    k1: -0x5678,
    k2: -0x5674,
    amp: -0x5670,
    until: -0x566c,
    fade: -0x5668,
};

/// A14 (the money amount in place of the name).
const MONEY: TrickConstants = TrickConstants {
    threshold: -0x5664,
    rate: -0x5660,
    k1: -0x565c,
    k2: -0x5658,
    amp: -0x5654,
    until: -0x5650,
    fade: -0x564c,
};

/// `lb` of a layout byte: the sign-extended byte as the old body loaded it.
fn layout_byte(c: &mut Cpu, element: u64, field: u32) -> u64 {
    c.lb(at(element, field))
}

/// The sign-extended low byte of `v` (`sll 24; sra 24`).
fn signed_byte(v: u64) -> u64 {
    sx((((v as u32) << 24) as i32 >> 24) as u32)
}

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

fn store_floats(c: &mut Cpu, base: u32, values: &[FpuF32]) {
    for (i, v) in values.iter().enumerate() {
        c.sw(base + 4 * i as u32, u64::from(v.0));
    }
}

/// What the combo box and the points icon hand `HUD_DrawSprite`: where it goes (the aligned
/// position), how large, the scale and the colour.
struct SpriteVectors {
    position: [FpuF32; 2],
    size: [FpuF32; 2],
    scale: [FpuF32; 2],
    colour: [FpuF32; 4],
}

/// Lend the four vectors to one or more `HUD_DrawSprite` calls: `f` gets the base of the
/// buffers (`pos`, `size`, `scale` 8 bytes each, then the colour at +0x18).
fn with_sprite_vectors<T>(
    c: &mut Cpu,
    v: &SpriteVectors,
    f: impl FnOnce(&mut Cpu, [u32; 4]) -> Res<T>,
) -> Res<T> {
    scratch(c, 0x30, |c, base| {
        let (pos, size, scale, colour) = (base, base + 8, base + 0x10, base + 0x20);
        store_floats(c, pos, &v.position);
        store_floats(c, size, &v.size);
        store_floats(c, scale, &v.scale);
        store_floats(c, colour, &v.colour);
        f(c, [pos, size, scale, colour])
    })
}

/// `HUD_DrawSprite(this, texture, pos, size, scale, colour)` with lent vectors.
fn draw_sprite(c: &mut Cpu, this: u64, texture: u64, buffers: [u32; 4]) -> Res<()> {
    let [position, size, scale, colour] = buffers;
    gcall(
        c,
        HUD_DRAW_SPRITE,
        [this as u32, texture as u32, position, size, scale, colour],
    )?;
    Ok(())
}

/// The second sprite of the combo box, by the item's parameter (1, 0, 2 and 3 pick a texture of
/// the HUD, anything else draws none).
fn parameter_texture(param: i64) -> Option<u32> {
    match param {
        1 => Some(0x4c4),
        0 => Some(0x4c8),
        2 => Some(0x4c0),
        3 => Some(0x4bc),
        _ => None,
    }
}

/// The combo box's two sprites at the aligned place: the box (`this + 0x4b8`) on the element's
/// layer, then the sprite its parameter picks one layer above.
fn box_sprites(
    c: &mut Cpu,
    r: &HudRender,
    element: u64,
    param: i64,
    vectors: &SpriteVectors,
) -> Res<()> {
    with_sprite_vectors(c, vectors, |c, buffers| {
        let layer = layout_byte(c, element, ELEM_LAYER);
        set_layer(c, layer);
        let texture = hud_word(c, r.this, THIS_TEX_COMBO_BOX);
        draw_sprite(c, r.this, texture, buffers)?;
        let layer = layout_byte(c, element, ELEM_LAYER);
        set_layer(c, layer.wrapping_add(1));
        if let Some(field) = parameter_texture(param) {
            let texture = hud_word(c, r.this, field);
            draw_sprite(c, r.this, texture, buffers)?;
        }
        Ok(())
    })
}

/// The icon beside the combo count (elem 13): `size` is the icon's size, `off_x` how far the
/// position moves (added after the side's mirroring); both sprites are drawn.
fn box_icon(c: &mut Cpu, r: &HudRender, param: i64, size: [FpuF32; 2], off_x: FpuF32) -> Res<()> {
    let element = elem(r, 13);
    let mut position = elem_position_value(c, element as u32);
    let colour = elem_colour_value(c, element as u32);
    if r.m != 0 {
        position[0] = SCREEN_W - position[0];
    }
    position[0] = position[0] + off_x;
    let scale = [ONE, ONE];
    let aligned = align_elem_position_value(c, position, size, scale, r.this, 0, 1, 0)?;
    box_sprites(
        c,
        r,
        element,
        param,
        &SpriteVectors {
            position: aligned,
            size,
            scale,
            colour,
        },
    )
}

/// `font = *(this + 0x42c)`, loaded at the point of use.
fn font(c: &mut Cpu, r: &HudRender) -> u64 {
    hud_word(c, r.this, THIS_FONT)
}

/// `lw hud+field` of a HUD pointer word (`mpHUDFont` or one of `mpGenTexElem`), sign-extended,
/// from the typed HUD (its guest bytes when none lives there).
fn hud_word(c: &mut Cpu, hud: u64, field: u32) -> u64 {
    let word = read_hud(c, hud as u32, |h| match field {
        THIS_FONT => h.hud_font,
        0x494..=0x4f8 => h.gen_tex_elem[((field - 0x494) / 4) as usize],
        _ => panic!("cOVStateHUD1P has no pointer word at {field:#x}"),
    });
    sx(word)
}

/// `HUD_DrawTextLerp(this, font, layout, 2, 0x11, text, M, scale, t, [0, colour, &R, 0x7f, 0x7f])`:
/// the trick line between elements 2 and 0x11; answers the rectangle drawn.
fn lerp_line(
    c: &mut Cpu,
    r: &HudRender,
    it: &Item,
    text: u64,
    scale: [FpuF32; 2],
    colour: [FpuF32; 4],
) -> Res<[FpuF32; 4]> {
    let args = TextLerp {
        font: font(c, r),
        i1: 2,
        i2: 0x11,
        text,
        x: r.m,
        scale: Some(scale),
        t: it.t,
        offset: None,
        colour: Some(colour),
        align: 0x7f,
        valign: 0x7f,
    };
    draw_text_lerp_rect(c, r, &args)
}

/// A13 (item kind 38: the trick name) and A14 (kind 48: the money amount): the line lerps between
/// element 2 and element 0x11 with a pulse while `t` is small, and the "NX Combo" line hangs
/// below it until `t` reaches 0.6.
///
/// Drawn when `F & 0x4000000` and `(F & 0x200 != 0) == money`.
pub fn trick_text(c: &mut Cpu, r: &mut HudRender, it: &Item, money: bool) -> Res<()> {
    let r = &*r;
    if r.flags & FLAG_TRICKS == 0 || (r.flags & FLAG_MONEY != 0) != money {
        return Ok(());
    }
    let k = if money { &MONEY } else { &NAME };
    let face = font(c, r);
    font_offset(c, face, ZERO, ZERO);
    let mut colour = elem_colour_value(c, elem(r, 2) as u32);
    let threshold = gp_float(c, k.threshold);
    let mut p = ONE;
    if it.t.lt(threshold) {
        let x = it.t * gp_float(c, k.rate);
        p = pulse(c, x, k.k1, k.k2, k.amp);
        colour = colour_at(c, COLOUR_TRICK_PULSE);
    }
    let scale = [p, p];
    let rect = if money {
        let text = format_money(c, it.value as u64)?;
        lerp_line(c, r, it, text, scale, colour)?
    } else {
        let line = sprintf_text(c, FMT_S, &[Arg::GuestStr(it.text as u32)]);
        with_text(c, &line, |c, text| lerp_line(c, r, it, text, scale, colour))?
    };
    let until = gp_float(c, k.until);
    if it.t.lt(until) {
        if threshold.lt(it.t) {
            let fade = (it.t - threshold) * gp_float(c, k.fade);
            colour[0] = colour[0] * (ONE - fade);
        }
        let below = [ZERO, -rect[3]];
        let line = sprintf_text(c, FMT_COUNT_X_COMBO, &[Arg::Int(it.count as u64)]);
        with_text(c, &line, |c, text| {
            let args = TextElem {
                font: font(c, r),
                idx: 2,
                text,
                x: r.m,
                scale: Some(scale),
                offset: Some(below),
                colour: Some(colour),
                align: 0x7f,
                valign: 0x7f,
            };
            draw_text_elem_rect(c, r, &args).map(|_| ())
        })?;
    }
    let face = font(c, r);
    font_offset(c, face, TWO, TWO);
    Ok(())
}

/// A15 (item kind 3): the combo box. A pulse while `t < 1` (and the `0x4c8728` colour), the
/// "NX" line and the box sprites for a count of two or more, the "+text" line and the "Combo"
/// line under it, and for a count of one the box sprites beside the "Combo" line instead.
///
/// Drawn when `F & 0x4000000`.
pub fn combo(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
    let r = &*r;
    if r.flags & FLAG_TRICKS == 0 {
        return Ok(());
    }
    let mut cp = None;
    let mut p = ONE;
    if it.t.lt(ONE) {
        cp = Some(colour_at(c, COLOUR_COMBO));
        p = pulse(c, it.t, -0x5648, -0x5644, -0x5640);
    }
    let s1 = [p, p];
    let s2 = [p * gp_float(c, -0xe4c), p * gp_float(c, -0xe48)];
    let many = it.count >= 2;
    if many {
        let label = sprintf_text(c, FMT_COUNT_X, &[Arg::Int(it.count as u64)]);
        let off = [gp_float(c, -0xe3c), gp_float(c, -0xe38)];
        let count_rect = with_text(c, &label, |c, text| {
            let args = TextElem {
                font: font(c, r),
                idx: 0xd,
                text,
                x: r.m | 2,
                scale: Some(s2),
                offset: Some(off),
                colour: cp,
                align: 1,
                valign: 0,
            };
            draw_text_elem_rect(c, r, &args)
        })?;
        // The icon is as high as the count text, beside it.
        let height = count_rect[3];
        let off_x = off[0] + (gp_float(c, -0xe34) - count_rect[2]);
        box_icon(c, r, it.param, [height, height], off_x)?;
    }
    let line = sprintf_text(c, FMT_PLUS_S, &[Arg::GuestStr(it.text as u32)]);
    let m2 = signed_byte(r.m | 2);
    let align = if many { u64::MAX } else { 0 };
    let rect = with_text(c, &line, |c, text| {
        let args = TextElem {
            font: font(c, r),
            idx: 0xd,
            text,
            x: m2,
            scale: Some(s1),
            offset: None,
            colour: cp,
            align,
            valign: u64::MAX,
        };
        draw_text_elem_rect(c, r, &args)
    })?;
    let below = [ZERO, -rect[3]];
    let args = TextElem {
        font: font(c, r),
        idx: 0xd,
        text: COMBO_TEXT,
        x: m2,
        scale: Some(s1),
        offset: Some(below),
        colour: cp,
        align,
        valign: u64::MAX,
    };
    let rect = draw_text_elem_rect(c, r, &args)?;
    if it.count == 1 {
        let side = rect[3] * gp_float(c, -0x563c);
        let off_x = ZERO + (gp_float(c, -0xe20) - rect[2] * HALF);
        box_icon(c, r, it.param, [side, side], off_x)?;
    }
    Ok(())
}

/// A16 (item kind 2): "+text" in the points colour and the points icon (elem 15, `this + 0x4f0`)
/// scaled by the pulse. A pulse while `t < 1` (colour `0x4c8748`), the element's own colour
/// otherwise.
///
/// Drawn when `F & 0x4000000`.
pub fn points_icon(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
    let r = &*r;
    if r.flags & FLAG_TRICKS == 0 {
        return Ok(());
    }
    let mut cp = None;
    let mut p = ONE;
    if it.t.lt(ONE) {
        p = pulse(c, it.t, -0x5638, -0x5634, -0x5630);
        cp = Some(colour_at(c, COLOUR_POINTS));
    }
    let line = sprintf_text(c, FMT_PLUS_S, &[Arg::GuestStr(it.text as u32)]);
    with_text(c, &line, |c, text| {
        let args = TextElem {
            font: font(c, r),
            idx: 0xe,
            text,
            x: r.m,
            scale: Some([p, p]),
            offset: None,
            colour: cp,
            align: 0x7f,
            valign: 0x7f,
        };
        draw_text_elem(c, r, &args)
    })?;
    let element = elem(r, 15);
    let texture = hud_word(c, r.this, THIS_TEX_POINTS);
    let position = elem_position_value(c, element as u32);
    let size = elem_size_value(c, element as u32, texture as u32);
    let scale = elem_scale_value(c, element as u32);
    let scale = [scale[0] * p, scale[1] * p];
    let size = [size[0] * scale[0], size[1] * scale[1]];
    let h = layout_byte(c, element, ELEM_ALIGN_H);
    let v = layout_byte(c, element, ELEM_ALIGN_V);
    let unit = [ONE, ONE];
    let aligned = align_elem_position_value(c, position, size, unit, r.this, r.m, h, v)?;
    let colour = match cp {
        Some(own) => own,
        None => elem_colour_value(c, element as u32),
    };
    with_sprite_vectors(
        c,
        &SpriteVectors {
            position: aligned,
            size,
            scale: unit,
            colour,
        },
        |c, buffers| {
            let layer = layout_byte(c, element, ELEM_LAYER);
            set_layer(c, layer);
            draw_sprite(c, r.this, texture, buffers)
        },
    )
}

// ---------------------------------------------------------------------------------------------
// Arm-entry boundary tests on the entry's shared kit (`hud_render::tests`): the old body is
// entered at the arm's block and compared with the arm followed by what the entry does after it.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud_render::tests::{ArmSetup, arm_boundary};

    // Branches: the kit's seeds pick `t`, count, param, M, flags and the unwinds; the kind of
    // the entered item is the arm's own (A13 38, A14 48, A15 3, A16 2).
    macro_rules! arm_test {
        ($name:ident, $entry:expr, $kind:expr, $part:expr, $seeds:expr) => {
            #[test]
            fn $name() {
                static SETUP: ArmSetup = ArmSetup {
                    entry: $entry,
                    kinds: &[$kind],
                    after_items: false,
                };
                arm_boundary(&SETUP, $part, $seeds);
            }
        };
    }

    fn name(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
        trick_text(c, r, it, false)
    }

    fn money(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
        trick_text(c, r, it, true)
    }

    arm_test!(trick_name_arm_boundary, 0x001e_e46c, 38, name, 160);
    arm_test!(trick_money_arm_boundary, 0x001e_e690, 48, money, 160);
    arm_test!(combo_arm_boundary, 0x001e_e8a0, 3, combo, 256);
    arm_test!(points_icon_arm_boundary, 0x001e_ee44, 2, points_icon, 160);
}
