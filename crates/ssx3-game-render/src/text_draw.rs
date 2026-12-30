//! Draw and measure text in one of the game's fonts, a byte per character.

use crate::abi::{arg, arg64, farg, ret, set_fret};
use crate::call::Flow;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::read_font;
use ssx3_game_base::object_calls::{Held, back_edge, call, enter, method};

/// Font_DrawText called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_draw_text(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00391cb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_draw_text)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (font, text, x, y) = (
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        enter(c, |c| draw_text(c, font, text, x, y));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Font_DrawTextCentered called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_draw_text_centered(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00392908;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_draw_text_centered)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (font, text, x, y) = (
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        enter(c, |c| draw_text_centered(c, font, text, x, y));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (DRAW_TEXT, a_draw_text, "Font_DrawText"),
    (MEASURE_TEXT, a_measure_text, "Font_MeasureText"),
    (0x0039_2908, a_draw_text_centered, "Font_DrawTextCentered"),
];

const DRAW_TEXT: u32 = 0x0039_1cb0;
const MEASURE_TEXT: u32 = 0x0039_1fb0;

/// `cFont` offsets the draw hands to the glyph drawer as colour pointers.
mod font {
    pub const COLOUR: u32 = 0x40;
    pub const SHADOW_COLOUR: u32 = 0x50;
}

mod glyph {
    pub const SIZE: u32 = 0xc;
    pub const CHARACTER: u32 = 0;
    pub const WIDTH: u32 = 2;
    pub const HEIGHT: u32 = 3;
    pub const ADVANCE: u32 = 8;
    pub const X_OFFSET: u32 = 9;
    pub const Y_OFFSET: u32 = 0xa;
}

mod renderer {
    /// `gp` offset of the global renderer.
    pub const GLOBAL: u32 = 0x2a90;
    pub const DRAW_STATE: u32 = 0xe84;
    pub const TABLE: u32 = 0x10d8;
    /// Method table offset.
    pub const DRAW_GLYPHS: u32 = 0x280;
}

mod draw_state {
    pub const FLAGS: u32 = 8;
    pub const TEXTURE: u32 = 0x10;
    pub const LAYER_SHIFT: u32 = 5;
    pub const LAYER_MASK: u32 = 0x1f << LAYER_SHIFT;
}

fn float(c: &mut Cpu, at: u32) -> FpuF32 {
    FpuF32(c.bus.read32(at))
}

fn draw_glyphs(
    c: &mut Cpu,
    renderer: u32,
    font: u64,
    text: u64,
    colour: u32,
    position: [FpuF32; 2],
) -> Flow {
    let table = c.bus.read32(renderer.wrapping_add(renderer::TABLE));
    let base = font as u32;
    let (scale, spacing) = read_font(c, base, |f| {
        (
            f.scale.map(FpuF32::from_f32),
            f.uv_scale.map(FpuF32::from_f32),
        )
    });
    let depth = FpuF32::ZERO;
    let floats = position.into_iter().chain(scale).chain(spacing);
    for (i, v) in floats.chain([depth]).enumerate() {
        c.f[12 + i] = v.0;
    }
    let args = [font, text, sx(base.wrapping_add(colour))];
    method(
        c,
        renderer,
        table,
        renderer::DRAW_GLYPHS,
        Held::Table,
        &args,
    )?;
    Ok(())
}

/// Put `layer` in the current draw state and answer the one it had.
fn change_layer(c: &mut Cpu, renderer: u32, layer: impl FnOnce(u32) -> u32) -> u32 {
    let state = c.bus.read32(renderer.wrapping_add(renderer::DRAW_STATE));
    let at = state.wrapping_add(draw_state::FLAGS);
    let flags = c.bus.read32(at);
    let old = (flags & draw_state::LAYER_MASK) >> draw_state::LAYER_SHIFT;
    let new = layer(old) << draw_state::LAYER_SHIFT;
    c.sw(at, (flags & !draw_state::LAYER_MASK | new) as u64);
    old
}

