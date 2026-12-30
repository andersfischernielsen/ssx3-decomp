//! n19 writer 1: the HUD text draws (`HUD_DrawWobbleText`, `HUD_DrawIconText`), the
//! pre-race load state update, the front-end module render and the popup-screen push: the
//! functions the n17 and n18 writers left legacy for budget.
//!
//! Persistent guest layouts (the HUD font object, the screens, the state objects) keep their
//! addresses and field offsets and are reached through named offsets; every temporary is a
//! Rust local. Calls into code that is not typed here stay address bridges that prepare the
//! registers the old body had defined. Scratch below `sp` is lent only for the duration of one
//! call that reads it (a character buffer, a vertex array). Nothing here charges cycles, opens
//! guest stack frames or services kernel objects.
//!
//! Entries that stay legacy, with the exact reason, are listed in
//! `target/gate/native/n19/festatesskip/report.txt`.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored
//! adapters are listed in the test-only `CANDIDATES`.

use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::V0;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers (this file only).

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + imm`, sign-extended into a whole register (an interior pointer).
#[allow(dead_code)]
fn addi(base: u64, imm: i32) -> u64 {
    sx((base as u32).wrapping_add(imm as u32))
}

/// A typed word of the game module at `module` (sign-extended, as `lw` would give it).
fn game_module_word(c: &mut Cpu, module: u64, f: impl FnOnce(&GameModule) -> u32) -> u64 {
    sx(c.read_object::<GameModule, _>(module as u32, f))
}

/// A typed word of the AI manager at `ai` (sign-extended, as `lw` would give it).
fn ai_word(c: &mut Cpu, ai: u64, f: impl FnOnce(&Ai) -> i32) -> u64 {
    sx(c.read_object::<Ai, _>(ai as u32, |a| f(a) as u32))
}

/// `lw base+field`, sign-extended.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
#[allow(dead_code)]
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// A float word at `base + field` (`lwc1`).
#[allow(dead_code)]
fn fl(c: &mut Cpu, base: u64, field: u32) -> FpuF32 {
    FpuF32(c.lw(at(base, field)) as u32)
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// `lw gp+offset`, sign-extended.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = (c.g[GP][0] as u32).wrapping_add(offset as u32);
    c.lw(address)
}

/// `swc1 value, base+field`.
fn fw(c: &mut Cpu, base: u64, field: u32, value: FpuF32) {
    c.sw(at(base, field), value.0 as u64);
}

/// Eight bytes at `address` as `ldl`/`ldr` (an unaligned doubleword) read them.
fn load64(c: &mut Cpu, address: u32) -> u64 {
    let mut value = 0u64;
    for i in 0..8 {
        value |= c.lbu(address.wrapping_add(i)) << (8 * i);
    }
    value
}

/// Eight bytes at `address` as `sdl`/`sdr` (an unaligned doubleword) write them.
fn store64(c: &mut Cpu, address: u32, value: u64) {
    for i in 0..8 {
        c.sb(address.wrapping_add(i), value >> (8 * i));
    }
}

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this` and the target (the table pointer, the delta and
/// the target are read in the order the compiled code reads them).
fn vslot(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method at byte offset `slot` of `object`'s table (`this = object + delta`,
/// the table pointer at `object + vtable_field`); `args` follow `this` in a1...
fn vcall(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32, args: &[u64]) -> R<u64> {
    let (receiver, target) = vslot(c, object, vtable_field, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// HUD_DrawWobbleText (ovstatehud.cpp, `cOVStateHUD1P_renderExplodeText`).

/// `strlen(text)` (0x416810) and `Font_DrawText(font, text)` (0x391cb0, the position in
/// `f12`/`f13`).
const STRLEN: u32 = 0x0041_6810;
const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;

/// The HUD font object: the glyph count (`+0`), the glyph table (`+4`, 12-byte entries `{ u16
/// code; u8 width; ...; i8 bearing at +9 }`, sorted by code beyond the first `last - first + 1`
/// direct entries), the default glyph (`+8`), the first and last direct code (`+0xc`, `+0x10`)
/// and the two scales (`+0x30`/`+0x34` natural, `+0x38`/`+0x3c` current).
mod font {
    #[cfg(test)]
    pub const COUNT: u32 = 0x00;
    #[cfg(test)]
    pub const TABLE: u32 = 0x04;
    #[cfg(test)]
    pub const DEFAULT: u32 = 0x08;
    #[cfg(test)]
    pub const FIRST: u32 = 0x0c;
    #[cfg(test)]
    pub const LAST: u32 = 0x10;
    #[cfg(test)]
    pub const NATURAL_X: u32 = 0x30;
    #[cfg(test)]
    pub const NATURAL_Y: u32 = 0x34;
    #[cfg(test)]
    pub const SCALE_X: u32 = 0x38;
    pub const GLYPH_SIZE: u32 = 0x0c;
    pub const GLYPH_WIDTH: u32 = 0x02;
    pub const GLYPH_BEARING: u32 = 0x09;
}

/// Two doublewords (`ldl`/`ldr` of four colour floats) as the float words they hold.
fn words_color(words: [u64; 2]) -> [f32; 4] {
    [
        f32::from_bits(words[0] as u32),
        f32::from_bits((words[0] >> 32) as u32),
        f32::from_bits(words[1] as u32),
        f32::from_bits((words[1] >> 32) as u32),
    ]
}

/// The four colour floats as two doublewords (the bits `load64` of the guest bytes gives).
fn shadow_words(color: &[f32; 4]) -> [u64; 2] {
    let b = |i: usize| u64::from(color[i].to_bits());
    [b(0) | b(1) << 32, b(2) | b(3) << 32]
}

/// The glyph of the signed character `ch` in `font`: the direct entry when the character is
/// inside the font's first/last range, a binary search over the sorted tail above it, the
/// default glyph when the search fails. Below the first code the glyph is the null pointer
/// (the caller reads its width and bearing at addresses 2 and 9, as the game does).
fn font_glyph(c: &mut Cpu, font: u64, ch: i64) -> u64 {
    let (first, last, count, table, default) = read_font(c, font as u32, |f| {
        (
            f.first_code,
            f.last_linear_code,
            f.num_glyphs,
            sx(f.glyphs),
            sx(f.missing_glyph),
        )
    });
    let (first, last) = (i64::from(first), i64::from(last));
    if ch < first {
        return 0;
    }
    if last < ch {
        let mut hi = i64::from(count);
        let mut lo = sx((last as u32).wrapping_sub(first as u32)) as i64;
        let mut sum = sx((lo as u32).wrapping_add(hi as u32));
        loop {
            let middle = sx(((sum as u32) as i32 >> 1) as u32);
            let offset = sx((middle as u32).wrapping_mul(font::GLYPH_SIZE));
            let entry = sx((offset as u32).wrapping_add(table as u32));
            let code = c.lhu(entry as u32) as i64;
            if ch == code {
                return entry;
            }
            if ch < code {
                hi = middle as i64;
            } else {
                lo = sx((middle as u32).wrapping_add(1)) as i64;
            }
            let more = lo < hi;
            sum = sx((lo as u32).wrapping_add(hi as u32));
            if !more {
                return default;
            }
        }
    }
    // Inside the direct range: `table + ch * 12 - first * 12` (32-bit wrap).
    let by_char = (ch as u32).wrapping_mul(font::GLYPH_SIZE);
    let by_first = (first as u32).wrapping_mul(font::GLYPH_SIZE);
    sx((table as u32).wrapping_add(by_char).wrapping_sub(by_first))
}

/// `HUD_DrawWobbleText(_, text, font, scale (f12), x (f13), y (f14))` (0x1f14b0): draws `text`
/// one character at a time through `Font_DrawText`; every character is displaced from the
/// running pen position by a pseudo-random offset derived from its code and its distance from
/// the middle of the string (the x offset negated left of the middle, the y offset always
/// negated, both times the scale), and the pen advances by the glyph's width plus bearing times
/// the font's current/natural x scale ratio. Answers its `v0`: the strlen answer for an empty
/// text, else the last glyph's advance.
pub fn hud_draw_wobble_text(
    c: &mut Cpu,
    _hud: u64,
    text: u64,
    font: u64,
    scale: FpuF32,
    pen_x: FpuF32,
    pen_y: FpuF32,
) -> R<u64> {
    let (scale_x, natural_x) = read_font(c, font as u32, |f| (f.scale[0], f.base_scale[0]));
    let ratio = FpuF32::from_f32(scale_x).div(FpuF32::from_f32(natural_x));
    let length = call(c, STRLEN, &[text])?;
    if (length as i64) <= 0 {
        return Ok(length);
    }
    let half = ((length as u32) as i32 >> 1) as u32;
    let mut pen_x = pen_x;
    let mut index = 0u64;
    lend(c, 0x10, |c, buffer| {
        // The one-character string lent to `Font_DrawText`: the character, then a terminator.
        c.sb(buffer.wrapping_add(1), 0);
        loop {
            let ch = c.lbu(at(text, index as u32)) as u32;
            c.sb(buffer, ch as u64);
            let distance = (index as u32).wrapping_sub(half) as i32;
            let (steps, negative) = match distance {
                0 => (1i32, false),
                d if d < 0 => (0i32.wrapping_sub(d), true),
                d => (d, false),
            };
            let twice = steps
                .wrapping_shl(1)
                .wrapping_mul(((ch & 0x7f) >> 1) as i32);
            let y_offset = (twice.wrapping_shl(2).wrapping_add(twice) as u32) & 0x7f;
            let x_offset = (steps.wrapping_mul((ch & 0xf) as i32).wrapping_shl(2) as u32) & 0x7f;
            let mut dx = FpuF32::from_i32(x_offset as i32);
            let dy = -FpuF32::from_i32(y_offset as i32);
            if negative {
                dx = -dx;
            }
            c.f[12] = (pen_x + scale * dx).0;
            c.f[13] = (pen_y + scale * dy).0;
            call(c, FONT_DRAW_TEXT, &[font, sx(buffer)])?;
            // The character, signed (the lent buffer is only read by the callee).
            let glyph = font_glyph(c, font, ch as u8 as i8 as i64);
            let width = c.lbu(at(glyph, font::GLYPH_WIDTH));
            index = sx((index as u32).wrapping_add(1));
            let bearing = c.lb(at(glyph, font::GLYPH_BEARING));
            let advance = sx((bearing as u32).wrapping_add(width as u32));
            pen_x = pen_x + FpuF32::from_i32(advance as u32 as i32) * ratio;
            if (index as i64) >= (length as i64) {
                return Ok(advance);
            }
        }
    })
}

/// The adapter: `a1` text, `a2` font, `f12` scale, `f13` x, `f14` y.
pub fn hud_draw_wobble_text_a(c: &mut Cpu) {
    adapt(c, hud_draw_wobble_text_a_entry)
}

fn hud_draw_wobble_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let hud = a.d(0);
    let text = a.d(1);
    let font = a.d(2);
    let scale = a.f(0);
    let pen_x = a.f(1);
    let pen_y = a.f(2);
    Ok(Out::raw(hud_draw_wobble_text(
        c, hud, text, font, scale, pen_x, pen_y,
    )?))
}

// ---------------------------------------------------------------------------------------------
// HUD_DrawIconText (ovstatehud.cpp, `drawTextPictLine`).

/// `Font_DrawTextW(font, text)` (0x391e30, the position in `f12`/`f13`).
const FONT_DRAW_TEXT_W: u32 = 0x0039_1e30;
/// The graphics manager (`gp - 0x854`): its current draw state (`+0xe84`, the texture id halfword
/// at `+0x10` of that), and the table behind `+0x10d8` whose slot `0x238` is `RenderTriStrip(this,
/// count, vertices, 0)`.
const GP_GRAPHICS: i32 = -0x854;
const GRAPHICS_STATE: u32 = 0xe84;
const STATE_TEXTURE: u32 = 0x10;
const GRAPHICS_TABLE: u32 = 0x10d8;
const GRAPHICS_TRI_STRIP: u32 = 0x238;
/// A vertex handed to `RenderTriStrip`: 0x30 bytes, `{ u, v, 1.0, pad, four colour words at +0x10,
/// position (x, y, z, w) at +0x20 }`.
const VERTEX_SIZE: u32 = 0x30;

/// The text-and-picture line: width (`+0`), height (`+4`), the font (`+8`), the font's y offset
/// (`+0xc`), the font scale base (`+0x10`, `+0x14`), the element count (`+0x18`) and the elements
/// from `+0x1c`: 8-byte `{ float width; pointer }`, even ones a wide string, odd ones a picture
/// record (texture id at `+8`, size at `+0xc`/`+0x10`, uv corners at `+0x14..+0x20`).
mod icon {
    pub const WIDTH: u32 = 0x00;
    pub const HEIGHT: u32 = 0x04;
    pub const FONT: u32 = 0x08;
    pub const FONT_OFFSET_Y: u32 = 0x0c;
    pub const FONT_SCALE_X: u32 = 0x10;
    pub const FONT_SCALE_Y: u32 = 0x14;
    pub const COUNT: u32 = 0x18;
    pub const ELEMS: u32 = 0x1c;
    pub const ELEM_SIZE: u32 = 8;
    pub const PIC_TEXTURE: u32 = 0x08;
    pub const PIC_WIDTH: u32 = 0x0c;
    pub const PIC_HEIGHT: u32 = 0x10;
    pub const PIC_U0: u32 = 0x14;
    pub const PIC_V0: u32 = 0x18;
    pub const PIC_U1: u32 = 0x1c;
    pub const PIC_V1: u32 = 0x20;
}

/// One picture of the line: the textured quad (four vertices of `RenderTriStrip(4, vertices, 0)`,
/// lent for that one call) at `x0..x1`, `y0..y1`.
fn icon_draw_picture(
    c: &mut Cpu,
    graphics: u64,
    uv: [u32; 4],
    x: [FpuF32; 2],
    y: [FpuF32; 2],
    colors: [u32; 4],
) -> R<u64> {
    let one = FpuF32::ONE;
    lend(c, 4 * VERTEX_SIZE, |c, vertices| {
        let corners = [(0, 0), (1, 0), (0, 1), (1, 1)];
        for (index, (cx, cy)) in corners.into_iter().enumerate() {
            let base = vertices.wrapping_add(VERTEX_SIZE * index as u32);
            c.sw(base, uv[cx * 2] as u64);
            c.sw(base.wrapping_add(4), uv[cy * 2 + 1] as u64);
            c.sw(base.wrapping_add(8), one.0 as u64);
            c.sw(base.wrapping_add(0x10), colors[1] as u64);
            c.sw(base.wrapping_add(0x14), colors[2] as u64);
            c.sw(base.wrapping_add(0x18), colors[3] as u64);
            c.sw(base.wrapping_add(0x1c), colors[0] as u64);
            c.sw(base.wrapping_add(0x20), x[cx].0 as u64);
            c.sw(base.wrapping_add(0x24), y[cy].0 as u64);
            c.sw(base.wrapping_add(0x28), 0);
            c.sw(base.wrapping_add(0x2c), one.0 as u64);
        }
        vcall(
            c,
            graphics,
            GRAPHICS_TABLE,
            GRAPHICS_TRI_STRIP,
            &[4, sx(vertices), 0],
        )
    })
}

/// `HUD_DrawIconText(self, pos, scale, color, alignX (t0), alignY (t1))` (0x1e95a0): draws the
/// line's elements left to right from `pos` (moved in place: first by the alignment, then past
/// every element drawn): the even elements as wide text through the font, the odd ones as
/// textured quads one text line high centred on the line. The font's scale, colour and shadow
/// colour (the alpha scaled by the colour's) are set for the line and put back afterwards (the
/// shadow colour restored, the scale reset to the natural size). Answers the font (`v0`), or 0
/// for an empty line.
pub fn hud_draw_icon_text(
    c: &mut Cpu,
    this: u64,
    pos: u64,
    scale: u64,
    color: u64,
    align_x: u64,
    align_y: u64,
) -> R<u64> {
    let count = rd(c, this, icon::COUNT);
    if count == 0 {
        return Ok(0);
    }
    let half = FpuF32(0x3f00_0000);
    let one = FpuF32::ONE;
    let alpha = fl(c, color, 0);
    let font = rd(c, this, icon::FONT);
    let saved = read_font(c, font as u32, |f| shadow_words(&f.shadow_color));
    // The line's text size, and the shadow colour with its alpha (the first float) scaled.
    let size_x = fl(c, this, icon::FONT_SCALE_X) * fl(c, scale, 0);
    let size_y = fl(c, this, icon::FONT_SCALE_Y) * fl(c, scale, 4);
    let shadow_alpha = FpuF32(saved[0] as u32) * alpha;
    let shadow = [(saved[0] & !0xffff_ffff) | shadow_alpha.0 as u64, saved[1]];
    let natural = read_font(c, font as u32, |f| f.base_scale);
    let natural_x = FpuF32::from_f32(natural[0]);
    let natural_y = FpuF32::from_f32(natural[1]);
    with_font(c, font as u32, |f| {
        f.scale = [(natural_x * size_x).to_f32(), (natural_y * size_y).to_f32()];
    });
    let font = rd(c, this, icon::FONT);
    let line_color = [load64(c, at(color, 0)), load64(c, at(color, 8))];
    with_font(c, font as u32, |f| f.color = words_color(line_color));
    let font = rd(c, this, icon::FONT);
    with_font(c, font as u32, |f| f.shadow_color = words_color(shadow));
    // The alignment of `pos`: centred on 0, right-aligned above, left-aligned below.
    if align_x == 0 {
        let factor = fl(c, scale, 0);
        let extent = fl(c, this, icon::WIDTH);
        let value = fl(c, pos, 0);
        fw(c, pos, 0, value - extent * factor * half);
    } else if (align_x as i64) > 0 {
        let factor = fl(c, scale, 0);
        let extent = fl(c, this, icon::WIDTH);
        let value = fl(c, pos, 0);
        fw(c, pos, 0, value - extent * factor);
    }
    if align_y == 0 {
        let factor = fl(c, scale, 4);
        let extent = fl(c, this, icon::HEIGHT);
        let value = fl(c, pos, 4);
        fw(c, pos, 4, value - extent * factor * half);
    } else if (align_y as i64) > 0 {
        let factor = fl(c, scale, 4);
        let extent = fl(c, this, icon::HEIGHT);
        let value = fl(c, pos, 4);
        fw(c, pos, 4, value - extent * factor);
    }
    let scale_y = fl(c, scale, 4);
    let height = fl(c, this, icon::HEIGHT);
    let font_offset = fl(c, this, icon::FONT_OFFSET_Y);
    let pen_y = fl(c, pos, 4);
    let line_offset = font_offset * scale_y;
    let centre = pen_y + height * scale_y * half;
    // The vertex colours: the colour times 128, truncated (the first channel at +0x1c).
    let k128 = FpuF32(0x4300_0000);
    let mut colors = [0u32; 4];
    for (k, word) in colors.iter_mut().enumerate() {
        *word = (fl(c, color, 4 * k as u32) * k128).to_i32() as u32;
    }
    let mut entry = addi(this, icon::ELEMS as i32);
    let mut index = 0u64;
    if (rd(c, this, icon::COUNT) as i64) > 0 {
        loop {
            if index & 1 == 0 {
                let text = rd(c, entry, 4);
                if c.lhu(at(text, 0)) != 0 {
                    let y = fl(c, pos, 4) + line_offset;
                    let font = rd(c, this, icon::FONT);
                    c.f[13] = y.0;
                    c.f[12] = fl(c, pos, 0).0;
                    call(c, FONT_DRAW_TEXT_W, &[font, text])?;
                    let advance = fl(c, entry, 0) * fl(c, scale, 0);
                    let x = fl(c, pos, 0);
                    fw(c, pos, 0, x + advance);
                }
            } else {
                let image = rd(c, entry, 4);
                let w = fl(c, image, icon::PIC_WIDTH) * fl(c, scale, 0);
                let x0 = fl(c, pos, 0);
                let h = fl(c, image, icon::PIC_HEIGHT) * fl(c, scale, 4);
                let x1 = x0 + w;
                let y0 = centre - h * half;
                let y1 = y0 + h;
                let u0 = c.lw(at(image, icon::PIC_U0)) as u32;
                let v0 = c.lw(at(image, icon::PIC_V0)) as u32;
                let u1 = c.lw(at(image, icon::PIC_U1)) as u32;
                let v1 = c.lw(at(image, icon::PIC_V1)) as u32;
                let texture = rd(c, image, icon::PIC_TEXTURE);
                let graphics = gpw(c, GP_GRAPHICS);
                let state = rd(c, graphics, GRAPHICS_STATE);
                c.sh(at(state, STATE_TEXTURE), texture);
                let graphics = gpw(c, GP_GRAPHICS);
                icon_draw_picture(c, graphics, [u0, v0, u1, v1], [x0, x1], [y0, y1], colors)?;
                let x = fl(c, pos, 0);
                fw(c, pos, 0, x + w);
            }
            index = sx((index as u32).wrapping_add(1));
            entry = addi(entry, icon::ELEM_SIZE as i32);
            if (index as i64) >= (rd(c, this, icon::COUNT) as i64) {
                break;
            }
        }
    }
    // The shadow colour back, and the font scale at the natural size.
    let font = rd(c, this, icon::FONT);
    with_font(c, font as u32, |f| f.shadow_color = words_color(saved));
    let font = rd(c, this, icon::FONT);
    let natural = read_font(c, font as u32, |f| f.base_scale);
    let natural_y = FpuF32::from_f32(natural[1]);
    with_font(c, font as u32, |f| {
        f.scale = [natural[0], (natural_y * one).to_f32()];
    });
    Ok(font)
}
pub fn hud_draw_icon_text_a(c: &mut Cpu) {
    adapt(c, hud_draw_icon_text_a_entry)
}

fn hud_draw_icon_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let pos = a.d(1);
    let scale = a.d(2);
    let color = a.d(3);
    let align_x = a.d(4);
    let align_y = a.d(5);
    Ok(Out::raw(hud_draw_icon_text(
        c, this, pos, scale, color, align_x, align_y,
    )?))
}

// ---------------------------------------------------------------------------------------------
// GameStatePreRaceLoad_Update (festateloadscreen.cpp, `cGFEventStartState`).

/// The pre-race load state: the reset flag (`+0x10`), the "start list" flag (`+0x14`) and the
/// load phase (`+0x1c`, 0..=4: wait for the intro list, set the riders up, load them, wait for
/// the scripts and hand over).
mod prl {
    pub const RESET: u32 = 0x10;
    pub const START: u32 = 0x14;
    pub const STATE: u32 = 0x1c;
}

/// gp-relative globals: the application (`+0x84` its UI, `+0x94` the load indicator), the script
/// engine and the holder of the AI manager (`+0xc`).
const GP_APP: i32 = -0x848;
const GP_ENGINE: i32 = -0x84c;
const GP_AI: i32 = -0x488;
/// The game options record: the race mode (`D_00535c10`), the "keep riders" flag and the previous
/// mode (bytes).
const RACE_MODE: u32 = 0x0053_5c10;
/// The AI manager's rider counts (`+0x80`, `+0x84`) and the flags set from them (`+0x14`,
/// `+0x8c`); only the fixture writes them by offset.
#[cfg(test)]
mod mgr {
    pub const COUNT_A: u32 = 0x80;
    pub const COUNT_B: u32 = 0x84;
}

const LOAD_INDICATOR_SET_BUSY: u32 = 0x001f_36c0;
const LOAD_INDICATOR_CLEAR_BUSY: u32 = 0x001f_36d8;
const LIST_PLAY_STATUS: u32 = 0x0027_9220;
const LIST_SET_PAUSED: u32 = 0x0027_9040;
const LIST_ACTIVE_FIELD: u32 = 0x0027_9298;
const LIST_GET_STATE: u32 = 0x0027_91d8;
const LIST_START: u32 = 0x0027_8f68;
const LIST_ENTRY_TYPE: u32 = 0x0027_9148;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const CHECK_INTRO_SCRIPT: u32 = 0x0023_4910;
const GAME_STATE_GOTO_NEXT: u32 = 0x0023_3aa0;
const AI_RESET_COMPUTER_RENDER_SLOTS: u32 = 0x0012_ab20;
const AI_RESET_ACTOR_RENDER_SLOTS: u32 = 0x0012_ac48;
const AI_SETUP_COMPUTER_RIDERS: u32 = 0x0012_8958;
const AI_SETUP_ACTOR_RIDERS: u32 = 0x0012_8998;
const AI_SET_RIDER_ORDER_MODE: u32 = 0x0012_8a48;
const AI_ALL_RIDERS_LOADED: u32 = 0x0012_a180;
const AI_LOAD_NEXT_RIDER: u32 = 0x0012_96f8;
const AI_RESET_RIDERS_DEFAULT: u32 = 0x0012_89f0;
const AI_COMPUTER_HAVE_RENDER_SLOTS: u32 = 0x0012_abd0;
const AI_ACTOR_HAVE_RENDER_SLOTS: u32 = 0x0012_acf8;
const AI_REMOVE_COMPUTER_RIDERS: u32 = 0x0012_b030;
const AI_REMOVE_ACTOR_RIDERS: u32 = 0x0012_b000;

/// The AI manager (`*(gp - 0x488) + 0xc`), read afresh at every use.
fn ai_manager(c: &mut Cpu) -> u64 {
    let holder = gpw(c, GP_AI);
    game_module_word(c, holder, |g| g.ai)
}

/// The load indicator (`app + 0x84`, then `+0x94`).
fn load_indicator(c: &mut Cpu) -> u64 {
    let app = gpw(c, GP_APP);
    let ui = rd(c, app, 0x84);
    game_module_word(c, ui, |g| g.load_indicator)
}

/// Phase 1: set the riders up for the race mode in the options record. The reset modes (mode 4,
/// mode 5 after anything but 4, mode 6 after anything but 5) free the render slots of both rider
/// groups and set the reset flag; otherwise a clear "keep" byte sets both groups up (the actors
/// as mode 0 or 2) and clears the manager's flag at `+0x8c`. Then the rider order mode (0, and 1
/// for modes 0 and 5, 2 for the others but 4) and phase 2. Answers 2.
fn pre_race_setup_riders(c: &mut Cpu, this: u64) -> R<u64> {
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[instance, 0])?;
    call(c, CHECK_INTRO_SCRIPT, &[this])?;
    let mode = c.lb(RACE_MODE) as i64;
    let keep = c.lb(RACE_MODE + 1) as i64;
    let previous = c.lb(RACE_MODE + 2) as i64;
    if mode == 4 || (mode == 5 && previous != 4) || (mode == 6 && previous != 5) {
        let manager = ai_manager(c);
        call(c, AI_RESET_COMPUTER_RENDER_SLOTS, &[manager])?;
        let manager = ai_manager(c);
        call(c, AI_RESET_ACTOR_RENDER_SLOTS, &[manager])?;
        wr(c, this, prl::RESET, 1);
    } else if keep == 0 {
        let manager = ai_manager(c);
        call(c, AI_SETUP_COMPUTER_RIDERS, &[manager])?;
        let manager = ai_manager(c);
        let actors = ai_word(c, manager, |a| a.computers_allocated);
        let manager = if actors != 0 {
            ai_manager(c)
        } else {
            let group = if mode == 0 { 0 } else { 2 };
            call(c, AI_SETUP_ACTOR_RIDERS, &[manager, group])?;
            ai_manager(c)
        };
        c.object::<Ai>(manager as u32).computer_actors_active = 0;
    }
    let manager = ai_manager(c);
    call(c, AI_SET_RIDER_ORDER_MODE, &[manager, 0])?;
    if mode == 5 || mode == 0 {
        let manager = ai_manager(c);
        call(c, AI_SET_RIDER_ORDER_MODE, &[manager, 1])?;
    } else if mode != 4 {
        let manager = ai_manager(c);
        call(c, AI_SET_RIDER_ORDER_MODE, &[manager, 2])?;
    }
    wr(c, this, prl::STATE, 2);
    Ok(2)
}

/// Phase 3: wait for the second script list to stop playing, flag the manager's rider groups,
/// start the first list (the start flag at `+0x14` clear selects its first argument) and, once it
/// has played (or its first entry is of type 5), reset the riders (not in mode 4), and wait for
/// the render slots of both groups before they are removed; then phase 4 and the hand-over.
/// Answers the callee's answer that ended the call, or the AI holder when it waits on the slots.
fn pre_race_wait_scripts(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = gpw(c, GP_ENGINE);
    let status = call(c, LIST_PLAY_STATUS, &[engine, 1])?;
    if status != 0 {
        return Ok(status);
    }
    let manager = ai_manager(c);
    if (ai_word(c, manager, |a| a.actors_allocated) as i64) > 0 {
        c.object::<Ai>(manager as u32).computer_actors_active = 1;
    }
    let manager = ai_manager(c);
    if (ai_word(c, manager, |a| a.computers_allocated) as i64) > 0 {
        c.object::<Ai>(manager as u32).computers_active = 1;
    }
    let engine = gpw(c, GP_ENGINE);
    let list_state = call(c, LIST_GET_STATE, &[engine, 0])?;
    let engine = gpw(c, GP_ENGINE);
    if list_state == 2 {
        let start = rd(c, this, prl::START);
        return call(c, LIST_START, &[engine, 0, (start < 1) as u64, 1]);
    }
    let status = call(c, LIST_PLAY_STATUS, &[engine, 0])?;
    let engine = gpw(c, GP_ENGINE);
    let kind = call(c, LIST_ENTRY_TYPE, &[engine, 0, 0])?;
    if status != 0 && (kind ^ 5) != 0 {
        return Ok(kind ^ 5);
    }
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[instance, 0])?;
    if c.lb(RACE_MODE) != 4 {
        let manager = ai_manager(c);
        call(c, AI_RESET_RIDERS_DEFAULT, &[manager])?;
        let manager = ai_manager(c);
        if (ai_word(c, manager, |a| a.computers_allocated) as i64) > 0 {
            c.object::<Ai>(manager as u32).computers_active = 1;
        }
    }
    if rd(c, this, prl::RESET) != 0 {
        let manager = ai_manager(c);
        if call(c, AI_COMPUTER_HAVE_RENDER_SLOTS, &[manager])? == 0 {
            return Ok(gpw(c, GP_AI));
        }
        let manager = ai_manager(c);
        if call(c, AI_ACTOR_HAVE_RENDER_SLOTS, &[manager])? == 0 {
            return Ok(gpw(c, GP_AI));
        }
        let manager = ai_manager(c);
        call(c, AI_REMOVE_COMPUTER_RIDERS, &[manager])?;
        let manager = ai_manager(c);
        call(c, AI_REMOVE_ACTOR_RIDERS, &[manager])?;
        wr(c, this, prl::RESET, 0);
    }
    wr(c, this, prl::STATE, 4);
    call(c, GAME_STATE_GOTO_NEXT, &[this])
}

