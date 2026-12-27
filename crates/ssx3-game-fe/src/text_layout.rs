//! Font bounds and the ordinary newlib sprintf ABI.

use crate::abi;
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A2, A3, SP, T0, T1, T2, T3, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{Font, read_font};

mod glyph {
    pub const SIZE: u32 = 12;
    pub const CHARACTER: u32 = 0;
    pub const WIDTH: u32 = 2;
    pub const HEIGHT: u32 = 3;
    pub const ADVANCE: u32 = 8;
    pub const X_OFFSET: u32 = 9;
    pub const Y_OFFSET: u32 = 10;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextRectangle {
    pub x0: FpuF32,
    pub y0: FpuF32,
    pub x1: FpuF32,
    pub y1: FpuF32,
}

#[derive(Clone, Copy)]
enum Edge {
    X0,
    Y0,
    X1,
    Y1,
}

impl Edge {
    fn offset(self) -> u32 {
        match self {
            Self::X0 => 0,
            Self::Y0 => 4,
            Self::X1 => 8,
            Self::Y1 => 12,
        }
    }
}

trait RectangleSink {
    fn read(&self, c: &mut Cpu, edge: Edge) -> FpuF32;
    fn write(&mut self, c: &mut Cpu, edge: Edge, value: FpuF32);
}

impl RectangleSink for TextRectangle {
    fn read(&self, _c: &mut Cpu, edge: Edge) -> FpuF32 {
        match edge {
            Edge::X0 => self.x0,
            Edge::Y0 => self.y0,
            Edge::X1 => self.x1,
            Edge::Y1 => self.y1,
        }
    }

    fn write(&mut self, _c: &mut Cpu, edge: Edge, value: FpuF32) {
        match edge {
            Edge::X0 => self.x0 = value,
            Edge::Y0 => self.y0 = value,
            Edge::X1 => self.x1 = value,
            Edge::Y1 => self.y1 = value,
        }
    }
}

struct GuestRectangle(u32);

impl RectangleSink for GuestRectangle {
    fn read(&self, c: &mut Cpu, edge: Edge) -> FpuF32 {
        FpuF32(c.lw(self.0.wrapping_add(edge.offset())) as u32)
    }