/// Draw `text` at `position`, over its shadow if the font has one. The shadow goes one layer
/// further back.
fn draw_text(c: &mut Cpu, font: u64, text: u64, x: FpuF32, y: FpuF32) -> Flow {
    let position = [x, y];
    let base = font as u32;
    let global = (c.g[GP][0] as u32).wrapping_add(renderer::GLOBAL);
    let renderer = c.bus.read32(global);
    let texture = read_font(c, base, |f| f.texture_id) as i64 as u64;
    let state = c.bus.read32(renderer.wrapping_add(renderer::DRAW_STATE));
    c.sh(state.wrapping_add(draw_state::TEXTURE), texture);

    let (offset, scale, shadow) = read_font(c, base, |f| {
        (
            f.offset.map(FpuF32::from_f32),
            f.scale.map(FpuF32::from_f32),
            f.shadow_offset.map(FpuF32::from_f32),
        )
    });
    let at = [0, 1].map(|i| position[i] + offset[i] * scale[i]);
    if shadow.into_iter().any(|v| !v.eq_s(FpuF32::ZERO)) {
        let layer = change_layer(c, renderer, |layer| layer.saturating_sub(1));
        let shadow = read_font(c, base, |f| f.shadow_offset.map(FpuF32::from_f32));
        let shadow_at = [0, 1].map(|i| at[i] + shadow[i]);
        draw_glyphs(c, renderer, font, text, font::SHADOW_COLOUR, shadow_at)?;
        change_layer(c, renderer, |_| layer);
    }
    draw_glyphs(c, renderer, font, text, font::COLOUR, at)
}

const X0: u32 = 0;
const Y0: u32 = 4;
const X1: u32 = 8;
const Y1: u32 = 0xc;

/// The bounds of a text. A caller's rectangle is written as the text is measured, because it can
/// overlap the text or the font.
enum Bounds {
    Own([FpuF32; 4]),
    Guest(u32),
}

impl Bounds {
    fn get(&self, c: &mut Cpu, edge: u32) -> FpuF32 {
        match self {
            Self::Own(edges) => edges[edge as usize / 4],
            Self::Guest(at) => float(c, at.wrapping_add(edge)),
        }
    }

    fn set(&mut self, c: &mut Cpu, edge: u32, v: FpuF32) {
        match self {
            Self::Own(edges) => edges[edge as usize / 4] = v,
            Self::Guest(at) => c.sw(at.wrapping_add(edge), v.0 as u64),
        }
    }
}

/// The glyph for `character`, or null.
fn find_glyph(c: &mut Cpu, font: u32, character: u32) -> u32 {
    let wanted = character as i32;
    let (first, last, glyphs, count, fallback) = read_font(c, font, |f| {
        (
            f.first_code,
            f.last_linear_code,
            f.glyphs,
            f.num_glyphs,
            f.missing_glyph,
        )
    });
    if wanted < first {
        return 0;
    }
    if wanted <= last {
        let index = wanted.wrapping_sub(first) as u32;
        return glyphs.wrapping_add(index.wrapping_mul(glyph::SIZE));
    }
    let mut low = last.wrapping_sub(first);
    let mut high = count;
    loop {
        let middle = low.wrapping_add(high) >> 1;
        let glyph = glyphs.wrapping_add((middle as u32).wrapping_mul(glyph::SIZE));
        let found = c.bus.read16(glyph.wrapping_add(glyph::CHARACTER)) as i32;
        if found == wanted {
            return glyph;
        }
        if wanted < found {
            high = middle;
        } else {
            low = middle.wrapping_add(1);
        }
        if low >= high {
            return fallback;
        }
        back_edge(c, 0x0039_2048);
    }
}