/// `GameStatePreRaceLoad_Update(this)` (0x2343b0): while the phase is below 3 the load indicator
/// is busy (reason 2) and a playing first script list (status 4) is paused; from phase 3 on a
/// paused list (status 3) is resumed and the indicator cleared. Then the phase dispatches (jump
/// table at 0x47c020, phases 0..=4; anything else answers `0x480000`): 0 waits for the active
/// list field to clear, 1 sets the riders up, 2 loads the riders one by one, 3 waits for the
/// scripts, 4 does nothing. Answers the `v0` the old body leaves.
pub fn game_state_pre_race_load_update(c: &mut Cpu, this: u64) -> R<u64> {
    if (rd(c, this, prl::STATE) as i64) < 3 {
        let indicator = load_indicator(c);
        call(c, LOAD_INDICATOR_SET_BUSY, &[indicator, 2])?;
        let engine = gpw(c, GP_ENGINE);
        if call(c, LIST_PLAY_STATUS, &[engine, 0])? == 4 {
            let engine = gpw(c, GP_ENGINE);
            call(c, LIST_SET_PAUSED, &[engine, 0, 1])?;
        }
    } else {
        let engine = gpw(c, GP_ENGINE);
        if call(c, LIST_PLAY_STATUS, &[engine, 0])? == 3 {
            let engine = gpw(c, GP_ENGINE);
            call(c, LIST_SET_PAUSED, &[engine, 0, 0])?;
        }
        let indicator = load_indicator(c);
        call(c, LOAD_INDICATOR_CLEAR_BUSY, &[indicator, 2])?;
    }
    match rd(c, this, prl::STATE) {
        0 => {
            let engine = gpw(c, GP_ENGINE);
            let active = call(c, LIST_ACTIVE_FIELD, &[engine])?;
            if active != 0 {
                return Ok(active);
            }
            wr(c, this, prl::STATE, 1);
            Ok(1)
        }
        1 => pre_race_setup_riders(c, this),
        2 => {
            let manager = ai_manager(c);
            if call(c, AI_ALL_RIDERS_LOADED, &[manager])? == 0 {
                let manager = ai_manager(c);
                return call(c, AI_LOAD_NEXT_RIDER, &[manager]);
            }
            wr(c, this, prl::STATE, 3);
            Ok(3)
        }
        3 => pre_race_wait_scripts(c, this),
        // The jump table entry for phase 4 is the epilogue; `v0` is the table's address.
        4 => Ok(0x0047_c020),
        _ => Ok(0x0048_0000),
    }
}
pub fn game_state_pre_race_load_update_a(c: &mut Cpu) {
    adapt(c, game_state_pre_race_load_update_a_entry)
}

