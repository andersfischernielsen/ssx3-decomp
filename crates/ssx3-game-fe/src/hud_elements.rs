//! The race HUD's layout elements: their colour, place, size and scale, and the sprite drawn there.
//!
//! An element is a record of the HUD layout files. The functions here answer into the caller's
//! memory, which can overlap the element.
//!
//! Each getter has an owned-result core (`elem_colour_value`, `elem_position_value`,
//! `elem_size_value`, `elem_scale_value`, `align_elem_position_value`) that typed callers use
//! without an out pointer; the adapters store the core's numbers, and fall back to storing number
//! by number when the answer lands on what it is made from.

use crate::abi::{arg, arg64, ret};
use crate::call::{Flow, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::object_calls::{Held, back_edge, call, enter, method};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::ui::read_texture_element;

/// HUD_DrawSprite called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_draw_sprite(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001f1190;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_draw_sprite)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
            x3 as u64,
            ssx3_ee_rt::cpu::sx(x4),
            ssx3_ee_rt::cpu::sx(x5),
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let texture = ssx3_ee_rt::cpu::sx(x1);
        let place = [
            x2,
            x3,
            ssx3_ee_rt::cpu::sx(x4) as u32,
            ssx3_ee_rt::cpu::sx(x5) as u32,
        ];
        enter(c, |c| {
            if texture == 0 {
                return Ok(());
            }
            draw_sprite(c, texture as u32, place)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001e_91a8, a_colour, "HUD_GetElemColor"),
    (0x001e_91f8, a_position, "HUD_GetElemPos"),
    (0x001e_9220, a_size, "HUD_GetElemSize"),
    (0x001e_9290, a_scale, "HUD_GetElemScale"),
    (0x001f_10f8, a_align_position, "HUD_AlignElemPos"),
    (0x001f_1190, a_draw_sprite, "HUD_DrawSprite"),
];

const ALIGN_X: u32 = 0x0021_e750;
const ALIGN_Y: u32 = 0x0021_e7a8;

mod element {
    /// Two signed 16-bit pixel positions.
    pub const POSITION: u32 = 0;
    /// Two signed 16-bit sizes; a negative one stands for the texture's.
    pub const SIZE: u32 = 4;
    pub const SCALE: u32 = 8;
    pub const COLOUR: u32 = 0x10;
}

mod renderer {
    /// `gp` minus this holds the renderer.
    pub const BELOW_GP: u32 = 0x854;
    pub const DRAW_STATE: u32 = 0xe84;
    pub const TABLE: u32 = 0x10d8;
    /// Method table offset.
    pub const DRAW_VERTICES: u32 = 0x238;
}

/// The draw state's image.
const DRAW_STATE_IMAGE: u32 = 0x10;

mod vertex {
    pub const SIZE: u32 = 0x30;
    /// Two texture coordinates and a 1.
    pub const TEXTURE: u32 = 0;
    pub const COLOUR: u32 = 0x10;
    pub const POSITION: u32 = 0x20;
}

/// The `cTextureElement` width (axis 0) or height (axis 1).
fn texture_size(c: &mut Cpu, texture: u32, axis: u32) -> FpuF32 {
    let (w, h) = read_texture_element(c, texture, |e| (e.width, e.height));
    FpuF32([w, h][axis as usize].to_bits())
}

/// Where the width and height lie in a `cTextureElement`.
const TEXTURE_SIZE: u32 = 4;

fn float(c: &mut Cpu, at: u32) -> FpuF32 {
    FpuF32(c.bus.read32(at))
}

fn put_float(c: &mut Cpu, at: u32, v: FpuF32) {
    c.sw(at, v.0 as u64);
}

/// The width of the HUD's virtual screen: the orthographic projection the
/// game sets for 2D (`SetOrtho(0, 0, 640, 480, ...)`, float bits).
pub const HUD_ORTHO_W: u32 = 0x4420_0000;

/// How far the race HUD's anchored elements slide toward the frame's edges
/// to sit where they did relative to them in the authored frame, in pixels
/// of the HUD's virtual screen (positions only, the elements keep their size
/// and their spacing: one delta per side). Elements in the left third slide
/// left, in the right third right, the middle stays.
///
/// The renderer squeezes the HUD space around its centre by the window's
/// squeeze (`ssx3_core::view::hud_squeeze`, from the window's size), so the
/// delta is half the width times `1 / squeeze - 1`: it follows the window as
/// it is resized, and is 0 when the layer fills it (4:3, headless, tests).
fn auto_edge(squeeze: f32, width: f32) -> f32 {
    if squeeze > 0.0 && squeeze < 1.0 {
        width / 2.0 * (1.0 / squeeze - 1.0)
    } else {
        0.0
    }
}

/// The delta for an `SSX3_HUD_EDGE` value ("HUD aspect" in F10):
/// unset is the window's edges ([`auto_edge`]), `16:9` the edges of a centred
/// 16:9 box, both clear of `safe`, the share of the window's width covered at
/// each side, but never further in than the authored HUD; `0` is the HUD as
/// authored (centred 4:3) and another number a fixed delta.
fn edge_for(value: &str, squeeze: f32, safe: f32, width: f32) -> f32 {
    let value = value.trim();
    if let Some(fixed) = value
        .parse::<f32>()
        .ok()
        .filter(|d| (0.0..=width / 2.0).contains(d))
    {
        return fixed;
    }
    let auto = auto_edge(squeeze, width);
    if auto == 0.0 {
        return 0.0;
    }
    // (The window's width is `width / squeeze` of the HUD's pixels.)
    let clear = (auto - safe * width / squeeze).max(0.0);
    if value == "16:9" {
        clear.min(auto_edge(0.75, width))
    } else {
        clear
    }
}

fn hud_edge(width: f32) -> f32 {
    edge_for(
        &ssx3_core::config::var("SSX3_HUD_EDGE").unwrap_or_default(),
        ssx3_core::view::hud_squeeze(),
        ssx3_core::view::safe_side(),
        width,
    )
}

/// `x` (in the HUD's virtual screen) slid toward the frame's edge by the race
/// HUD's edge delta (`hud_edge`): the left third slides left, the right third
/// right, the middle stays; `x` itself outside a race (and when the delta is
/// 0). Used by every race HUD element, in `HUD_GetElemPos` and by the ones
/// that draw outside the element system (the progress meter).
pub fn hud_slide_x(c: &Cpu, x: f32) -> f32 {
    let width = f32::from_bits(HUD_ORTHO_W);
    let edge = hud_edge(width);
    if edge <= 0.5
        || !ssx3_core::view::screen(|a| c.bus.ram_u32(a), c.g[GP][0] as u32)
            .full_course(ssx3_core::view::menu_aspect())
    {
        return x;
    }
    if x < width / 3.0 {
        x - edge
    } else if x > width * 2.0 / 3.0 {
        x + edge
    } else {
        x
    }
}

/// Copy floats one at a time: the two can overlap.
fn copy_floats(c: &mut Cpu, from: u32, to: u32, count: u32) {
    for at in (0..4 * count).step_by(4) {
        let v = float(c, from.wrapping_add(at));
        put_float(c, to.wrapping_add(at), v);
    }
}

/// The element's colour: four floats.
pub fn elem_colour_value(c: &mut Cpu, element: u32) -> [FpuF32; 4] {
    let at = element.wrapping_add(element::COLOUR);
    [0, 4, 8, 12].map(|i| float(c, at.wrapping_add(i)))
}

/// The element's scale: two floats.
pub fn elem_scale_value(c: &mut Cpu, element: u32) -> [FpuF32; 2] {
    let at = element.wrapping_add(element::SCALE);
    [0, 4].map(|i| float(c, at.wrapping_add(i)))
}

/// The element's position, `x` moved by the race HUD's edge.
pub fn elem_position_value(c: &mut Cpu, element: u32) -> [FpuF32; 2] {
    let at = element.wrapping_add(element::POSITION);
    let x = c.lh(at) as i32 as f32;
    let x = hud_slide_x(c, x);
    let y = c.lh(at.wrapping_add(2));
    [FpuF32::from_i32(x as i32), FpuF32::from_i32(y as i32)]
}

/// The element's size; in place of a negative one the texture's (0 without a texture).
pub fn elem_size_value(c: &mut Cpu, element: u32, texture: u32) -> [FpuF32; 2] {
    [0, 1].map(|i| {
        let own = c.lh(element.wrapping_add(element::SIZE + 2 * i)) as i32;
        if own < 0 && texture != 0 {
            texture_size(c, texture, i)
        } else {
            FpuF32::from_i32(own.max(0))
        }
    })
}

/// Where an element starts (x, y): `place` gives the position, size and scale numbers of an axis,
/// read when the axis is aligned (the second axis after the first call returned). With
/// `clear_unused` the argument registers the helpers do not take are zeroed; otherwise they keep
/// what the caller (the register-level `HUD_AlignElemPos`) had there.
pub fn align_elem_position_with(
    c: &mut Cpu,
    place: &mut dyn FnMut(&mut Cpu, u32) -> [FpuF32; 3],
    screen: u64,
    flags: u64,
    horizontal: u64,
    vertical: u64,
    clear_unused: bool,
    store: &mut dyn FnMut(&mut Cpu, u32, FpuF32),
) -> Result<[FpuF32; 2], Unwound> {
    let mut out = [FpuF32::ZERO; 2];
    for axis in 0..2u32 {
        let numbers = place(c, axis);
        for (i, v) in numbers.into_iter().enumerate() {
            c.f[12 + i] = v.0;
        }
        if clear_unused {
            // `a3` (and for the vertical helper `a2`) are not arguments.
            let (a2, a3) = if axis == 0 { (flags, 0) } else { (0, 0) };
            c.g[A2][0] = a2;
            c.g[A3][0] = a3;
        }
        if axis == 0 {
            call(c, ALIGN_X, &[screen, horizontal, flags])?;
        } else {
            call(c, ALIGN_Y, &[screen, vertical])?;
        }
        out[axis as usize] = FpuF32(c.f[0]);
        // The caller stores each axis before the next is loaded.
        store(c, axis, out[axis as usize]);
    }
    Ok(out)
}

/// Where an element with this position, size and scale starts (x, y).
#[allow(clippy::too_many_arguments)]
pub fn align_elem_position_value(
    c: &mut Cpu,
    position: [FpuF32; 2],
    size: [FpuF32; 2],
    scale: [FpuF32; 2],
    screen: u64,
    flags: u64,
    horizontal: u64,
    vertical: u64,
) -> Result<[FpuF32; 2], Unwound> {
    let mut place = |_: &mut Cpu, axis: u32| {
        let i = axis as usize;
        [position[i], size[i], scale[i]]
    };
    align_elem_position_with(
        c,
        &mut place,
        screen,
        flags,
        horizontal,
        vertical,
        true,
        &mut |_, _, _| {},
    )
}

fn overlaps(a: u32, alen: u32, b: u32, blen: u32) -> bool {
    a.wrapping_sub(b) < blen || b.wrapping_sub(a) < alen
}

/// Store the element's position, moved by the race HUD's edge, and answer its own `y`.
fn position(c: &mut Cpu, element: u32, out: u32) -> u64 {
    let at = element.wrapping_add(element::POSITION);
    let x = c.lh(at) as i32 as f32;
    let x = hud_slide_x(c, x);
    put_float(c, out, FpuF32::from_i32(x as i32));
    let y = c.lh(at.wrapping_add(2));
    put_float(c, out.wrapping_add(4), FpuF32::from_i32(y as i32));
    y
}

/// Store the element's size and answer its own height. In place of a negative one it takes the
/// texture's, or 0 without a texture.
fn size(c: &mut Cpu, element: u32, out: u32, texture: u64) -> u64 {
    let mut own = 0;
    for i in 0..2 {
        let to = out.wrapping_add(4 * i);
        own = c.lh(element.wrapping_add(element::SIZE + 2 * i));
        let own = own as i32;
        put_float(c, to, FpuF32::from_i32(own.max(0)));
        if own < 0 && texture != 0 {
            let v = texture_size(c, texture as u32, i);
            put_float(c, to, v);
        }
    }
    own
}

/// How `HUD_AlignElemPos` places an element: the screen's alignment object and flags, and which
/// edge or centre of the element is at its position.
struct Alignment {
    screen: u64,
    flags: u64,
    horizontal: u64,
    vertical: u64,
}

/// The guest addresses of a sprite's position, size, scale and colour.
type Place = [u32; 4];

/// Draw a texture from `position`, `size` times `scale` large. The renderer gets the four
/// vertices by address: they are lent guest memory at the bottom of the original's 0xe0-byte
/// frame, which keeps the word of each vertex nobody sets where the original had it.
fn draw_sprite(c: &mut Cpu, texture: u32, place: Place) -> Flow {
    lend(c, 0xe0, |c, vertices| {
        draw_sprite_at(c, texture, place, vertices)
    })
}

fn draw_sprite_at(
    c: &mut Cpu,
    texture: u32,
    [position, size, scale, colour]: Place,
    vertices: u32,
) -> Flow {
    let global = (c.g[GP][0] as u32).wrapping_sub(renderer::BELOW_GP);
    let renderer = c.bus.read32(global);
    let image = read_texture_element(c, texture, |e| e.source_shape as i64 as u64);
    let state = c.bus.read32(renderer.wrapping_add(renderer::DRAW_STATE));
    c.sh(state.wrapping_add(DRAW_STATE_IMAGE), image);

    // The original counts through the four vertices here without setting anything.
    for _ in 1..4 {
        back_edge(c, 0x001f_11c0);
    }
    let one = FpuF32::from_f32(1.0);
    let mut channel = |i: u32| {
        let v = float(c, colour.wrapping_add(4 * i)) * FpuF32::from_f32(128.0);
        v.to_i32() as u32
    };
    // The first number of the colour goes last.
    let colour = [channel(1), channel(2), channel(3), channel(0)];
    for i in 0..4 {
        let vertex = vertices + vertex::SIZE * i;
        for (at, v) in (0..).step_by(4).zip(colour) {
            c.sw(vertex + vertex::COLOUR + at, v as u64);
        }
        put_float(c, vertex + vertex::TEXTURE + 8, one);
        if i < 3 {
            back_edge(c, 0x001f_1238);
        }
    }

    let mut span = |axis: u32| {
        let at = 4 * axis;
        let start = float(c, position.wrapping_add(at));
        let size = float(c, size.wrapping_add(at));
        [start, start + size * float(c, scale.wrapping_add(at))]
    };
    let (x, y) = (span(0), span(1));
    // Read after the colour stores, as the old body does (a frame over the element sees them).
    let (u, v) = read_texture_element(c, texture, |e| {
        let f = |x: f32| FpuF32(x.to_bits());
        ([f(e.left), f(e.right)], [f(e.top), f(e.bottom)])
    });
    for i in 0..4 {
        let vertex = vertices + vertex::SIZE * i;
        let (column, row) = (i as usize % 2, i as usize / 2);
        put_float(c, vertex + vertex::TEXTURE, u[column]);
        put_float(c, vertex + vertex::TEXTURE + 4, v[row]);
        let place = [x[column], y[row], FpuF32::ZERO, one];
        for (at, v) in (0..).step_by(4).zip(place) {
            put_float(c, vertex + vertex::POSITION + at, v);
        }
    }

    let renderer = c.bus.read32(global);
    let table = c.bus.read32(renderer.wrapping_add(renderer::TABLE));
    let args = [4, sx(vertices), 0, sx(renderer)];
    let slot = renderer::DRAW_VERTICES;
    method(c, renderer, table, slot, Held::Function, &args)?;
    Ok(())
}

// An answer that lands on what it is made from is written number by number, as the original
// does (the later numbers are read after the earlier ones are stored).
fn a_colour(c: &mut Cpu) {
    let (element, out) = (arg(c, 0), arg(c, 1));
    if overlaps(out, 16, element.wrapping_add(element::COLOUR), 16) {
        copy_floats(c, element.wrapping_add(element::COLOUR), out, 4);
    } else {
        let v = elem_colour_value(c, element);
        for (i, v) in v.into_iter().enumerate() {
            put_float(c, out.wrapping_add(4 * i as u32), v);
        }
    }
    ret(c);
}

fn a_scale(c: &mut Cpu) {
    let (element, out) = (arg(c, 0), arg(c, 1));
    if overlaps(out, 8, element.wrapping_add(element::SCALE), 8) {
        copy_floats(c, element.wrapping_add(element::SCALE), out, 2);
    } else {
        let v = elem_scale_value(c, element);
        for (i, v) in v.into_iter().enumerate() {
            put_float(c, out.wrapping_add(4 * i as u32), v);
        }
    }
    ret(c);
}

// These two leave the last number they read in `v0`, as the original does.
fn a_position(c: &mut Cpu) {
    let (element, out) = (arg(c, 0), arg(c, 1));
    if overlaps(out, 8, element, 4) {
        c.g[V0][0] = position(c, element, out);
    } else {
        let v = elem_position_value(c, element);
        for (i, v) in v.into_iter().enumerate() {
            put_float(c, out.wrapping_add(4 * i as u32), v);
        }
        c.g[V0][0] = c.lh(element.wrapping_add(element::POSITION + 2));
    }
    ret(c);
}

fn a_size(c: &mut Cpu) {
    let (element, out, texture) = (arg(c, 0), arg(c, 1), arg64(c, 2));
    let from_texture =
        texture != 0 && overlaps(out, 8, (texture as u32).wrapping_add(TEXTURE_SIZE), 8);
    if overlaps(out, 8, element.wrapping_add(element::SIZE), 4) || from_texture {
        c.g[V0][0] = size(c, element, out, texture);
    } else {
        let t = if texture != 0 { texture as u32 } else { 0 };
        let v = elem_size_value(c, element, t);
        for (i, v) in v.into_iter().enumerate() {
            put_float(c, out.wrapping_add(4 * i as u32), v);
        }
        c.g[V0][0] = c.lh(element.wrapping_add(element::SIZE + 2));
    }
    ret(c);
}

fn a_align_position(c: &mut Cpu) {
    let out = arg(c, 1);
    let place = [arg(c, 2), arg(c, 3), c.g[T0][0] as u32];
    let how = Alignment {
        screen: arg64(c, 0),
        flags: c.g[T3][0],
        horizontal: c.g[T1][0],
        vertical: c.g[T2][0],
    };
    enter(c, |c| {
        let mut numbers =
            |c: &mut Cpu, axis: u32| place.map(|pair| float(c, pair.wrapping_add(4 * axis)));
        // Each axis is stored before the next one's numbers are read: the answer can land on them.
        let mut store =
            |c: &mut Cpu, axis: u32, v: FpuF32| put_float(c, out.wrapping_add(4 * axis), v);
        align_elem_position_with(
            c,
            &mut numbers,
            how.screen,
            how.flags,
            how.horizontal,
            how.vertical,
            false,
            &mut store,
        )?;
        Ok(())
    });
}

fn a_draw_sprite(c: &mut Cpu) {
    let texture = arg64(c, 1);
    let place = [
        arg(c, 2),
        arg(c, 3),
        ssx3_game_base::abi::arg64(c, 4) as u32,
        ssx3_game_base::abi::arg64(c, 5) as u32,
    ];
    enter(c, |c| {
        if texture == 0 {
            return Ok(());
        }
        draw_sprite(c, texture as u32, place)
    });
}

#[cfg(test)]
mod edge_tests {
    /// The automatic HUD edge delta undoes the renderer's squeeze: an element
    /// at the left edge lands on it again at any window shape.
    #[test]
    fn hud_auto_edge_undoes_the_squeeze() {
        let w = f32::from_bits(super::HUD_ORTHO_W);
        assert_eq!(super::auto_edge(1.0, w), 0.0);
        assert_eq!(super::auto_edge(0.0, w), 0.0);
        for aspect in [960.0f32 / 672.0, 16.0 / 9.0, 21.0 / 9.0, 32.0 / 9.0] {
            let squeeze = ((4.0f32 / 3.0) / aspect).min(1.0);
            let edge = super::auto_edge(squeeze, w);
            // x = 0 slid left by `edge`, then squeezed around the centre.
            let on_screen = w / 2.0 + (0.0 - edge - w / 2.0) * squeeze;
            assert!(on_screen.abs() < 1e-3, "aspect {aspect}: {on_screen}");
        }
    }

    /// Where each `SSX3_HUD_EDGE` value puts the HUD's left edge, as a share
    /// of the window's width.
    #[test]
    fn hud_position_values() {
        let w = f32::from_bits(super::HUD_ORTHO_W);
        let left = |value: &str, aspect: f32, safe: f32| {
            let squeeze = ((4.0f32 / 3.0) / aspect).min(1.0);
            0.5 - (0.5 + super::edge_for(value, squeeze, safe, w) / w) * squeeze
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a} is not {b}");
        let (wide, hd) = (21.0 / 9.0, 16.0 / 9.0);
        for aspect in [hd, wide] {
            near(left("", aspect, 0.0), 0.0);
            near(left("wide", aspect, 0.0), 0.0);
            // The covered side is kept clear of.
            near(left("", aspect, 0.05), 0.05);
            // Never further in than the authored 4:3 HUD.
            let authored = (1.0 - (4.0 / 3.0) / aspect) / 2.0;
            near(left("0", aspect, 0.0), authored);
            near(left("", aspect, 0.5), authored);
        }
        // A centred 16:9 box, unless more than that is covered.
        near(left("16:9", hd, 0.0), 0.0);
        near(left("16:9", wide, 0.0), (1.0 - hd / wide) / 2.0);
        near(left("16:9", wide, 0.05), (1.0 - hd / wide) / 2.0);
        near(left("16:9", hd, 0.05), 0.05);
        // A 4:3 window shows the HUD as authored.
        for value in ["", "16:9", "0"] {
            near(left(value, 4.0 / 3.0, 0.05), 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::GAME_GP;
    use crate::difftest::fakes::{FAKE, fall_back, hook};
    use ssx3_core::view::{MenuAspect, set_hud_squeeze, set_menu_aspect};
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::{journaled, scripted_callees};

    mod texture {
        pub const SIZE: u32 = super::TEXTURE_SIZE;
    }

    scripted_callees! { arm:
        quiet align_x = s05::OVERRIDE_0021E750, f_0021e750__generated;
        quiet align_y = s05::OVERRIDE_0021E7A8, f_0021e7a8__generated;
    }

    /// `a0` to `a3` and the scale in `f14` at each align call. The oracle compares neither the
    /// upper half of an argument nor `f14`.
    const LANES: u32 = BASE + 0x1400;

    fn log_lanes(c: &mut Cpu) {
        if gated(c, GATE) {
            let at = LANES + 0x28 * calls_made(c);
            for (i, lane) in [A0, A1, A2, A3].into_iter().enumerate() {
                let v = c.g[lane][0];
                c.bus.write64(at + 8 * i as u32, v);
            }
            let scale = c.f[14];
            put(c, at + 0x20, scale);
        }
    }

    fn align_x_with_lanes(c: &mut Cpu) {
        log_lanes(c);
        fall_back(c);
    }

    fn align_y_with_lanes(c: &mut Cpu) {
        log_lanes(c);
        fall_back(c);
    }

    fn arm_with_lanes() {
        arm();
        let slot = 0x0021_e750;
        hook(slot, align_x_with_lanes);
        let slot = 0x0021_e7a8;
        hook(slot, align_y_with_lanes);
    }

    const ELEMENT: u32 = BASE + 0x1000;
    const OUT: u32 = BASE + 0x1100;
    const TEXTURE: u32 = BASE + 0x1200;
    const PLACE: u32 = BASE + 0x1300;
    const RENDERERS: [u32; 2] = [BASE + 0x4000, BASE + 0x6000];
    const TABLES: [u32; 2] = [BASE + 0x2000, BASE + 0x2800];
    const STATE: u32 = BASE + 0x3000;
    /// The vertices the renderer got.
    const DRAWN: u32 = BASE + 0x3800;

    journaled!(
        old_colour,
        new_colour,
        s04::f_001e91a8__generated,
        a_colour,
        V0
    );
    journaled!(
        old_position,
        new_position,
        s04::f_001e91f8__generated,
        a_position,
        V0
    );
    journaled!(old_size, new_size, s04::f_001e9220__generated, a_size, V0);
    journaled!(
        old_scale,
        new_scale,
        s04::f_001e9290__generated,
        a_scale,
        V0
    );
    journaled!(
        old_align,
        new_align,
        s04::f_001f10f8__generated,
        a_align_position,
        V0
    );
    journaled!(
        old_draw_body,
        new_draw_body,
        s04::f_001f1190__generated,
        a_draw_sprite,
        V0
    );

    /// An element whose answer goes elsewhere, or over any part of the element itself.
    fn element_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = machine(c, GATE, seed, entry, 0);
        for at in (0..0x24).step_by(4) {
            let v = r.edge_f32();
            put(c, ELEMENT + at, v);
        }
        for i in 0..4 {
            let v = [0, 1, 0xffff, 0x8000, 0x7fff, 639][r.next_u32() as usize % 6];
            c.bus.write16(ELEMENT + 2 * i, v);
        }
        for i in 0..2 {
            let v = r.edge_f32();
            put(c, TEXTURE + texture::SIZE + 4 * i, v);
        }
        let out = match seed % 4 {
            0 => ELEMENT + 4 * (seed / 4 % 9) - 8,
            1 => TEXTURE + 4 * (seed / 4 % 3),
            _ => OUT,
        };
        c.g[A0][0] = (r.next_u32() as u64) << 32 | ELEMENT as u64;
        c.g[A1][0] = (r.next_u32() as u64) << 32 | out as u64;
    }

    fn check_element(new: GuestFn, entry: u32) {
        compare(new, 256, (0, 0), &[], &|c, seed| {
            element_fixture(c, seed, entry);
            c.g[A2][0] = [0, TEXTURE as u64, 1 << 32][seed as usize / 5 % 3];
        });
    }

    #[test]
    fn element_colour_boundary() {
        check_element(new_colour, 0x001e_91a8);
    }

    #[test]
    fn element_position_boundary() {
        check_element(new_position, 0x001e_91f8);
    }

    #[test]
    fn element_size_boundary() {
        check_element(new_size, 0x001e_9220);
    }

    #[test]
    fn element_scale_boundary() {
        check_element(new_scale, 0x001e_9290);
    }

    /// Each core answers the numbers its adapter stores (no overlap).
    #[test]
    fn element_cores_match_their_adapters() {
        for seed in 0..32u32 {
            let mut c = crate::difftest::fresh();
            c.g[GP][0] = GAME_GP as u64;
            let mut r = machine(&mut c, GATE, seed, 0x001e_91a8, 0);
            for at in (0..0x24).step_by(4) {
                let v = r.edge_f32();
                put(&mut c, ELEMENT + at, v);
            }
            for i in 0..4 {
                let v = [0, 1, 0xffff, 0x8000, 0x7fff, 639][r.next_u32() as usize % 6];
                c.bus.write16(ELEMENT + 2 * i, v);
            }
            for i in 0..2 {
                let v = r.edge_f32();
                put(&mut c, TEXTURE + texture::SIZE + 4 * i, v);
            }
            let bytes = |c: &mut Cpu, n: u32| {
                (0..n)
                    .map(|i| c.bus.read32(OUT + 4 * i))
                    .collect::<Vec<_>>()
            };
            let words = |v: &[FpuF32]| v.iter().map(|f| f.0).collect::<Vec<_>>();
            c.g[A0][0] = ELEMENT as u64;
            c.g[A1][0] = OUT as u64;
            a_colour(&mut c);
            let adapter = bytes(&mut c, 4);
            assert_eq!(words(&elem_colour_value(&mut c, ELEMENT)), adapter);
            a_scale(&mut c);
            let adapter = bytes(&mut c, 2);
            assert_eq!(words(&elem_scale_value(&mut c, ELEMENT)), adapter);
            a_position(&mut c);
            let adapter = bytes(&mut c, 2);
            assert_eq!(words(&elem_position_value(&mut c, ELEMENT)), adapter);
            for texture in [0, TEXTURE] {
                c.g[A2][0] = texture as u64;
                a_size(&mut c);
                let adapter = bytes(&mut c, 2);
                assert_eq!(words(&elem_size_value(&mut c, ELEMENT, texture)), adapter);
            }
        }
    }

    /// The alignment core answers the numbers the adapter stores.
    #[test]
    fn align_core_matches_its_adapter() {
        for seed in 0..24u32 {
            let run = |adapter: bool| {
                let mut c = crate::difftest::fresh();
                let mut r = machine(&mut c, GATE, seed, 0x001f_10f8, 0);
                arm();
                for at in (0..0x60).step_by(4) {
                    let v = r.edge_f32();
                    put(&mut c, PLACE + at, v);
                }
                c.g[A0][0] = (BASE + 0x1500) as u64;
                c.g[A1][0] = OUT as u64;
                c.g[A2][0] = PLACE as u64;
                c.g[A3][0] = (PLACE + 0x20) as u64;
                c.g[T0][0] = (PLACE + 0x40) as u64;
                c.g[T1][0] = (seed % 3) as u64;
                c.g[T2][0] = (seed % 5) as u64;
                c.g[T3][0] = (seed % 2) as u64;
                if adapter {
                    a_align_position(&mut c);
                    [c.bus.read32(OUT), c.bus.read32(OUT + 4)]
                } else {
                    let pair = |c: &mut Cpu, at: u32| [float(c, at), float(c, at + 4)];
                    let (p, s, k) = (
                        pair(&mut c, PLACE),
                        pair(&mut c, PLACE + 0x20),
                        pair(&mut c, PLACE + 0x40),
                    );
                    let v = align_elem_position_value(
                        &mut c,
                        p,
                        s,
                        k,
                        (BASE + 0x1500) as u64,
                        (seed % 2) as u64,
                        (seed % 3) as u64,
                        (seed % 5) as u64,
                    )
                    .unwrap();
                    v.map(|f| f.0)
                }
            };
            assert_eq!(run(true), run(false), "seed {seed}");
        }
    }

    /// The race HUD's edge moves `x` in the outer thirds of the screen, during a race only.
    #[test]
    fn element_position_with_the_hud_edge() {
        // The settings and the window are the process's own, and the environment wins over them:
        // a child process without the variable.
        const CHILD: &str = "SSX3_HUD_EDGE_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let module = module_path!().split_once("::").unwrap().1;
            let name = format!("{module}::element_position_with_the_hud_edge");
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([name.as_str(), "--exact", "--nocapture"])
                .env_remove("SSX3_HUD_EDGE")
                .env(CHILD, "1")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && text.contains("1 passed"), "{text}");
            return;
        }
        let run = |x: i16, module: u32, paused: u32| {
            let mut c = crate::difftest::fresh();
            c.g[GP][0] = GAME_GP as u64;
            put(&mut c, GAME_GP + 0x2a74, BASE + 0x1400);
            put(&mut c, BASE + 0x1400, BASE + 0x1500);
            put(&mut c, BASE + 0x1500, module);
            put(&mut c, GAME_GP - 0x6a0, paused);
            c.bus.write16(ELEMENT, x as u16);
            c.bus.write16(ELEMENT + 2, (-7i16) as u16);
            c.g[A0][0] = ELEMENT as u64;
            c.g[A1][0] = OUT as u64;
            a_position(&mut c);
            assert_eq!(f32::from_bits(c.bus.read32(OUT + 4)), -7.0);
            assert_eq!(c.g[V0][0], -7i64 as u64);
            f32::from_bits(c.bus.read32(OUT))
        };
        const RACE: u32 = 0x0047_d110;
        let set = |v: &str| ssx3_core::config::set_default("SSX3_HUD_EDGE", v);
        set("40.75");
        let moves = [
            (-3, -43.0),
            (0, -40.0),
            (213, 172.0),
            (214, 214.0),
            (426, 426.0),
            (427, 467.0),
            (639, 679.0),
        ];
        for (x, want) in moves {
            assert_eq!(run(x, RACE, 0), want, "{x} in a race");
            assert_eq!(run(x, RACE + 8, 0), x as f32, "{x} in the menus");
            assert_eq!(run(x, RACE, 1), x as f32, "{x} paused");
        }
        set_menu_aspect(MenuAspect::Dynamic);
        assert_eq!(
            run(0, RACE, 1),
            -40.0,
            "paused, with the menus filling the window"
        );
        set_menu_aspect(MenuAspect::Fill);
        set("0");
        for (x, _) in moves {
            assert_eq!(run(x, RACE, 0), x as f32, "{x} with the edge off");
        }
        // Without the setting the edge follows the window.
        set("");
        assert_eq!(run(0, RACE, 0), 0.0);
        set_hud_squeeze(0.75);
        assert_eq!(run(0, RACE, 0), -106.0);
        set_hud_squeeze(1.0);
    }

    /// The answer can go over the numbers the second call takes.
    #[test]
    fn align_position_boundary() {
        compare(new_align, 160, (2, 0), &[], &|c, seed| {
            let mut r = machine(c, GATE, seed, 0x001f_10f8, 2);
            arm_with_lanes();
            for at in (0..0x60).step_by(4) {
                let v = r.edge_f32();
                put(c, PLACE + at, v);
            }
            for (i, lane) in [A2, A3, T0].into_iter().enumerate() {
                c.g[lane][0] = (r.next_u32() as u64) << 32 | (PLACE + 0x20 * i as u32) as u64;
            }
            let out = match seed % 8 {
                i @ 0..=2 => PLACE + 0x20 * i + 4,
                _ => OUT,
            };
            c.g[A1][0] = out as u64;
            if seed % 5 == 0 {
                store_in_call(c, 0, PLACE + 0x20 * (seed / 5 % 3) + 4, 0x4120_0000);
            }
        });
    }

    fn keeps_vertices(c: &mut Cpu, target: u32) {
        let from = c.g[A2][0] as u32;
        for at in (0..4 * vertex::SIZE).step_by(4) {
            // The original never sets the fourth word of a vertex.
            if at % vertex::SIZE != 0xc {
                let v = c.bus.read32(from + at);
                put(c, DRAWN + at, v);
            }
        }
        quiet(c, target);
    }

    /// The kit logs `t0` to `t3` at the call. The last three are the original's temporaries; the
    /// installed method (0x379860) takes `a0` to `a2`.
    fn forget_temporaries(c: &mut Cpu) {
        for i in 1..4 {
            c.bus.write64(BASE + 0x200 + 8 * i, 0);
        }
    }

    fn new_draw(c: &mut Cpu) {
        new_draw_body(c);
        forget_temporaries(c);
    }

    /// With and without a texture. An event can change the renderer and each number that is
    /// read after it.
    #[test]
    fn draw_sprite_boundary() {
        let heads = [0x001f_11c0, 0x001f_1238];
        compare(new_draw, 384, (1, 0), &heads, &|c, seed| {
            let mut r = machine(c, GATE, seed, 0x001f_1190, 1);
            c.hooks.miss = keeps_vertices;
            let global = GAME_GP - renderer::BELOW_GP;
            put(c, global, RENDERERS[0]);
            for i in 0..2 {
                put(
                    c,
                    RENDERERS[i] + renderer::DRAW_STATE,
                    STATE + 0x100 * i as u32,
                );
                put(c, RENDERERS[i] + renderer::TABLE, TABLES[i]);
                let entry = TABLES[i] + renderer::DRAW_VERTICES;
                put(c, entry, [0x18, 0xffe0][i]);
                put(c, entry + 4, FAKE + 0x100 * i as u32);
            }
            for at in (0..0x80).step_by(4) {
                let v = r.edge_f32();
                put(c, PLACE + at, v);
                let v = r.next_u32();
                put(c, TEXTURE + at, v);
            }
            for (i, lane) in [A2, A3, T0, T1].into_iter().enumerate() {
                c.g[lane][0] = (r.next_u32() as u64) << 32 | (PLACE + 0x20 * i as u32) as u64;
            }
            c.g[A1][0] = match seed % 16 {
                0 => 0,
                // The original tests all 64 bits.
                1 => 1 << 32,
                _ => (r.next_u32() as u64) << 32 | TEXTURE as u64,
            };
            let event = r.next_u32() % 6;
            match r.next_u32() % 4 {
                0 => store_in_event(c, event, global, RENDERERS[1]),
                1 => {
                    let at = PLACE + 0x20 * (r.next_u32() % 4) + 4 * (r.next_u32() % 4);
                    store_in_event(c, event, at, 0x4120_0000);
                }
                2 => store_in_event(c, event, TEXTURE + 4 * (r.next_u32() % 7), 0x3f00_0000),
                _ => (),
            }
        });
    }
}
