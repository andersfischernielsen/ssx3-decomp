//! n19 writer 2: the `HUD` draw functions the n17/n18 writers skipped for budget: the lerped and
//! element text draws (`HUD_DrawTextLerp`, `HUD_DrawTextLerpW`, `HUD_DrawTextElemW`) and
//! `HUD_DrawPositionPanel`.
//!
//! The vectors, sizes, colours and vertex arrays the old bodies kept in their stack frames are
//! Rust values here. The HUD getters, the font measures and `HUD_AlignElemPos` are owned results
//! (`hud_elements::elem_*_value` / `align_elem_position_value`, `text_draw::measure_text_value`,
//! `text_layout::font_measure_text_w`): nothing a register-level callee wrote is read back from
//! the stack. A vector a later callee reads through a pointer (position, size, scale, colour,
//! vertex array, line text) is written by typed code into scratch lent to that one call, the way
//! the old frame held it. Guest objects (the HUD state, the fonts, the element table, the render
//! state) keep their layout and are read and written through named offsets at the old body's
//! points. Calls into code that is still register-level go through [`call`] by address with every
//! argument register the old body set, whole-register where the old body passed a register on
//! unchanged and sign-extended low words where it spilled the argument with `sw` and reloaded it
//! with `lw`. Floats go through the PS2 float helpers (`FpuF32`; `VuF32` for the VU0 colour
//! blend). Cycle charges, saved-register spills and the old frames are absent.
//!
//! `HUD_DrawTextLerp(W)` and `HUD_DrawWrappedText(W)` also have rect-returning cores
//! (`hud_draw_text_lerp_rect`, `hud_draw_wrapped_text_w_rect`, ...): the pointer-taking functions
//! run the same body and store the rectangle through `out` at the points the old body did.
//!
//! The sprite and panel draws still get their input vectors lent for one call each.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::hud_elements;
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use crate::text_layout;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, SP, T0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::hud::{Hud1P, read_hud};
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::ui::{TextureElement, read_texture_element};
use ssx3_game_render::text_draw::measure_text_value;

/// A call into register-level code that can unwind.
pub type Res<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers (this file only).