    fn write(&mut self, c: &mut Cpu, edge: Edge, value: FpuF32) {
        c.sw(self.0.wrapping_add(edge.offset()), value.0 as u64);
    }
}

/// A field of the font at `font` (the typed font, or the guest bytes of a fixture's), as a
/// register word (`lw`: sign-extended).
fn font_word(c: &mut Cpu, font: u32, field: impl FnOnce(&Font) -> i32) -> u64 {
    read_font(c, font, |f| field(f) as i64 as u64)
}

/// A shadow offset component of the font at `font`.
fn font_shadow(c: &mut Cpu, font: u32, field: impl FnOnce(&Font) -> f32) -> FpuF32 {
    read_font(c, font, |f| FpuF32::from_f32(field(f)))
}

/// Measure a UTF-16 guest string without allocating a guest output rectangle.
pub fn font_measure_text_w(
    c: &mut Cpu,
    font: u32,
    text: u32,
    monospaced: bool,
    scale_x: FpuF32,
    scale_y: FpuF32,
) -> TextRectangle {
    let mut rectangle = TextRectangle::default();
    measure_into(c, font, text, monospaced, scale_x, scale_y, &mut rectangle);
    rectangle
}

fn measure_into(
    c: &mut Cpu,
    font: u32,
    mut text: u32,
    monospaced: bool,
    scale_x: FpuF32,
    scale_y: FpuF32,
    rectangle: &mut impl RectangleSink,
) -> FpuF32 {
    for edge in [Edge::X0, Edge::Y0, Edge::X1, Edge::Y1] {
        rectangle.write(c, edge, FpuF32::ZERO);
    }
    let mut x = rectangle.read(c, Edge::X0);
    let y = x;
    while c.lhu(text) != 0 {
        let character = c.lhu(text);
        let first = font_word(c, font, |f| f.first_code);
        let next = text.wrapping_add(2);
        let found = if (character as i64) < (first as i64) {
            0
        } else {
            let last = font_word(c, font, |f| f.last_linear_code);
            if (last as i64) >= (character as i64) {
                let table = read_font(c, font, |f| f.glyphs);
                table
                    .wrapping_add((character as u32).wrapping_mul(glyph::SIZE))
                    .wrapping_sub((first as u32).wrapping_mul(glyph::SIZE))
            } else {
                let mut lower = (last as u32).wrapping_sub(first as u32) as i32;
                let mut upper = font_word(c, font, |f| f.num_glyphs) as i64;
                let table = read_font(c, font, |f| f.glyphs);
                loop {
                    let middle = (lower as u32).wrapping_add(upper as u32) as i32 >> 1;
                    let candidate = table.wrapping_add((middle as u32).wrapping_mul(glyph::SIZE));
                    let code = c.lhu(candidate.wrapping_add(glyph::CHARACTER));
                    if character == code {
                        break candidate;
                    }
                    if (character as i64) < (code as i64) {
                        upper = middle as i64;
                    } else {
                        lower = middle.wrapping_add(1);
                    }
                    if lower as i64 >= upper {
                        break read_font(c, font, |f| f.missing_glyph);
                    }
                }
            }
        };
        if found != 0 {
            let x_offset = FpuF32::from_i32(c.lb(found.wrapping_add(glyph::X_OFFSET)) as i32);
            let x0 = rectangle.read(c, Edge::X0);
            let advance = FpuF32::from_i32(c.lb(found.wrapping_add(glyph::ADVANCE)) as i32);
            let y0 = rectangle.read(c, Edge::Y0);
            let y1 = rectangle.read(c, Edge::Y1);
            let left = x_offset * scale_x;
            let advance = advance * scale_x;
            rectangle.write(c, Edge::X0, (x + left).min(x0));

            let y_offset = FpuF32::from_i32(c.lb(found.wrapping_add(glyph::Y_OFFSET)) as i32);
            rectangle.write(c, Edge::Y0, (y + y_offset * scale_y).min(y0));

            let y_offset = c.lb(found.wrapping_add(glyph::Y_OFFSET)) as u32;
            let height = c.lbu(found.wrapping_add(glyph::HEIGHT)) as u32;
            let bottom = FpuF32::from_i32(y_offset.wrapping_add(height) as i32);
            rectangle.write(c, Edge::Y1, (y + bottom * scale_y).max(y1));

            let (right, x1, next_x) = if monospaced {
                let next_x = x + advance;
                let x1 = rectangle.read(c, Edge::X1);
                (next_x, x1, next_x)
            } else {
                let width = c.lbu(found.wrapping_add(glyph::WIDTH)) as u32;
                let next_x = x + advance;
                let x_offset = c.lb(found.wrapping_add(glyph::X_OFFSET)) as u32;
                let x1 = rectangle.read(c, Edge::X1);
                let right = FpuF32::from_i32(x_offset.wrapping_add(width) as i32);
                (x + right * scale_x, x1, next_x)
            };
            rectangle.write(c, Edge::X1, right.max(x1));
            x = next_x;
        }
        text = next;
    }

    let x1 = rectangle.read(c, Edge::X1);
    let y1 = rectangle.read(c, Edge::Y1);
    let x0 = rectangle.read(c, Edge::X0);
    let y0 = rectangle.read(c, Edge::Y0);
    let width = x1 + x0;
    let height = y1 + y0;
    rectangle.write(c, Edge::X1, width);
    rectangle.write(c, Edge::Y1, height);
    let shadow_x = font_shadow(c, font, |f| f.shadow_offset[0]);
    let width = if shadow_x.lt(FpuF32::ZERO) {
        rectangle.write(c, Edge::X0, x0 - shadow_x);
        let shadow_x = font_shadow(c, font, |f| f.shadow_offset[0]);
        width - shadow_x
    } else {
        width + shadow_x
    };
    rectangle.write(c, Edge::X1, width);
    let shadow_y = font_shadow(c, font, |f| f.shadow_offset[1]);
    if shadow_y.lt(FpuF32::ZERO) {
        let y0 = rectangle.read(c, Edge::Y0);
        let height = rectangle.read(c, Edge::Y1);
        rectangle.write(c, Edge::Y0, y0 - shadow_y);
        let shadow_y = font_shadow(c, font, |f| f.shadow_offset[1]);
        rectangle.write(c, Edge::Y1, height - shadow_y);
    } else {
        let height = rectangle.read(c, Edge::Y1);
        rectangle.write(c, Edge::Y1, height + shadow_y);
    }
    rectangle.read(c, Edge::X1)
}

fn font_measure_text_w_a(c: &mut Cpu) {
    let font = abi::arg(c, 0);
    let text = abi::arg(c, 1);
    let output = abi::arg64(c, 2);
    let monospaced = abi::arg64(c, 3) != 0;
    let scale_x = abi::farg(c, 0);
    let scale_y = abi::farg(c, 1);
    let result = if output == 0 {
        font_measure_text_w(c, font, text, monospaced, scale_x, scale_y).x1
    } else {
        measure_into(
            c,
            font,
            text,
            monospaced,
            scale_x,
            scale_y,
            &mut GuestRectangle(output as u32),
        )
    };
    abi::set_fret(c, result);
    abi::ret(c);
}

/// The ordinary sprintf wrapper's register arguments. Integer words are a2, a3, t0..t3; the
/// floating words (f12, f14, f16, f18) are carried for the callers but never read: the engine
/// takes a double from its integer slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SprintfArguments {
    pub integer: [u64; 6],
    pub floating: [FpuF32; 4],
}