/// Grow `bounds` by a glyph drawn at `x`, and answer where the next one goes.
fn add_glyph(
    c: &mut Cpu,
    bounds: &mut Bounds,
    glyph: u32,
    fixed_advance: bool,
    scale: [FpuF32; 2],
    x: FpuF32,
) -> FpuF32 {
    let y = FpuF32::ZERO;
    let signed = |c: &mut Cpu, field: u32| c.lb(glyph.wrapping_add(field)) as i32;
    let unsigned = |c: &mut Cpu, field: u32| c.lbu(glyph.wrapping_add(field)) as i32;
    let [scale_x, scale_y] = scale;

    let left = FpuF32::from_i32(signed(c, glyph::X_OFFSET));
    let advance = FpuF32::from_i32(signed(c, glyph::ADVANCE)) * scale_x;
    let (x0, y0, y1) = (bounds.get(c, X0), bounds.get(c, Y0), bounds.get(c, Y1));
    bounds.set(c, X0, (x + left * scale_x).min(x0));
    let top = FpuF32::from_i32(signed(c, glyph::Y_OFFSET));
    bounds.set(c, Y0, (y + top * scale_y).min(y0));
    let bottom = signed(c, glyph::Y_OFFSET) + unsigned(c, glyph::HEIGHT);
    let bottom = FpuF32::from_i32(bottom);
    bounds.set(c, Y1, (y + bottom * scale_y).max(y1));

    let next = x + advance;
    let right = if fixed_advance {
        next
    } else {
        let right = signed(c, glyph::X_OFFSET) + unsigned(c, glyph::WIDTH);
        x + FpuF32::from_i32(right) * scale_x
    };
    let x1 = bounds.get(c, X1);
    bounds.set(c, X1, right.max(x1));
    next
}

/// Make room for the shadow, which can lie to either side: `low` and `high` are the edges.
fn add_shadow(c: &mut Cpu, bounds: &mut Bounds, font: u32, axis: usize, low: u32, high: u32) {
    let shadow = |c: &mut Cpu| read_font(c, font, |f| FpuF32::from_f32(f.shadow_offset[axis]));
    if shadow(c).lt(FpuF32::ZERO) {
        let edge = bounds.get(c, low) - shadow(c);
        bounds.set(c, low, edge);
        let edge = bounds.get(c, high) - shadow(c);
        bounds.set(c, high, edge);
    } else {
        let edge = bounds.get(c, high) + shadow(c);
        bounds.set(c, high, edge);
    }
}

/// Measure `text` into `bounds` and answer its right edge.
fn measure_text(
    c: &mut Cpu,
    font: u32,
    text: u32,
    bounds: &mut Bounds,
    fixed_advance: bool,
    scale: [FpuF32; 2],
) -> FpuF32 {
    for edge in [X0, Y0, X1, Y1] {
        bounds.set(c, edge, FpuF32::ZERO);
    }
    let mut x = FpuF32::ZERO;
    let mut from = text;
    let mut character = c.bus.read8(from);
    while character != 0 {
        let glyph = find_glyph(c, font, character as u32);
        if glyph != 0 {
            x = add_glyph(c, bounds, glyph, fixed_advance, scale, x);
        }
        from = from.wrapping_add(1);
        character = c.bus.read8(from);
        if character != 0 {
            back_edge(c, 0x0039_1ff0);
        }
    }
    let (x0, y0) = (bounds.get(c, X0), bounds.get(c, Y0));
    let (x1, y1) = (bounds.get(c, X1), bounds.get(c, Y1));
    bounds.set(c, X1, x1 + x0);
    bounds.set(c, Y1, y1 + y0);
    add_shadow(c, bounds, font, 0, X0, X1);
    add_shadow(c, bounds, font, 1, Y0, Y1);
    bounds.get(c, X1)
}

/// `Font_MeasureText` (0x391fb0) with an owned rectangle: the bounds `[x0, y0, x1, y1]` of the
/// guest text at `text`, and its right edge (`f0`).
pub fn measure_text_value(
    c: &mut Cpu,
    font: u32,
    text: u32,
    fixed_advance: bool,
    scale: [FpuF32; 2],
) -> ([FpuF32; 4], FpuF32) {
    let mut bounds = Bounds::Own([FpuF32::ZERO; 4]);
    let right = measure_text(c, font, text, &mut bounds, fixed_advance, scale);
    let Bounds::Own(edges) = bounds else {
        unreachable!("an owned rectangle stays owned")
    };
    (edges, right)
}