fn game_state_pre_race_load_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(game_state_pre_race_load_update(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// FEModule_Render (fereal.cpp, `cRealFE::render`).

/// The front-end module: the UI engine (`+0xc`), the clear colour (three floats at `+0x10`), the
/// fog/colour block handed to the graphics manager (`+0x50`), the rider previews (`+0xb0`), the
/// movie player (`+0xb5ad4`) and the render-fade counter (`+0xb5adc`).
mod module {
    pub const ENGINE: u32 = 0x0c;
    pub const CLEAR_COLOR: u32 = 0x10;
    pub const BLOCK: u32 = 0x50;
    pub const PREVIEWS: u32 = 0xb0;
    pub const VIDEO: u32 = 0xb5ad4;
    pub const FADE_COUNTER: u32 = 0xb5adc;
}

/// `gp - 0x1724`: nonzero while the screen is covered (a black quad is drawn instead of the
/// scene).
const GP_COVER: i32 = -0x1724;
/// `gp - 0x5970`: the audio update's time step (a float).
const GP_AUDIO_STEP: i32 = -0x5970;
/// The draw-state block copied into every pushed state (`D_00501420`, 0x14 bytes).
const RENDER_STATE_TEMPLATE: u32 = 0x0050_1420;
const APP_RENDER_FADE: u32 = 0x0023_1d60;
const VIDEO_PLAYER_RENDER: u32 = 0x0025_3890;
const UI_RENDER_STATE_MGR: u32 = 0x0039_8018;
const RENDER_RIDER_PREVIEWS: u32 = 0x001a_0598;
const UI_ENGINE_RENDER: u32 = 0x0039_7df8;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_UPDATE: u32 = 0x0028_5bf8;

/// The graphics manager's slots used here (byte offset of the `{ delta, fn }` entry in the table
/// behind `+0x10d8`): `READY` answers whether a frame can be drawn, `BEGIN`/`END` bracket the frame
/// (`0xa8`/`0xa0`), the others set up and tear down views (`0xf8`/`0x100`, `0xb0`), take the clear
/// colour (`0xc8`, floats), a block (`0x110`) and an orthographic projection (`0xd0`, floats), and
/// answer the screen width and height (`0x50`, `0x58`).
mod graphics {
    pub const READY: u32 = 0x88;
    pub const END: u32 = 0xa0;
    pub const BEGIN: u32 = 0xa8;
    pub const POP_VIEW: u32 = 0xb0;
    pub const CLEAR_COLOR: u32 = 0xc8;
    pub const ORTHO: u32 = 0xd0;
    pub const PUSH_VIEW: u32 = 0xf8;
    pub const POP_VIEWPORT: u32 = 0x100;
    pub const SET_BLOCK: u32 = 0x110;
    pub const WIDTH: u32 = 0x50;
    pub const HEIGHT: u32 = 0x58;
}

/// A virtual call on the graphics manager (`gp - 0x854`, read afresh), `this = manager + delta`.
fn graphics_call(c: &mut Cpu, slot: u32, args: &[u64]) -> R<u64> {
    let manager = gpw(c, GP_GRAPHICS);
    vcall(c, manager, GRAPHICS_TABLE, slot, args)
}

/// A manager answer (`v0`, whole register) as the float the old code makes of it: a non-negative
/// value converts as a signed word, a negative one (the register's top bit set) as the unsigned
/// 32-bit value (halved with the low bit kept, converted, doubled).
fn float_of_answer(answer: u64) -> FpuF32 {
    if (answer as i64) < 0 {
        let word = (answer as u32 >> 1) | (answer as u32 & 1);
        let half = FpuF32::from_i32(word as i32);
        half + half
    } else {
        FpuF32::from_i32(answer as u32 as i32)
    }
}

/// `*(manager + 0xe84)` is the draw-state stack pointer; push copies the current 0x14-byte state
/// above it and advances.
fn push_draw_state(c: &mut Cpu) {
    let manager = gpw(c, GP_GRAPHICS);
    let state = rd(c, manager, GRAPHICS_STATE);
    let first = load64(c, at(state, 0));
    let second = load64(c, at(state, 8));
    let last = c.lw(at(state, 0x10));
    store64(c, at(state, 0x14), first);
    store64(c, at(state, 0x1c), second);
    c.sw(at(state, 0x24), last);
    let state = rd(c, manager, GRAPHICS_STATE);
    c.sw(at(manager, GRAPHICS_STATE), state.wrapping_add(0x14));
}

/// Pops the draw state (moves the stack pointer back by 0x14).
fn pop_draw_state(c: &mut Cpu) {
    let manager = gpw(c, GP_GRAPHICS);
    let state = rd(c, manager, GRAPHICS_STATE);
    c.sw(at(manager, GRAPHICS_STATE), state.wrapping_sub(0x14));
}

/// `state[offset] = (state[offset] & mask) | bits` on the current draw state.
fn edit_draw_state(c: &mut Cpu, manager: u64, offset: u32, mask: u32, bits: u32) {
    let state = rd(c, manager, GRAPHICS_STATE);
    let word = c.lw(at(state, offset)) as u32;
    c.sw(at(state, offset), (word & mask | bits) as u64);
}

/// The cover quad of the covered screen: four vertices of `RenderTriStrip(4, vertices, 0)`
/// (colour word `0x80` at `+0x1c`, the other colour words zero, `1.0` at `+8`, positions
/// `(0, 0|width, 0|height, 1)` at `+0x20`), lent for that one call.
fn render_cover_quad(c: &mut Cpu, width: FpuF32, height: FpuF32) -> R<u64> {
    let one = FpuF32::ONE;
    let corners = [
        (FpuF32::ZERO, FpuF32::ZERO),
        (width, FpuF32::ZERO),
        (FpuF32::ZERO, height),
        (width, height),
    ];
    let result = lend(c, 4 * VERTEX_SIZE, |c, vertices| {
        for (index, (y, z)) in corners.into_iter().enumerate() {
            let base = vertices.wrapping_add(VERTEX_SIZE * index as u32);
            c.sw(base.wrapping_add(0x1c), 0x80);
            c.sw(base.wrapping_add(0x10), 0);
            c.sw(base.wrapping_add(0x14), 0);
            c.sw(base.wrapping_add(0x18), 0);
            c.sw(base.wrapping_add(8), one.0 as u64);
            c.sw(base.wrapping_add(0x20), 0);
            c.sw(base.wrapping_add(0x24), y.0 as u64);
            c.sw(base.wrapping_add(0x28), z.0 as u64);
            c.sw(base.wrapping_add(0x2c), one.0 as u64);
        }
        let manager = gpw(c, GP_GRAPHICS);
        let state = rd(c, manager, GRAPHICS_STATE);
        c.sh(at(state, STATE_TEXTURE), 0xffff);
        graphics_call(c, GRAPHICS_TRI_STRIP, &[4, sx(vertices), 0])
    })?;
    Ok(result)
}

/// The covered-screen frame: the screen size (floats from the manager's answers), the frame and
/// view set up, an orthographic projection over the screen, the dark quad over it, then the
/// views and viewport restored and the frame ended.
fn fe_module_render_covered(c: &mut Cpu) -> R<u64> {
    let width = float_of_answer(graphics_call(c, graphics::WIDTH, &[])?);
    let height = float_of_answer(graphics_call(c, graphics::HEIGHT, &[])?);
    graphics_call(c, graphics::BEGIN, &[])?;
    graphics_call(c, graphics::PUSH_VIEW, &[])?;
    push_draw_state(c);
    c.f[12] = 0;
    c.f[13] = 0;
    c.f[14] = width.0;
    c.f[15] = height.0;
    c.f[16] = 0;
    c.f[17] = FpuF32::ONE.0;
    graphics_call(c, graphics::ORTHO, &[0, 0])?;
    graphics_call(c, graphics::SET_BLOCK, &[RENDER_STATE_BLOCK])?;
    let manager = gpw(c, GP_GRAPHICS);
    edit_draw_state(c, manager, 8, 0xffff_fc1f, 0x120);
    render_cover_quad(c, width, height)?;
    graphics_call(c, graphics::POP_VIEW, &[])?;
    graphics_call(c, graphics::POP_VIEWPORT, &[])?;
    pop_draw_state(c);
    graphics_call(c, graphics::END, &[])?;
    Ok(1)
}

/// The block `0x110` is handed in the covered frame (`D_004ff1a0`).
const RENDER_STATE_BLOCK: u64 = 0x004f_f1a0;

/// The normal frame: the clear colour, the module's block, a pushed draw state initialised from
/// the template and edited, the UI render-state manager, the rider previews, the viewport and
/// view restored, the UI engine, the frame ended and the audio system updated.
fn fe_module_render_scene(c: &mut Cpu, this: u64) -> R<u64> {
    graphics_call(c, graphics::BEGIN, &[])?;
    graphics_call(c, graphics::PUSH_VIEW, &[])?;
    let manager = gpw(c, GP_GRAPHICS);
    for k in 0..3u32 {
        c.f[12 + k as usize] = c.lw(at(this, module::CLEAR_COLOR + 4 * k)) as u32;
    }
    vcall(c, manager, GRAPHICS_TABLE, graphics::CLEAR_COLOR, &[])?;
    graphics_call(c, graphics::SET_BLOCK, &[addi(this, module::BLOCK as i32)])?;
    push_draw_state(c);
    let manager = gpw(c, GP_GRAPHICS);
    let state = rd(c, manager, GRAPHICS_STATE);
    let first = load64(c, RENDER_STATE_TEMPLATE);
    let second = load64(c, RENDER_STATE_TEMPLATE + 8);
    let last = c.lw(RENDER_STATE_TEMPLATE + 0x10);
    store64(c, at(state, 0), first);
    store64(c, at(state, 8), second);
    c.sw(at(state, 0x10), last);
    let manager = gpw(c, GP_GRAPHICS);
    edit_draw_state(c, manager, 4, 0xffbf_ffff, 0);
    edit_draw_state(c, manager, 4, 0xfe7f_ffff, 0x80_0000);
    edit_draw_state(c, manager, 4, 0xffcf_ffff, 0x30_0000);
    edit_draw_state(c, manager, 4, 0xfff0_0fff, 0xd000);
    edit_draw_state(c, manager, 8, 0xffff_fc1f, 0x2a0);
    edit_draw_state(c, manager, 4, 0xffff_ff83, 0x14);
    let engine = rd(c, this, module::ENGINE);
    call(c, UI_RENDER_STATE_MGR, &[engine])?;
    call(
        c,
        RENDER_RIDER_PREVIEWS,
        &[addi(this, module::PREVIEWS as i32)],
    )?;
    pop_draw_state(c);
    graphics_call(c, graphics::POP_VIEWPORT, &[])?;
    graphics_call(c, graphics::POP_VIEW, &[])?;
    let engine = rd(c, this, module::ENGINE);
    call(c, UI_ENGINE_RENDER, &[engine])?;
    graphics_call(c, graphics::END, &[])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let step = gpw(c, GP_AUDIO_STEP);
    c.f[12] = step as u32;
    call(c, AUDIO_UPDATE, &[audio, 0])?;
    Ok(1)
}

/// `FEModule_Render(this)` (0x1a2208): answers 0 when the manager cannot draw a frame. Otherwise
/// the render-fade counter ticks down, a fade (`AppModule_RenderFade`) or the movie player
/// (`this + 0xb5ad4`) draws the frame (the manager's end-frame slot closes it), else the covered
/// or the normal scene. Answers 1.
pub fn fe_module_render(c: &mut Cpu, this: u64) -> R<u64> {
    if graphics_call(c, graphics::READY, &[])? == 0 {
        return Ok(0);
    }
    let counter = rd(c, this, module::FADE_COUNTER);
    if counter != 0 {
        wr(c, this, module::FADE_COUNTER, counter.wrapping_sub(1));
    }
    if call(c, APP_RENDER_FADE, &[this])? != 0 {
        graphics_call(c, graphics::END, &[])?;
        return Ok(1);
    }
    let video = rd(c, this, module::VIDEO);
    let covered = gpw(c, GP_COVER);
    if video != 0 {
        call(c, VIDEO_PLAYER_RENDER, &[video, 0])?;
        graphics_call(c, graphics::END, &[])?;
        return Ok(1);
    }
    if covered != 0 {
        fe_module_render_covered(c)
    } else {
        fe_module_render_scene(c, this)
    }
}
pub fn fe_module_render_a(c: &mut Cpu) {
    adapt(c, fe_module_render_a_entry)
}

fn fe_module_render_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(fe_module_render(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// GameUI_PushPopupScreen (ovtemplatedialog.cpp, `cOVStateManager_triggerPopup`).

/// The `cUIState`/`cOVState` fields the popup builder writes (ui/uistate.h, fe/ovstate.h and the
/// overlay subclasses; all offsets verified against the generated twin's stores).
mod ui_state {
    /// `VPTR_OF(cListNode)`.
    pub const VTABLE: u32 = 0x08;
    /// `cUIState::mHashName`.
    pub const HASH_NAME: u32 = 0x0c;
    /// `cUIState::mpParentState`.
    pub const PARENT_STATE: u32 = 0x20;
    /// `cOVState::mDoneTransition`.
    pub const DONE_TRANSITION: u32 = 0x48;
    /// `cOVState::mAllowPauseMenu`.
    pub const ALLOW_PAUSE_MENU: u32 = 0x4c;
    /// `cOVState::mRemovePDA`.
    pub const REMOVE_PDA: u32 = 0x54;
    /// `cOVState::mszChatBuff`.
    pub const CHAT_BUFF: u32 = 0x58;
    /// `cOVState::mOVID`.
    pub const OVERLAY_ID: u32 = 0x98;
    /// `cOVTemplate_Dialog::mDialogType` (and `cOVState_SAVEPROMPT`, types 23..28 and 38).
    pub const DIALOG_TYPE: u32 = 0x9c;
    /// `cOVState_PAUSE_ONLINE_ERROR::miStartPingTick`.
    pub const START_PING_TICK: u32 = 0x9c;
    /// `cOVState_RACE_FINISHOV::mCanContinue`.
    pub const CAN_CONTINUE: u32 = 0xa0;
    /// `cOVState_PAUSE_ONLINE_ERROR::mbShouldDisplayAuxInfo`.
    pub const AUX_INFO: u32 = 0xa0;
    /// `cOVTemplate_PauseMenu::mpThread`.
    pub const MP_THREAD: u32 = 0xc4;
}

/// `gp - 0x848`: the game object; `+0x84` is its `cUIEngine` (`SSXApp->Game->UI`), whose
/// `mStateStack` is at `+0x18`.
const GP_GAME: i32 = -0x848;

const POPUP_GET_CURRENT_STATE: u32 = 0x0039_fa88;
const POPUP_PUSH: u32 = 0x0039_f290;
const POPUP_OPERATOR_NEW: u32 = 0x0031_7d70;
const POPUP_UI_STATE_CTOR: u32 = 0x0039_e2a0;
const POPUP_SAVE_REPLAY_CTOR: u32 = 0x001f_dbf0;
const POPUP_SAVE_OPTIONS_CTOR: u32 = 0x001f_e968;
const POPUP_MESSAGE_CENTER_CTOR: u32 = 0x001e_3c00;
const POPUP_PROFILE_CTOR: u32 = 0x0021_1088;
const POPUP_AUTOSAVE_CTOR: u32 = 0x0021_2138;
const POPUP_MAP_INIT: u32 = 0x0020_06b8;
const POPUP_CHALLENGE_START_DATA: u32 = 0x001f_7548;
const POPUP_CHALLENGE_FAIL_DATA: u32 = 0x001f_7738;
const POPUP_STR_HASH: u32 = 0x0031_7670;
/// `str_cOVStateOverlay` (`"cOVStateOverlay"`), the allocation name.
const POPUP_OVERLAY_NAME: u64 = 0x0047_1a30;
/// `str_sp_b[0]`: the halfword copied into `mszChatBuff` (`lhu 0x4a2088`).
const POPUP_CHAT_SPACE: u32 = 0x004a_2088;
/// `str_finishov`, hashed for the two finish overlays.
const POPUP_FINISHOV_NAME: u64 = 0x0046_e340;

/// `operator new(size, "cOVStateOverlay", 0, 0)`.
fn popup_alloc(c: &mut Cpu, size: u64) -> R<u64> {
    call(c, POPUP_OPERATOR_NEW, &[size, POPUP_OVERLAY_NAME, 0, 0])
}

/// An inline `cOVState` arm: allocate, run `cUIState_cUIState(object, ui)`, then store the
/// vtable, chat halfword, overlay id and the zeroed defaults. Answers the object and the chat
/// halfword (some arms pass it on to their extra call).
fn popup_ui_state(c: &mut Cpu, ui: u64, kind: u64, size: u64, vtable: u64) -> R<(u64, u64)> {
    let object = popup_alloc(c, size)?;
    call(c, POPUP_UI_STATE_CTOR, &[object, ui])?;
    let half = c.lhu(POPUP_CHAT_SPACE);
    c.sw(at(object, ui_state::VTABLE), vtable);
    c.sh(at(object, ui_state::CHAT_BUFF), half);
    c.sw(at(object, ui_state::OVERLAY_ID), kind);
    c.sw(at(object, ui_state::DONE_TRANSITION), 0);
    c.sw(at(object, ui_state::ALLOW_PAUSE_MENU), 0);
    c.sw(at(object, ui_state::REMOVE_PDA), 0);
    Ok((object, half))
}

/// A plain inline overlay arm (no extra field or call); answers the object.
fn popup_ui_plain(c: &mut Cpu, ui: u64, kind: u64, size: u64, vtable: u64) -> R<u64> {
    let (object, _) = popup_ui_state(c, ui, kind, size, vtable)?;
    Ok(object)
}

/// One of the six pause menus (`cOVTemplate_PauseMenu`): also clears `mpThread` at `+0xc4`.
fn popup_ui_thread(c: &mut Cpu, ui: u64, kind: u64, size: u64, vtable: u64) -> R<u64> {
    let (object, _) = popup_ui_state(c, ui, kind, size, vtable)?;
    c.sw(at(object, ui_state::MP_THREAD), 0);
    Ok(object)
}

/// One of the dialogs (types 23..28 and 38): also sets `mDialogType` at `+0x9c`.
fn popup_ui_dialog(c: &mut Cpu, ui: u64, kind: u64, size: u64, vtable: u64, dialog: u64) -> R<u64> {
    let object = popup_alloc(c, size)?;
    call(c, POPUP_UI_STATE_CTOR, &[object, ui])?;
    let half = c.lhu(POPUP_CHAT_SPACE);
    c.sw(at(object, ui_state::VTABLE), vtable);
    c.sh(at(object, ui_state::CHAT_BUFF), half);
    c.sw(at(object, ui_state::DIALOG_TYPE), dialog);
    c.sw(at(object, ui_state::OVERLAY_ID), kind);
    c.sw(at(object, ui_state::DONE_TRANSITION), 0);
    c.sw(at(object, ui_state::ALLOW_PAUSE_MENU), 0);
    c.sw(at(object, ui_state::REMOVE_PDA), 0);
    Ok(object)
}

/// The two race-finish overlays (types 12 and 13): `mCanContinue` at `+0xa0` is set and
/// `mHashName` at `+0xc` is the hash of `"finishov"`.
fn popup_finishov(c: &mut Cpu, ui: u64, kind: u64, vtable: u64) -> R<u64> {
    let object = popup_alloc(c, 0xa4)?;
    call(c, POPUP_UI_STATE_CTOR, &[object, ui])?;
    let half = c.lhu(POPUP_CHAT_SPACE);
    c.sh(at(object, ui_state::CHAT_BUFF), half);
    c.sw(at(object, ui_state::VTABLE), vtable);
    c.sw(at(object, ui_state::CAN_CONTINUE), 1);
    c.sw(at(object, ui_state::OVERLAY_ID), kind);
    c.sw(at(object, ui_state::DONE_TRANSITION), 0);
    c.sw(at(object, ui_state::ALLOW_PAUSE_MENU), 0);
    c.sw(at(object, ui_state::REMOVE_PDA), 0);
    let hash = call(c, POPUP_STR_HASH, &[POPUP_FINISHOV_NAME, half])?;
    c.sw(at(object, ui_state::HASH_NAME), hash);
    Ok(object)
}

/// The two big-challenge overlays (types 29 and 30): after the inline `cOVState` construction,
/// load the challenge data (the old body keeps the chat halfword in `a1`).
fn popup_challenge(c: &mut Cpu, ui: u64, kind: u64, size: u64, vtable: u64, target: u32) -> R<u64> {
    let (object, half) = popup_ui_state(c, ui, kind, size, vtable)?;
    call(c, target, &[object, half])?;
    Ok(object)
}

/// The PAUSE_ONLINE_ERROR overlay (type 39): auxiliary info on (`+0xa0`), ping tick cleared
/// (`+0x9c`).
fn popup_ui_aux(c: &mut Cpu, ui: u64, kind: u64) -> R<u64> {
    let object = popup_alloc(c, 0xa4)?;
    call(c, POPUP_UI_STATE_CTOR, &[object, ui])?;
    let half = c.lhu(POPUP_CHAT_SPACE);
    c.sw(at(object, ui_state::VTABLE), 0x0047_2ab0);
    c.sh(at(object, ui_state::CHAT_BUFF), half);
    c.sw(at(object, ui_state::AUX_INFO), 1);
    c.sw(at(object, ui_state::OVERLAY_ID), kind);
    c.sw(at(object, ui_state::DONE_TRANSITION), 0);
    c.sw(at(object, ui_state::ALLOW_PAUSE_MENU), 0);
    c.sw(at(object, ui_state::REMOVE_PDA), 0);
    c.sw(at(object, ui_state::START_PING_TICK), 0);
    Ok(object)
}

/// One of the five overlays with a constructor of its own (types 18, 19, 34, 36 and 37):
/// allocate then run the constructor `(object, ui, id, extra)`; its answer is the pushed state.
fn popup_ui_special(c: &mut Cpu, ui: u64, size: u64, ctor: u32, id: u64, extra: u64) -> R<u64> {
    let object = popup_alloc(c, size)?;
    call(c, ctor, &[object, ui, id, extra])
}

/// `GameUI_PushPopupScreen(type)` (0x20bab8, `cOVStateManager_triggerPopup(type)`): look up
/// the current overlay state on the game UI engine's `mStateStack` (`UI + 0x18`), build the
/// overlay of the requested type 1..=40 (inline `cOVState` layouts, five own constructors, the
/// two challenge-data loads, the map-template init and the hash name on the finish overlays),
/// record the current state as its `mpParentState` at `+0x20` and push it with
/// `cUIStateStack_pushPopup`. Any other type leaves the result null and still stores the parent
/// state through address `0x20` and pushes a null state (the shared bug in the old body).
pub fn game_ui_push_popup_screen(c: &mut Cpu, kind: u64) -> R<u64> {
    let game = gpw(c, GP_GAME);
    let engine = rd(c, game, 0x84);
    let ui = game_module_word(c, engine, |g| g.ui_engine);
    let state_stack = addi(ui, 0x18);
    let current = call(c, POPUP_GET_CURRENT_STATE, &[state_stack])?;
    let pushed = match kind {
        1 => popup_ui_thread(c, ui, kind, 0x114, 0x0047_3098)?,
        2 => popup_ui_thread(c, ui, kind, 0x114, 0x0047_2fc0)?,
        3 => popup_ui_thread(c, ui, kind, 0x114, 0x0047_2ee8)?,
        4 => popup_ui_thread(c, ui, kind, 0x114, 0x0047_2e10)?,
        5 => popup_ui_thread(c, ui, kind, 0x114, 0x0047_2d38)?,
        6 => popup_ui_thread(c, ui, kind, 0x114, 0x0047_2c60)?,
        7 => popup_ui_plain(c, ui, kind, 0x9c, 0x0047_2b88)?,
        8 => popup_ui_plain(c, ui, kind, 0x9c, 0x0047_2850)?,
        9 => popup_ui_plain(c, ui, kind, 0x9c, 0x0047_2778)?,
        10 => popup_ui_plain(c, ui, kind, 0x9c, 0x0047_4088)?,
        11 => popup_ui_plain(c, ui, kind, 0xa0, 0x0047_3fb0)?,
        12 => popup_finishov(c, ui, kind, 0x0047_3e00)?,
        13 => popup_finishov(c, ui, kind, 0x0047_3d28)?,
        14 => popup_ui_plain(c, ui, kind, 0x9c, 0x0047_4b80)?,
        15 => popup_ui_plain(c, ui, kind, 0xa4, 0x0047_34d0)?,
        16 => popup_ui_plain(c, ui, kind, 0xa0, 0x0047_2108)?,
        17 => popup_ui_plain(c, ui, kind, 0xb8, 0x0047_4aa8)?,
        18 => popup_ui_special(c, ui, 0x274, POPUP_SAVE_REPLAY_CTOR, 0x12, 0)?,
        19 => popup_ui_special(c, ui, 0x274, POPUP_SAVE_OPTIONS_CTOR, 0x13, 0)?,
        20 => popup_ui_plain(c, ui, kind, 0x9c, 0x0047_25c8)?,
        21 => popup_ui_plain(c, ui, kind, 0x9c, 0x0047_26a0)?,
        22 => popup_ui_plain(c, ui, kind, 0x9c, 0x0047_3ed8)?,
        23 => popup_ui_dialog(c, ui, kind, 0xa0, 0x0047_49d0, 0)?,
        24 => popup_ui_dialog(c, ui, kind, 0xa0, 0x0047_48f8, 1)?,
        25 => popup_ui_dialog(c, ui, kind, 0xa0, 0x0047_4820, 2)?,
        26 => popup_ui_dialog(c, ui, kind, 0xa0, 0x0047_4748, 3)?,
        27 => popup_ui_dialog(c, ui, kind, 0xa0, 0x0047_4670, 4)?,
        28 => popup_ui_dialog(c, ui, kind, 0xa0, 0x0047_4598, 5)?,
        29 => popup_challenge(c, ui, kind, 0xa0, 0x0047_3688, POPUP_CHALLENGE_START_DATA)?,
        30 => popup_challenge(c, ui, kind, 0xa4, 0x0047_35b0, POPUP_CHALLENGE_FAIL_DATA)?,
        31 => popup_ui_plain(c, ui, kind, 0x9c, 0x0047_3760)?,
        32 => popup_ui_plain(c, ui, kind, 0x1d4, 0x0047_3320)?,
        33 => {
            let (object, half) = popup_ui_state(c, ui, kind, 0x390, 0x0047_33f8)?;
            call(c, POPUP_MAP_INIT, &[addi(object, 0x9c), half])?;
            object
        }
        34 => popup_ui_special(c, ui, 0x180, POPUP_MESSAGE_CENTER_CTOR, 0x22, 0)?,
        35 => popup_ui_plain(c, ui, kind, 0x9c, 0x0047_3c50)?,
        36 => popup_ui_special(c, ui, 0x27c, POPUP_PROFILE_CTOR, 0x24, 0x2a)?,
        37 => popup_ui_special(c, ui, 0x234, POPUP_AUTOSAVE_CTOR, 0x25, 0)?,
        38 => popup_ui_dialog(c, ui, kind, 0xa0, 0x0047_44c0, 6)?,
        39 => popup_ui_aux(c, ui, kind)?,
        40 => popup_ui_plain(c, ui, kind, 0xe4, 0x0047_3248)?,
        _ => 0,
    };
    wr(c, pushed, ui_state::PARENT_STATE, current);
    call(c, POPUP_PUSH, &[state_stack, pushed])
}
pub fn game_ui_push_popup_screen_a(c: &mut Cpu) {
    adapt(c, game_ui_push_popup_screen_a_entry)
}

fn game_ui_push_popup_screen_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let kind = a.d(0);
    Ok(Out::raw(game_ui_push_popup_screen(c, kind)?))
}

/// Authored adapters, installed by tests only (address, adapter, name).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (0x001f_14b0, hud_draw_wobble_text_a, "HUD_DrawWobbleText"),
    (
        0x0020_bab8,
        game_ui_push_popup_screen_a,
        "GameUI_PushPopupScreen",
    ),
];

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001a_2208, fe_module_render_a, "FEModule_Render"),
    (
        0x0023_43b0,
        game_state_pre_race_load_update_a,
        "GameStatePreRaceLoad_Update",
    ),
    (
        0x0020_bab8,
        game_ui_push_popup_screen_a,
        "GameUI_PushPopupScreen",
    ),
    (0x001e_95a0, hud_draw_icon_text_a, "HUD_DrawIconText"),
    (0x001f_14b0, hud_draw_wobble_text_a, "HUD_DrawWobbleText"),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee). Fixture range 0x01800000..0x0180f000