/// `sprintf(destination, format, ...)` (0x417828) over the native printf engine
/// (`ssx3_game_sys::printf`): the output and its NUL are stored at `destination`, the result is
/// the old body's `v0` (sign-extended). Arguments beyond the six register words are read from
/// the caller's argument area at `sp`, as the old body's va_list continued there. Not
/// reproduced: the stack `FILE` and va_list spill below `sp`.
pub fn sprintf(
    c: &mut Cpu,
    destination: u32,
    format: u64,
    arguments: SprintfArguments,
) -> Result<u64, Unwound> {
    let caller_stack = c.g[SP][0] as u32;
    let result = ssx3_game_sys::printf::sprintf_entry(
        c,
        destination,
        format as u32,
        &arguments.integer,
        caller_stack,
    );
    Ok(sx(result))
}

fn sprintf_a(c: &mut Cpu) {
    let destination = abi::arg(c, 0);
    let format = abi::arg64(c, 1);
    let arguments = SprintfArguments {
        integer: [A2, A3, T0, T1, T2, T3].map(|register| c.g[register][0]),
        ..Default::default()
    };
    if let Ok(result) = sprintf(c, destination, format, arguments) {
        c.g[V0][0] = result;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_21f0, font_measure_text_w_a, "Font_MeasureTextW"),
    (0x0041_7828, sprintf_a, "sprintf"),
];

#[cfg(test)]
mod tests {
    use super::*;