/// [`measure_text_value`] of text the caller owns: the bytes up to the first NUL (or the end).
pub fn measure_bytes_value(
    c: &mut Cpu,
    font: u32,
    text: &[u8],
    fixed_advance: bool,
    scale: [FpuF32; 2],
) -> ([FpuF32; 4], FpuF32) {
    let mut bounds = Bounds::Own([FpuF32::ZERO; 4]);
    let text = text.split(|&b| b == 0).next().unwrap_or(&[]);
    let mut x = FpuF32::ZERO;
    for &character in text {
        let glyph = find_glyph(c, font, character as u32);
        if glyph != 0 {
            x = add_glyph(c, &mut bounds, glyph, fixed_advance, scale, x);
        }
    }
    let (x0, y0) = (bounds.get(c, X0), bounds.get(c, Y0));
    let (x1, y1) = (bounds.get(c, X1), bounds.get(c, Y1));
    bounds.set(c, X1, x1 + x0);
    bounds.set(c, Y1, y1 + y0);
    add_shadow(c, &mut bounds, font, 0, X0, X1);
    add_shadow(c, &mut bounds, font, 1, Y0, Y1);
    let right = bounds.get(c, X1);
    let Bounds::Own(edges) = bounds else {
        unreachable!("an owned rectangle stays owned")
    };
    (edges, right)
}

/// Draw `text` with its middle at `x`.
fn draw_text_centered(c: &mut Cpu, font: u64, text: u64, x: FpuF32, y: FpuF32) -> Flow {
    let scale = read_font(c, font as u32, |f| f.scale.map(FpuF32::from_f32));
    c.f[12] = scale[0].0;
    c.f[13] = scale[1].0;
    call(c, MEASURE_TEXT, &[font, text, 0, 0])?;
    let width = FpuF32(c.f[0]);
    let left = x - width * FpuF32::from_f32(0.5);
    c.f[12] = left.0;
    c.f[13] = y.0;
    call(c, DRAW_TEXT, &[font, text])?;
    Ok(())
}

fn a_draw_text(c: &mut Cpu) {
    let (font, text, x, y) = (arg64(c, 0), arg64(c, 1), farg(c, 0), farg(c, 1));
    enter(c, |c| draw_text(c, font, text, x, y));
}

fn a_measure_text(c: &mut Cpu) {
    let (font, text) = (arg(c, 0), arg(c, 1));
    let mut bounds = match arg64(c, 2) {
        0 => Bounds::Own([FpuF32::ZERO; 4]),
        at => Bounds::Guest(at as u32),
    };
    let fixed_advance = arg64(c, 3) != 0;
    let scale = [farg(c, 0), farg(c, 1)];
    let right = measure_text(c, font, text, &mut bounds, fixed_advance, scale);
    set_fret(c, right);
    // The original ends with the text's last byte in `v0`.
    c.g[V0][0] = 0;
    ret(c);
}