// (control words, the call journal, one area per function), gate word 0x0180f000, magic
// 0x4e313901.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    const DATA: u32 = 0x0180_0000;
    const GATE: u32 = 0x0180_f000;
    const MAGIC: u32 = 0x4e31_3901;
    const COUNT: u32 = DATA;
    const UNWIND_AT: u32 = DATA + 4;
    const SEED: u32 = DATA + 8;
    const RESULT: u32 = DATA + 0x10;
    const JOURNAL: u32 = DATA + 0x100;
    const RECORD: u32 = 0x40;
    const MAX_CALLS: u32 = 48;
    /// The function fixtures live here.
    const AREA: u32 = DATA + 0x2000;
    /// `cPS2GraphicsMan::RenderTriStrip` (the real slot target of `GRAPHICS_TRI_STRIP`).
    const TRI_STRIP: u32 = 0x0037_9860;
    const VERT_COUNT: u32 = DATA + 0x20;
    const STATUS0_COUNT: u32 = DATA + 0x24;
    /// The graphics manager's real slot targets (vtable 0x493260) used by `FEModule_Render`.
    const GR_READY: u32 = 0x0039_5f60;
    const GR_WIDTH: u32 = 0x0039_5330;
    const GR_HEIGHT: u32 = 0x0039_5350;
    const GR_CLEAR_COLOR: u32 = 0x0037_6c58;
    const GR_ORTHO: u32 = 0x0037_7458;
    const GR_SET_BLOCK: u32 = 0x0039_5c38;
    /// The journal of the vertex arrays handed to `RenderTriStrip` (0x100 bytes each).
    const VERTS: u32 = DATA + 0x6000;

    /// An independent pseudo-random digit `< n` for choice `k` of fixture `seed`.
    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn sel<T: Copy>(seed: u32, k: u32, list: &[T]) -> T {
        list[digit(seed, k, list.len())]
    }

    /// A pointer register: canonical, or with a noncanonical upper word.
    fn wide(address: u32, seed: u32, k: u32) -> u64 {
        match digit(seed, k, 4) {
            0 | 1 => sx(address),
            2 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn jw(c: &mut Cpu, n: u32, i: u32, value: u32) {
        c.bus.write32(JOURNAL + RECORD * n + 4 * i, value);
    }

    fn put_float(c: &mut Cpu, address: u32, value: f32) {
        c.bus.write32(address, value.to_bits());
    }

    /// A float argument: zero, small and large values of both signs.
    fn float_of(seed: u32, k: u32) -> f32 {
        sel(
            seed,
            k,
            &[
                0.0f32, 1.0, 0.5, 2.0, -3.0, 100.5, 640.0, -0.25, 17.75, 1.0e-3,
            ],
        )
    }

    fn put_string(c: &mut Cpu, address: u32, bytes: &[u8]) {
        for (i, byte) in bytes.iter().enumerate() {
            c.bus.write8(address + i as u32, *byte);
        }
        c.bus.write8(address + bytes.len() as u32, 0);
    }

    /// What a fake records of the call (arguments the oracle log does not carry).
    fn observe(c: &mut Cpu, target: u32, n: u32, regs: [u64; 8]) {
        jw(c, n, 0, target);
        jw(c, n, 1, n);
        match target {
            FONT_DRAW_TEXT => {
                // The font (low word) and the lent text: up to three characters.
                jw(c, n, 2, regs[0] as u32);
                let mut word = 0u32;
                for k in 0..3u32 {
                    word |= (c.bus.read8((regs[1] as u32).wrapping_add(k)) as u32) << (8 * k);
                }
                jw(c, n, 3, word);
            }
            FONT_DRAW_TEXT_W => {
                // The font and the text pointer (low words) and the first two characters.
                jw(c, n, 2, regs[0] as u32);
                jw(c, n, 3, regs[1] as u32);
                let first = c.bus.read16(regs[1] as u32) as u32;
                let second = c.bus.read16((regs[1] as u32).wrapping_add(2)) as u32;
                jw(c, n, 4, first | second << 16);
            }
            TRI_STRIP => {
                // The receiver and count (low words), and the four vertices lent as scratch.
                jw(c, n, 2, regs[0] as u32);
                jw(c, n, 3, regs[1] as u32);
                let slot = c.bus.read32(VERT_COUNT);
                if slot < 8 {
                    c.bus.write32(VERT_COUNT, slot + 1);
                    for k in 0..4 * VERTEX_SIZE / 4 {
                        let word = c.bus.read32((regs[2] as u32).wrapping_add(4 * k));
                        c.bus.write32(VERTS + 0x100 * slot + 4 * k, word);
                    }
                }
            }
            GR_ORTHO => {
                // The six floats of the orthographic projection (f12..f17).
                for k in 0..6u32 {
                    jw(c, n, 2 + k, c.f[12 + k as usize]);
                }
            }
            GR_CLEAR_COLOR => {
                for k in 0..3u32 {
                    jw(c, n, 2 + k, c.f[12 + k as usize]);
                }
            }
            VIDEO_PLAYER_RENDER => {
                jw(c, n, 2, regs[0] as u32);
                jw(c, n, 3, regs[1] as u32);
            }
            GR_SET_BLOCK
            | UI_RENDER_STATE_MGR
            | RENDER_RIDER_PREVIEWS
            | UI_ENGINE_RENDER
            | APP_RENDER_FADE => {
                jw(c, n, 2, regs[0] as u32);
            }
            AUDIO_UPDATE => {
                jw(c, n, 2, regs[0] as u32);
                jw(c, n, 3, regs[1] as u32);
                jw(c, n, 4, c.f[12]);
            }
            _ => {}
        }
    }

    /// What a fake answers in `v0` (a whole register).
    fn answer(c: &mut Cpu, target: u32, n: u32, regs: [u64; 8]) -> u64 {
        let seed = c.bus.read32(SEED);
        // What a callee may change behind the caller's back: the pen position and the font of
        // an icon line (live reloads must see it).
        if target == FONT_DRAW_TEXT_W || target == TRI_STRIP {
            if seed % 5 == 1 && n == 0 {
                let pen = f32::from_bits(c.bus.read32(ICON_POS));
                c.bus.write32(ICON_POS, (pen + 3.0).to_bits());
            }
            if seed % 7 == 3 && n == 0 {
                c.bus.write32(ICON_OBJ + icon::FONT, ICON_FONT2);
            }
        }
        let profile = digit(seed, 11, 6);
        match target {
            LIST_PLAY_STATUS => {
                if regs[1] as u32 == 1 {
                    return if profile == 0 { 3 } else { 0 };
                }
                let k = c.bus.read32(STATUS0_COUNT);
                c.bus.write32(STATUS0_COUNT, k + 1);
                if k == 0 {
                    // The phase may change under the caller (the phase is read again after).
                    if seed % 9 == 4 {
                        let state = c.bus.read32(PRL_THIS + prl::STATE);
                        c.bus.write32(PRL_THIS + prl::STATE, (state + 2) % 5);
                    }
                    sel(seed, 101, &[0u64, 4, 3, 0, 1, 0x1_0000_0004])
                } else if profile == 2 || profile == 3 {
                    1
                } else {
                    0
                }
            }
            LIST_ACTIVE_FIELD => sel(seed, 102, &[0u64, 5, 0x1_0000_0000]),
            LIST_GET_STATE => {
                if profile == 1 {
                    2
                } else {
                    sel(seed, 103, &[0u64, 1, 3])
                }
            }
            LIST_ENTRY_TYPE => match profile {
                2 => 3,
                3 => 5,
                _ => sel(seed, 104, &[0u64, 5, 1]),
            },
            GR_READY => sel(seed, 201, &[0u64, 1, 1, 1, 1, 0x1_0000_0000]),
            APP_RENDER_FADE => sel(seed, 202, &[0u64, 0, 0, 5]),
            GR_WIDTH | GR_HEIGHT => sel(
                seed,
                210 + n,
                &[
                    640u64,
                    480,
                    0xffff_ffff_ffff_fff0,
                    0x8000_0000,
                    0xffff_ffff_8000_0000,
                    1,
                    0x7fff_ffff,
                    0x1_0000_0003,
                ],
            ),
            AI_ALL_RIDERS_LOADED => digit(seed, 105, 2) as u64,
            AI_COMPUTER_HAVE_RENDER_SLOTS => (profile != 4) as u64,
            AI_ACTOR_HAVE_RENDER_SLOTS => (profile != 5) as u64,
            CHECK_INTRO_SCRIPT => {
                // The race options may change behind the caller's back (read after the call).
                if seed % 3 == 0 {
                    c.bus.write8(RACE_MODE, sel(seed, 106, &[0u8, 4, 5, 6, 1]));
                    c.bus.write8(RACE_MODE + 1, sel(seed, 107, &[0u8, 1, 0xff]));
                    c.bus.write8(RACE_MODE + 2, sel(seed, 108, &[4u8, 5, 0, 3]));
                }
                sx(fakes::mix(n as u64) as u32 | 1)
            }
            LOAD_INDICATOR_SET_BUSY
            | LOAD_INDICATOR_CLEAR_BUSY
            | LIST_SET_PAUSED
            | LIST_START
            | BE_GET_INSTANCE
            | BE_GET_INTERFACE
            | AI_RESET_COMPUTER_RENDER_SLOTS
            | AI_RESET_ACTOR_RENDER_SLOTS
            | AI_SETUP_COMPUTER_RIDERS
            | AI_SETUP_ACTOR_RIDERS
            | AI_SET_RIDER_ORDER_MODE
            | AI_LOAD_NEXT_RIDER
            | AI_RESET_RIDERS_DEFAULT
            | AI_REMOVE_COMPUTER_RIDERS
            | AI_REMOVE_ACTOR_RIDERS
            | GAME_STATE_GOTO_NEXT
            | AUDIO_GET_INSTANCE => sx(fakes::mix((target as u64) << 8 ^ n as u64) as u32 | 1),
            STRLEN => {
                // The real length of the text (the fixture's strings end within 0x40 bytes),
                // sometimes zero or negative so that the empty-text exit is reached.
                let mut length = 0u64;
                while length < 0x40
                    && c.bus.read8((regs[0] as u32).wrapping_add(length as u32)) != 0
                {
                    length += 1;
                }
                match seed % 9 {
                    1 => 0,
                    2 => u64::MAX - 1,
                    _ => length,
                }
            }
            POPUP_OPERATOR_NEW => {
                // A canonical low word in the object area and a varying upper half: the old
                // body keeps the whole register as the pushed state.
                let high = fakes::mix((target as u64) << 32 ^ n as u64) & 0xffff_ffff_0000_0000;
                high | POPUP_OBJECT as u64
            }
            POPUP_GET_CURRENT_STATE => {
                fakes::mix((target as u64) << 8 ^ n as u64) | 0x5a5a_0000_0000_0000
            }
            POPUP_SAVE_REPLAY_CTOR
            | POPUP_SAVE_OPTIONS_CTOR
            | POPUP_MESSAGE_CENTER_CTOR
            | POPUP_PROFILE_CTOR
            | POPUP_AUTOSAVE_CTOR => {
                let high =
                    fakes::mix((target as u64) << 32 ^ n as u64 ^ 0x77) & 0xffff_ffff_0000_0000;
                high | POPUP_CTOR_OBJECT as u64
            }
            POPUP_UI_STATE_CTOR
            | POPUP_MAP_INIT
            | POPUP_CHALLENGE_START_DATA
            | POPUP_CHALLENGE_FAIL_DATA
            | POPUP_STR_HASH => fakes::mix((target as u64) << 8 ^ n as u64) | 0x1234_0000_0000_0000,
            POPUP_PUSH => {
                fakes::mix((target as u64) << 8 ^ n as u64 ^ seed as u64) | 0x8000_0000_0000_0000
            }
            _ => 0,
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNT);
        assert!(n < MAX_CALLS, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        let regs = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0],
            c.g[T3][0],
        ];
        fakes::fake_call(c, target);
        observe(c, target, n, regs);
        let value = answer(c, target, n, regs);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        c.g[V0][0] = value;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);)*
            }
        };
    }

    gated_fakes!(
        (
            fake_00391cb0,
            ssx3_ee::s12::OVERRIDE_00391CB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_1cb0
        ),
        (
            fake_00379860,
            ssx3_ee::s12::OVERRIDE_00379860,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0037_9860
        ),
        (
            fake_00391e30,
            ssx3_ee::s12::OVERRIDE_00391E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_1e30
        ),
        (
            fake_001f36c0,
            ssx3_ee::s04::OVERRIDE_001F36C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_36c0
        ),
        (
            fake_00279220,
            ssx3_ee::s07::OVERRIDE_00279220,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0027_9220
        ),
        (
            fake_00279040,
            ssx3_ee::s07::OVERRIDE_00279040,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0027_9040
        ),
        (
            fake_001f36d8,
            ssx3_ee::s04::OVERRIDE_001F36D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_36d8
        ),
        (
            fake_00279298,
            ssx3_ee::s07::OVERRIDE_00279298,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0027_9298
        ),
        (
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dd58
        ),
        (
            fake_00234910,
            ssx3_ee::s06::OVERRIDE_00234910,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_4910
        ),
        (
            fake_0012ab20,
            ssx3_ee::s00::OVERRIDE_0012AB20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_ab20
        ),
        (
            fake_0012ac48,
            ssx3_ee::s00::OVERRIDE_0012AC48,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_ac48
        ),
        (
            fake_00128958,
            ssx3_ee::s00::OVERRIDE_00128958,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_8958
        ),
        (
            fake_00128998,
            ssx3_ee::s00::OVERRIDE_00128998,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_8998
        ),
        (
            fake_00128a48,
            ssx3_ee::s00::OVERRIDE_00128A48,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_8a48
        ),
        (
            fake_0012a180,
            ssx3_ee::s00::OVERRIDE_0012A180,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_a180
        ),
        (
            fake_001296f8,
            ssx3_ee::s00::OVERRIDE_001296F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_96f8
        ),
        (
            fake_002791d8,
            ssx3_ee::s07::OVERRIDE_002791D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0027_91d8
        ),
        (
            fake_00278f68,
            ssx3_ee::s07::OVERRIDE_00278F68,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0027_8f68
        ),
        (
            fake_00279148,
            ssx3_ee::s07::OVERRIDE_00279148,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0027_9148
        ),
        (
            fake_001289f0,
            ssx3_ee::s00::OVERRIDE_001289F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_89f0
        ),
        (
            fake_0012abd0,
            ssx3_ee::s00::OVERRIDE_0012ABD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_abd0
        ),
        (
            fake_0012acf8,
            ssx3_ee::s00::OVERRIDE_0012ACF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_acf8
        ),
        (
            fake_0012b030,
            ssx3_ee::s00::OVERRIDE_0012B030,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_b030
        ),
        (
            fake_0012b000,
            ssx3_ee::s00::OVERRIDE_0012B000,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_b000
        ),
        (
            fake_00233aa0,
            ssx3_ee::s06::OVERRIDE_00233AA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_3aa0
        ),
        (
            fake_00395f60,
            ssx3_ee::s13::OVERRIDE_00395F60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_5f60
        ),
        (
            fake_00377a10,
            ssx3_ee::s12::OVERRIDE_00377A10,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0037_7a10
        ),
        (
            fake_003765b8,
            ssx3_ee::s12::OVERRIDE_003765B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0037_65b8
        ),
        (
            fake_00376768,
            ssx3_ee::s12::OVERRIDE_00376768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0037_6768
        ),
        (
            fake_00376c58,
            ssx3_ee::s12::OVERRIDE_00376C58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0037_6c58
        ),
        (
            fake_00377458,
            ssx3_ee::s12::OVERRIDE_00377458,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0037_7458
        ),
        (
            fake_003956e8,
            ssx3_ee::s13::OVERRIDE_003956E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_56e8
        ),
        (
            fake_00395730,
            ssx3_ee::s13::OVERRIDE_00395730,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_5730
        ),
        (
            fake_00395c38,
            ssx3_ee::s13::OVERRIDE_00395C38,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_5c38
        ),
        (
            fake_00395330,
            ssx3_ee::s13::OVERRIDE_00395330,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_5330
        ),
        (
            fake_00395350,
            ssx3_ee::s13::OVERRIDE_00395350,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_5350
        ),
        (
            fake_00231d60,
            ssx3_ee::s06::OVERRIDE_00231D60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_1d60
        ),
        (
            fake_00253890,
            ssx3_ee::s06::OVERRIDE_00253890,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_3890
        ),
        (
            fake_00398018,
            ssx3_ee::s13::OVERRIDE_00398018,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_8018
        ),
        (
            fake_001a0598,
            ssx3_ee::s03::OVERRIDE_001A0598,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_0598
        ),
        (
            fake_00397df8,
            ssx3_ee::s13::OVERRIDE_00397DF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7df8
        ),
        (
            fake_0028b180,
            ssx3_ee::s07::OVERRIDE_0028B180,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_b180
        ),
        (
            fake_00285bf8,
            ssx3_ee::s07::OVERRIDE_00285BF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_5bf8
        ),
        (
            fake_00416810,
            ssx3_ee::s15::OVERRIDE_00416810,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_6810
        ),
        (
            fake_0039fa88,
            ssx3_ee::s13::OVERRIDE_0039FA88,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_GET_CURRENT_STATE
        ),
        (
            fake_00317d70,
            ssx3_ee::s10::OVERRIDE_00317D70,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_OPERATOR_NEW
        ),
        (
            fake_0039e2a0,
            ssx3_ee::s13::OVERRIDE_0039E2A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_UI_STATE_CTOR
        ),
        (
            fake_001fdbf0,
            ssx3_ee::s05::OVERRIDE_001FDBF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_SAVE_REPLAY_CTOR
        ),
        (
            fake_001fe968,
            ssx3_ee::s05::OVERRIDE_001FE968,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_SAVE_OPTIONS_CTOR
        ),
        (
            fake_001f7548,
            ssx3_ee::s04::OVERRIDE_001F7548,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_CHALLENGE_START_DATA
        ),
        (
            fake_001f7738,
            ssx3_ee::s04::OVERRIDE_001F7738,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_CHALLENGE_FAIL_DATA
        ),
        (
            fake_002006b8,
            ssx3_ee::s05::OVERRIDE_002006B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_MAP_INIT
        ),
        (
            fake_001e3c00,
            ssx3_ee::s04::OVERRIDE_001E3C00,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_MESSAGE_CENTER_CTOR
        ),
        (
            fake_00211088,
            ssx3_ee::s05::OVERRIDE_00211088,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_PROFILE_CTOR
        ),
        (
            fake_00212138,
            ssx3_ee::s05::OVERRIDE_00212138,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_AUTOSAVE_CTOR
        ),
        (
            fake_00317670,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_STR_HASH
        ),
        (
            fake_0039f290,
            ssx3_ee::s13::OVERRIDE_0039F290,
            ssx3_game_base::difftest::fakes::deleted_body,
            POPUP_PUSH
        ),
    );

    /// The common machine: scrambled registers, the gated fakes, the control words and a zeroed
    /// stack window (scratch bytes neither side writes read the same).
    fn machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let rng = fakes::machine(c, seed, 0x4e31_3901_0000_0000 ^ salt, 0);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        for k in (0..0x4000u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x4000 + k, 0);
        }
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(VERT_COUNT, 0);
        c.bus.write32(STATUS0_COUNT, 0);
        c.bus
            .write32(UNWIND_AT, if seed < 24 { u32::MAX } else { seed % 14 });
        rng
    }

    /// The test's call-log map: every call is compared as it is.
    fn keep(_c: &mut Cpu, _call: &[u64; 7]) -> fakes::Map {
        fakes::Map::Keep
    }

    macro_rules! boundary_test {
        ($name:ident, $old:path, $adapter:path, $seeds:expr, $setup:path) => {
            #[test]
            fn $name() {
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(typed, $seeds, &|c, seed| $setup(c, seed), keep, &[]);
            }
        };
    }

    // ----- HUD_DrawWobbleText ----------------------------------------------------------------

    const WOBBLE_FONT: u32 = AREA;
    const WOBBLE_GLYPHS: u32 = AREA + 0x100;
    const WOBBLE_DEFAULT: u32 = AREA + 0x700;
    const WOBBLE_TEXT: u32 = AREA + 0x720;

    /// Branches reached: an empty text (strlen answers 0 or a negative value: `v0` is that
    /// answer), texts of one to ten characters taken from codes below the font's first code
    /// (null glyph: the width and bearing are read at addresses 2 and 9), inside the direct range
    /// (index arithmetic) and above its last code (binary search: found, and not found, which
    /// ends on the default glyph); characters at, left and right of the middle of the string
    /// (the three signs of the distance, the zero distance counting as one); natural scale
    /// zero (division by zero) and nonzero; one fake call unwinding.
    fn wobble_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x001f_14b0;
        let mut r = machine(c, seed, 0x1f14b0);
        // The font: direct entries `first..=last`, then sorted entries above `last`.
        let first: u32 = sel(seed, 1, &[0x30, 0x41, 0x21, 0x30]);
        let last: u32 = sel(seed, 2, &[0x5a, 0x7a, 0x4f, 0x5a]);
        let direct = last - first + 1;
        let extras = sel(seed, 3, &[0u32, 3, 6, 1]).min(128 - direct);
        let count = direct + extras;
        for i in 0..128u32 {
            let entry = WOBBLE_GLYPHS + font::GLYPH_SIZE * i;
            for k in (0..font::GLYPH_SIZE).step_by(4) {
                c.bus.write32(entry + k, r.next_u32());
            }
            let code = if i < direct {
                first + i
            } else {
                last + 1 + 4 * (i - direct) + (i - direct) % 2
            };
            c.bus.write16(entry, code as u16);
            c.bus
                .write8(entry + font::GLYPH_WIDTH, (r.next_u32() % 24) as u8);
            let bearing = (r.next_u32() % 9) as u8;
            let bearing = if r.next_u32() % 2 == 0 {
                bearing
            } else {
                bearing.wrapping_neg()
            };
            c.bus.write8(entry + font::GLYPH_BEARING, bearing);
        }
        for k in (0..0x10).step_by(4) {
            c.bus.write32(WOBBLE_DEFAULT + k, r.next_u32());
        }
        c.bus.write8(WOBBLE_DEFAULT + font::GLYPH_WIDTH, 7);
        c.bus.write8(WOBBLE_DEFAULT + font::GLYPH_BEARING, 0xfe);
        for k in (0..0x100).step_by(4) {
            c.bus.write32(WOBBLE_FONT + k, r.next_u32());
        }
        c.bus.write32(WOBBLE_FONT + font::COUNT, count);
        c.bus.write32(WOBBLE_FONT + font::TABLE, WOBBLE_GLYPHS);
        c.bus.write32(WOBBLE_FONT + font::DEFAULT, WOBBLE_DEFAULT);
        c.bus.write32(WOBBLE_FONT + font::FIRST, first);
        c.bus.write32(WOBBLE_FONT + font::LAST, last);
        put_float(
            c,
            WOBBLE_FONT + font::NATURAL_X,
            sel(seed, 4, &[1.0, 2.0, 0.5, 0.0, 1.5]),
        );
        put_float(
            c,
            WOBBLE_FONT + font::SCALE_X,
            sel(seed, 5, &[1.0, 3.0, 0.75, 0.0, 2.0]),
        );
        // The text: characters from a set that covers every glyph path.
        let codes = [
            0x20u8, 0x2d, 0x30, 0x39, 0x41, 0x5a, 0x5b, 0x5e, 0x61, 0x7a, 0x7d, 0x7f, 0x80, 0xe9,
            0xff, 0x31, 0x62, 0x66,
        ];
        let length = [0usize, 1, 2, 3, 5, 6, 7, 10, 4][digit(seed, 6, 9)];
        let text: Vec<u8> = (0..length)
            .map(|i| codes[digit(seed, 100 + i as u32, codes.len())])
            .collect();
        for k in (0..0x40).step_by(4) {
            c.bus.write32(WOBBLE_TEXT + k, r.next_u32());
        }
        put_string(c, WOBBLE_TEXT, &text);
        c.g[A1][0] = wide(WOBBLE_TEXT, seed, 7);
        c.g[A2][0] = wide(WOBBLE_FONT, seed, 8);
        c.f[12] = float_of(seed, 9).to_bits();
        c.f[13] = float_of(seed, 10).to_bits();
        c.f[14] = float_of(seed, 11).to_bits();
    }

    boundary_test!(
        hud_draw_wobble_text_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud_draw_wobble_text_a,
        160,
        wobble_setup
    );
    // ----- HUD_DrawIconText ------------------------------------------------------------------

    const ICON_OBJ: u32 = DATA + 0x3000;
    const ICON_FONT: u32 = DATA + 0x3100;
    const ICON_FONT2: u32 = DATA + 0x3200;
    const ICON_POS: u32 = DATA + 0x3300;
    const ICON_SCALE: u32 = DATA + 0x3310;
    const ICON_COLOR: u32 = DATA + 0x3320;
    const ICON_TEXTS: u32 = DATA + 0x3400;
    const ICON_PICS: u32 = DATA + 0x3500;
    const GRMAN: u32 = DATA + 0x4000;
    const GR_TABLE: u32 = DATA + 0x5200;
    const GR_STATE: u32 = DATA + 0x5500;
    const GR_STATES: u32 = DATA + 0x5600;

    fn fill_random(c: &mut Cpu, r: &mut Rng, address: u32, bytes: u32) {
        for k in (0..bytes).step_by(4) {
            c.bus.write32(address + k, r.next_u32());
        }
    }

    fn put_wide(c: &mut Cpu, address: u32, units: &[u16]) {
        for (k, unit) in units.iter().enumerate() {
            c.bus.write16(address + 2 * k as u32, *unit);
        }
        c.bus.write16(address + 2 * units.len() as u32, 0);
    }

    /// The graphics manager as the line draws through it: `gp - 0x854` points at it, `+0xe84` is
    /// the draw state (the texture halfword at `+0x10`), `+0x10d8` the table whose slot `0x238`
    /// is `{ delta, 0, RenderTriStrip }`.
    fn graphics_manager(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill_random(c, r, GRMAN, 0x1100);
        fill_random(c, r, GR_STATE, 0x20);
        c.bus.write32(GAME_GP.wrapping_sub(0x854), GRMAN);
        // The draw-state stack: the current state is the second block.
        c.bus.write32(GRMAN + 0xe84, GR_STATES + 0x14);
        for k in 0..0x10 {
            c.bus.write32(GR_STATES + 4 * k, r.next_u32());
        }
        c.bus.write32(GRMAN + 0x10d8, GR_TABLE);
        // The slots the frame code calls, at their real targets (vtable 0x493260).
        let slots: [(u32, u32); 12] = [
            (0x50, GR_WIDTH),
            (0x58, GR_HEIGHT),
            (0x88, GR_READY),
            (0xa0, 0x0037_7a10),
            (0xa8, 0x0037_65b8),
            (0xb0, 0x0037_6768),
            (0xc8, GR_CLEAR_COLOR),
            (0xd0, GR_ORTHO),
            (0xf8, 0x0039_56e8),
            (0x100, 0x0039_5730),
            (0x110, GR_SET_BLOCK),
            (0x238, TRI_STRIP),
        ];
        for (k, (slot, target)) in slots.into_iter().enumerate() {
            let delta = sel(seed, 40 + k as u32, &[0u16, 4, 8, 0xfffc]);
            c.bus.write16(GR_TABLE + slot, delta);
            c.bus.write32(GR_TABLE + slot + 4, target);
        }
    }

    /// Branches reached: no elements (v0 = 0: nothing touched), a negative count (setup and
    /// restore only), one to six elements (even ones text, odd ones pictures), empty and
    /// non-empty text, alignment x and y each zero (centred), positive (right: also a nonzero
    /// value whose low word is zero) and negative (left), colours with every channel scaled,
    /// both aligned and unaligned colour pointers, a text call that moves `pos[0]` behind the
    /// caller's back, one that swaps the font, and one fake call unwinding.
    fn icon_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x001e_95a0;
        let mut r = machine(c, seed, 0x1e95a0);
        graphics_manager(c, &mut r, seed);
        for object in [ICON_OBJ, ICON_FONT, ICON_FONT2] {
            fill_random(c, &mut r, object, 0x100);
        }
        for font_object in [ICON_FONT, ICON_FONT2] {
            put_float(
                c,
                font_object + font::NATURAL_X,
                sel(seed, 1, &[1.0, 0.5, 2.0, 0.0]),
            );
            put_float(
                c,
                font_object + font::NATURAL_Y,
                sel(seed, 2, &[1.0, 0.75, 3.0, 1.0e-3]),
            );
        }
        c.bus.write32(ICON_OBJ + 8, ICON_FONT);
        put_float(c, ICON_OBJ, float_of(seed, 3));
        put_float(c, ICON_OBJ + 4, float_of(seed, 4));
        put_float(c, ICON_OBJ + 0xc, float_of(seed, 5));
        put_float(c, ICON_OBJ + 0x10, sel(seed, 6, &[1.0, 0.5, 2.0, 1.25]));
        put_float(c, ICON_OBJ + 0x14, sel(seed, 7, &[1.0, 0.5, 2.0, 0.8]));
        let count: u32 = sel(seed, 8, &[0u32, 1, 2, 3, 4, 6, 0xffff_ffff, 5, 2, 3]);
        c.bus.write32(ICON_OBJ + icon::COUNT, count);
        for k in 0..6u32 {
            let element = ICON_OBJ + icon::ELEMS + 8 * k;
            put_float(c, element, float_of(seed, 20 + k));
            if k % 2 == 0 {
                let text = ICON_TEXTS + 0x40 * (k / 2);
                let units: Vec<u16> = (0..digit(seed, 30 + k, 4) as u16)
                    .map(|i| 0x41 + i)
                    .collect();
                put_wide(c, text, &units);
                c.bus.write32(element + 4, text);
            } else {
                let picture = ICON_PICS + 0x40 * (k / 2);
                fill_random(c, &mut r, picture, 0x40);
                put_float(c, picture + icon::PIC_WIDTH, float_of(seed, 40 + k));
                put_float(c, picture + icon::PIC_HEIGHT, float_of(seed, 50 + k));
                for (field, base) in [
                    (icon::PIC_U0, 0.0f32),
                    (icon::PIC_V0, 0.25),
                    (icon::PIC_U1, 1.0),
                    (icon::PIC_V1, 0.75),
                ] {
                    put_float(
                        c,
                        picture + field,
                        base + float_of(seed, 60 + k + field) * 0.01,
                    );
                }
                c.bus.write32(element + 4, picture);
            }
        }
        for k in 0..2 {
            put_float(c, ICON_POS + 4 * k, float_of(seed, 70 + k));
            put_float(
                c,
                ICON_SCALE + 4 * k,
                sel(seed, 72 + k, &[1.0, 0.5, 2.0, 0.0, -1.0]),
            );
        }
        let color = ICON_COLOR + 4 * (seed % 2);
        for k in 0..4 {
            put_float(
                c,
                color + 4 * k,
                sel(seed, 80 + k, &[0.0, 0.5, 1.0, 2.0, -0.5, 0.999]),
            );
        }
        c.g[A0][0] = wide(ICON_OBJ, seed, 90);
        c.g[A1][0] = wide(ICON_POS, seed, 91);
        c.g[A2][0] = wide(ICON_SCALE, seed, 92);
        c.g[A3][0] = wide(color, seed, 93);
        let align: [u64; 5] = [0, 1, u64::MAX, 0x1_0000_0000, 5];
        c.g[T0][0] = align[digit(seed, 94, 5)];
        c.g[T1][0] = align[digit(seed, 95, 5)];
    }

    boundary_test!(
        hud_draw_icon_text_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud_draw_icon_text_a,
        192,
        icon_setup
    );
    // ----- GameStatePreRaceLoad_Update --------------------------------------------------------

    const PRL_THIS: u32 = DATA + 0x7000;
    const PRL_APP: u32 = DATA + 0x7100;
    const PRL_UI: u32 = DATA + 0x7200;
    const PRL_INDICATOR: u32 = DATA + 0x7300;
    const PRL_ENGINE: u32 = DATA + 0x7400;
    const PRL_HOLDER: u32 = DATA + 0x7500;
    const PRL_MGR: u32 = DATA + 0x7600;

    /// Branches reached: every phase (0..=4, and above or negative: the table is bypassed), the
    /// phase below and from 3 (busy with a playing list paused, or idle with a paused list resumed
    /// and the indicator cleared), the phase changed behind the caller's back by the status
    /// call, phase 1 with every reset condition of the race mode (4; 5 after 4 and after another;
    /// 6 after 5 and after another; others with the keep byte clear and set, the actors set up
    /// when the first rider group is empty, mode 0 or not), the race options rewritten by the
    /// intro script check, phase 2 loaded and loading, phase 3 waiting on the second list, on
    /// the first list in state 2 (started with the start flag clear and set), playing with an
    /// entry of type 5 or another, resetting riders (not in mode 4), waiting on either group's
    /// render slots and handing over; one fake call unwinding.
    fn prl_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x2343b0);
        difftest::elf_image(c);
        for object in [
            PRL_THIS,
            PRL_APP,
            PRL_UI,
            PRL_INDICATOR,
            PRL_ENGINE,
            PRL_HOLDER,
        ] {
            fill_random(c, &mut r, object, 0x100);
        }
        fill_random(c, &mut r, PRL_MGR, 0x100);
        let state =
            [0u32, 1, 2, 3, 3, 3, 4, 5, 1, 1, 0xffff_ffff, 1, 2, 3, 3, 7][(seed % 16) as usize];
        c.bus.write32(PRL_THIS + prl::STATE, state);
        c.bus
            .write32(PRL_THIS + prl::RESET, sel(seed, 1, &[0u32, 1, 5]));
        c.bus
            .write32(PRL_THIS + prl::START, sel(seed, 2, &[0u32, 1, 0xffff_ffff]));
        c.bus.write32(GAME_GP.wrapping_sub(0x848), PRL_APP);
        c.bus.write32(GAME_GP.wrapping_sub(0x84c), PRL_ENGINE);
        c.bus.write32(GAME_GP.wrapping_sub(0x488), PRL_HOLDER);
        c.bus.write32(PRL_APP + 0x84, PRL_UI);
        c.bus.write32(PRL_UI + 0x94, PRL_INDICATOR);
        c.bus.write32(PRL_HOLDER + 0xc, PRL_MGR);
        for field in [mgr::COUNT_A, mgr::COUNT_B] {
            c.bus.write32(
                PRL_MGR + field,
                sel(seed, 3 + field, &[0u32, 1, 3, 0x8000_0000, 0xffff_ffff]),
            );
        }
        c.bus
            .write8(RACE_MODE, sel(seed, 4, &[0u8, 4, 5, 6, 1, 2, 0x7f, 0xff]));
        c.bus.write8(RACE_MODE + 1, sel(seed, 5, &[0u8, 1, 0xff]));
        c.bus
            .write8(RACE_MODE + 2, sel(seed, 6, &[4u8, 5, 0, 3, 6]));
        c.pc = 0x0023_43b0;
        c.g[A0][0] = wide(PRL_THIS, seed, 7);
    }

    boundary_test!(
        game_state_pre_race_load_update_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        game_state_pre_race_load_update_a,
        384,
        prl_setup
    );
    // ----- FEModule_Render ---------------------------------------------------------------------

    /// The module object is 0xb5ae0 bytes: its low fields live below the fixture range.
    const MODULE: u32 = 0x0170_0000;

    /// Branches reached: the manager not ready (v0 = 0), the fade counter zero and nonzero (ticks
    /// down), `AppModule_RenderFade` answering nonzero (end frame only), the movie player set (render
    /// then end frame), the covered screen (the screen width and height as signed and negative
    /// answers: both float conversions, the orthographic projection, the quad with the texture id
    /// -1) and the normal scene (clear colour, block, pushed state with every bit edit, the UI
    /// engine, previews and audio update); slots with zero and nonzero deltas; one fake call
    /// unwinding.
    fn render_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x001a_2208;
        let mut r = machine(c, seed, 0x1a2208);
        difftest::elf_image(c);
        graphics_manager(c, &mut r, seed);
        fill_random(c, &mut r, MODULE, 0x100);
        c.bus
            .write32(MODULE + module::ENGINE, 0x0170_1000 + 4 * (seed % 5));
        for k in 0..3 {
            put_float(
                c,
                MODULE + module::CLEAR_COLOR + 4 * k,
                float_of(seed, 220 + k),
            );
        }
        c.bus.write32(
            MODULE + module::FADE_COUNTER,
            sel(seed, 221, &[0u32, 1, 5, 0xffff_ffff]),
        );
        c.bus.write32(
            MODULE + module::VIDEO,
            sel(seed, 222, &[0u32, 0, 0, 0x0170_2000]),
        );
        c.bus.write32(
            GAME_GP.wrapping_sub(0x1724),
            sel(seed, 223, &[0u32, 1, 0, 0x8000_0000]),
        );
        put_float(c, GAME_GP.wrapping_sub(0x5970), float_of(seed, 224));
        c.g[A0][0] = wide(MODULE, seed, 225);
    }

    boundary_test!(
        fe_module_render_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_module_render_a,
        256,
        render_setup
    );

    // ----- GameUI_PushPopupScreen -------------------------------------------------------------

    const POPUP_WORLD: u32 = DATA + 0x8000;
    const POPUP_APP: u32 = DATA + 0x8100;
    const POPUP_UI: u32 = DATA + 0x8200;
    const POPUP_OBJECT: u32 = DATA + 0x9000;
    const POPUP_CTOR_OBJECT: u32 = DATA + 0xa000;

    /// Branches reached: every overlay type 1..=40 (the six pause menus with `mpThread` cleared,
    /// the plain inline states, the two finish overlays with the hash-name call, the five own
    /// constructors, the dialogs with `mDialogType` 0..=6, the two challenge-data loads, the map
    /// template init, the online-error aux fields, the private message), the fall-through for
    /// 0, 41, 43, a negative type, a type whose low word is in range but whose upper word is not
    /// (0x1_0000_0001, 0x1_0000_0020, 0x8000_0000_0000_0000, 0xffff_ffff_0000_0014), the
    /// complete run of every kind (occurrence 0 and 6..7 never unwind), and fake calls
    /// unwinding at every call position 0..4 (occurrence 1..5 set the unwind index): the object
    /// and constructor-result areas are prefilled with random data. The allocator and
    /// constructors answer high-word-set pointers; the chat halfword comes from the ELF image.
    fn popup_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x0020_bab8;
        let mut r = machine(c, seed, 0x20bab8);
        difftest::elf_image(c);
        for object in [POPUP_WORLD, POPUP_APP, POPUP_UI] {
            fill_random(c, &mut r, object, 0x100);
        }
        fill_random(c, &mut r, POPUP_OBJECT, 0x400);
        fill_random(c, &mut r, POPUP_CTOR_OBJECT, 0x400);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), POPUP_WORLD);
        c.bus.write32(POPUP_WORLD + 0x84, POPUP_APP);
        c.bus.write32(POPUP_APP + 0x48, POPUP_UI);
        let kinds: [u64; 48] = [
            1,
            2,
            3,
            4,
            5,
            6,
            7,
            8,
            9,
            10,
            11,
            12,
            13,
            14,
            15,
            16,
            17,
            18,
            19,
            20,
            21,
            22,
            23,
            24,
            25,
            26,
            27,
            28,
            29,
            30,
            31,
            32,
            33,
            34,
            35,
            36,
            37,
            38,
            39,
            40,
            0,
            41,
            0x1_0000_0001,
            0xffff_ffff_ffff_ffff,
            0x2b,
            0x1_0000_0020,
            0x8000_0000_0000_0000,
            0xffff_ffff_0000_0014,
        ];
        c.g[A0][0] = kinds[(seed as usize) % kinds.len()];
        let occurrence = (seed as usize) / kinds.len();
        let unwind = if (1..=5).contains(&occurrence) {
            (occurrence - 1) as u32
        } else {
            u32::MAX
        };
        c.bus.write32(UNWIND_AT, unwind);
    }

    boundary_test!(
        game_ui_push_popup_screen_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        game_ui_push_popup_screen_a,
        384,
        popup_setup
    );
}