/// `base + field` as a guest address.
pub fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + field` sign-extended into a whole register (an interior pointer).
pub fn sub(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// `lw base+field`, sign-extended.
pub fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `lwc1 base+field`: the raw bits of a PS2 float.
pub fn rdf(c: &mut Cpu, base: u64, field: u32) -> FpuF32 {
    FpuF32(c.lwu(at(base, field)) as u32)
}

/// `swc1 base+field`.
pub fn wrf(c: &mut Cpu, base: u64, field: u32, value: FpuF32) {
    c.sw(at(base, field), u64::from(value.0));
}

/// Which named pointer word of the typed HUD a byte offset is (the words 0x434..0x53c and each
/// panel's `rider`), if any.
#[derive(Clone, Copy)]
enum HudWord {
    HudFont,
    FeFont,
    Countdown(usize),
    White(usize),
    Ordinal(usize),
    Slash,
    Switch,
    Gen(usize),
    Adrenalin(usize),
    Sphere,
    Rider(usize),
}

fn hud_word_slot(off: u32) -> Option<HudWord> {
    let run = |start: u32, len: u32| {
        (off >= start && off < start + 4 * len && off % 4 == 0)
            .then(|| ((off - start) / 4) as usize)
    };
    match off {
        0x428 => Some(HudWord::FeFont),
        0x42c => Some(HudWord::HudFont),
        0x46c => Some(HudWord::Slash),
        0x470 => Some(HudWord::Switch),
        0x538 => Some(HudWord::Sphere),
        _ => run(0x434, 4)
            .map(HudWord::Countdown)
            .or_else(|| run(0x444, 6).map(HudWord::White))
            .or_else(|| run(0x45c, 4).map(HudWord::Ordinal))
            .or_else(|| run(0x494, 26).map(HudWord::Gen))
            .or_else(|| run(0x4fc, 15).map(HudWord::Adrenalin))
            .or_else(|| {
                (0..2usize)
                    .find(|&s| off == 0x48 + 0x8c * s as u32)
                    .map(HudWord::Rider)
            }),
    }
}

fn hud_slot_value(h: &Hud1P, slot: HudWord) -> u32 {
    match slot {
        HudWord::HudFont => h.hud_font,
        HudWord::FeFont => h.fe_font,
        HudWord::Countdown(i) => h.countdown_elements[i],
        HudWord::White(i) => h.num_white[i],
        HudWord::Ordinal(i) => h.num_ordinal[i],
        HudWord::Slash => h.num_slash,
        HudWord::Switch => h.switch_elem,
        HudWord::Gen(i) => h.gen_tex_elem[i],
        HudWord::Adrenalin(i) => h.adrenalin_elem[i / 3][i % 3],
        HudWord::Sphere => h.sphere_elem,
        HudWord::Rider(i) => h.rider_info[i].rider as u32,
    }
}

/// `lw hud+off`, sign-extended: a pointer word of the HUD, from the typed HUD when `off` is one of
/// its named words (the guest bytes of those are stale), else the guest word.
pub fn hud_word_at(c: &mut Cpu, hud: u64, off: u32) -> u64 {
    match hud_word_slot(off) {
        Some(slot) => sx(read_hud(c, hud as u32, |h| hud_slot_value(h, slot))),
        None => c.lw(at(hud, off)),
    }
}

/// `lwc1 hud+off` of the glow element (`mGlow` at `Hud1P::GLOW`): a texture rectangle edge.
fn glow_float(c: &mut Cpu, hud: u64, off: u32) -> FpuF32 {
    let pick: fn(&TextureElement) -> f32 = match off - Hud1P::GLOW {
        0x0c => |e| e.top,
        0x10 => |e| e.left,
        0x14 => |e| e.right,
        0x18 => |e| e.bottom,
        other => panic!("mGlow has no float at +{other:#x}"),
    };
    FpuF32(read_texture_element(c, at(hud, Hud1P::GLOW), |e| {
        pick(e).to_bits()
    }))
}

/// `lw hud+0x474`: the glow's source shape word, sign-extended.
fn glow_shape(c: &mut Cpu, hud: u64) -> u64 {
    sx(read_texture_element(c, at(hud, Hud1P::GLOW), |e| {
        e.source_shape as u32
    }))
}

/// `gp + offset` (a global's address).
pub fn gp_addr(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended: the value of a gp-relative global.
pub fn gp_word(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_addr(c, offset);
    c.lw(address)
}

/// `lwc1 gp+offset`: a `.lit4`/`.sdata` float constant.
pub fn gp_float(c: &mut Cpu, offset: i32) -> FpuF32 {
    let address = gp_addr(c, offset);
    FpuF32(c.lwu(address) as u32)
}

/// A 16-byte colour (the old body moved it with `ldl/ldr/sdl/sdr` pairs), as four raw floats.
fn read_colour(c: &mut Cpu, pointer: u64) -> [FpuF32; 4] {
    [
        rdf(c, pointer, 0),
        rdf(c, pointer, 4),
        rdf(c, pointer, 8),
        rdf(c, pointer, 12),
    ]
}

/// Store a 16-byte colour at `pointer + field`.
fn write_colour_at(c: &mut Cpu, pointer: u64, field: u32, colour: [FpuF32; 4]) {
    for (i, lane) in colour.into_iter().enumerate() {
        wrf(c, pointer, field + 4 * i as u32, lane);
    }
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
pub fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Res<u64> {
    assert!(args.len() <= 8);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    for (i, &value) in args.iter().enumerate().skip(4) {
        c.g[T0 + i - 4][0] = value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Runs `f` with `bytes` of scratch below the stack pointer (a callee's pointer argument needs
/// guest memory; nothing of the state lives there) and restores the stack pointer afterwards.
pub fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> Res<T>) -> Res<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

/// The draw-layer bits of the render state (`*(*(gp - 0x854) + 0xe84) + 8`, bits 5..9): the
/// layer is the low word of `layer` (a sign-extended byte or the byte plus a layer offset).
pub fn set_draw_layer(c: &mut Cpu, layer: u64) {
    let ui = gp_word(c, GP_UI);
    let state = rd(c, ui, UI_RENDER_STATE);
    let word = rd(c, state, RENDER_LAYER_WORD) as u32;
    let bits = ((layer as u32) << 5) & 0x3e0;
    c.sw(
        at(state, RENDER_LAYER_WORD),
        u64::from((word & 0xffff_fc1f) | bits),
    );
}

/// `lb elem + field` of an element record, the way the alignment bytes are loaded.
fn elem_byte(c: &mut Cpu, elem: u64, field: u32) -> u64 {
    c.lb(at(elem, field))
}

/// The element `index` of the table at `elems`: `elems + index * 0x24` (a 32-bit multiply and
/// add, sign-extended).
fn element(elems: u64, index: u64) -> u64 {
    sx((elems as u32).wrapping_add((index as u32).wrapping_mul(hud_elem::STRIDE)))
}

// ---------------------------------------------------------------------------------------------
// The register-level HUD helpers this unit calls, and the layouts it reads.

pub const HUD_GET_ELEM_COLOR: u32 = 0x001e_91a8;
pub const HUD_GET_ELEM_COLOR_ROTATED: u32 = 0x001e_91d0;
pub const HUD_GET_ELEM_POS: u32 = 0x001e_91f8;
pub const HUD_GET_ELEM_SIZE: u32 = 0x001e_9220;
pub const HUD_GET_ELEM_SCALE: u32 = 0x001e_9290;
pub const HUD_ALIGN_ELEM_POS: u32 = 0x001f_10f8;
pub const HUD_DRAW_SPRITE: u32 = 0x001f_1190;
pub const HUD_DRAW_PANEL_SEGMENT: u32 = 0x0021_ea00;
pub const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;
pub const FONT_DRAW_TEXT_W: u32 = 0x0039_1e30;
pub const FONT_MEASURE_TEXT: u32 = 0x0039_1fb0;
pub const FONT_MEASURE_TEXT_W: u32 = 0x0039_21f0;

/// Globals (gp-relative) and the render state / graphics object.
pub const GP_UI: i32 = -0x854;
/// `*(gp - 0x854) + 0xe84`: the draw state whose word at `+8` holds the layer bits.
pub const UI_RENDER_STATE: u32 = 0xe84;
pub const RENDER_LAYER_WORD: u32 = 0x8;
/// `*(gp - 0x854) + 0x10d8`: the graphics object's vtable; the strip-draw slot is at `+0x238`
/// (`{ i16 delta; i16; u32 fn }`).
pub const UI_GRAPHICS_VTABLE: u32 = 0x10d8;
pub const STRIP_DRAW_SLOT: u32 = 0x238;

/// A HUD element record (`HudElemDef`, 0x24 bytes): its alignment bytes behind the floats.
pub mod hud_elem {
    pub const STRIDE: u32 = 0x24;
    pub const ALIGN_H: u32 = 0x20;
    pub const ALIGN_V: u32 = 0x21;
    pub const LAYER: u32 = 0x22;
}

/// The font's base scale lane `lane` (`BaseScale`).
fn font_base(c: &mut Cpu, font: u64, lane: usize) -> FpuF32 {
    FpuF32::from_f32(read_font(c, font as u32, |f| f.base_scale[lane]))
}

/// The font's effective scale lane `lane` (`Scale`).
fn font_scale_of(c: &mut Cpu, font: u64, lane: usize) -> FpuF32 {
    FpuF32::from_f32(read_font(c, font as u32, |f| f.scale[lane]))
}

/// Set the font's effective scale lane `lane`.
fn set_font_scale(c: &mut Cpu, font: u64, lane: usize, value: FpuF32) {
    with_font(c, font as u32, |f| f.scale[lane] = value.to_f32());
}

/// Set the font's text colour, or its shadow colour (`shadow`).
fn set_font_colour(c: &mut Cpu, font: u64, shadow: bool, colour: [FpuF32; 4]) {
    let lanes = colour.map(FpuF32::to_f32);
    with_font(c, font as u32, |f| {
        if shadow {
            f.shadow_color = lanes;
        } else {
            f.color = lanes;
        }
    });
}

/// `cOVStateHUD1P` fields these draws read.
pub mod hud {
    /// The HUD font (`Font*`).
    pub const FONT: u32 = 0x42c;
    /// The layer byte of the whole data table (`elems + 0x3ca`).
    pub const TABLE_LAYER: u32 = 0x3ca;
    /// The glow strip's texture rectangle (`u0 v0 u1 v1` as `+0x484 +0x480 +0x488 +0x48c`).
    pub const GLOW_V0: u32 = 0x480;
    pub const GLOW_U0: u32 = 0x484;
    pub const GLOW_U1: u32 = 0x488;
    pub const GLOW_V1: u32 = 0x48c;
    /// The sprite the uber-char background draws (`UITexture*`).
    pub const UBER_TEXTURE: u32 = 0x494;
    /// The halfword the glow copies into the render state (`+0x10`).
    pub const GLOW_STATE: u32 = 0x474;
}

/// `1.0f`, `0.5f` and the other constants the old bodies load with `lui`.
pub const ONE: FpuF32 = FpuF32(0x3f80_0000);
pub const HALF: FpuF32 = FpuF32(0x3f00_0000);
pub const TWO: FpuF32 = FpuF32(0x4000_0000);
pub const THIRTY_SIX: FpuF32 = FpuF32(0x4210_0000);
pub const SEVENTY_TWO: FpuF32 = FpuF32(0x4290_0000);
pub const ONE_TWENTY_EIGHT: FpuF32 = FpuF32(0x4300_0000);
pub const SIX_FORTY: FpuF32 = FpuF32(0x4420_0000);

// ---------------------------------------------------------------------------------------------
// The HUD getters, the measure and the alignment as owned results (no lent out-vectors).

/// `HUD_GetElemPos(elem)`: the element's position.
fn elem_pos(c: &mut Cpu, elem: u64) -> [FpuF32; 2] {
    hud_elements::elem_position_value(c, elem as u32)
}

/// `HUD_GetElemScale(elem)`: the element's scale.
fn elem_scale(c: &mut Cpu, elem: u64) -> [FpuF32; 2] {
    hud_elements::elem_scale_value(c, elem as u32)
}

/// `HUD_GetElemSize(elem, 0)`: the element's size with no texture to take it from.
fn elem_size(c: &mut Cpu, elem: u64) -> [FpuF32; 2] {
    hud_elements::elem_size_value(c, elem as u32, 0)
}

/// `HUD_GetElemColor(elem)`: the element's RGBA.
fn elem_color(c: &mut Cpu, elem: u64) -> [FpuF32; 4] {
    hud_elements::elem_colour_value(c, elem as u32)
}

/// `HUD_GetElemColorRotated(elem)` (0x1e91d0): the channels rotated by one, `{ g, b, a, r }`.
fn elem_color_rotated(c: &mut Cpu, elem: u64) -> [FpuF32; 4] {
    let [r, g, b, a] = hud_elements::elem_colour_value(c, elem as u32);
    [g, b, a, r]
}

/// `Font_MeasureText(W)(font, text, out, 0)` at the scale `scale`: the measured rectangle
/// (`x0 y0 x1 y1`; `x1` is also the answer in `f0`).
fn measure(c: &mut Cpu, wide: bool, font: u64, text: u64, scale: [FpuF32; 2]) -> [FpuF32; 4] {
    if wide {
        let r = text_layout::font_measure_text_w(
            c,
            font as u32,
            text as u32,
            false,
            scale[0],
            scale[1],
        );
        [r.x0, r.y0, r.x1, r.y1]
    } else {
        measure_text_value(c, font as u32, text as u32, false, scale).0
    }
}

/// `HUD_AlignElemPos(hud, out, pos, size, scale, h, v, x)` with the scale at the guest pointer
/// `scale`, read per axis at the point the old body's helper calls read it (the second axis after
/// the first helper returned).
#[allow(clippy::too_many_arguments)]
fn align_guest_scale(
    c: &mut Cpu,
    hud: u64,
    pos: [FpuF32; 2],
    size: [FpuF32; 2],
    scale: u64,
    h: u64,
    v: u64,
    x: u64,
) -> Res<[FpuF32; 2]> {
    let mut place = |c: &mut Cpu, axis: u32| {
        let i = axis as usize;
        [pos[i], size[i], rdf(c, scale, 4 * axis)]
    };
    hud_elements::align_elem_position_with(c, &mut place, hud, x, h, v, true, &mut |_, _, _| {})
}

/// `HUD_AlignElemPos` with the unit scale: the screen position of an element.
fn align(
    c: &mut Cpu,
    hud: u64,
    pos: [FpuF32; 2],
    size: [FpuF32; 2],
    h: u64,
    v: u64,
    x: u64,
) -> Res<[FpuF32; 2]> {
    hud_elements::align_elem_position_value(c, pos, size, [ONE, ONE], hud, x, h, v)
}

/// The rectangle the HUD text draws report: where the text went and how large it is. In guest
/// memory it is `{ x, y, width, height }` at `+0, +4, +8, +12`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: FpuF32,
    pub y: FpuF32,
    pub width: FpuF32,
    pub height: FpuF32,
}

/// The font's effective scale (`+0x38`, `+0x3c`) from its base scale (`+0x30`, `+0x34`) times
/// `x`, `y`.
fn font_scale(c: &mut Cpu, font: u64, x: FpuF32, y: FpuF32) {
    let width = font_base(c, font, 0) * x;
    let height = font_base(c, font, 1) * y;
    set_font_scale(c, font, 0, width);
    set_font_scale(c, font, 1, height);
}

// ---------------------------------------------------------------------------------------------
// HUD_DrawTextLerp / HUD_DrawTextLerpW.

/// The arguments of `HUD_DrawTextLerp(W)`: `f12` and the eight register arguments, then the five
/// stack arguments at `sp + 0, 8, .. 0x20`.
#[derive(Clone, Copy, Debug)]
pub struct TextLerp {
    /// `f12`: the lerp factor between the two elements.
    pub t: FpuF32,
    /// `a0`: the HUD state (spilled and reloaded: its sign-extended low word is passed on).
    pub hud: u64,
    /// `a1`: the font.
    pub font: u64,
    /// `a2`: the element table.
    pub elems: u64,
    /// `a3`, `t0`: the two element indexes.
    pub index_a: u64,
    pub index_b: u64,
    /// `t1`: the text (the measure call gets the whole register, the draw its low word).
    pub text: u64,
    /// `t2`: the x passed to the alignment (spilled and reloaded).
    pub x: u64,
    /// `t3`: an optional `float[2]` multiplied into both scales.
    pub scale: u64,
    /// Stack arguments: an optional offset `float[2]`, an optional colour, an optional output
    /// rectangle, and the two alignment overrides (`0x7f`: take the element's byte).
    pub offset: u64,
    pub colour: u64,
    pub out: u64,
    pub h_override: u64,
    pub v_override: u64,
}

/// One alignment byte: the element's own when the override is `0x7f`, else the override's low
/// byte sign-extended.
fn lerp_align_byte(c: &mut Cpu, over: u64, elem: u64, field: u32) -> u64 {
    if over == 0x7f {
        elem_byte(c, elem, field)
    } else {
        sx((((over as u32) << 24) as i32 >> 24) as u32)
    }
}

/// The VU0 colour blend of `HUD_DrawTextLerp`: `colour_a + (colour_b - colour_a) * t`, lane by
/// lane, with the fourth lane of colour B forced to zero. Leaves `vf3 = (b - a) * t`, `vf4 = a`,
/// `vf5` = the blend, as the old macro sequence did (`vf3`'s lanes past `x` and the VU0 flags
/// are scratch the old body never read back and are not reproduced).
fn blend_colours(c: &mut Cpu, a: [FpuF32; 4], b: [FpuF32; 4], t: FpuF32) -> [FpuF32; 4] {
    let lane = |f: FpuF32| VuF32(f.0);
    let a4 = [lane(a[0]), lane(a[1]), lane(a[2]), lane(a[3])];
    let b4 = [lane(b[0]), lane(b[1]), lane(b[2]), VuF32::ZERO];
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
    // The font takes the colour in the element's `r g b a` order: the blend's lanes rotated back.
    [
        FpuF32(blend[3].0),
        FpuF32(blend[0].0),
        FpuF32(blend[1].0),
        FpuF32(blend[2].0),
    ]
}

/// `HUD_DrawTextLerp(t, hud, font, elems, a, b, text, x, scale, offset, colour, out, h, v)`
/// (0x1f1e28) and its wide-text twin `HUD_DrawTextLerpW` (0x1f25e0; only the measure and draw
/// callees differ): draws `text` between the positions and scales of elements `a` and `b`
/// (`t`), in the elements' colour blend or a given colour faded by `1 - t`, and reports the drawn
/// rectangle. The rectangle goes to `report` at the point the old body stored it (before the
/// draw). Returns the draw call's `v0`.
fn text_lerp(
    c: &mut Cpu,
    args: &TextLerp,
    wide: bool,
    draw_target: u32,
    report: &mut dyn FnMut(&mut Cpu, Rect),
) -> Res<u64> {
    let TextLerp {
        t,
        hud,
        font,
        elems,
        index_a,
        index_b,
        text,
        x,
        scale,
        offset,
        colour,
        out: _,
        h_override,
        v_override,
    } = *args;
    let hud_word = sx(hud as u32);
    let text_word = sx(text as u32);
    let x_word = sx(x as u32);
    // The font draws at its base scale while the text is measured.
    let font_x = font_base(c, font, 0);
    let font_y = font_base(c, font, 1);
    set_font_scale(c, font, 0, font_x);
    set_font_scale(c, font, 1, font_y);
    let rect = measure(c, wide, font, text, [font_x, font_y]);
    let (width, height) = (rect[2], rect[3]);
    // Element A: position and scale (times the optional scale).
    let elem_a = element(elems, index_a);
    let pos_a = elem_pos(c, elem_a);
    let mut scale_a = elem_scale(c, elem_a);
    if scale != 0 {
        let (sx_, sy_) = (rdf(c, scale, 0), rdf(c, scale, 4));
        scale_a = [scale_a[0] * sx_, scale_a[1] * sy_];
    }
    // Element B.
    let elem_b = element(elems, index_b);
    let pos_b = elem_pos(c, elem_b);
    let mut scale_b = elem_scale(c, elem_b);
    if scale != 0 {
        let (sx_, sy_) = (rdf(c, scale, 0), rdf(c, scale, 4));
        scale_b = [scale_b[0] * sx_, scale_b[1] * sy_];
    }
    let size_a = [width * scale_a[0], height * scale_a[1]];
    let size_b = [width * scale_b[0], height * scale_b[1]];
    let h_a = lerp_align_byte(c, h_override, elem_a, hud_elem::ALIGN_H);
    let v_a = lerp_align_byte(c, v_override, elem_a, hud_elem::ALIGN_V);
    let h_b = lerp_align_byte(c, h_override, elem_b, hud_elem::ALIGN_H);
    let v_b = lerp_align_byte(c, v_override, elem_b, hud_elem::ALIGN_V);
    let out_a = align(c, hud_word, pos_a, size_a, h_a, v_a, x_word)?;
    let out_b = align(c, hud_word, pos_b, size_b, h_b, v_b, x_word)?;
    // The blend between the two placements.
    let delta_scale = [scale_b[0] - scale_a[0], scale_b[1] - scale_a[1]];
    let delta_pos = [out_b[0] - out_a[0], out_b[1] - out_a[1]];
    let mut pos = [delta_pos[0] * t + out_a[0], delta_pos[1] * t + out_a[1]];
    let blend_scale = [
        delta_scale[0] * t + scale_a[0],
        delta_scale[1] * t + scale_a[1],
    ];
    if offset != 0 {
        let (off_x, off_y) = (rdf(c, offset, 0), rdf(c, offset, 4));
        pos = [pos[0] + off_x, pos[1] + off_y];
    }
    report(
        c,
        Rect {
            x: pos[0],
            y: pos[1],
            width: width * blend_scale[0],
            height: height * blend_scale[1],
        },
    );
    // The colour: the two elements' blend, or the given colour with its first lane faded.
    let mut text_colour;
    if colour == 0 {
        let col_a = elem_color_rotated(c, elem_a);
        let col_b = elem_color_rotated(c, elem_b);
        text_colour = blend_colours(c, col_a, col_b, t);
    } else {
        text_colour = read_colour(c, colour);
        text_colour[0] = text_colour[0] * (ONE - t);
    }
    let layer = c.lb(at(elems, hud::TABLE_LAYER));
    set_draw_layer(c, layer);
    set_font_colour(c, font, false, text_colour);
    let (base_x, base_y) = (font_base(c, font, 0), font_base(c, font, 1));
    set_font_scale(c, font, 0, base_x * blend_scale[0]);
    set_font_scale(c, font, 1, base_y * blend_scale[1]);
    c.f[12] = pos[0].0;
    c.f[13] = pos[1].0;
    let drawn = call(c, draw_target, &[font, text_word])?;
    font_scale(c, font, ONE, ONE);
    Ok(drawn)
}

/// The old body's store of the drawn rectangle through `out`: `x`, `y`, then the height at `+12`
/// and the width at `+8`.
fn store_lerp_rect(c: &mut Cpu, out: u64, rect: Rect) {
    wrf(c, out, 0, rect.x);
    wrf(c, out, 4, rect.y);
    wrf(c, out, 12, rect.height);
    wrf(c, out, 8, rect.width);
}

/// `HUD_DrawTextLerp` (0x1f1e28): the rectangle is stored through `args.out` when it is not null.
pub fn hud_draw_text_lerp(c: &mut Cpu, args: &TextLerp) -> Res<u64> {
    let out = args.out;
    text_lerp(c, args, false, FONT_DRAW_TEXT, &mut |c, rect| {
        if out != 0 {
            store_lerp_rect(c, out, rect);
        }
    })
}

/// `HUD_DrawTextLerpW` (0x1f25e0): the same body over wide text.
pub fn hud_draw_text_lerp_w(c: &mut Cpu, args: &TextLerp) -> Res<u64> {
    let out = args.out;
    text_lerp(c, args, true, FONT_DRAW_TEXT_W, &mut |c, rect| {
        if out != 0 {
            store_lerp_rect(c, out, rect);
        }
    })
}

/// The rect-returning core of `HUD_DrawTextLerp`: the draw call's `v0` and the drawn rectangle
/// (what the pointer version stores through `out`, which this ignores).
pub fn hud_draw_text_lerp_rect(c: &mut Cpu, args: &TextLerp) -> Res<(u64, Rect)> {
    let mut rect = Rect::default();
    let drawn = text_lerp(c, args, false, FONT_DRAW_TEXT, &mut |_, r| rect = r)?;
    Ok((drawn, rect))
}

/// The rect-returning core of `HUD_DrawTextLerpW`.
pub fn hud_draw_text_lerp_w_rect(c: &mut Cpu, args: &TextLerp) -> Res<(u64, Rect)> {
    let mut rect = Rect::default();
    let drawn = text_lerp(c, args, true, FONT_DRAW_TEXT_W, &mut |_, r| rect = r)?;
    Ok((drawn, rect))
}

// ---------------------------------------------------------------------------------------------
// HUD_DrawTextElemW.

/// The arguments of `HUD_DrawTextElemW`: the eight register arguments and the four stack
/// arguments at `sp + 0, 8, 0x10, 0x18`.
#[derive(Clone, Copy, Debug)]
pub struct TextElemW {
    /// `a0`: the HUD state (spilled and reloaded: its sign-extended low word is passed on).
    pub hud: u64,
    /// `a1`: the font.
    pub font: u64,
    /// `a2`: the element table.
    pub elems: u64,
    /// `a3`: the element index.
    pub index: u64,
    /// `t0`: the wide text (spilled and reloaded).
    pub text: u64,
    /// `t1`: the x passed to the alignment (spilled and reloaded).
    pub x: u64,
    /// `t2`: an optional `float[2]` multiplied into the element's scale.
    pub scale: u64,
    /// `t3`: an optional `float[2]` added to the aligned position.
    pub offset: u64,
    /// Stack arguments: an optional colour, an optional output rectangle and the two alignment
    /// overrides (`0x7f`: take the element's byte; any other value is passed on whole).
    pub colour: u64,
    pub out: u64,
    pub h_override: u64,
    pub v_override: u64,
}

/// `HUD_DrawTextElemW(hud, font, elems, index, text, x, scale, offset, colour, out, h, v)`
/// (0x1f22e8): draws the wide `text` at the element's aligned position and scale in the
/// element's colour (or a given one, with a shadow of the colour's first lane), reports the drawn
/// rectangle and restores the font's scale and shadow colour. Returns the draw call's `v0`.
pub fn hud_draw_text_elem_w(c: &mut Cpu, args: &TextElemW) -> Res<u64> {
    let TextElemW {
        hud,
        font,
        elems,
        index,
        text,
        x,
        scale,
        offset,
        colour,
        out,
        h_override,
        v_override,
    } = *args;
    let hud_word = sx(hud as u32);
    let text_word = sx(text as u32);
    let x_word = sx(x as u32);
    let elem = element(elems, index);
    let pos = elem_pos(c, elem);
    let mut scale_v = elem_scale(c, elem);
    if scale != 0 {
        let (sx_, sy_) = (rdf(c, scale, 0), rdf(c, scale, 4));
        scale_v = [scale_v[0] * sx_, scale_v[1] * sy_];
    }
    // The font measures at its base scale times the element's.
    let font_x = font_base(c, font, 0) * scale_v[0];
    let font_y = font_base(c, font, 1) * scale_v[1];
    set_font_scale(c, font, 0, font_x);
    set_font_scale(c, font, 1, font_y);
    let rect = measure(c, true, font, text_word, [font_x, font_y]);
    let h = if h_override == 0x7f {
        elem_byte(c, elem, hud_elem::ALIGN_H)
    } else {
        h_override
    };
    let v = if v_override == 0x7f {
        elem_byte(c, elem, hud_elem::ALIGN_V)
    } else {
        v_override
    };
    let size = [rect[2], rect[3]];
    let mut at_pos = align(c, hud_word, pos, size, h, v, x_word)?;
    if offset != 0 {
        let (off_x, off_y) = (rdf(c, offset, 0), rdf(c, offset, 4));
        at_pos = [at_pos[0] + off_x, at_pos[1] + off_y];
    }
    if out != 0 {
        wrf(c, out, 0, at_pos[0]);
        wrf(c, out, 12, rect[3]);
        wrf(c, out, 4, at_pos[1]);
        wrf(c, out, 8, rect[2]);
    }
    let text_colour = if colour == 0 {
        elem_color(c, elem)
    } else {
        read_colour(c, colour)
    };
    let shadow = [text_colour[0], FpuF32::ZERO, FpuF32::ZERO, FpuF32::ZERO];
    let layer = elem_byte(c, elem, hud_elem::LAYER);
    set_draw_layer(c, layer);
    set_font_colour(c, font, false, text_colour);
    set_font_colour(c, font, true, shadow);
    c.f[12] = at_pos[0].0;
    c.f[13] = at_pos[1].0;
    let drawn = call(c, FONT_DRAW_TEXT_W, &[font, text_word])?;
    // The shadow colour goes back to opaque red and the scale to the base scale.
    set_font_colour(
        c,
        font,
        true,
        [ONE, FpuF32::ZERO, FpuF32::ZERO, FpuF32::ZERO],
    );
    font_scale(c, font, ONE, ONE);
    Ok(drawn)
}

// ---------------------------------------------------------------------------------------------
// HUD_DrawPanelSegment.

/// A vertex of the HUD's strip draw (0x30 bytes): the texture coordinates and `q`, the colour
/// words and the position. The word at `+0xc` is never written.
#[derive(Clone, Copy, Debug)]
struct Vertex {
    u: FpuF32,
    v: FpuF32,
    /// The words at `+0x10`, `+0x14`, `+0x18`, `+0x1c`.
    colour: [u32; 4],
    pos: [FpuF32; 2],
}

// ---------------------------------------------------------------------------------------------
// HUD_DrawPositionPanel.

/// The old body's globals: the uber-letter table pointer (`gp - 0xf28`), the float constants
/// and the two read-only tables in `.data`.
const GP_UBER_LETTERS: i32 = -0xf28;
const GP_UBER_TINT: i32 = -0x5358;
const GP_UBER_LETTER_SCALE: i32 = -0x5354;
const GP_GLOW_RAMP: i32 = -0x5350;
const GP_GLOW_GAIN: i32 = -0x534c;
const GP_GLOW_GROW: i32 = -0x5348;
/// `D_0046ED40`: the nine four-byte entries whose first byte is the letter element's index.
const UBER_ELEMENT_TABLE: u32 = 0x0046_ed40;
/// `str_star_c`: the two-byte template of the drawn string (`"*"`, then its terminator).
const UBER_STRING_TEMPLATE: u32 = 0x004a_22e8;
/// Rider fields: the glow colour (`+0x54`) and the glow frame (`+0x64`).
const RIDER_GLOW_COLOUR: u32 = 0x54;
const RIDER_GLOW_FRAME: u32 = 0x64;

/// The arguments of `HUD_DrawPositionPanel`: the eight register arguments and the layer at `sp`.
#[derive(Clone, Copy, Debug)]
pub struct PositionPanel {
    /// `a0`: the HUD state (passed on whole).
    pub hud: u64,
    /// `a1`: the element table.
    pub elems: u64,
    /// `a2`: the rider (spilled and reloaded).
    pub rider: u64,
    /// `a3`: the mode (0: the letter element is `index * 2 + 30`, else from the table).
    pub mode: u64,
    /// `t0`: the letter's index.
    pub index: u64,
    /// `t1`: the `float[2]` scale of the letter, scaled in place by the element's size.
    pub scale: u64,
    /// `t2`: the `float[2]` the background's size is multiplied by (spilled and reloaded).
    pub background_scale: u64,
    /// `t3`: the state (0: letter only, 2: locked with a glow; spilled and reloaded).
    pub kind: u64,
    /// The stack argument: the draw layer (loaded with `lw`).
    pub layer: u64,
}

/// `HUD_DrawPositionPanel(hud, elems, rider, mode, index, scale, bg_scale, kind, layer)`
/// (0x21ed48): the uber-letter of the position panel: the letter text at its aligned place, then
/// (unless the state is 0) its background sprite and, for state 2 with a non-negative glow
/// frame, the glowing panel strips around it. Returns the last callee's `v0` (the font word when
/// only the letter is drawn, `2` when the glow is skipped).
pub fn hud_draw_position_panel(c: &mut Cpu, args: &PositionPanel) -> Res<u64> {
    let PositionPanel {
        hud,
        elems,
        rider,
        mode,
        index,
        scale,
        background_scale,
        kind,
        layer,
    } = *args;
    let rider_word = sx(rider as u32);
    let background_word = sx(background_scale as u32);
    let kind_word = sx(kind as u32);
    // The letter's element: from the table by index, or `index * 2 + 30` as a signed byte.
    let terminator = c.lb(UBER_STRING_TEMPLATE + 1);
    let def_index = if mode != 0 {
        c.lb(UBER_ELEMENT_TABLE.wrapping_add((index as u32) << 2))
    } else {
        sx(((((index as u32) << 1).wrapping_add(0x1e) << 24) as i32 >> 24) as u32)
    };
    let mut colour = [gp_float(c, GP_UBER_TINT), ONE, ONE, ONE];
    if kind_word == 2 {
        colour = elem_color(c, element(elems, def_index));
    }
    // The letter.
    let letters = gp_word(c, GP_UBER_LETTERS);
    let letter = c.lbu((letters as u32).wrapping_add(index as u32));
    let letter_def = element(elems, def_index);
    let letter_pos = elem_pos(c, letter_def);
    let letter_size = elem_size(c, letter_def);
    let h = elem_byte(c, letter_def, hud_elem::ALIGN_H);
    let v = elem_byte(c, letter_def, hud_elem::ALIGN_V);
    let draw_pos = align_guest_scale(c, hud, letter_pos, letter_size, scale, h, v, mode)?;
    // The letter's scale, in place: scale * (1/18) * size.
    let grow = gp_float(c, GP_UBER_LETTER_SCALE);
    let (scale_x, scale_y) = (rdf(c, scale, 0), rdf(c, scale, 4));
    let new_y = scale_y * grow * letter_size[1];
    let new_x = scale_x * grow * letter_size[0];
    wrf(c, scale, 4, new_y);
    wrf(c, scale, 0, new_x);
    let def_layer = elem_byte(c, letter_def, hud_elem::LAYER);
    set_draw_layer(c, sx((def_layer as u32).wrapping_add(layer as u32)));
    let font = hud_word_at(c, hud, hud::FONT);
    set_font_colour(c, font, false, colour);
    let font = hud_word_at(c, hud, hud::FONT);
    let (scale_x, scale_y) = (rdf(c, scale, 0), rdf(c, scale, 4));
    let width = font_base(c, font, 0) * scale_x;
    set_font_scale(c, font, 0, width);
    let height = font_base(c, font, 1) * scale_y;
    set_font_scale(c, font, 1, height);
    let font = hud_word_at(c, hud, hud::FONT);
    c.f[12] = draw_pos[0].0;
    c.f[13] = draw_pos[1].0;
    with_stack(c, 0x10, |c, buf| {
        c.sb(buf, letter);
        c.sb(buf + 1, terminator);
        c.sb(buf + 2, 0);
        call(c, FONT_DRAW_TEXT, &[font, sx(buf)])
    })?;
    let font = hud_word_at(c, hud, hud::FONT);
    font_scale(c, font, ONE, ONE);
    if kind_word == 0 {
        return Ok(font);
    }
    // The background sprite.
    let background = element(elems, def_index.wrapping_add(1));
    let bg_pos = elem_pos(c, background);
    let bg_raw_size = elem_size(c, background);
    let (factor_x, factor_y) = (rdf(c, background_word, 0), rdf(c, background_word, 4));
    let bg_size = [bg_raw_size[0] * factor_x, bg_raw_size[1] * factor_y];
    let h = elem_byte(c, letter_def, hud_elem::ALIGN_H);
    let v = elem_byte(c, letter_def, hud_elem::ALIGN_V);
    let bg_draw = align(c, hud, bg_pos, bg_size, h, v, mode)?;
    let bg_colour = elem_color(c, background);
    let font = hud_word_at(c, hud, hud::FONT);
    set_font_colour(c, font, false, bg_colour);
    let bg_layer = elem_byte(c, background, hud_elem::LAYER);
    set_draw_layer(c, sx((bg_layer as u32).wrapping_add(layer as u32)));
    let texture = hud_word_at(c, hud, hud::UBER_TEXTURE);
    with_stack(c, 0x40, |c, buf| {
        let base = sx(buf);
        wrf(c, base, 0, ONE);
        wrf(c, base, 4, ONE);
        wrf(c, base, 0x10, bg_draw[0]);
        wrf(c, base, 0x14, bg_draw[1]);
        wrf(c, base, 0x20, bg_size[0]);
        wrf(c, base, 0x24, bg_size[1]);
        write_colour_at(c, base, 0x30, bg_colour);
        call(
            c,
            HUD_DRAW_SPRITE,
            &[
                hud,
                texture,
                sub(base, 0x10),
                sub(base, 0x20),
                base,
                sub(base, 0x30),
            ],
        )
    })?;
    // The sprite's answer is replaced by the `2` the state compare loads.
    if kind_word != 2 {
        return Ok(2);
    }
    let frame = panel_float(c, rider_word, RIDER_GLOW_FRAME);
    let glowing = FpuF32::ZERO.le(frame);
    abi::set_fcc(c, glowing);
    if !glowing {
        return Ok(2);
    }
    // The glow around the background: the panel strips, grown by the glow frame's ramp.
    set_draw_layer(
        c,
        sx((bg_layer as u32).wrapping_add((layer as u32).wrapping_sub(1))),
    );
    let ramp = gp_float(c, GP_GLOW_RAMP);
    let gain = gp_float(c, GP_GLOW_GAIN);
    let mut glow_colour = [0, 4, 8, 12].map(|k| panel_float(c, rider_word, RIDER_GLOW_COLOUR + k));
    let frame = panel_float(c, rider_word, RIDER_GLOW_FRAME);
    let mut glow_pos = bg_draw;
    let ramp_input = if abi::c_lt_s(c, ONE, frame) {
        (TWO - frame) * gain
    } else {
        frame * gain
    };
    let grow = gp_float(c, GP_GLOW_GROW);
    glow_colour[0] = glow_colour[0] * (ramp_input + ramp);
    let grown_x = bg_size[0] * grow;
    let grown_y = bg_size[1] * grow;
    let state_half = glow_shape(c, hud);
    let ui = gp_word(c, GP_UI);
    let size_x = bg_size[0] + grown_x;
    glow_pos[1] = glow_pos[1] - grown_y * HALF;
    glow_pos[0] = glow_pos[0] - grown_x * HALF;
    let size_y = bg_size[1] + grown_y;
    let state = rd(c, ui, UI_RENDER_STATE);
    c.sh(at(state, 0x10), state_half);
    // One strip, or three (two 36-pixel ends around the stretched middle) over 72 pixels wide.
    let segment = |c: &mut Cpu, pos: [FpuF32; 2], width: FpuF32, u0: FpuF32, u1: FpuF32| {
        let v0 = glow_float(c, hud, hud::GLOW_V0);
        let v1 = glow_float(c, hud, hud::GLOW_V1);
        panel_segment_call(c, hud, glow_colour, pos, [width, size_y, u0, v0, u1, v1])
    };
    c.f[12] = size_x.0;
    if abi::c_lt_s(c, SEVENTY_TWO, size_x) {
        let u0 = glow_float(c, hud, hud::GLOW_U0);
        let u1 = glow_float(c, hud, hud::GLOW_U1);
        let middle = (u0 + u1) * HALF;
        segment(c, glow_pos, THIRTY_SIX, u0, middle)?;
        glow_pos[0] = glow_pos[0] + THIRTY_SIX;
        segment(c, glow_pos, size_x - SEVENTY_TWO, middle, middle)?;
        glow_pos[0] = glow_pos[0] + (size_x - SEVENTY_TWO);
        let u1 = glow_float(c, hud, hud::GLOW_U1);
        segment(c, glow_pos, THIRTY_SIX, middle, u1)
    } else {
        let u0 = glow_float(c, hud, hud::GLOW_U0);
        let u1 = glow_float(c, hud, hud::GLOW_U1);
        segment(c, glow_pos, size_x, u0, u1)
    }
}

/// A `HUD_DrawPanelSegment(hud, colour, pos, w, h, u0, v0, u1, v1)` call by address: the colour
/// and the position are lent to this one call, the float arguments go in `f12..f17`.
fn panel_segment_call(
    c: &mut Cpu,
    hud: u64,
    colour: [FpuF32; 4],
    pos: [FpuF32; 2],
    floats: [FpuF32; 6],
) -> Res<u64> {
    for (i, value) in floats.into_iter().enumerate() {
        c.f[12 + i] = value.0;
    }
    with_stack(c, 0x20, |c, buf| {
        let base = sx(buf);
        write_colour_at(c, base, 0, colour);
        wrf(c, base, 0x10, pos[0]);
        wrf(c, base, 0x14, pos[1]);
        call(c, HUD_DRAW_PANEL_SEGMENT, &[hud, base, sub(base, 0x10)])
    })
}

// ---------------------------------------------------------------------------------------------
// HUD_DrawWrappedText / HUD_DrawWrappedTextW.

/// The HUD's wrap font (`Font*` at `+0x428`): it measures and breaks the lines.
pub const HUD_WRAP_FONT: u32 = 0x428;
pub const FONT_FIND_LINE_BREAK: u32 = 0x0039_2430;
pub const FONT_FIND_LINE_BREAK_W: u32 = 0x0039_2680;
/// The font's glyph height word (`+0x14`, an integer), written by the fixtures.
#[cfg(test)]
pub const FONT_HEIGHT: u32 = 0x14;
/// `65536.0f`: the left edge the reported rectangle starts from.
const FAR_LEFT: FpuF32 = FpuF32(0x4780_0000);
/// The most units a line holds (`Font_FindLineBreak`'s `size` argument is 0x32 for both widths).
const LINE_UNITS: u32 = 0x32;

/// What differs between the narrow and the wide wrapped text.
#[derive(Clone, Copy, Debug)]
struct WrapKind {
    draw: u32,
    find: u32,
    /// Wide text: the lines are halfword strings (the old frame spaced them 0x64 bytes apart).
    wide: bool,
    /// The wide twin takes the wrap width from the fixed element `elems + 0x414`.
    wrap_element: Option<u32>,
}

/// The arguments of `HUD_DrawWrappedText(W)`: the register arguments `a0..a3`, `t0..t2`.
#[derive(Clone, Copy, Debug)]
pub struct Wrapped {
    /// `a0`: the HUD state (the wrap font is at `+0x428`).
    pub hud: u64,
    /// `a1`: the font the lines are drawn with.
    pub font: u64,
    /// `a2`: the element table.
    pub elems: u64,
    /// `a3`: the element index.
    pub index: u64,
    /// `t0`: the text (null: nothing to draw).
    pub text: u64,
    /// `t1`: flags (spilled and reloaded): bit 0 mirrors around 640, bit 1 keeps the alignment.
    pub flags: u64,
    /// `t2`: an optional rectangle receiving `{ left, top, widest, height }`.
    pub rect: u64,
}

/// One `Font_FindLineBreak(W)(font, rest, line, 0x32)` call: the line the callee wrote (its units
/// up to and including the terminator, which every exit of the callee writes) and the rest of the
/// text (`0` when the text is done).
fn find_line(c: &mut Cpu, kind: &WrapKind, font: u64, rest: u64) -> Res<(Vec<u8>, u64)> {
    let stride = if kind.wide {
        2 * LINE_UNITS
    } else {
        LINE_UNITS
    };
    let (line, next) = with_stack(c, stride, |c, buf| {
        let next = call(c, kind.find, &[font, rest, sx(buf), u64::from(LINE_UNITS)])?;
        let mut line = Vec::new();
        for unit in 0..LINE_UNITS {
            if kind.wide {
                let half = c.lhu(buf + 2 * unit) as u16;
                line.extend_from_slice(&half.to_le_bytes());
                if half == 0 {
                    return Ok((Some(line), next));
                }
            } else {
                let byte = c.lbu(buf + unit) as u8;
                line.push(byte);
                if byte == 0 {
                    return Ok((Some(line), next));
                }
            }
        }
        Ok((None, next))
    })?;
    match line {
        Some(line) => Ok((line, next)),
        None => {
            (c.hooks.fatal)(c, kind.find, "wrapped line without a terminator");
            Err(Unwound)
        }
    }
}

/// `HUD_DrawWrappedText(hud, font, elems, index, text, flags, rect)` (0x1f2aa0) and its wide
/// twin (0x1f2db0): breaks `text` into lines at the width of the element (`HUD_GetElemSize`) at
/// the wrap font's scale, then draws the lines one under another from the element's position
/// (the block centred or bottom-aligned by the element's vertical byte), each line aligned by the
/// element's horizontal byte (mirrored around 640 with flag 1, the alignment flipped unless flag
/// 2), and reports `{ left, top, widest, block height }`. Resets the font's scale to its base.
/// Returns `0` after drawing, the vertical alignment byte when there was no text.
fn wrapped_text(c: &mut Cpu, args: &Wrapped, kind: WrapKind, rect: &mut RectOut) -> Res<u64> {
    let Wrapped {
        hud,
        font,
        elems,
        index,
        text,
        flags,
        rect: _,
    } = *args;
    let flags_word = sx(flags as u32);
    let elem = element(elems, index);
    let wrap_elem = match kind.wrap_element {
        Some(offset) => sx(at(elems, offset)),
        None => elem,
    };
    let wrap_size = elem_size(c, wrap_elem);
    let pos = elem_pos(c, elem);
    let scale = elem_scale(c, elem);
    // The wrap font measures at its base scale times the element's.
    let wrap_font = hud_word_at(c, hud, HUD_WRAP_FONT);
    let wrap_x = font_base(c, wrap_font, 0) * scale[0];
    set_font_scale(c, wrap_font, 0, wrap_x);
    let wrap_y = font_base(c, wrap_font, 1) * scale[1];
    set_font_scale(c, wrap_font, 1, wrap_y);
    // The lines.
    let mut lines: Vec<Vec<u8>> = Vec::new();
    if text != 0 {
        let mut rest = text;
        let mut breaker = hud_word_at(c, hud, HUD_WRAP_FONT);
        loop {
            c.f[13] = wrap_size[0].0;
            c.f[12] = font_scale_of(c, breaker, 0).0;
            let (line, next) = find_line(c, &kind, breaker, rest)?;
            lines.push(line);
            if next == 0 {
                break;
            }
            rest = next;
            breaker = hud_word_at(c, hud, HUD_WRAP_FONT);
        }
    }
    // The colour, the layer and the block's height and top.
    let colour = elem_color(c, elem);
    set_font_colour(c, font, false, colour);
    let line_count = FpuF32::from_i32(lines.len() as i32);
    let layer = elem_byte(c, elem, hud_elem::LAYER);
    set_draw_layer(c, layer);
    let glyph_height = FpuF32::from_i32(read_font(c, font as u32, |f| f.max_char_height));
    let base_y = font_base(c, font, 1);
    let vertical = elem_byte(c, elem, hud_elem::ALIGN_V);
    let line_height = glyph_height * base_y * scale[1];
    let block = line_height * line_count;
    let mut y = pos[1];
    if vertical == 0 {
        y = y - block * HALF;
    } else if (vertical as i64) > 0 {
        y = y - block;
    }
    rect.begin(c, block, y);
    if lines.is_empty() {
        font_reset_scale(c, font);
        return Ok(vertical);
    }
    let mirrored = flags_word & 1 != 0;
    let keep_alignment = flags_word & 2 != 0;
    for line in &lines {
        let line_scale = [font_scale_of(c, font, 0), font_scale_of(c, font, 1)];
        // The line is typed-filled scratch lent to the one measure.
        let width = with_stack(c, line.len() as u32, |c, buf| {
            for (i, byte) in line.iter().enumerate() {
                c.sb(buf + i as u32, u64::from(*byte));
            }
            Ok(measure(c, kind.wide, font, sx(buf), line_scale)[2])
        })?;
        let mut x = pos[0];
        let mut horizontal = elem_byte(c, elem, hud_elem::ALIGN_H);
        if mirrored {
            x = SIX_FORTY - x;
            let flipped = sx(0u32.wrapping_sub(horizontal as u32));
            if !keep_alignment {
                horizontal = flipped;
            }
        }
        if horizontal == 0 {
            x = x - width * HALF;
        } else if (horizontal as i64) > 0 {
            x = x - width;
        }
        c.f[12] = x.0;
        c.f[13] = y.0;
        with_stack(c, line.len() as u32, |c, buf| {
            for (i, byte) in line.iter().enumerate() {
                c.sb(buf + i as u32, u64::from(*byte));
            }
            call(c, kind.draw, &[font, sx(buf)])
        })?;
        rect.widen(c, x, width);
        y = y + line_height;
    }
    font_reset_scale(c, font);
    Ok(0)
}

/// The font's effective scale back to its base scale (a copy, not a product).
fn font_reset_scale(c: &mut Cpu, font: u64) {
    let base_x = font_base(c, font, 0);
    let base_y = font_base(c, font, 1);
    set_font_scale(c, font, 1, base_y);
    set_font_scale(c, font, 0, base_x);
}

/// Where the wrapped text's `{ left, top, widest, height }` goes: nowhere (null `rect`), the
/// guest rectangle (stored and compared at the old body's points) or an owned value.
enum RectOut {
    Skip,
    Guest(u64),
    Own(Rect),
}

impl RectOut {
    fn guest(rect: u64) -> Self {
        if rect == 0 {
            Self::Skip
        } else {
            Self::Guest(rect)
        }
    }

    /// The block's height and top, with the left edge at `65536.0` and no width yet.
    fn begin(&mut self, c: &mut Cpu, block: FpuF32, top: FpuF32) {
        match self {
            Self::Skip => {}
            Self::Guest(rect) => {
                let rect = *rect;
                wrf(c, rect, 12, block);
                wrf(c, rect, 0, FAR_LEFT);
                wrf(c, rect, 4, top);
                c.sw(at(rect, 8), 0);
            }
            Self::Own(rect) => {
                *rect = Rect {
                    x: FAR_LEFT,
                    y: top,
                    width: FpuF32::ZERO,
                    height: block,
                }
            }
        }
    }

    /// A drawn line at `x`, `width` wide: the left edge and the widest line only grow outwards.
    fn widen(&mut self, c: &mut Cpu, x: FpuF32, width: FpuF32) {
        match self {
            Self::Skip => {}
            Self::Guest(rect) => {
                let rect = *rect;
                let left = rdf(c, rect, 0);
                if abi::c_lt_s(c, x, left) {
                    wrf(c, rect, 0, x);
                }
                let widest = rdf(c, rect, 8);
                if abi::c_lt_s(c, widest, width) {
                    wrf(c, rect, 8, width);
                }
            }
            Self::Own(rect) => {
                if abi::c_lt_s(c, x, rect.x) {
                    rect.x = x;
                }
                if abi::c_lt_s(c, rect.width, width) {
                    rect.width = width;
                }
            }
        }
    }
}

fn narrow_wrap() -> WrapKind {
    WrapKind {
        draw: FONT_DRAW_TEXT,
        find: FONT_FIND_LINE_BREAK,
        wide: false,
        wrap_element: None,
    }
}

/// Wide text, its wrap width from the element `elems + 0x414`.
fn wide_wrap() -> WrapKind {
    WrapKind {
        draw: FONT_DRAW_TEXT_W,
        find: FONT_FIND_LINE_BREAK_W,
        wide: true,
        wrap_element: Some(0x414),
    }
}

/// `HUD_DrawWrappedText` (0x1f2aa0): the rectangle goes to `args.rect` when it is not null.
pub fn hud_draw_wrapped_text(c: &mut Cpu, args: &Wrapped) -> Res<u64> {
    wrapped_text(c, args, narrow_wrap(), &mut RectOut::guest(args.rect))
}

/// `HUD_DrawWrappedTextW` (0x1f2db0): the rectangle goes to `args.rect` when it is not null.
pub fn hud_draw_wrapped_text_w(c: &mut Cpu, args: &Wrapped) -> Res<u64> {
    wrapped_text(c, args, wide_wrap(), &mut RectOut::guest(args.rect))
}

/// The rect-returning core of `HUD_DrawWrappedText`: the answer and `{ left, top, widest,
/// height }` (what the pointer version stores through `rect`, which this ignores).
pub fn hud_draw_wrapped_text_rect(c: &mut Cpu, args: &Wrapped) -> Res<(u64, Rect)> {
    let mut rect = RectOut::Own(Rect::default());
    let answer = wrapped_text(c, args, narrow_wrap(), &mut rect)?;
    let RectOut::Own(rect) = rect else {
        unreachable!("an owned rectangle stays owned")
    };
    Ok((answer, rect))
}

/// The rect-returning core of `HUD_DrawWrappedTextW`.
pub fn hud_draw_wrapped_text_w_rect(c: &mut Cpu, args: &Wrapped) -> Res<(u64, Rect)> {
    let mut rect = RectOut::Own(Rect::default());
    let answer = wrapped_text(c, args, wide_wrap(), &mut rect)?;
    let RectOut::Own(rect) = rect else {
        unreachable!("an owned rectangle stays owned")
    };
    Ok((answer, rect))
}

// ---------------------------------------------------------------------------------------------
// HUD_DrawControlHint / HUD_DrawRiderIndicator.

/// The BE library calls and HUD sub-draws these two functions make.
pub const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
pub const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
pub const BE_NEW_PLAYER_CONTROLLER_MAPPING: u32 = 0x0014_7618;
pub const HUD_DRAW_ICON_TEXT: u32 = 0x001e_95a0;
pub const HUD_DRAW_RECT: u32 = 0x001f_1338;
pub const HUD_DRAW_STRETCHED_PANEL: u32 = 0x0021_e7e0;

/// `HUD_DrawControlHint`'s HUD/element fields and its fill-colour static.
pub const HUD_CONTROL_HINT_PLAYER_STRIDE: u32 = 0x8c;
pub const HUD_CONTROL_HINT_PLAYER_RIDER: u32 = 0x48;
pub const HUD_CONTROL_HINT_ICON_TEXT: u32 = 0x6ac;
pub const HUD_CONTROL_HINT_ICON_TEXT_ALT: u32 = 0x7f8;
pub const HUD_CONTROL_HINT_SPRITES: u32 = 0x494;
pub const HUD_CONTROL_HINT_END_SPRITE: u32 = 0x4d4;
pub const HUD_CONTROL_HINT_MID_SPRITE: u32 = 0x4d8;
pub const HUD_CONTROL_HINT_ICON_ELEM: u32 = 0x7bc;
pub const HUD_CONTROL_HINT_GAUGE_ELEM: u32 = 0x798;
pub const HUD_CONTROL_HINT_FILL_COLOUR: u32 = 0x004c_8668;
pub const HUD_CONTROL_HINT_MARGIN_INIT: i32 = 0x1da8;
pub const HUD_CONTROL_HINT_MARGIN_X: i32 = 0x2a38;
pub const HUD_CONTROL_HINT_MARGIN_Y: i32 = 0x2a3c;

/// `HUD_DrawRiderIndicator`'s globals, tables and object fields.
pub const HUD_RIDER_INDICATOR_ELEMS: u32 = 0x0047_7f30;
pub const HUD_RIDER_INDICATOR_SINE: u32 = 0x0050_4fb8;
pub const HUD_RIDER_INDICATOR_BADGE: u32 = 0x0053_5bf8;
pub const GP_RIDER_WORLD: i32 = -0x848;
pub const GP_RIDER_BOUNCE_ANGLE: i32 = -0x5368;
pub const GP_RIDER_BOUNCE_INDEX: i32 = -0x5364;
pub const GP_RIDER_BOUNCE_AMP: i32 = -0x5360;
pub const GP_RIDER_PANEL_STRETCH: i32 = -0x535c;
pub const RIDER_INDEX: u32 = 0x0;
pub const RIDER_TIMER: u32 = 0x48;
pub const RIDER_PULSE: u32 = 0x4c;
pub const RIDER_OBJ_ELEM: u32 = 0x360;
pub const RIDER_OBJ_ALIGN_H: u32 = 0x380;
pub const RIDER_OBJ_ALIGN_V: u32 = 0x381;
pub const RIDER_OBJ_LAYER: u32 = 0x382;

/// `3.0f`, `9.0f`, `20.0f`.
pub const THREE: FpuF32 = FpuF32(0x4040_0000);
pub const NINE: FpuF32 = FpuF32(0x4110_0000);
pub const TWENTY: FpuF32 = FpuF32(0x41a0_0000);

/// `HUD_DrawIconText(text, pos, scale, colour, align_x, align_y)`: the pos, scale and colour
/// vectors are lent to this one call.
fn icon_text_call(
    c: &mut Cpu,
    text: u64,
    pos: [FpuF32; 2],
    scale: [FpuF32; 2],
    colour: [FpuF32; 4],
    align_x: u64,
    align_y: u64,
) -> Res<u64> {
    with_stack(c, 0x40, |c, buf| {
        let base = sx(buf);
        wrf(c, base, 0, pos[0]);
        wrf(c, base, 4, pos[1]);
        wrf(c, base, 0x10, scale[0]);
        wrf(c, base, 0x14, scale[1]);
        write_colour_at(c, base, 0x20, colour);
        call(
            c,
            HUD_DRAW_ICON_TEXT,
            &[
                text,
                sub(base, 0),
                sub(base, 0x10),
                sub(base, 0x20),
                align_x,
                align_y,
            ],
        )
    })
}

/// `HUD_DrawRect(hud, pos, size, scale, colour)`: the vectors are lent to this one call.
fn draw_rect_call(
    c: &mut Cpu,
    hud: u64,
    pos: [FpuF32; 2],
    size: [FpuF32; 2],
    colour: [FpuF32; 4],
) -> Res<u64> {
    with_stack(c, 0x40, |c, buf| {
        let base = sx(buf);
        wrf(c, base, 0, pos[0]);
        wrf(c, base, 4, pos[1]);
        wrf(c, base, 0x10, size[0]);
        wrf(c, base, 0x14, size[1]);
        wrf(c, base, 0x20, ONE);
        wrf(c, base, 0x24, ONE);
        write_colour_at(c, base, 0x30, colour);
        call(
            c,
            HUD_DRAW_RECT,
            &[
                hud,
                sub(base, 0),
                sub(base, 0x10),
                sub(base, 0x20),
                sub(base, 0x30),
            ],
        )
    })
}

/// `HUD_DrawSprite(hud, texture, pos, size, scale, colour)`: the vectors are lent to this one
/// call.
fn sprite_call(
    c: &mut Cpu,
    hud: u64,
    texture: u64,
    pos: [FpuF32; 2],
    size: [FpuF32; 2],
    scale: [FpuF32; 2],
    colour: [FpuF32; 4],
) -> Res<u64> {
    with_stack(c, 0x40, |c, buf| {
        let base = sx(buf);
        wrf(c, base, 0, pos[0]);
        wrf(c, base, 4, pos[1]);
        wrf(c, base, 0x10, size[0]);
        wrf(c, base, 0x14, size[1]);
        wrf(c, base, 0x20, scale[0]);
        wrf(c, base, 0x24, scale[1]);
        write_colour_at(c, base, 0x30, colour);
        call(
            c,
            HUD_DRAW_SPRITE,
            &[
                hud,
                texture,
                sub(base, 0),
                sub(base, 0x10),
                sub(base, 0x20),
                sub(base, 0x30),
            ],
        )
    })
}

/// `HUD_DrawStretchedPanel(hud, colour, pos, size)` with `f12` the pulse, `f13`/`f14` the
/// stretch, `f15 = 0.5` and `f16 = 1.0`: the vectors are lent to this one call.
fn stretched_panel_call(
    c: &mut Cpu,
    hud: u64,
    colour: [FpuF32; 4],
    pos: [FpuF32; 2],
    size: [FpuF32; 2],
    pulse: FpuF32,
    stretch: FpuF32,
) -> Res<u64> {
    c.f[12] = pulse.0;
    c.f[13] = stretch.0;
    c.f[14] = stretch.0;
    c.f[15] = HALF.0;
    c.f[16] = ONE.0;
    with_stack(c, 0x40, |c, buf| {
        let base = sx(buf);
        write_colour_at(c, base, 0, colour);
        wrf(c, base, 0x10, pos[0]);
        wrf(c, base, 0x14, pos[1]);
        wrf(c, base, 0x20, size[0]);
        wrf(c, base, 0x24, size[1]);
        call(
            c,
            HUD_DRAW_STRETCHED_PANEL,
            &[hud, base, sub(base, 0x10), sub(base, 0x20)],
        )
    })
}

/// A control-hint sprite quad: the sprite's texture id goes into the draw state (`+0x10`), the
/// UVs come from the sprite (`u0 +0x10`, `v0 +0xc`, `u1 +0x14`, `v1 +0x18`), and the four
/// vertices are lent to the one virtual strip-draw call (the graphics object is also left in
/// `t0`, as the old body did). `flipped` mirrors `u0`/`u1` for the closing end piece.
fn hint_quad(
    c: &mut Cpu,
    sprite: u64,
    pos: [FpuF32; 2],
    size: [FpuF32; 2],
    colour: [u32; 4],
    flipped: bool,
) -> Res<u64> {
    let (texture, u0, v0, u1, v1) = read_texture_element(c, at(sprite, 0), |e| {
        (
            e.source_shape as i64 as u64,
            FpuF32(e.left.to_bits()),
            FpuF32(e.top.to_bits()),
            FpuF32(e.right.to_bits()),
            FpuF32(e.bottom.to_bits()),
        )
    });
    let ui = gp_word(c, GP_UI);
    let state = rd(c, ui, UI_RENDER_STATE);
    c.sh(at(state, 0x10), texture);
    let (ul, ur) = if flipped { (u1, u0) } else { (u0, u1) };
    let x0 = pos[0];
    let y0 = pos[1];
    let x1 = x0 + size[0];
    let y1 = y0 + size[1];
    let vertices = [
        Vertex {
            u: ul,
            v: v0,
            colour,
            pos: [x0, y0],
        },
        Vertex {
            u: ur,
            v: v0,
            colour,
            pos: [x1, y0],
        },
        Vertex {
            u: ul,
            v: v1,
            colour,
            pos: [x0, y1],
        },
        Vertex {
            u: ur,
            v: v1,
            colour,
            pos: [x1, y1],
        },
    ];
    with_stack(c, 0x30 * vertices.len() as u32, |c, buf| {
        let base = sx(buf);
        for (i, vertex) in vertices.iter().enumerate() {
            let at_vertex = sub(base, 0x30 * i as u32);
            wrf(c, at_vertex, 0, vertex.u);
            wrf(c, at_vertex, 4, vertex.v);
            wrf(c, at_vertex, 8, ONE);
            for (lane, word) in vertex.colour.into_iter().enumerate() {
                c.sw(at(at_vertex, 0x10 + 4 * lane as u32), u64::from(word));
            }
            wrf(c, at_vertex, 0x20, vertex.pos[0]);
            wrf(c, at_vertex, 0x24, vertex.pos[1]);
            c.sw(at(at_vertex, 0x28), 0);
            wrf(c, at_vertex, 0x2c, ONE);
        }
        let ui = gp_word(c, GP_UI);
        let table = rd(c, ui, UI_GRAPHICS_VTABLE);
        let delta = c.lh(at(table, STRIP_DRAW_SLOT));
        let target = c.lw(at(table, STRIP_DRAW_SLOT + 4)) as u32;
        let this = sx(at(ui, 0).wrapping_add(delta as u32));
        call(c, target, &[this, vertices.len() as u64, base, 0, ui])
    })
}

/// The arguments of `HUD_DrawControlHint`: `f12`, `f13` and the eight register arguments.
#[derive(Clone, Copy, Debug)]
pub struct ControlHint {
    /// `f12`: the fill fraction.
    pub fill: FpuF32,
    /// `f13`: the alpha.
    pub alpha: FpuF32,
    /// `a0`: the HUD root.
    pub hud: u64,
    /// `a1`: the element table.
    pub elems: u64,
    /// `a2`: the gauge bar (`scale` float at `+0`, `count` int at `+4`).
    pub bar: u64,
    /// `a3`: the player index.
    pub idx: u64,
    /// `t0`: nonzero draws the icon text first.
    pub icon: u64,
    /// `t1`: the `float[2]` input scale.
    pub scale: u64,
}

/// `HUD_DrawControlHint(fill, alpha, hud, elems, bar, idx, icon, scale)` (0x21d9a0): the gauge
/// with the control hint icon, its cap/end/middle/mirrored-end strip quads and, when `fill > 0`,
/// the fill rectangle inside the lazily initialised 3-pixel margins. Returns the last callee's
/// `v0` (`HUD_DrawRect` when the fill is drawn, else the closing strip draw's).
pub fn hud_draw_control_hint(c: &mut Cpu, args: &ControlHint) -> Res<u64> {
    let ControlHint {
        fill,
        alpha,
        hud,
        elems,
        bar,
        idx,
        icon,
        scale,
    } = *args;
    let instance = call(c, BE_LIBRARY_GET_INSTANCE, &[])?;
    let interface = call(c, BE_LIBRARY_GET_INTERFACE, &[instance, 1])?;
    let rider = hud_word_at(
        c,
        hud,
        (idx as u32)
            .wrapping_mul(HUD_CONTROL_HINT_PLAYER_STRIDE)
            .wrapping_add(HUD_CONTROL_HINT_PLAYER_RIDER),
    );
    let alt = call(c, BE_NEW_PLAYER_CONTROLLER_MAPPING, &[interface, rider])?;
    if icon != 0 {
        let icon_elem = sub(elems, HUD_CONTROL_HINT_ICON_ELEM);
        let icon_pos = elem_pos(c, icon_elem);
        let icon_scale = elem_scale(c, icon_elem);
        let icon_colour = elem_color(c, icon_elem);
        let text = if alt == 0 {
            sx((hud as u32).wrapping_add(HUD_CONTROL_HINT_ICON_TEXT))
        } else {
            sx((hud as u32).wrapping_add(HUD_CONTROL_HINT_ICON_TEXT_ALT))
        };
        let align_x = elem_byte(c, elems, 0x7dc);
        let align_y = elem_byte(c, elems, 0x7dd);
        let _ = icon_text_call(c, text, icon_pos, icon_scale, icon_colour, align_x, align_y)?;
    }
    let gauge_elem = sub(elems, HUD_CONTROL_HINT_GAUGE_ELEM);
    let pos = elem_pos(c, gauge_elem);
    let raw_size = elem_size(c, gauge_elem);
    let raw_scale = elem_scale(c, gauge_elem);
    let input_scale = [rdf(c, scale, 0), rdf(c, scale, 4)];
    let sc = [raw_scale[0] * input_scale[0], raw_scale[1] * input_scale[1]];
    let mut t = [raw_size[0] * sc[0], raw_size[1] * sc[1]];
    let h_align = elem_byte(c, elems, 0x7b8);
    let v_align = elem_byte(c, elems, 0x7b9);
    let mut p = align(c, hud, pos, t, h_align, v_align, idx)?;
    let row = elem_byte(c, elems, 0x7ba);
    set_draw_layer(c, row);
    let red = (alpha * ONE_TWENTY_EIGHT).to_i32() as u32;
    let colour = [0x80, 0x80, 0x80, red];
    let cap_off = if alt == 0 { 0x48u32 } else { 0x4cu32 };
    let cap_sprite = hud_word_at(c, hud, HUD_CONTROL_HINT_SPRITES.wrapping_add(cap_off));
    let cap_h = sc[1] * TWENTY;
    let cap_w = sc[0] * TWENTY;
    let cap_x = p[0];
    let cap_y = p[1] + (t[1] - cap_h) * HALF;
    let _ = hint_quad(c, cap_sprite, [cap_x, cap_y], [cap_w, cap_h], colour, false)?;
    let span = cap_w + sc[0] * THREE;
    t[0] = t[0] - span;
    p[0] = p[0] + span;
    let v = p;
    let end_sprite = hud_word_at(c, hud, HUD_CONTROL_HINT_END_SPRITE);
    let (bar_scale, count) = bar_config(c, bar);
    let seg_w = sc[0] * (bar_scale * NINE);
    let _ = hint_quad(c, end_sprite, p, [seg_w, t[1]], colour, false)?;
    p[0] = p[0] + seg_w;
    if (count as i64) > 0 {
        let mid_sprite = hud_word_at(c, hud, HUD_CONTROL_HINT_MID_SPRITE);
        let mid_w = t[0] - (seg_w + seg_w);
        let _ = hint_quad(c, mid_sprite, p, [mid_w, t[1]], colour, false)?;
        p[0] = p[0] + mid_w;
    }
    let end_sprite_flip = hud_word_at(c, hud, HUD_CONTROL_HINT_END_SPRITE);
    let mirrored = hint_quad(c, end_sprite_flip, p, [seg_w, t[1]], colour, true)?;
    let empty = fill.le(FpuF32::ZERO);
    abi::set_fcc(c, empty);
    if empty {
        return Ok(mirrored);
    }
    if gp_word(c, HUD_CONTROL_HINT_MARGIN_INIT) == 0 {
        c.sw(gp_addr(c, HUD_CONTROL_HINT_MARGIN_Y), u64::from(THREE.0));
        c.sw(gp_addr(c, HUD_CONTROL_HINT_MARGIN_INIT), 1);
        c.sw(gp_addr(c, HUD_CONTROL_HINT_MARGIN_X), u64::from(THREE.0));
    }
    let margin_x = gp_float(c, HUD_CONTROL_HINT_MARGIN_X);
    let margin_y = gp_float(c, HUD_CONTROL_HINT_MARGIN_Y);
    let inset_x = margin_x * sc[0];
    let inset_y = margin_y * sc[1];
    let fill_size = [
        (t[0] - (inset_x + inset_x)) * fill,
        t[1] - (inset_y + inset_y),
    ];
    let mut fill_colour = [
        rdf(c, HUD_CONTROL_HINT_FILL_COLOUR as u64, 0),
        rdf(c, HUD_CONTROL_HINT_FILL_COLOUR as u64, 4),
        rdf(c, HUD_CONTROL_HINT_FILL_COLOUR as u64, 8),
        rdf(c, HUD_CONTROL_HINT_FILL_COLOUR as u64, 12),
    ];
    fill_colour[0] = fill_colour[0] * alpha;
    let fill_pos = [v[0] + inset_x, v[1] + inset_y];
    let fill_row = elem_byte(c, elems, 0x7ba);
    set_draw_layer(c, sx((fill_row as u32).wrapping_add(1)));
    draw_rect_call(c, hud, fill_pos, fill_size, fill_colour)
}

/// `lw rider+0`: the rider's index. In the race `rider` is a HUD panel (`rider_info[slot]` of a
/// typed HUD), read typed; any other pointer (a fixture's) is read raw.
fn rider_index(c: &mut Cpu, rider: u64) -> u64 {
    match panel_home(c, rider) {
        Some((hud, slot)) => sx(read_hud(c, hud, |h| h.rider_info[slot].rider as u32)),
        None => rd(c, rider, RIDER_INDEX),
    }
}

/// The typed HUD and slot whose panel (`rider_info[slot]`, at `hud + 0x48 + 0x8c * slot`) is at
/// `panel`, if one lives there.
fn panel_home(c: &mut Cpu, panel: u64) -> Option<(u32, usize)> {
    (0..2u32).find_map(|slot| {
        let hud = (panel as u32).wrapping_sub(0x48 + 0x8c * slot);
        c.live_object::<Hud1P>(hud).map(|_| (hud, slot as usize))
    })
}

/// `lwc1 panel+field` of a HUD panel's float: typed when a HUD owns the panel, else raw.
fn panel_float(c: &mut Cpu, panel: u64, field: u32) -> FpuF32 {
    let Some((hud, slot)) = panel_home(c, panel) else {
        return rdf(c, panel, field);
    };
    let bits = read_hud(c, hud, |h| {
        let p = &h.rider_info[slot];
        match field {
            RIDER_TIMER => p.rank_anim_frame,
            RIDER_PULSE => p.rank_glow_frame,
            0x54..=0x60 => p.uber_glow_colour[((field - 0x54) / 4) as usize],
            RIDER_GLOW_FRAME => p.uber_glow_frame,
            _ => panic!("tHUDRiderInfo has no float at {field:#x}"),
        }
        .to_bits()
    });
    FpuF32(bits)
}

/// The typed HUD and member index (0, 1: `mBoostBarConfig`; 2, 3: the wipeout meters) whose
/// `tBarConfig` is at `bar`, if one lives there.
fn bar_home(c: &mut Cpu, bar: u64) -> Option<(u32, usize)> {
    [0x53c, 0x544, 0x54c, 0x554]
        .into_iter()
        .enumerate()
        .find_map(|(k, off)| {
            let hud = (bar as u32).wrapping_sub(off);
            c.live_object::<Hud1P>(hud).map(|_| (hud, k))
        })
}

/// The `tBarConfig` at `bar` (`partScale`, `numMidSegments`): typed when a HUD owns it, else raw.
fn bar_config(c: &mut Cpu, bar: u64) -> (FpuF32, u64) {
    match bar_home(c, bar) {
        Some((hud, k)) => read_hud(c, hud, |h| {
            let b = match k {
                0 | 1 => h.boost_bar_config[k],
                2 => h.wipeout_meter_config_1p,
                _ => h.wipeout_meter_config_2p,
            };
            (
                FpuF32(b.part_scale.to_bits()),
                sx(b.num_mid_segments as u32),
            )
        }),
        None => (rdf(c, bar, 0), rd(c, bar, 4)),
    }
}

/// The rider's `RaceRanking` (the indicator's style), as the sign-extended word `lw` gave.
fn rider_style(c: &mut Cpu, rider: u32) -> u64 {
    read_rider(c, rider, |x| x.race_ranking) as i64 as u64
}

/// The arguments of `HUD_DrawRiderIndicator`: `a0` the HUD, `a1` the object, `a2` the rider and
/// `a3` the alignment (both spilled with `sw` and reloaded with `lw`: sign-extended low words).
#[derive(Clone, Copy, Debug)]
pub struct RiderIndicator {
    pub hud: u64,
    pub obj: u64,
    pub rider: u64,
    pub align: u64,
}

/// `HUD_DrawRiderIndicator(hud, obj, rider, align)` (0x21e1b0): the indicator over another
/// rider: its style element's colour (bounced or red-faded while the rider's timer runs), the
/// marker and badge sprites, the arrow and side piece, and while the pulse is non-negative both
/// pieces again as stretched panels one row lower. Returns the last callee's `v0`.
pub fn hud_draw_rider_indicator(c: &mut Cpu, args: &RiderIndicator) -> Res<u64> {
    let RiderIndicator {
        hud,
        obj,
        rider,
        align: align_arg,
    } = *args;
    let rider = sx(rider as u32);
    let align_word = sx(align_arg as u32);
    let world = gp_word(c, GP_RIDER_WORLD);
    let race = rd(c, world, 0x84);
    let ai = c.read_object::<GameModule, _>(race as u32, |g| g.ai);
    let index = rider_index(c, rider);
    // `ai + 0x28 + index * 4`: the rider table; an index past it is a state the game never reaches.
    let Some(rider_slot) =
        c.read_object::<Ai, _>(ai, |a| a.riders.get(index as u32 as usize).copied())
    else {
        (c.hooks.fatal)(
            c,
            0x0021_e1b0,
            "HUD_DrawRiderIndicator: rider index past the AI rider table",
        );
        return Err(Unwound);
    };
    let style = rider_style(c, rider_slot);
    let style_elem = element(HUD_RIDER_INDICATOR_ELEMS as u64, style);
    let mut colour = hud_elements::elem_colour_value(c, style_elem as u32);
    let timer = panel_float(c, rider, RIDER_TIMER);
    let running = FpuF32::ZERO.le(timer);
    abi::set_fcc(c, running);
    let mut bounce = ONE;
    if running {
        let style_now = rider_style(c, rider_slot);
        if style_now == 0 {
            let k_angle = gp_float(c, GP_RIDER_BOUNCE_ANGLE);
            let k_index = gp_float(c, GP_RIDER_BOUNCE_INDEX);
            let amp = gp_float(c, GP_RIDER_BOUNCE_AMP);
            let angle = timer * k_angle;
            let tt = timer * timer;
            let angle = angle * k_index;
            let fall = ONE - tt;
            let i = angle.to_i32() as u32;
            let offset = (i & 0x1ff) << 2;
            let addr = sx(HUD_RIDER_INDICATOR_SINE.wrapping_add(offset));
            let s = rdf(c, addr as u64, 0);
            let s = s * amp;
            let s = s * fall;
            bounce = s + ONE;
        } else {
            let m = timer * HALF;
            let m = m + HALF;
            colour[0] = colour[0] * m;
        }
    }
    let obj_elem = sub(obj, RIDER_OBJ_ELEM);
    let sc = hud_elements::elem_scale_value(c, obj_elem as u32);
    let pos = hud_elements::elem_position_value(c, obj_elem as u32);
    let elem6 = sx(HUD_RIDER_INDICATOR_ELEMS.wrapping_add(0xd8));
    let raw1 = hud_elements::elem_size_value(c, elem6 as u32, 0);
    let mut size1 = [raw1[0] * sc[0], raw1[1] * sc[1]];
    let style_now = rider_style(c, rider_slot);
    let style_elem_now = element(HUD_RIDER_INDICATOR_ELEMS as u64, style_now);
    let texture_style = hud_word_at(c, hud, 0x444u32.wrapping_add((style_now as u32) << 2));
    let raw2 = hud_elements::elem_size_value(c, style_elem_now as u32, texture_style as u32);
    let mut size2 = [raw2[0] * sc[0], raw2[1] * sc[1]];
    let mut dim = [size2[0] + size1[0], size2[1]];
    let h_align = elem_byte(c, obj, RIDER_OBJ_ALIGN_H);
    let v_align = elem_byte(c, obj, RIDER_OBJ_ALIGN_V);
    let mut p = align(c, hud, pos, dim, h_align, v_align, align_word)?;
    p = [p[0] + size2[0], p[1] + size1[1]];
    let row = elem_byte(c, obj, RIDER_OBJ_LAYER);
    set_draw_layer(c, row);
    let elem7 = sx(HUD_RIDER_INDICATOR_ELEMS.wrapping_add(0xfc));
    let marker_colour = hud_elements::elem_colour_value(c, elem7 as u32);
    let raw_marker = hud_elements::elem_size_value(c, elem7 as u32, 0);
    let w3 = raw_marker[0] * sc[0];
    let h3 = raw_marker[1] * sc[1];
    let marker_size = [w3, h3];
    let texture_marker = hud_word_at(c, hud, 0x46c);
    let _ = sprite_call(
        c,
        hud,
        texture_marker,
        p,
        marker_size,
        [ONE, ONE],
        marker_colour,
    )?;
    p[0] = p[0] + w3;
    let elem8 = sx(HUD_RIDER_INDICATOR_ELEMS.wrapping_add(0x120));
    let badge_colour = hud_elements::elem_colour_value(c, elem8 as u32);
    let badge_size = hud_elements::elem_size_value(c, elem8 as u32, 0);
    let instance = call(c, BE_LIBRARY_GET_INSTANCE, &[])?;
    let _ = call(c, BE_LIBRARY_GET_INTERFACE, &[instance, 0])?;
    let badge = rd(c, HUD_RIDER_INDICATOR_BADGE as u64, 0);
    let texture_badge = hud_word_at(
        c,
        hud,
        0x444u32.wrapping_add(((badge as u32).wrapping_sub(1)) << 2),
    );
    let _ = sprite_call(c, hud, texture_badge, p, badge_size, sc, badge_colour)?;
    let unit_bounce = bounce.eq_s(ONE);
    abi::set_fcc(c, unit_bounce);
    if !unit_bounce {
        size2 = [size2[0] * bounce, size2[1] * bounce];
        size1 = [size1[0] * bounce, size1[1] * bounce];
        dim = [dim[0] * bounce, dim[1] * bounce];
    }
    let h_align = elem_byte(c, obj, RIDER_OBJ_ALIGN_H);
    let v_align = elem_byte(c, obj, RIDER_OBJ_ALIGN_V);
    p = align(c, hud, pos, dim, h_align, v_align, align_word)?;
    let row = elem_byte(c, obj, RIDER_OBJ_LAYER);
    set_draw_layer(c, row);
    let style_arrow = rider_style(c, rider_slot);
    let texture_arrow = hud_word_at(c, hud, 0x444u32.wrapping_add((style_arrow as u32) << 2));
    let _ = sprite_call(c, hud, texture_arrow, p, size2, [ONE, ONE], colour)?;
    let style_side = rider_style(c, rider_slot);
    let clamped = if (style_side as i64) < 4 {
        style_side
    } else {
        3
    };
    let shifted = sx((clamped as u32) << 24);
    let off = sx(((shifted as u32) as i32 >> 22) as u32);
    let texture_side = hud_word_at(c, hud, (off as u32).wrapping_add(0x45c));
    let side_pos = [p[0] + size2[0], p[1]];
    let side_v0 = sprite_call(c, hud, texture_side, side_pos, size1, [ONE, ONE], colour)?;
    let pulse = panel_float(c, rider, RIDER_PULSE);
    let pulsing = FpuF32::ZERO.le(pulse);
    abi::set_fcc(c, pulsing);
    if !pulsing {
        return Ok(side_v0);
    }
    let layer = elem_byte(c, obj, RIDER_OBJ_LAYER);
    set_draw_layer(c, sx((layer as u32).wrapping_sub(1)));
    let stretch = gp_float(c, GP_RIDER_PANEL_STRETCH);
    let _ = stretched_panel_call(c, hud, colour, p, size2, pulse, stretch)?;
    stretched_panel_call(c, hud, colour, side_pos, size1, pulse, stretch)
}

// ---------------------------------------------------------------------------------------------
// Register-level adapters (what the override table installs).

/// A stack argument: the word at `sp + 8 * slot`, sign-extended (`lw`).
fn stack_arg(c: &mut Cpu, slot: u32) -> u64 {
    let sp = c.g[SP][0] as u32;
    c.lw(sp.wrapping_add(8 * slot))
}

/// Hand the answer back as `v0` and return to the caller (the guest `ra` the job-style calls
/// clobbered is restored first); an unwound callee leaves its own `pc`.
fn finish(c: &mut Cpu, ra: u64, result: Res<u64>) {
    if let Ok(value) = result {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn text_lerp_args(c: &mut Cpu) -> TextLerp {
    TextLerp {
        t: abi::farg(c, 0),
        hud: abi::arg64(c, 0),
        font: abi::arg64(c, 1),
        elems: abi::arg64(c, 2),
        index_a: abi::arg64(c, 3),
        index_b: abi::arg64(c, 4),
        text: abi::arg64(c, 5),
        x: abi::arg64(c, 6),
        scale: abi::arg64(c, 7),
        offset: stack_arg(c, 0),
        colour: stack_arg(c, 1),
        out: stack_arg(c, 2),
        h_override: stack_arg(c, 3),
        v_override: stack_arg(c, 4),
    }
}

pub fn hud_draw_text_lerp_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = text_lerp_args(c);
    let result = hud_draw_text_lerp(c, &args);
    finish(c, ra, result);
}

pub fn hud_draw_text_lerp_w_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = text_lerp_args(c);
    let result = hud_draw_text_lerp_w(c, &args);
    finish(c, ra, result);
}

pub fn hud_draw_text_elem_w_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = TextElemW {
        hud: abi::arg64(c, 0),
        font: abi::arg64(c, 1),
        elems: abi::arg64(c, 2),
        index: abi::arg64(c, 3),
        text: abi::arg64(c, 4),
        x: abi::arg64(c, 5),
        scale: abi::arg64(c, 6),
        offset: abi::arg64(c, 7),
        colour: stack_arg(c, 0),
        out: stack_arg(c, 1),
        h_override: stack_arg(c, 2),
        v_override: stack_arg(c, 3),
    };
    let result = hud_draw_text_elem_w(c, &args);
    finish(c, ra, result);
}