    mod font {
        pub const GLYPH_COUNT: u32 = 0;
        pub const GLYPHS: u32 = 4;
        pub const FALLBACK_GLYPH: u32 = 8;
        pub const FIRST_DIRECT: u32 = 0x0c;
        pub const LAST_DIRECT: u32 = 0x10;
        pub const SHADOW_X: u32 = 0x28;
        pub const SHADOW_Y: u32 = 0x2c;
    }
    use crate::difftest::{self, DATA, Rng, fakes, ram_diff_skipping, vectors};
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA};

    const GATE: u32 = DATA + 0x3f060;
    const MAGIC: u32 = 0x6e12_000d;
    const FONT: u32 = DATA + 0xa0000;
    const GLYPHS: u32 = DATA + 0xa0100;
    const TEXT: u32 = DATA + 0xa0800;
    const RECTANGLE: u32 = DATA + 0xa1000;
    const RESULT: u32 = DATA + 0xa2000;

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, 0x6e12_000d_0000_0000 | entry as u64, 0);
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
    }

    fn old_measure(c: &mut Cpu) {
        ssx3_ee::s12::f_003921f0__generated(c);
        c.bus.write32(RESULT, c.f[0]);
    }

    fn new_measure(c: &mut Cpu) {
        font_measure_text_w_a(c);
        c.bus.write32(RESULT, c.f[0]);
    }

    // Empty and mixed strings; below-range, direct, searched and missing glyphs, with and
    // without fallback; both flags and shadow signs; positive, negative, zero, denormal and
    // saturating scales. Outputs alias the text, glyphs, lookup fields and both shadow words.
    #[test]
    fn font_measure_text_w_boundary() {
        fakes::boundary_mapped(
            old_measure,
            new_measure,
            240,
            &|c, seed| {
                setup(c, seed, 0x0039_21f0);
                for offset in 0..0x100 {
                    c.bus.write8(FONT + offset, 0);
                    c.bus.write8(GLYPHS + offset, 0);
                    c.bus.write8(TEXT + offset, 0);
                }
                c.bus.write32(FONT + font::GLYPH_COUNT, 6);
                c.bus.write32(FONT + font::GLYPHS, GLYPHS);
                c.bus.write32(
                    FONT + font::FALLBACK_GLYPH,
                    if seed / 10 % 2 == 0 {
                        0
                    } else {
                        GLYPHS + 5 * glyph::SIZE
                    },
                );
                c.bus.write32(FONT + font::FIRST_DIRECT, 0x40);
                c.bus.write32(FONT + font::LAST_DIRECT, 0x42);
                for (i, code) in [0x40, 0x41, 0x42, 0x70, 0x90, 0xb0].into_iter().enumerate() {
                    let g = GLYPHS + glyph::SIZE * i as u32;
                    c.bus.write16(g + glyph::CHARACTER, code);
                    c.bus.write8(g + glyph::WIDTH, 6 + i as u8);
                    c.bus.write8(g + glyph::HEIGHT, 10 + i as u8);
                    c.bus.write8(g + glyph::ADVANCE, 5 + i as u8);
                    c.bus.write8(g + glyph::X_OFFSET, (-3i8) as u8);
                    c.bus.write8(g + glyph::Y_OFFSET, (-5i8) as u8);
                }
                let shadows = [0x3fa0_0001, 0xbfc0_0001, 0, 0x8000_0001];
                c.bus
                    .write32(FONT + font::SHADOW_X, shadows[(seed / 10 % 4) as usize]);
                c.bus
                    .write32(FONT + font::SHADOW_Y, shadows[(seed / 40 % 4) as usize]);
                if seed / 10 % 6 != 0 {
                    for (i, code) in [0x41, 0x40, 0x20, 0x42, 0x70, 0x90, 0xb0, 0x80, 0xff]
                        .into_iter()
                        .enumerate()
                    {
                        c.bus.write16(TEXT + 2 * i as u32, code);
                    }
                }
                let output = match seed % 10 {
                    0 => 0,
                    1 => RECTANGLE,
                    2 => TEXT,
                    3 => TEXT + 4,
                    4 => FONT + 0x28,
                    5 => FONT + 0x20,
                    6 => FONT + 0x2c,
                    7 => GLYPHS + 8,
                    8 => FONT + 4,
                    _ => GLYPHS - 8,
                };
                let scales = [0x3f80_0000, 0x3f00_0001, 0xbf80_0000, 0, 1, 0x7f7f_ffff];
                c.g[A0][0] = FONT as u64;
                c.g[A1][0] = TEXT as u64;
                c.g[A2][0] = output as u64;
                c.g[A3][0] = [0, 1, 0x1234_5678_0000_0000][(seed / 10 % 3) as usize];
                c.f[12] = scales[(seed / 10 % 6) as usize];
                c.f[13] = scales[(seed / 60 % 4) as usize];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- `sprintf` against the generated twin (the whole old chain as real code). ---

    const SPRINTF_PC: u32 = 0x0041_7828;
    const SALT: u64 = 0x6e12_5072_0000_0000;
    /// The fixture range: the reent, locale names, format, `%s` arguments, `%n` targets and the
    /// destination (with guard bytes after it).
    const FIX: u32 = DATA + 0xc0000;
    const REENT: u32 = FIX + 0x100;
    const NAME_C: u32 = FIX + 0x600;
    const FORMAT: u32 = FIX + 0x800;
    const STRS: u32 = FIX + 0x1000;
    const COUNTS: u32 = FIX + 0x1800;
    const DEST: u32 = FIX + 0x2000;
    const DEST_LEN: u32 = 0x1000;
    /// Slots after the case's own (zero on both sides).
    const SPARE_SLOTS: usize = 8;
    /// The globals the old formatter reads: `_impure_ptr`, `MB_CUR_MAX`, the locale names.
    const IMPURE_PTR: u32 = 0x0045_4944;
    const MB_LEN: u32 = 0x0045_5140;
    const LOCALE_NAMES: [u32; 3] = [0x0049_a200, 0x0049_a208, 0x0049_a210];

    #[derive(Clone, Debug)]
    enum Slot {
        Int(u64),
        Dbl(u64),
        Str(Option<Vec<u8>>),
        Cnt,
    }

    #[derive(Clone, Debug)]
    struct Case {
        format: Vec<u8>,
        slots: Vec<Slot>,
        /// 0: null locale name, 1: `"C"`, 2..=4: the three multibyte names.
        locale: usize,
        mb: u32,
    }

    impl Case {
        fn words(&self) -> Vec<u64> {
            let (mut strs, mut cnts) = (0u32, 0u32);
            self.slots
                .iter()
                .map(|s| match s {
                    Slot::Int(v) | Slot::Dbl(v) => *v,
                    Slot::Str(None) => 0,
                    Slot::Str(Some(_)) => {
                        strs += 1;
                        (STRS + 0x100 * (strs - 1)) as u64
                    }
                    Slot::Cnt => {
                        cnts += 1;
                        (COUNTS + 0x10 * (cnts - 1)) as u64
                    }
                })
                .collect()
        }
    }

    fn put_cstr(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (k, &b) in bytes.iter().enumerate() {
            c.bus.write8(at + k as u32, b);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    /// A machine for `case`: the game image, the reent with the case's locale, the format, the
    /// strings, `%n` targets, the destination, and the stack arguments from slot 6 at `sp`.
    fn sprintf_world(case: &Case, seed: u32) -> Box<Cpu> {
        let mut c = difftest::fresh();
        fakes::machine(&mut c, seed, SALT, 0);
        difftest::elf_image(&mut c);
        for k in 0..0x100 {
            c.bus.write32(REENT + 4 * k, 0);
        }
        c.bus.write32(IMPURE_PTR, REENT);
        let name = match case.locale {
            0 => 0,
            1 => NAME_C,
            n => LOCALE_NAMES[n - 2],
        };
        c.bus.write32(REENT + 0x34, name);
        c.bus.write32(MB_LEN, case.mb);
        put_cstr(&mut c, NAME_C, b"C");
        put_cstr(&mut c, FORMAT, &case.format);
        for k in 0..DEST_LEN {
            c.bus.write8(DEST + k, 0xcc);
        }
        for k in 0..0x100 {
            c.bus.write8(COUNTS + k, 0x5a);
        }
        let mut strs = 0;
        for slot in &case.slots {
            if let Slot::Str(Some(bytes)) = slot {
                put_cstr(&mut c, STRS + 0x100 * strs, bytes);
                strs += 1;
            }
        }
        let mut words = case.words();
        words.extend(std::iter::repeat(0).take(SPARE_SLOTS));
        for (k, w) in words.iter().enumerate().skip(6) {
            c.bus.write64(difftest::SP + 8 * (k as u32 - 6), *w);
        }
        c.g[RA][0] = difftest::RA as u64;
        c.g[A0][0] = DEST as u64;
        // The upper half of the format register is garbage on purpose: the pointer is 32 bits.
        c.g[A1][0] = 0x1234_5678_0000_0000 | FORMAT as u64;
        for (k, reg) in [A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = words[k];
        }
        c.pc = SPRINTF_PC;
        c
    }

    fn until_nul(c: &mut Cpu, at: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for k in 0..DEST_LEN {
            let b = c.bus.read8(at + k);
            if b == 0 {
                break;
            }
            out.push(b);
        }
        out
    }

    /// The stack window below `sp` (the old stack `FILE`, frames and va_list spill) and the old
    /// chain's own statics, which only it writes and reads: `vfprintf_FloatToStr`'s digit buffer
    /// and the two `BufferedWrite` iov blocks (0x52adf0..0x52afa0).
    fn skips() -> [std::ops::Range<u32>; 4] {
        [
            difftest::SP - 0x4000..difftest::SP,
            0x0052_adf0..0x0052_ae98,
            0x0052_ae98..0x0052_af18,
            0x0052_af18..0x0052_afa0,
        ]
    }

    fn check_sprintf(case: &Case, seed: u32) {
        let what = format!("seed {seed}: {case:?}");
        let mut b = sprintf_world(case, seed);
        sprintf_a(&mut b);
        assert_eq!(b.pc, difftest::RA, "{what}\nreturn address");
        if vectors::replay() {
            // A replay has no old body: the text is part of the RAM.
            let mut outcome = vectors::Digest::default();
            outcome.u64(b.g[V0][0]);
            outcome.ram(&b, &skips());
            return vectors::check_outcome(seed, &outcome);
        }
        let mut a = sprintf_world(case, seed);
        difftest::events::drive(&mut a, ssx3_ee::s15::f_00417828__generated);
        let (old, new) = (until_nul(&mut a, DEST), until_nul(&mut b, DEST));
        assert!(
            old == new,
            "{what}\nbytes: \"{}\" vs \"{}\"",
            old.escape_ascii(),
            new.escape_ascii()
        );
        assert!(
            a.g[V0][0] == b.g[V0][0],
            "{what}\nv0: {:#x} vs {:#x}",
            a.g[V0][0],
            b.g[V0][0]
        );
        let diff = ram_diff_skipping(&a, &b, &skips());
        assert!(diff.is_empty(), "{what}\nram: {diff:#?}");
    }

    fn pick<T: Clone>(r: &mut Rng, xs: &[T]) -> T {
        xs[r.next_u32() as usize % xs.len()].clone()
    }

    fn double_bits(r: &mut Rng) -> u64 {
        let f = |v: f64| v.to_bits();
        pick(
            r,
            &[
                f(0.0),
                f(-0.0),
                f(1.5),
                f(-2.5e-3),
                f(3.14159),
                f(123456.789),
                f(1e9),
                f(1e-7),
                f(f64::INFINITY),
                f(f64::NAN),
                f(0.1),
                f(99.995),
            ],
        )
    }

    fn int_bits(r: &mut Rng) -> u64 {
        match r.next_u32() % 6 {
            0 => 0,
            1 => u64::MAX,
            2 => (r.next_u32() % 1000) as u64,
            3 => r.next_u32() as u64,
            4 => (r.next_u32() as i32) as i64 as u64,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Literal text, conversions of every argument kind (integers, strings, a null string,
    /// floats, `%c`, `%p`, `*`, `%n`, `%%`) in random order and number (up to nine, so the stack
    /// slots from slot 6 are read), every locale name.
    fn random_case(r: &mut Rng) -> Case {
        let mut format = Vec::new();
        let mut slots = Vec::new();
        for _ in 0..r.next_u32() % 10 {
            let lit: &[&[u8]] = &[b"", b"ab", b" x:", b"|", b"\x81\x40", b"\xa1\xa1", b"\xb1"];
            format.extend_from_slice(&pick(r, lit));
            match r.next_u32() % 16 {
                0 => {
                    format.extend_from_slice(&pick(r, &[&b"%d"[..], b"%u", b"%x", b"%o", b"%ld"]));
                    slots.push(Slot::Int(int_bits(r)));
                }
                1 => {
                    format.extend_from_slice(&pick(r, &[&b"%5d|"[..], b"%-6u|", b"%08x", b"%+d"]));
                    slots.push(Slot::Int(int_bits(r)));
                }
                2 => {
                    format.extend_from_slice(&pick(r, &[&b"%lld"[..], b"%llu", b"%llx", b"%qd"]));
                    slots.push(Slot::Int(int_bits(r)));
                }
                3 => {
                    format.extend_from_slice(&pick(r, &[&b"%c"[..], b"%3c|", b"%p"]));
                    slots.push(Slot::Int(int_bits(r)));
                }
                4 | 5 => {
                    format.extend_from_slice(&pick(
                        r,
                        &[&b"%s"[..], b"%10s|", b"%-8s|", b"%.3s", b"%5.2s|"],
                    ));
                    let len = r.next_u32() % 20;
                    slots.push(Slot::Str(if r.next_u32() % 6 == 0 {
                        None
                    } else {
                        Some(
                            (0..len)
                                .map(|_| 0x20 + (r.next_u32() % 0x5f) as u8)
                                .collect(),
                        )
                    }));
                }
                6..=8 => {
                    format.extend_from_slice(&pick(
                        r,
                        &[
                            &b"%f"[..],
                            b"%.1f",
                            b"%8.3f|",
                            b"%e",
                            b"%.2E",
                            b"%g",
                            b"%G",
                            b"%#.3g",
                        ],
                    ));
                    slots.push(Slot::Dbl(double_bits(r)));
                }
                9 => {
                    format.extend_from_slice(&pick(r, &[&b"%*d|"[..], b"%-*d|"]));
                    slots.push(Slot::Int((r.next_u32() % 20) as u64));
                    slots.push(Slot::Int(int_bits(r)));
                }
                10 => {
                    format.extend_from_slice(&pick(r, &[&b"%n"[..], b"%hn", b"%ln"]));
                    slots.push(Slot::Cnt);
                }
                11 => format.extend_from_slice(b"%%"),
                _ => {
                    format.extend_from_slice(b"%d");
                    slots.push(Slot::Int(int_bits(r)));
                }
            }
        }
        let locale = r.next_u32() as usize % 5;
        Case {
            format,
            slots,
            locale,
            mb: 1 + r.next_u32() % 3,
        }
    }

    // Random formats and argument lists under every locale name, with registers a2..t3 and
    // the stack slots from slot 6: the destination bytes through the NUL, all of `v0`, the
    // return address and all RAM outside the stack window and the old chain's statics (see
    // `skips`) must match the generated twin.
    #[test]
    fn sprintf_boundary() {
        let mut r = Rng(0x6e12_5072_696e_7400);
        for seed in 0..difftest::seed_count(2_500) {
            check_sprintf(&random_case(&mut r), seed);
        }
    }

    // Arguments of mixed kinds, more than fit in registers: the last come from the caller's stack.
    #[test]
    fn sprintf_reads_the_stack_slots() {
        let slots = vec![
            Slot::Int(1),
            Slot::Int(2),
            Slot::Int(3),
            Slot::Int(4),
            Slot::Int(5),
            Slot::Int(6),
            Slot::Int(7),
            Slot::Str(Some(b"seven".to_vec())),
            Slot::Dbl(8.5f64.to_bits()),
            Slot::Cnt,
        ];
        for seed in 0..4 {
            let case = Case {
                format: b"%d %d %d %d %d %d %d %s %.1f %n".to_vec(),
                slots: slots.clone(),
                locale: seed as usize,
                mb: 1,
            };
            check_sprintf(&case, seed);
        }
    }
}