fn a_draw_text_centered(c: &mut Cpu) {
    let (font, text, x, y) = (arg64(c, 0), arg64(c, 1), farg(c, 0), farg(c, 1));
    enter(c, |c| draw_text_centered(c, font, text, x, y));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cFont` offsets.
    mod font {
        pub const GLYPH_COUNT: u32 = 0;
        pub const GLYPHS: u32 = 4;
        pub const FALLBACK: u32 = 8;
        pub const FIRST: u32 = 0xc;
        pub const LAST: u32 = 0x10;
        pub const SHADOW: u32 = 0x28;
        pub const SCALE: u32 = 0x38;
        pub const TEXTURE: u32 = 0x60;
    }

    /// Two floats that belong together, such as a position.
    fn pair(c: &mut Cpu, at: u32) -> [FpuF32; 2] {
        [float(c, at), float(c, at.wrapping_add(4))]
    }
    use crate::difftest::fakes::{FAKE, fall_back, hook};
    use crate::difftest::{GAME_GP, Rng};
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::{journaled, scripted_callees};

    scripted_callees! { arm:
        quiet measure_fake = s12::OVERRIDE_00391FB0, f_00391fb0__generated;
        quiet draw_fake = s12::OVERRIDE_00391CB0, f_00391cb0__generated;
    }

    /// `a1` to `a3` at each call of `MeasureText` and of the renderer: the oracle leaves out the
    /// last ones a typed body passes as 0.
    const LANES: u32 = BASE + 0x1c00;

    fn log_lanes(c: &mut Cpu) {
        if gated(c, GATE) {
            let at = LANES + 0x18 * calls_made(c);
            for (i, lane) in [A1, A2, A3].into_iter().enumerate() {
                let v = c.g[lane][0];
                c.bus.write64(at + 8 * i as u32, v);
            }
        }
    }

    fn measure_with_lanes(c: &mut Cpu) {
        log_lanes(c);
        fall_back(c);
    }

    fn arm_with_lanes() {
        arm();
        let slot = 0x0039_1fb0;
        hook(slot, measure_with_lanes);
    }

    const FONT: u32 = BASE + 0x1000;
    const GLYPHS: u32 = BASE + 0x1100;
    const TEXT: u32 = BASE + 0x1300;
    const RECTANGLE: u32 = BASE + 0x1400;
    /// `f14` to `f18` at each call, which the oracle does not compare.
    const FLOATS: u32 = BASE + 0x1800;
    const RENDERER: u32 = BASE + 0x4000;
    const STATES: [u32; 2] = [BASE + 0x2000, BASE + 0x2100];
    const TABLES: [u32; 2] = [BASE + 0x2800, BASE + 0x3000];

    journaled!(
        old_draw_body,
        new_draw_body,
        s12::f_00391cb0__generated,
        a_draw_text,
        V0
    );
    journaled!(
        old_centered,
        new_centered,
        s12::f_00392908__generated,
        a_draw_text_centered,
        V0
    );
    journaled!(
        old_measure_v0,
        new_measure_v0,
        s12::f_00391fb0__generated,
        a_measure_text,
        V0
    );

    /// The kit logs `t0` at each call. The original loads the method for the shadow into it; the
    /// installed one (0x378808) takes `a0` to `a3`.
    fn forget_t0(c: &mut Cpu) {
        let shadow = pair(c, FONT + font::SHADOW);
        if shadow.into_iter().any(|v| !v.eq_s(FpuF32::ZERO)) {
            c.bus.write64(BASE + 0x200, 0);
        }
    }

    fn new_draw(c: &mut Cpu) {
        new_draw_body(c);
        forget_t0(c);
    }

    fn new_measure(c: &mut Cpu) {
        new_measure_v0(c);
        journal(c, Answer::F0);
    }

    fn logs_floats(c: &mut Cpu, target: u32) {
        let at = FLOATS + 0x20 * calls_made(c);
        for i in 0..5 {
            let v = c.f[14 + i];
            put(c, at + 4 * i as u32, v);
        }
        log_lanes(c);
        quiet(c, target);
    }

    /// Combinations of shadow signs with the layers 0, 1, 2 and 31; the shadow's draw can replace
    /// the draw state, the table and the font's own numbers.
    #[test]
    fn draw_text_boundary() {
        compare(new_draw, 512, (2, 0), &[], &|c, seed| {
            let mut r = machine(c, GATE, seed, DRAW_TEXT, 2);
            c.hooks.miss = logs_floats;
            for at in (0..font::TEXTURE + 4).step_by(4) {
                let v = r.f32(8.0);
                put(c, FONT + at, v);
            }
            let shadows = [0, 0x8000_0000, 0x3f80_0000, 0xc000_0000, 1];
            put(c, FONT + font::SHADOW, shadows[r.next_u32() as usize % 5]);
            put(
                c,
                FONT + font::SHADOW + 4,
                shadows[r.next_u32() as usize % 5],
            );
            put(c, GAME_GP + renderer::GLOBAL, RENDERER);
            put(c, RENDERER + renderer::DRAW_STATE, STATES[0]);
            put(c, RENDERER + renderer::TABLE, TABLES[0]);
            for (i, state) in STATES.into_iter().enumerate() {
                let layer = [0, 1, 2, 0x1f][r.next_u32() as usize % 4];
                let flags = r.next_u32() & !draw_state::LAYER_MASK;
                put(
                    c,
                    state + draw_state::FLAGS,
                    flags | layer << draw_state::LAYER_SHIFT,
                );
                put(c, state + draw_state::TEXTURE, 0xabcd_1234);
                let entry = TABLES[i] + renderer::DRAW_GLYPHS;
                put(c, entry, [0x18, 0xffe0][i]);
                put(c, entry + 4, FAKE + 0x100 * i as u32);
            }
            let v = r.next_u32();
            match r.next_u32() % 6 {
                0 => store_in_call(c, 0, RENDERER + renderer::DRAW_STATE, STATES[1]),
                1 => store_in_call(c, 0, RENDERER + renderer::TABLE, TABLES[1]),
                2 => store_in_call(c, 0, STATES[0] + draw_state::FLAGS, v),
                3 => store_in_call(c, 0, FONT + font::SCALE, v),
                4 => store_in_call(c, 0, GAME_GP + renderer::GLOBAL, 0),
                _ => (),
            }
            c.g[A0][0] = (r.next_u32() as u64) << 32 | FONT as u64;
            [c.f[12], c.f[13]] = [r.edge_f32(), r.edge_f32()];
        });
    }

    #[test]
    fn draw_text_centered_boundary() {
        compare(new_centered, 96, (2, 0), &[], &|c, seed| {
            let mut r = machine(c, GATE, seed, 0x0039_2908, 2);
            arm_with_lanes();
            for i in 0..2 {
                let v = r.edge_f32();
                put(c, FONT + font::SCALE + 4 * i, v);
            }
            c.g[A0][0] = (r.next_u32() as u64) << 32 | FONT as u64;
            [c.f[12], c.f[13]] = [r.f32(640.0), r.f32(480.0)];
        });
    }

    /// The owned-rectangle cores give the rectangle and the right edge the adapter writes.
    #[test]
    fn measure_cores_match_the_adapter() {
        let texts: [&[u8]; 5] = [
            b"",
            b"\x20\x21\x22\x70\x90\xb0",
            b"\x22\xb0\x80\xff\x23\x7f\x21",
            b"\x01\x09\x1f",
            b"\xb0",
        ];
        for seed in 0..128u32 {
            let mut c = crate::difftest::fresh();
            let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ seed as u64);
            font_fixture(&mut c, &mut r);
            let text = texts[seed as usize % texts.len()];
            for i in 0..0x20 {
                let b = text.get(i as usize).copied().unwrap_or(0);
                c.bus.write8(TEXT + i, b);
            }
            let scales = [0x3f80_0000, 0x3f00_0001, 0xbf80_0000, 0, 1];
            let scale = [
                FpuF32(scales[r.next_u32() as usize % 5]),
                FpuF32(scales[r.next_u32() as usize % 5]),
            ];
            let fixed = seed % 2 == 0;
            let (edges, right) = measure_text_value(&mut c, FONT, TEXT, fixed, scale);
            let (byte_edges, byte_right) = measure_bytes_value(&mut c, FONT, text, fixed, scale);
            let mut bounds = Bounds::Guest(RECTANGLE);
            let guest_right = measure_text(&mut c, FONT, TEXT, &mut bounds, fixed, scale);
            assert_eq!(right.0, guest_right.0, "seed {seed}");
            assert_eq!(byte_right.0, guest_right.0, "seed {seed}");
            for i in 0..4u32 {
                let stored = c.bus.read32(RECTANGLE + 4 * i);
                assert_eq!(edges[i as usize].0, stored, "seed {seed} edge {i}");
                assert_eq!(byte_edges[i as usize].0, stored, "seed {seed} edge {i}");
            }
        }
    }

    /// Characters 0x20 to 0x22 are in order; 0x70, 0x90 and 0xb0 are found by the search.
    fn font_fixture(c: &mut Cpu, r: &mut Rng) {
        for (field, v) in [
            (font::GLYPH_COUNT, 6),
            (font::GLYPHS, GLYPHS),
            (
                font::FALLBACK,
                [0, GLYPHS + 5 * glyph::SIZE][r.next_u32() as usize % 2],
            ),
            (font::FIRST, 0x20),
            (font::LAST, 0x22),
        ] {
            put(c, FONT + field, v);
        }
        for (i, code) in [0x20, 0x21, 0x22, 0x70, 0x90, 0xb0].into_iter().enumerate() {
            let at = GLYPHS + glyph::SIZE * i as u32;
            c.bus.write16(at + glyph::CHARACTER, code);
            c.bus.write8(at + glyph::WIDTH, [6, 0xf0][i % 2] + i as u8);
            c.bus
                .write8(at + glyph::HEIGHT, [0xf1, 10][i % 2] + i as u8);
            for field in [glyph::ADVANCE, glyph::X_OFFSET, glyph::Y_OFFSET] {
                let v = (r.next_u32() % 40) as i8 - 12;
                c.bus.write8(at + field, v as u8);
            }
        }
        for i in 0..2 {
            let v = [0x3fa0_0001, 0xbfc0_0001, 0, 0x8000_0001][r.next_u32() as usize % 4];
            put(c, FONT + font::SHADOW + 4 * i, v);
        }
    }

    /// Empty texts, control codes, missing characters and the last one the font has. The
    /// rectangle can lie on the text, the glyphs and each word of the font that is read, and an
    /// event can change the text ahead.
    #[test]
    fn measure_text_boundary() {
        let texts: [&[u8]; 6] = [
            b"",
            b" ",
            b"\x01\x09\x1f",
            b"\x20\x21\x22\x70\x90\xb0",
            b"\x22\xb0\x80\xff\x23\x7f\x21",
            b"\xb0",
        ];
        let heads = [0x0039_1ff0, 0x0039_2048];
        compare(new_measure, 1024, (0, 0), &heads, &|c, seed| {
            let mut r = machine(c, GATE, seed, MEASURE_TEXT, 0);
            font_fixture(c, &mut r);
            let text = texts[r.next_u32() as usize % 6];
            for i in 0..0x20 {
                let b = text.get(i as usize).copied().unwrap_or(0);
                c.bus.write8(TEXT + i, b);
            }
            let rectangles = [
                0,
                0,
                RECTANGLE,
                RECTANGLE,
                TEXT,
                TEXT + 4,
                FONT + font::SHADOW,
                FONT + font::SHADOW - 8,
                FONT + font::SHADOW + 4,
                FONT + font::GLYPHS,
                GLYPHS - 8,
                GLYPHS + 8,
            ];
            c.g[A0][0] = (r.next_u32() as u64) << 32 | FONT as u64;
            c.g[A1][0] = (r.next_u32() as u64) << 32 | TEXT as u64;
            // The original tests all 64 bits of the rectangle's address.
            let above = (r.next_u32() as u64 % 3) << 32;
            c.g[A2][0] = above | rectangles[r.next_u32() as usize % 12] as u64;
            c.g[A3][0] = [0, 1, 1 << 32][r.next_u32() as usize % 3];
            let scales = [0x3f80_0000, 0x3f00_0001, 0xbf80_0000, 0, 1, 0x7f7f_ffff];
            c.f[12] = scales[r.next_u32() as usize % 6];
            c.f[13] = scales[r.next_u32() as usize % 6];
            if r.next_u32() % 4 == 0 {
                store_in_event(c, r.next_u32() % 3, TEXT, 0x2190_b070);
            }
        });
    }
}