fn wrapped_args(c: &mut Cpu) -> Wrapped {
    Wrapped {
        hud: abi::arg64(c, 0),
        font: abi::arg64(c, 1),
        elems: abi::arg64(c, 2),
        index: abi::arg64(c, 3),
        text: abi::arg64(c, 4),
        flags: abi::arg64(c, 5),
        rect: abi::arg64(c, 6),
    }
}

pub fn hud_draw_wrapped_text_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = wrapped_args(c);
    let result = hud_draw_wrapped_text(c, &args);
    finish(c, ra, result);
}

pub fn hud_draw_wrapped_text_w_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = wrapped_args(c);
    let result = hud_draw_wrapped_text_w(c, &args);
    finish(c, ra, result);
}

pub fn hud_draw_position_panel_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = PositionPanel {
        hud: abi::arg64(c, 0),
        elems: abi::arg64(c, 1),
        rider: abi::arg64(c, 2),
        mode: abi::arg64(c, 3),
        index: abi::arg64(c, 4),
        scale: abi::arg64(c, 5),
        background_scale: abi::arg64(c, 6),
        kind: abi::arg64(c, 7),
        layer: stack_arg(c, 0),
    };
    let result = hud_draw_position_panel(c, &args);
    finish(c, ra, result);
}

pub fn hud_draw_control_hint_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = ControlHint {
        fill: abi::farg(c, 0),
        alpha: abi::farg(c, 1),
        hud: abi::arg64(c, 0),
        elems: abi::arg64(c, 1),
        bar: abi::arg64(c, 2),
        idx: abi::arg64(c, 3),
        icon: abi::arg64(c, 4),
        scale: abi::arg64(c, 5),
    };
    let result = hud_draw_control_hint(c, &args);
    finish(c, ra, result);
}

pub fn hud_draw_rider_indicator_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = RiderIndicator {
        hud: abi::arg64(c, 0),
        obj: abi::arg64(c, 1),
        rider: abi::arg64(c, 2),
        align: abi::arg64(c, 3),
    };
    let result = hud_draw_rider_indicator(c, &args);
    finish(c, ra, result);
}

/// This unit's replacements. The HUD getters, the measure and the alignment are owned results
/// (`hud_elements`, `text_draw::measure_text_value`, `text_layout::font_measure_text_w`), so none
/// of these bodies reads a callee-written stack vector back.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001f_1e28, hud_draw_text_lerp_a, "HUD_DrawTextLerp"),
    (0x001f_22e8, hud_draw_text_elem_w_a, "HUD_DrawTextElemW"),
    (0x001f_25e0, hud_draw_text_lerp_w_a, "HUD_DrawTextLerpW"),
    (0x001f_2aa0, hud_draw_wrapped_text_a, "HUD_DrawWrappedText"),
    (
        0x001f_2db0,
        hud_draw_wrapped_text_w_a,
        "HUD_DrawWrappedTextW",
    ),
    (0x0021_d9a0, hud_draw_control_hint_a, "HUD_DrawControlHint"),
    (
        0x0021_ed48,
        hud_draw_position_panel_a,
        "HUD_DrawPositionPanel",
    ),
    (
        0x0021_e1b0,
        hud_draw_rider_indicator_a,
        "HUD_DrawRiderIndicator",
    ),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee) and the graphics object's strip-draw
// method answered by the `miss` hook. Fixture ranges: 0x01840000..0x0184f000 (control words, the
// HUD state object, two fonts, the element table, the rider, the vectors the pointer arguments
// reach, the strings, the UI object with its render state and graphics vtable, and the journal of
// what the fakes saw); gate word 0x0184f000, magic 0x4e313902.
// The fakes write deterministic floats through the out pointers of the getters, the measure and
// the alignment, and journal (per call index, in RAM) what the alignment, the sprite, the font
// draws, the panel-segment and the strip draw read through their pointers and registers at call
// time: vectors, scales, colours, the font's effective scale and colours, the text, the render
// state's layer word, `f14..f17`, the vertex array (all but the never-written word at `+0xc`).
// A fake sometimes changes the state behind the caller's back (the font pointer, the base scale,
// the layer word, the glow rectangle, the scale vector, the glow frame), so only reads at the old
// body's own points pass. After every run `v0` and `vf3..vf5` are stored for the RAM compare.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
    use std::ptr::addr_of_mut;

    mod font_at {
        /// `cFont` base scale (`+0x30`).
        pub const BASE_SCALE: u32 = 0x30;
    }

    const GATE: u32 = 0x0184_f000;
    const MAGIC: u32 = 0x4e31_3902;
    const AREA: u32 = 0x0184_0000;
    const SEED: u32 = AREA + 0x10;
    const CALL_COUNT: u32 = AREA + 0x14;
    const UNWIND_AT: u32 = AREA + 0x18;
    const RESULT: u32 = AREA + 0x20;
    const VU: u32 = AREA + 0x30; // vf3..vf5 after the run (0x30 bytes)
    const FIND_COUNT: u32 = AREA + 0x60; // line-break calls so far
    const FIND_LIMIT: u32 = AREA + 0x64; // the call after which the text is done
    /// `MAGIC` when the HUD getters, the measure and the alignment run real code (the typed side
    /// calls their owned cores): the old side folds the five getters and the two measures and runs
    /// `HUD_AlignElemPos` for real, so only the alignment helpers `0x21e750` / `0x21e7a8` are
    /// faked, on both sides. Every boundary test of this unit runs this way (`setup`).
    const NATIVE: u32 = AREA + 0x68;
    const HUD: u32 = AREA + 0x1000; // the HUD state object (0x1000 bytes)
    const FONT: u32 = AREA + 0x2000; // two fonts of 0x100 bytes
    const FONT_2: u32 = AREA + 0x2100;
    const WRAP_FONT: u32 = AREA + 0x2200; // the HUD's wrap font (`hud + 0x428`)
    const ELEMS: u32 = AREA + 0x2400; // the element table (0x1000 bytes)
    const RIDER: u32 = AREA + 0x3800; // the rider (0x400 bytes)
    const TEXT: u32 = AREA + 0x3c00; // strings
    const SCALE_V: u32 = AREA + 0x3e00; // 0x20 bytes each: the vectors the pointer arguments reach
    const OFFSET_V: u32 = AREA + 0x3e20;
    const COLOUR_V: u32 = AREA + 0x3e40;
    const OUT_V: u32 = AREA + 0x3e60;
    const BG_SCALE_V: u32 = AREA + 0x3e80;
    const PANEL_POS_V: u32 = AREA + 0x3ea0;
    const LETTERS: u32 = AREA + 0x3ec0;
    const GLYPHS: u32 = AREA + 0x4000; // the fonts' shared glyph table (95 glyphs of 12 bytes)
    const UI: u32 = AREA + 0x5000; // the UI object: render state at +0xe84, graphics vtable at +0x10d8
    const RSTATE: u32 = AREA + 0x6200;
    const GFX_VTABLE: u32 = AREA + 0x6300; // slot 0x238 (0x240 bytes)
    const JOURNAL: u32 = AREA + 0x8000; // 0x200 bytes per fake call
    const MAX_CALLS: u32 = 40;
    /// The lines a line-break fake writes (the last has 49 units: the longest the callee allows).
    const LINE_TEXTS: [&str; 6] = [
        "",
        "A",
        "Hello",
        "Two words",
        "A somewhat longer line of text",
        "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVW",
    ];
    /// The strip-draw method (a fake target, answered by the `miss` hook).
    const VIRTUAL_STRIP: u32 = fakes::FAKE + 0x20;

    const FLOATS: [u32; 16] = [
        0x0000_0000, // 0.0
        0x3f80_0000, // 1.0
        0x3f00_0000, // 0.5
        0x4120_0000, // 10.0
        0x4188_0000, // 17.0
        0x4208_0000, // 34.0
        0x42c8_0000, // 100.0
        0x43a0_0000, // 320.0
        0x4370_0000, // 240.0
        0x41c0_0000, // 24.0
        0xc100_0000, // -8.0
        0x40c0_0000, // 6.0
        0x4020_0000, // 2.5
        0x3e80_0000, // 0.25
        0xbf80_0000, // -1.0
        0x4040_0000, // 3.0
    ];

    /// An independent pseudo-random digit `< n` for choice `k` of fixture `seed`.
    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn sel<T: Copy>(seed: u32, k: u32, list: &[T]) -> T {
        list[digit(seed, k, list.len())]
    }

    /// A pointer register: mostly canonical, sometimes with noncanonical upper words.
    fn wide(address: u32, seed: u32, k: u32) -> u64 {
        match digit(seed, k, 4) {
            0 | 1 => sx(address),
            2 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn nice(h: u64, k: u32) -> u32 {
        FLOATS[((h >> (4 * k)) as usize) % FLOATS.len()]
    }

    fn jw(c: &mut Cpu, n: u32, i: u32, value: u32) {
        c.bus.write32(JOURNAL + 0x200 * n + 4 * i, value);
    }

    /// A pointer into the stack window (the old frame / the typed scratch): journalled as a
    /// marker, never as the raw address.
    fn marker(pointer: u64) -> u32 {
        if (difftest::SP - 0x4000..difftest::SP).contains(&(pointer as u32)) {
            0x5a5a_0000
        } else {
            pointer as u32
        }
    }

    /// The NUL-terminated text at `pointer`, packed into up to eight words (at most 31 bytes).
    fn text_words(c: &mut Cpu, pointer: u64) -> [u32; 8] {
        let mut words = [0u32; 8];
        for i in 0..31u32 {
            let byte = c.bus.read8((pointer as u32).wrapping_add(i)) as u32;
            if byte == 0 {
                break;
            }
            words[(i / 4) as usize] |= byte << (8 * (i % 4));
        }
        words
    }

    /// The halfword string at `pointer` up to its terminator, packed into up to eight words (at
    /// most 15 units).
    fn text_words_wide(c: &mut Cpu, pointer: u64) -> [u32; 8] {
        let mut words = [0u32; 8];
        for i in 0..15u32 {
            let unit = c.bus.read16((pointer as u32).wrapping_add(2 * i)) as u32;
            if unit == 0 {
                break;
            }
            words[(i / 2) as usize] |= unit << (16 * (i % 2));
        }
        words
    }

    fn put_text(c: &mut Cpu, destination: u32, text: &str) {
        for (i, byte) in text.bytes().enumerate() {
            c.bus.write8(destination + i as u32, byte);
        }
        c.bus.write8(destination + text.len() as u32, 0);
    }

    /// Journal `words` words at the pointer `base` (a stack-window pointer reads its scratch).
    fn jwords(c: &mut Cpu, n: u32, first: u32, base: u64, words: u32) {
        for k in 0..words {
            let word = c.bus.read32((base as u32).wrapping_add(4 * k));
            jw(c, n, first + k, word);
        }
    }

    /// What the fake of `target` writes through its pointers and journals of what it read.
    fn record(c: &mut Cpu, target: u32, n: u32, h: u64, regs: [u64; 8]) {
        let [a0, a1, a2, a3, t0, t1, t2, t3] = regs;
        match target {
            HUD_GET_ELEM_POS | HUD_GET_ELEM_SIZE | HUD_GET_ELEM_SCALE => {
                for k in 0..2 {
                    c.bus.write32((a1 as u32) + 4 * k, nice(h, k));
                }
            }
            HUD_GET_ELEM_COLOR | HUD_GET_ELEM_COLOR_ROTATED => {
                for k in 0..4 {
                    c.bus.write32((a1 as u32) + 4 * k, nice(h, k));
                }
            }
            HUD_ALIGN_ELEM_POS => {
                jwords(c, n, 0, a2, 2);
                jwords(c, n, 2, a3, 2);
                jwords(c, n, 4, t0, 2);
                jw(c, n, 6, marker(t0));
                jw(c, n, 7, t1 as u32);
                jw(c, n, 8, (t1 >> 32) as u32);
                jw(c, n, 9, t2 as u32);
                jw(c, n, 10, (t2 >> 32) as u32);
                jw(c, n, 11, t3 as u32);
                jw(c, n, 12, (t3 >> 32) as u32);
                jw(c, n, 13, marker(a1));
                for k in 0..2 {
                    c.bus.write32((a1 as u32) + 4 * k, nice(h, k + 2));
                }
            }
            FONT_MEASURE_TEXT | FONT_MEASURE_TEXT_W => {
                let font = a0 as u32;
                let (scale_x, scale_y) = (c.bus.read32(font + 0x38), c.bus.read32(font + 0x3c));
                jw(c, n, 0, scale_x);
                jw(c, n, 1, scale_y);
                jw(c, n, 2, a3 as u32);
                let words = if target == FONT_MEASURE_TEXT_W {
                    text_words_wide(c, a1)
                } else {
                    text_words(c, a1)
                };
                for (i, word) in words.into_iter().enumerate() {
                    jw(c, n, 3 + i as u32, word);
                }
                jw(c, n, 11, marker(a1));
                jw(c, n, 12, marker(a2));
                if a2 != 0 {
                    for k in 0..4 {
                        c.bus.write32((a2 as u32) + 4 * k, nice(h, k + 1));
                    }
                }
            }
            FONT_DRAW_TEXT | FONT_DRAW_TEXT_W => {
                let font = a0 as u32;
                for k in 0..10u32 {
                    let word = c.bus.read32(font + 0x38 + 4 * k);
                    jw(c, n, k, word);
                }
                let layer = c.bus.read32(RSTATE + RENDER_LAYER_WORD);
                jw(c, n, 10, layer);
                let words = if target == FONT_DRAW_TEXT_W {
                    text_words_wide(c, a1)
                } else {
                    text_words(c, a1)
                };
                for (i, word) in words.into_iter().enumerate() {
                    jw(c, n, 11 + i as u32, word);
                }
                jw(c, n, 19, marker(a1));
            }
            FONT_FIND_LINE_BREAK | FONT_FIND_LINE_BREAK_W => {
                // The line the callee wrote (narrow bytes or halfwords, then the terminator).
                let count = c.bus.read32(FIND_COUNT) + 1;
                c.bus.write32(FIND_COUNT, count);
                let text = LINE_TEXTS[((h >> 8) as usize) % LINE_TEXTS.len()];
                let wide = target == FONT_FIND_LINE_BREAK_W;
                for (i, byte) in text.bytes().enumerate() {
                    if wide {
                        c.bus.write16((a2 as u32) + 2 * i as u32, byte as u16);
                    } else {
                        c.bus.write8((a2 as u32) + i as u32, byte);
                    }
                }
                if wide {
                    c.bus.write16((a2 as u32) + 2 * text.len() as u32, 0);
                } else {
                    c.bus.write8((a2 as u32) + text.len() as u32, 0);
                }
                let scale_x = c.bus.read32((a0 as u32) + 0x38);
                jw(c, n, 0, scale_x);
                jw(c, n, 1, a1 as u32);
                jw(c, n, 2, (a1 >> 32) as u32);
                jw(c, n, 3, a3 as u32);
                jw(c, n, 4, marker(a2));
                jw(c, n, 5, a0 as u32);
            }
            HUD_DRAW_SPRITE => {
                jwords(c, n, 0, a2, 2);
                jwords(c, n, 2, a3, 2);
                jwords(c, n, 4, t0, 2);
                jwords(c, n, 7, t1, 4);
                let layer = c.bus.read32(RSTATE + RENDER_LAYER_WORD);
                jw(c, n, 6, marker(t0));
                jw(c, n, 11, layer);
                jw(c, n, 12, marker(t1));
                jw(c, n, 13, a1 as u32);
                jw(c, n, 14, (a1 >> 32) as u32);
            }
            HUD_DRAW_PANEL_SEGMENT => {
                jwords(c, n, 0, a1, 4);
                jwords(c, n, 4, a2, 2);
                for k in 0..4u32 {
                    let word = c.f[14 + k as usize];
                    jw(c, n, 6 + k, word);
                }
                jw(c, n, 10, marker(a1));
                jw(c, n, 11, marker(a2));
                jw(c, n, 12, a0 as u32);
                jw(c, n, 13, (a0 >> 32) as u32);
            }
            VIRTUAL_STRIP => {
                jw(c, n, 0, a1 as u32);
                jw(c, n, 1, marker(a2));
                let count = (a1 as u32).min(8);
                for i in 0..count {
                    for (j, w) in [0u32, 1, 2, 4, 5, 6, 7, 8, 9, 10, 11]
                        .into_iter()
                        .enumerate()
                    {
                        let word = c.bus.read32((a2 as u32) + 0x30 * i + 4 * w);
                        jw(c, n, 2 + 11 * i + j as u32, word);
                    }
                }
                let texture = c.bus.read32(RSTATE + 0x10);
                let layer = c.bus.read32(RSTATE + RENDER_LAYER_WORD);
                jw(c, n, 100, texture);
                jw(c, n, 101, layer);
            }
            BE_LIBRARY_GET_INTERFACE | BE_NEW_PLAYER_CONTROLLER_MAPPING => {
                jw(c, n, 0, a0 as u32);
                jw(c, n, 1, (a0 >> 32) as u32);
                jw(c, n, 2, a1 as u32);
                jw(c, n, 3, (a1 >> 32) as u32);
            }
            HUD_DRAW_ICON_TEXT => {
                jw(c, n, 0, a0 as u32);
                jw(c, n, 1, (a0 >> 32) as u32);
                jwords(c, n, 2, a1, 2);
                jw(c, n, 4, marker(a1));
                jwords(c, n, 5, a2, 2);
                jw(c, n, 7, marker(a2));
                jwords(c, n, 8, a3, 4);
                jw(c, n, 12, marker(a3));
                jw(c, n, 13, t0 as u32);
                jw(c, n, 14, (t0 >> 32) as u32);
                jw(c, n, 15, t1 as u32);
                jw(c, n, 16, (t1 >> 32) as u32);
                let layer = c.bus.read32(RSTATE + RENDER_LAYER_WORD);
                let texture = c.bus.read32(RSTATE + 0x10);
                jw(c, n, 17, layer);
                jw(c, n, 18, texture);
            }
            HUD_DRAW_RECT => {
                jw(c, n, 0, a0 as u32);
                jw(c, n, 1, (a0 >> 32) as u32);
                jwords(c, n, 2, a1, 2);
                jw(c, n, 4, marker(a1));
                jwords(c, n, 5, a2, 2);
                jw(c, n, 7, marker(a2));
                jwords(c, n, 8, a3, 2);
                jw(c, n, 10, marker(a3));
                jwords(c, n, 11, t0, 4);
                jw(c, n, 15, marker(t0));
                let layer = c.bus.read32(RSTATE + RENDER_LAYER_WORD);
                let texture = c.bus.read32(RSTATE + 0x10);
                jw(c, n, 16, layer);
                jw(c, n, 17, texture);
            }
            HUD_DRAW_STRETCHED_PANEL => {
                jw(c, n, 0, a0 as u32);
                jw(c, n, 1, (a0 >> 32) as u32);
                jwords(c, n, 2, a1, 4);
                jw(c, n, 6, marker(a1));
                jwords(c, n, 7, a2, 2);
                jw(c, n, 9, marker(a2));
                jwords(c, n, 10, a3, 2);
                jw(c, n, 12, marker(a3));
                for k in 0..5u32 {
                    jw(c, n, 13 + k, c.f[12 + k as usize]);
                }
                let layer = c.bus.read32(RSTATE + RENDER_LAYER_WORD);
                let texture = c.bus.read32(RSTATE + 0x10);
                jw(c, n, 18, layer);
                jw(c, n, 19, texture);
            }
            _ => {}
        }
    }

    fn answer(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 8]) -> u64 {
        match target {
            VIRTUAL_STRIP => (h >> 20) % 8,
            // The control map: sometimes 0 (the main icon text slot), sometimes another map.
            BE_NEW_PLAYER_CONTROLLER_MAPPING => {
                let seed = c.bus.read32(SEED);
                if seed & 1 == 0 {
                    0
                } else {
                    u64::from(1 + ((seed >> 1) & 3))
                }
            }
            // The rest of the text: a nonzero register for the first calls, then `0`.
            FONT_FIND_LINE_BREAK | FONT_FIND_LINE_BREAK_W => {
                let count = c.bus.read32(FIND_COUNT);
                if count <= c.bus.read32(FIND_LIMIT) {
                    match count % 2 {
                        0 => sx(TEXT + 0x20 + count),
                        _ => 0x1_0000_0000 | (TEXT + 0x20 + count) as u64,
                    }
                } else {
                    0
                }
            }
            _ => sx(0x0080_0000 + (h as u32 & 0x3fff0)),
        }
    }

    /// What a callee may change behind the caller's back (live reloads must see it).
    fn mutate(c: &mut Cpu, h: u64) {
        match (h >> 56) % 10 {
            0 => c
                .bus
                .write32(HUD + hud::FONT, [FONT, FONT_2][(h >> 8) as usize & 1]),
            1 => c.bus.write32(RSTATE + RENDER_LAYER_WORD, (h >> 4) as u32),
            2 => c.bus.write32(HUD + hud::UBER_TEXTURE, (h >> 16) as u32),
            3 => c.bus.write32(HUD + hud::GLOW_U0, nice(h, 3)),
            4 => c.bus.write8(ELEMS + hud::TABLE_LAYER, (h >> 12) as u8),
            5 => c.bus.write32(SCALE_V, nice(h, 5)),
            6 => c.bus.write32(RIDER + RIDER_GLOW_FRAME, nice(h, 6)),
            7 => c.bus.write32(FONT + font_at::BASE_SCALE, nice(h, 7)),
            8 => c.bus.write32(HUD + hud::GLOW_V1, nice(h, 8)),
            _ => {}
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let regs = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0],
            c.g[T3][0],
        ];
        fakes::fake_call(c, target);
        let seed = c.bus.read32(SEED) as u64;
        let h = fakes::mix(seed << 40 ^ (n as u64) << 20 ^ target as u64);
        record(c, target, n, h, regs);
        let value = answer(c, target, h, regs);
        if n % 3 == 1 {
            mutate(c, h);
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        // The measure answers the width in `f0` (a result that depends on the call).
        if target == FONT_MEASURE_TEXT || target == FONT_MEASURE_TEXT_W {
            c.f[0] = nice(h, 7);
        }
        // The alignment helpers answer a coordinate in `f0`.
        if target == 0x0021_e750 || target == 0x0021_e7a8 {
            c.f[0] = nice(h, 5);
        }
        c.g[V0][0] = value;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr $(,)?)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $old);
                    }
                    if c.bus.read32(NATIVE) == MAGIC {
                        match $address {
                            0x001e_91a8 | 0x001e_91d0 | 0x001e_91f8 | 0x001e_9220
                            | 0x001e_9290 | 0x0039_1fb0 | 0x0039_21f0 => {
                                return fakes::fold(c, $old);
                            }
                            0x001f_10f8 => return $old(c),
                            _ => {}
                        }
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));)*
            }
        };
    }

    gated_fakes!(
        (
            fake_001e91a8,
            ssx3_ee::s04::OVERRIDE_001E91A8,
            ssx3_ee::s04::f_001e91a8__generated,
            0x001e_91a8,
        ),
        (
            fake_001e91d0,
            ssx3_ee::s04::OVERRIDE_001E91D0,
            ssx3_ee::s04::f_001e91d0__generated,
            0x001e_91d0,
        ),
        (
            fake_001e91f8,
            ssx3_ee::s04::OVERRIDE_001E91F8,
            ssx3_ee::s04::f_001e91f8__generated,
            0x001e_91f8,
        ),
        (
            fake_001e9220,
            ssx3_ee::s04::OVERRIDE_001E9220,
            ssx3_ee::s04::f_001e9220__generated,
            0x001e_9220,
        ),
        (
            fake_001e9290,
            ssx3_ee::s04::OVERRIDE_001E9290,
            ssx3_ee::s04::f_001e9290__generated,
            0x001e_9290,
        ),
        (
            fake_001f10f8,
            ssx3_ee::s04::OVERRIDE_001F10F8,
            ssx3_ee::s04::f_001f10f8__generated,
            0x001f_10f8,
        ),
        (
            fake_001f1190,
            ssx3_ee::s04::OVERRIDE_001F1190,
            ssx3_ee::s04::f_001f1190__generated,
            0x001f_1190,
        ),
        (
            fake_0021ea00,
            ssx3_ee::s05::OVERRIDE_0021EA00,
            ssx3_ee::s05::f_0021ea00__generated,
            0x0021_ea00,
        ),
        (
            fake_00392430,
            ssx3_ee::s12::OVERRIDE_00392430,
            ssx3_ee::s12::f_00392430__generated,
            0x0039_2430,
        ),
        (
            fake_00392680,
            ssx3_ee::s12::OVERRIDE_00392680,
            ssx3_ee::s12::f_00392680__generated,
            0x0039_2680,
        ),
        (
            fake_00391cb0,
            ssx3_ee::s12::OVERRIDE_00391CB0,
            ssx3_ee::s12::f_00391cb0__generated,
            0x0039_1cb0,
        ),
        (
            fake_00391e30,
            ssx3_ee::s12::OVERRIDE_00391E30,
            ssx3_ee::s12::f_00391e30__generated,
            0x0039_1e30,
        ),
        (
            fake_00391fb0,
            ssx3_ee::s12::OVERRIDE_00391FB0,
            ssx3_ee::s12::f_00391fb0__generated,
            0x0039_1fb0,
        ),
        (
            fake_003921f0,
            ssx3_ee::s12::OVERRIDE_003921F0,
            ssx3_ee::s12::f_003921f0__generated,
            0x0039_21f0,
        ),
        (
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_ee::s01::f_0014dc80__generated,
            0x0014_dc80,
        ),
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_ee::s01::f_0014dd58__generated,
            0x0014_dd58,
        ),
        (
            fake_00147618,
            ssx3_ee::s01::OVERRIDE_00147618,
            ssx3_ee::s01::f_00147618__generated,
            0x0014_7618,
        ),
        (
            fake_001e95a0,
            ssx3_ee::s04::OVERRIDE_001E95A0,
            ssx3_ee::s04::f_001e95a0__generated,
            0x001e_95a0,
        ),
        (
            fake_001f1338,
            ssx3_ee::s04::OVERRIDE_001F1338,
            ssx3_ee::s04::f_001f1338__generated,
            0x001f_1338,
        ),
        (
            fake_0021e750,
            ssx3_ee::s05::OVERRIDE_0021E750,
            ssx3_ee::s05::f_0021e750__generated,
            0x0021_e750,
        ),
        (
            fake_0021e7a8,
            ssx3_ee::s05::OVERRIDE_0021E7A8,
            ssx3_ee::s05::f_0021e7a8__generated,
            0x0021_e7a8,
        ),
        (
            fake_0021e7e0,
            ssx3_ee::s05::OVERRIDE_0021E7E0,
            ssx3_ee::s05::f_0021e7e0__generated,
            0x0021_e7e0,
        ),
    );

    /// `count` floats from the test set at `address`.
    fn fill_floats(c: &mut Cpu, address: u32, count: u32, rng: &mut Rng) {
        for k in 0..count {
            c.bus.write32(
                address + 4 * k,
                FLOATS[rng.next_u32() as usize % FLOATS.len()],
            );
        }
    }

    fn world(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        for off in (0..0x1000).step_by(4) {
            c.bus.write32(HUD + off, rng.next_u32());
            c.bus.write32(ELEMS + off, rng.next_u32());
        }
        for off in (0..0x400).step_by(4) {
            c.bus.write32(RIDER + off, rng.next_u32());
        }
        for font in [FONT, FONT_2, WRAP_FONT] {
            for off in (0..0x100).step_by(4) {
                c.bus.write32(font + off, rng.next_u32());
            }
            fill_floats(c, font + font_at::BASE_SCALE, 2, rng);
            // The glyph height word: a small integer.
            c.bus.write32(font + FONT_HEIGHT, 1 + rng.next_u32() % 40);
        }
        c.bus.write32(HUD + HUD_WRAP_FONT, WRAP_FONT);
        c.bus.write32(FIND_COUNT, 0);
        c.bus.write32(FIND_LIMIT, digit(seed, 60, 5) as u32);
        c.bus
            .write32(HUD + hud::FONT, if seed & 1 == 0 { FONT } else { FONT_2 });
        // The glow rectangle (`v0 u0 u1 v1`) and the sprite texture the position panel reads.
        fill_floats(c, HUD + hud::GLOW_V0, 4, rng);
        for vector in [SCALE_V, OFFSET_V, COLOUR_V, OUT_V, BG_SCALE_V, PANEL_POS_V] {
            fill_floats(c, vector, 4, rng);
        }
        fill_floats(c, RIDER + RIDER_GLOW_COLOUR, 4, rng);
        c.bus.write32(
            RIDER + RIDER_GLOW_FRAME,
            sel(
                seed,
                50,
                &[
                    0x0000_0000,
                    0x3f80_0000,
                    0x4000_0000,
                    0x4040_0000,
                    0x3f00_0000,
                    0xbf80_0000,
                    0x8000_0000,
                    0x3f80_0001,
                ],
            ),
        );
        // Strings, the letters and the UI object with its render state and graphics vtable.
        put_text(c, TEXT, "Hello");
        put_text(c, TEXT + 0x20, "AB CD EF GH");
        for k in 0..16u32 {
            c.bus.write8(LETTERS + k, b'A' + (k as u8 * 7) % 26);
        }
        c.bus.write32(GAME_GP.wrapping_sub(0x854), UI);
        c.bus.write32(GAME_GP.wrapping_sub(0xf28), LETTERS);
        c.bus.write32(UI + UI_RENDER_STATE, RSTATE);
        c.bus.write32(RSTATE + RENDER_LAYER_WORD, rng.next_u32());
        c.bus.write32(RSTATE + 0x10, rng.next_u32());
        c.bus.write32(UI + UI_GRAPHICS_VTABLE, GFX_VTABLE);
        c.bus.write16(
            GFX_VTABLE + STRIP_DRAW_SLOT,
            sel(seed, 51, &[0u16, 4, 0x10, 0xfff0, 0x7ffc, 0x8000]),
        );
        c.bus.write16(GFX_VTABLE + STRIP_DRAW_SLOT + 2, 0);
        c.bus
            .write32(GFX_VTABLE + STRIP_DRAW_SLOT + 4, VIRTUAL_STRIP);
    }

    fn set_arg(c: &mut Cpu, index: usize, value: u64) {
        c.g[[A0, A1, A2, A3, T0, T1, T2, T3][index]][0] = value;
    }

    /// A stack argument (the callee loads it with `lw`).
    fn stack_word(c: &mut Cpu, slot: u32, value: u32) {
        c.bus.write32(difftest::SP + 8 * slot, value);
    }

    fn pointer_or_null(seed: u32, k: u32, address: u32) -> u32 {
        if digit(seed, k, 3) == 0 { 0 } else { address }
    }

    /// Alignment overrides: `0x7f` takes the element's byte.
    fn override_word(seed: u32, k: u32) -> u32 {
        sel(
            seed,
            k,
            &[0x7f, 0x7f, 0, 1, 2, 0xffff_ffff, 0x17f, 0x80, 0xffff_ff7f],
        )
    }

    fn args(c: &mut Cpu, seed: u32, entry: u32) {
        let font = if seed & 2 == 0 { FONT } else { FONT_2 };
        let index = |k: u32| {
            sel(
                seed,
                k,
                &[0u64, 1, 2, 7, 40, 100, 0x1_0000_0003, 0xffff_ffff_0000_0005],
            )
        };
        match entry {
            0x001f_1e28 | 0x001f_25e0 => {
                c.f[12] = sel(seed, 2, &FLOATS);
                set_arg(c, 0, wide(HUD, seed, 1));
                set_arg(c, 1, wide(font, seed, 3));
                set_arg(c, 2, wide(ELEMS, seed, 4));
                set_arg(c, 3, index(5));
                set_arg(c, 4, index(6));
                set_arg(c, 5, wide(TEXT + 0x20 * (seed & 1), seed, 7));
                set_arg(
                    c,
                    6,
                    sel(seed, 8, &[0, 1, 0x1_0000_0001, 0x4420_0000, u64::MAX]),
                );
                set_arg(c, 7, sx(pointer_or_null(seed, 9, SCALE_V)));
                stack_word(c, 0, pointer_or_null(seed, 10, OFFSET_V));
                stack_word(c, 1, pointer_or_null(seed, 11, COLOUR_V));
                stack_word(c, 2, pointer_or_null(seed, 12, OUT_V));
                stack_word(c, 3, override_word(seed, 13));
                stack_word(c, 4, override_word(seed, 14));
            }
            0x001f_22e8 => {
                set_arg(c, 0, wide(HUD, seed, 1));
                set_arg(c, 1, wide(font, seed, 3));
                set_arg(c, 2, wide(ELEMS, seed, 4));
                set_arg(c, 3, index(5));
                set_arg(c, 4, wide(TEXT + 0x20 * (seed & 1), seed, 7));
                set_arg(
                    c,
                    5,
                    sel(seed, 8, &[0, 1, 0x1_0000_0001, 0x4420_0000, u64::MAX]),
                );
                set_arg(c, 6, sx(pointer_or_null(seed, 9, SCALE_V)));
                set_arg(c, 7, sx(pointer_or_null(seed, 10, OFFSET_V)));
                stack_word(c, 0, pointer_or_null(seed, 11, COLOUR_V));
                stack_word(c, 1, pointer_or_null(seed, 12, OUT_V));
                stack_word(c, 2, override_word(seed, 13));
                stack_word(c, 3, override_word(seed, 14));
            }
            0x001f_2aa0 | 0x001f_2db0 => {
                set_arg(c, 0, wide(HUD, seed, 1));
                set_arg(c, 1, wide(font, seed, 3));
                set_arg(c, 2, wide(ELEMS, seed, 4));
                set_arg(c, 3, index(5));
                let text = sel(seed, 6, &[0u32, TEXT, TEXT, TEXT + 0x20]);
                set_arg(c, 4, if text == 0 { 0 } else { wide(text, seed, 7) });
                set_arg(
                    c,
                    5,
                    sel(
                        seed,
                        8,
                        &[0u64, 1, 2, 3, 0xffff_ffff_ffff_fff2, 0x1_0000_0001],
                    ),
                );
                set_arg(c, 6, sx(pointer_or_null(seed, 9, OUT_V)));
            }
            0x0021_ea00 => {
                // Heights around the 72-pixel threshold; colours inside and outside 0..1.
                let height = sel(
                    seed,
                    2,
                    &[
                        0x4208_0000u32,
                        0x4290_0000,
                        0x4290_0001,
                        0x42c8_0000,
                        0x4348_0000,
                        0,
                        0xc120_0000,
                        0x428f_ffff,
                    ],
                );
                c.f[12] = sel(seed, 3, &FLOATS);
                c.f[13] = height;
                for k in 0..4 {
                    c.f[14 + k] = sel(seed, 4 + k as u32, &FLOATS);
                }
                set_arg(c, 0, wide(HUD, seed, 1));
                set_arg(c, 1, wide(COLOUR_V, seed, 8));
                set_arg(c, 2, wide(PANEL_POS_V, seed, 9));
                let colours = [
                    0x0000_0000u32,
                    0x3f80_0000,
                    0x3f00_0000,
                    0x3fff_ffff,
                    0x4000_0000,
                    0xbf80_0000,
                    0x42c8_0000,
                    0x3c00_0000,
                ];
                for k in 0..4u32 {
                    c.bus.write32(COLOUR_V + 4 * k, sel(seed, 20 + k, &colours));
                }
            }
            0x0021_ed48 => {
                set_arg(c, 0, wide(HUD, seed, 1));
                set_arg(c, 1, wide(ELEMS, seed, 2));
                set_arg(c, 2, wide(RIDER, seed, 3));
                set_arg(
                    c,
                    3,
                    sel(seed, 4, &[0u64, 0, 1, 0x1_0000_0000, 5, u64::MAX]),
                );
                set_arg(
                    c,
                    4,
                    sel(seed, 5, &[0u64, 1, 2, 3, 4, 5, 6, 7, 8, 0x1_0000_0002]),
                );
                set_arg(c, 5, wide(SCALE_V, seed, 6));
                set_arg(c, 6, wide(BG_SCALE_V, seed, 7));
                set_arg(
                    c,
                    7,
                    sel(
                        seed,
                        8,
                        &[0u64, 1, 2, 2, 2, 3, 0x1_0000_0002, 0x1_0000_0000, u64::MAX],
                    ),
                );
                stack_word(
                    c,
                    0,
                    sel(seed, 9, &[0u32, 1, 5, 31, 0xffff_ffff, 0x7fff_ffff]),
                );
            }
            0x0021_d9a0 => {
                let bar = AREA + 0x4e00;
                let spr_base = AREA + 0x4800;
                for k in 0..4u32 {
                    let sprite = spr_base + 0x40 * k;
                    c.bus
                        .write32(HUD + HUD_CONTROL_HINT_SPRITES + 4 * (0x10 + k), sprite);
                    c.bus.write32(sprite, 0x20 + k);
                    for (off, j) in [(0x0cu32, 0u32), (0x10, 1), (0x14, 2), (0x18, 3)] {
                        c.bus
                            .write32(sprite + off, sel(seed, 300 + 4 * k + j, &FLOATS));
                    }
                }
                let bytes = [0u8, 1, 2, 3, 0x7f, 0x80, 0xff];
                c.bus.write8(ELEMS + 0x7b8, sel(seed, 320, &bytes));
                c.bus.write8(ELEMS + 0x7b9, sel(seed, 321, &bytes));
                c.bus.write8(ELEMS + 0x7ba, sel(seed, 322, &bytes));
                c.bus.write8(ELEMS + 0x7dc, sel(seed, 323, &bytes));
                c.bus.write8(ELEMS + 0x7dd, sel(seed, 324, &bytes));
                c.bus.write32(bar, sel(seed, 330, &FLOATS));
                let count: i32 = match seed % 4 {
                    0 => 0,
                    1 => -1 - (seed % 5) as i32,
                    _ => 1 + (seed % 8) as i32,
                };
                c.bus.write32(bar + 4, count as u32);
                for k in 0..2u32 {
                    c.bus.write32(SCALE_V + 4 * k, sel(seed, 331 + k, &FLOATS));
                }
                let init = if seed % 5 == 0 { 0u32 } else { 1 };
                c.bus.write32(
                    GAME_GP.wrapping_add(HUD_CONTROL_HINT_MARGIN_INIT as u32),
                    init,
                );
                c.bus.write32(
                    GAME_GP.wrapping_add(HUD_CONTROL_HINT_MARGIN_X as u32),
                    sel(seed, 340, &FLOATS),
                );
                c.bus.write32(
                    GAME_GP.wrapping_add(HUD_CONTROL_HINT_MARGIN_Y as u32),
                    sel(seed, 341, &FLOATS),
                );
                for k in 0..4u32 {
                    c.bus.write32(
                        HUD_CONTROL_HINT_FILL_COLOUR + 4 * k,
                        sel(seed, 350 + k, &FLOATS),
                    );
                }
                c.f[12] = sel(
                    seed,
                    360,
                    &[
                        0x0000_0000u32,
                        0x8000_0000,
                        0xbf80_0000,
                        0x3e80_0000,
                        0x3f80_0000,
                        0x4020_0000,
                        0x4040_0000,
                    ],
                );
                c.f[13] = sel(seed, 361, &FLOATS);
                set_arg(c, 0, wide(HUD, seed, 370));
                set_arg(c, 1, wide(ELEMS, seed, 371));
                set_arg(c, 2, wide(bar, seed, 372));
                set_arg(
                    c,
                    3,
                    sel(
                        seed,
                        373,
                        &[
                            0u64,
                            1,
                            2,
                            0x1_0000_0001,
                            0xffff_ffff_0000_0000,
                            0x1_0000_0000,
                        ],
                    ),
                );
                set_arg(c, 4, sel(seed, 374, &[0u64, 1, 2, 0x1_0000_0000, u64::MAX]));
                set_arg(c, 5, wide(SCALE_V, seed, 375));
                c.bus.write32(
                    UNWIND_AT,
                    if seed % 4 != 3 {
                        u32::MAX
                    } else {
                        (seed / 4) % 16
                    },
                );
            }
            0x0021_e1b0 => {
                let obj = AREA + 0x4400;
                let world = AREA + 0x4a00;
                let race = AREA + 0x4b00;
                let slots = AREA + 0x4c00;
                let slot = AREA + 0x4d00;
                let spr_base = AREA + 0x4800;
                for k in 0..11u32 {
                    let sprite = spr_base + 0x20 * k;
                    c.bus.write32(HUD + 0x444 + 4 * k, sprite);
                    c.bus.write32(sprite, 0x40 + k);
                    for j in 0..4u32 {
                        c.bus
                            .write32(sprite + 0xc + 4 * j, sel(seed, 400 + 4 * k + j, &FLOATS));
                    }
                }
                let bytes = [0u8, 1, 2, 3, 0x7f, 0x80, 0xff];
                c.bus
                    .write8(obj + RIDER_OBJ_ALIGN_H, sel(seed, 450, &bytes));
                c.bus
                    .write8(obj + RIDER_OBJ_ALIGN_V, sel(seed, 451, &bytes));
                c.bus.write8(obj + RIDER_OBJ_LAYER, sel(seed, 452, &bytes));
                let index = sel(seed, 460, &[0u32, 1, 2, 3]);
                let style = sel(seed, 461, &[0u32, 1, 2, 3, 4, 5, 0xffff_ffff]);
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x84, race);
                c.bus.write32(race + 0x0c, slots);
                for i in 0..4u32 {
                    c.bus.write32(slots + 0x28 + 4 * i, slot);
                }
                c.bus.write32(slot + 0xec, style);
                c.bus.write32(RIDER + RIDER_INDEX, index);
                c.bus.write32(
                    RIDER + RIDER_TIMER,
                    sel(
                        seed,
                        462,
                        &[
                            0x0000_0000u32,
                            0x3f00_0000,
                            0x3f80_0000,
                            0x4000_0000,
                            0xbf80_0000,
                            0x8000_0000,
                            0x3e80_0000,
                            0x4040_0000,
                        ],
                    ),
                );
                c.bus.write32(
                    RIDER + RIDER_PULSE,
                    sel(
                        seed,
                        463,
                        &[
                            0x0000_0000u32,
                            0x8000_0000,
                            0xbf80_0000,
                            0x3f00_0000,
                            0x3f80_0000,
                            0x4000_0000,
                            0x3e80_0000,
                            0xc000_0000,
                        ],
                    ),
                );
                c.bus.write32(HUD_RIDER_INDICATOR_BADGE, 1 + (seed % 6));
                let mut sr = Rng(fakes::mix((seed as u64) << 16 ^ 0x504f_b8));
                for i in 0..512u32 {
                    c.bus.write32(
                        HUD_RIDER_INDICATOR_SINE + 4 * i,
                        FLOATS[(sr.next_u32() as usize) % FLOATS.len()],
                    );
                }
                set_arg(c, 0, wide(HUD, seed, 470));
                set_arg(c, 1, wide(obj, seed, 471));
                set_arg(c, 2, wide(RIDER, seed, 472));
                set_arg(
                    c,
                    3,
                    sel(
                        seed,
                        473,
                        &[
                            0u64,
                            1,
                            2,
                            3,
                            0x1_0000_0001,
                            0xffff_ffff_ffff_ffff,
                            0x1_0000_0000,
                        ],
                    ),
                );
                c.bus.write32(
                    UNWIND_AT,
                    if seed % 4 != 3 {
                        u32::MAX
                    } else {
                        (seed / 4) % 19
                    },
                );
            }
            _ => unreachable!(),
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3902_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(SEED, seed ^ entry);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(
            UNWIND_AT,
            if seed % 4 != 3 {
                u32::MAX
            } else {
                (seed / 4) % 14
            },
        );
        // Words the old body reads from its own frame but never writes (the strip's `+0xc` pad):
        // both sides read zero.
        for off in (0..0x1000).step_by(4) {
            c.bus.write32(difftest::SP - 0x1000 + off, 0);
        }
        world(c, seed, &mut rng);
        c.bus.write32(NATIVE, MAGIC);
        native_fonts(c, seed);
        args(c, seed, entry);
    }

    /// The fonts as the real measure needs them: glyphs `0x20..=0x7e` in order at the start of a
    /// table (no higher ones, so a halfword character above `0x7e` takes the fallback glyph, the
    /// second of the table), small deterministic glyph metrics.
    fn native_fonts(c: &mut Cpu, seed: u32) {
        for k in 0..95u32 {
            let glyph = GLYPHS + 12 * k;
            let h = fakes::mix((seed as u64) << 16 | k as u64);
            c.bus.write16(glyph, 0x20 + k as u16);
            c.bus.write8(glyph + 2, 3 + (h & 7) as u8);
            c.bus.write8(glyph + 3, 4 + (h >> 4 & 7) as u8);
            c.bus.write8(glyph + 8, 4 + (h >> 8 & 7) as u8);
            c.bus.write8(glyph + 9, (h >> 12 & 3) as u8);
            c.bus
                .write8(glyph + 10, ((h >> 16 & 3) as u8).wrapping_sub(1));
        }
        for font in [FONT, FONT_2, WRAP_FONT] {
            c.bus.write32(font, 95);
            c.bus.write32(font + 4, GLYPHS);
            c.bus.write32(font + 8, GLYPHS + 12);
            c.bus.write32(font + 0xc, 0x20);
            c.bus.write32(font + 0x10, 0x7e);
        }
    }

    /// `v0` and the three VU0 registers the colour blend uses, stored for the RAM compare.
    fn store_result(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
        for register in 3..=5usize {
            let value = c.bus.plat.vf(register);
            for (lane, word) in value.into_iter().enumerate() {
                c.bus
                    .write32(VU + 0x10 * (register as u32 - 3) + 4 * lane as u32, word);
            }
        }
    }

    /// `HUD_AlignElemPos` runs for real on the old side (its entry is not compared: the typed side
    /// calls the alignment core, whose helper calls are the same ones).
    fn map(_: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] == 0x001f_10f8 {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    /// The old measure writes its rectangle through a null pointer for the wrapped text (the
    /// typed owner keeps it in a value): the low words are not compared.
    fn run(entry: u32, old: GuestFn, typed: GuestFn, seeds: u32) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| setup(c, seed, entry),
            map,
            &[0..0x10],
        );
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr) => {
            #[test]
            fn $name() {
                fn old(c: &mut Cpu) {
                    $old(c);
                    store_result(c);
                }
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    store_result(c);
                }
                run($entry, old, typed, $seeds);
            }
        };
    }

    // Branches reached by the fixtures (seeds pick them; `seed % 4 == 3` unwinds the call numbered
    // `(seed / 4) % 14`; fake answers are keyed by call index and target; every third call
    // changes state behind the caller's back):
    // - text lerp (both widths): `t` over 0, 0.25, 0.5, 1, 3, -1 (a negative and an out-of-range
    //   factor); the optional scale, offset, colour and out pointers each null and non-null (the
    //   colour null: the VU0 blend and its `vf3..vf5`, non-null: the first lane faded by `1 - t`);
    //   alignment overrides `0x7f` (the element's byte), small values, -1, `0x17f` and `0x80`
    //   (low byte sign-extended); noncanonical `hud`, `font`, `elems`, `text` and indexes with
    //   upper words (indexes up to 100: element addresses inside the table);
    // - text elem W: the same optional pointers, overrides passed on whole (`0x17f` stays `0x17f`),
    //   the element's colour or a given one with its shadow lane, noncanonical registers;
    // - wrapped text (both widths): no text (the block rectangle only, `v0` the vertical byte), one
    //   to five lines (the line-break fake answers the rest of the text a nonzero register, also
    //   with a high word, for the first calls), empty lines and a 49-unit line, flags 0..3
    //   (mirrored, alignment kept or flipped), the vertical byte 0, positive and negative, the rect
    //   null and non-null (its left edge and widest line updated by the compares), the wrap font's
    //   scale changed behind the caller's back;
    // - panel segment: heights 34, 72, just above and below 72, 100, 200, 0 and negative (the
    //   four- and the eight-vertex strips), colours below 0, inside, at 2.0 and far above 1
    //   (the `x * 128` conversion saturates), widths and texture rectangles over the float set;
    //   vtable deltas 0, 4, 0x10, negative and `0x8000`;
    // - position panel: modes 0 and non-zero (including a high word only), every index 0..8 and a
    //   high word, states 0 (letter only), 1 (background), 2 (glow: frame negative/zero/0.5/1/
    //   2/3 selects no glow, the ramp below and above 1, one strip or three by the size over 72)
    //   and noncanonical states with only the low word deciding, layers 0, 1, 5, 31, -1 and
    //   `0x7fffffff`; unwinds after each call.
    // - control hint: with and without the icon (zero, small and high-word-only nonzero), control
    //   map 0 (slot 0x6ac) and another (slot 0x7f8), fill 0, -0.0, negative and positive, bar
    //   count 0, negative and positive, margins initialised and uninitialised, alignment/row
    //   bytes 0, 1, 2, 3, 0x7f, 0x80, 0xff, index 0..2 and high-word values, noncanonical
    //   pointers, scale vector changed behind the caller's back, unwinds after calls 0..15;
    // - rider indicator: timer negative/zero/positive, style 0 (bounce) and non-zero (red fade),
    //   styles 0..5 and -1 (the side piece clamp), bounce == 1 and != 1 (sizes and dim scaled),
    //   pulse negative and non-negative (two stretched panels), badge 1..6, index 0..3,
    //   noncanonical pointers and align values, unwinds after calls 0..18.
    // Not reached: no fixture drives the old body into a fault; `index` above 8 (the old body
    // reads its 36-byte stack copy of `D_0046ED40` past its end there; the table has nine entries).
    boundary_test!(
        hud_draw_text_lerp_boundary,
        0x001f_1e28,
        ssx3_ee::s04::f_001f1e28__generated,
        hud_draw_text_lerp_a,
        192
    );
    boundary_test!(
        hud_draw_text_elem_w_boundary,
        0x001f_22e8,
        ssx3_ee::s04::f_001f22e8__generated,
        hud_draw_text_elem_w_a,
        160
    );
    boundary_test!(
        hud_draw_text_lerp_w_boundary,
        0x001f_25e0,
        ssx3_ee::s04::f_001f25e0__generated,
        hud_draw_text_lerp_w_a,
        192
    );
    boundary_test!(
        hud_draw_wrapped_text_boundary,
        0x001f_2aa0,
        ssx3_ee::s04::f_001f2aa0__generated,
        hud_draw_wrapped_text_a,
        192
    );
    boundary_test!(
        hud_draw_wrapped_text_w_boundary,
        0x001f_2db0,
        ssx3_ee::s04::f_001f2db0__generated,
        hud_draw_wrapped_text_w_a,
        192
    );
    boundary_test!(
        hud_draw_position_panel_boundary,
        0x0021_ed48,
        ssx3_ee::s05::f_0021ed48__generated,
        hud_draw_position_panel_a,
        256
    );
    boundary_test!(
        hud_draw_control_hint_boundary,
        0x0021_d9a0,
        ssx3_ee::s05::f_0021d9a0__generated,
        hud_draw_control_hint_a,
        192
    );
    /// Against the old body with the HUD getters real: the typed side calls their cores (no
    /// call, no scratch), the old side runs the four getters folded and `HUD_AlignElemPos`
    /// for real (its own entry dropped), so the alignment helpers it calls are compared.
    #[test]
    fn hud_draw_rider_indicator_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s05::f_0021e1b0__generated(c);
            store_result(c);
        }
        fn typed(c: &mut Cpu) {
            hud_draw_rider_indicator_a(c);
            store_result(c);
        }
        fakes::boundary_mapped(
            old,
            typed,
            256,
            &|c, seed| setup(c, seed, 0x0021_e1b0),
            map,
            &[0..0x10],
        );
    }
}
