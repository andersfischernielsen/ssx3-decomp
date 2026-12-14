//! Font bounds and the ordinary newlib sprintf ABI.

use crate::abi;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

mod font {
    pub const GLYPH_COUNT: u32 = 0;
    pub const GLYPHS: u32 = 4;
    pub const FALLBACK_GLYPH: u32 = 8;
    pub const FIRST_DIRECT: u32 = 0x0c;
    pub const LAST_DIRECT: u32 = 0x10;
    pub const SHADOW_X: u32 = 0x28;
    pub const SHADOW_Y: u32 = 0x2c;
}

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
        let first = c.lw(font.wrapping_add(font::FIRST_DIRECT));
        let next = text.wrapping_add(2);
        let found = if (character as i64) < (first as i64) {
            0
        } else {
            let last = c.lw(font.wrapping_add(font::LAST_DIRECT));
            if (last as i64) >= (character as i64) {
                let table = c.lw(font.wrapping_add(font::GLYPHS)) as u32;
                table
                    .wrapping_add((character as u32).wrapping_mul(glyph::SIZE))
                    .wrapping_sub((first as u32).wrapping_mul(glyph::SIZE))
            } else {
                let mut lower = (last as u32).wrapping_sub(first as u32) as i32;
                let mut upper = c.lw(font.wrapping_add(font::GLYPH_COUNT)) as i64;
                let table = c.lw(font.wrapping_add(font::GLYPHS)) as u32;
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
                        break c.lw(font.wrapping_add(font::FALLBACK_GLYPH)) as u32;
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
    let shadow_x = FpuF32(c.lw(font.wrapping_add(font::SHADOW_X)) as u32);
    let width = if shadow_x.lt(FpuF32::ZERO) {
        rectangle.write(c, Edge::X0, x0 - shadow_x);
        let shadow_x = FpuF32(c.lw(font.wrapping_add(font::SHADOW_X)) as u32);
        width - shadow_x
    } else {
        width + shadow_x
    };
    rectangle.write(c, Edge::X1, width);
    let shadow_y = FpuF32(c.lw(font.wrapping_add(font::SHADOW_Y)) as u32);
    if shadow_y.lt(FpuF32::ZERO) {
        let y0 = rectangle.read(c, Edge::Y0);
        let height = rectangle.read(c, Edge::Y1);
        rectangle.write(c, Edge::Y0, y0 - shadow_y);
        let shadow_y = FpuF32(c.lw(font.wrapping_add(font::SHADOW_Y)) as u32);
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

mod string_file {
    pub const ABI_SIZE: u32 = 0xe0;
    pub const CURRENT: u32 = 0;
    pub const WRITE_SPACE: u32 = 8;
    pub const FLAGS: u32 = 0x0c;
    pub const BASE: u32 = 0x10;
    pub const SIZE: u32 = 0x14;
    pub const REENT: u32 = 0x54;
    pub const FLOAT_ARGUMENTS: u32 = 0xa0;
    pub const INTEGER_ARGUMENTS: u32 = 0xb0;
    pub const WRITE_STRING: u16 = 0x208;
}

const IMPURE_PTR: u32 = 0x0045_4944;
const VFPRINTF: u32 = 0x0041_b658;

/// The ordinary sprintf wrapper's register arguments, before newlib's va_list bridge.
/// Integer words are a2, a3, t0..t3; floating words are f12, f14, f16, f18.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SprintfArguments {
    pub integer: [u64; 6],
    pub floating: [FpuF32; 4],
}

/// Format through the existing native stdio implementation, retaining the complete ABI result.
/// Arguments beyond the six register words remain in the legacy caller's argument area.
pub fn sprintf(
    c: &mut Cpu,
    destination: u32,
    format: u64,
    arguments: SprintfArguments,
) -> Result<u64, Unwound> {
    sprintf_consumer_abi(c, destination, format, arguments)
}

// Only this bridge owns guest scratch: newlib consumes FILE* and va_list pointers. The
// 0xe0-byte layout puts register varargs immediately before the caller's stack arguments.
// The FILE end pointer is live across the call; neither the result nor Rust locals live here.
fn sprintf_consumer_abi(
    c: &mut Cpu,
    destination: u32,
    format: u64,
    arguments: SprintfArguments,
) -> Result<u64, Unwound> {
    let caller_stack = c.g[SP][0] as u32;
    let file = caller_stack.wrapping_sub(string_file::ABI_SIZE);
    c.g[SP][0] = sx(file);
    let reent = c.lw(IMPURE_PTR);
    c.sd(
        file.wrapping_add(string_file::INTEGER_ARGUMENTS),
        arguments.integer[0],
    );
    c.sw(file.wrapping_add(string_file::SIZE), 0x7fff_ffff);
    c.sw(file.wrapping_add(string_file::WRITE_SPACE), 0x7fff_ffff);
    for (i, &word) in arguments.integer.iter().enumerate().skip(1) {
        c.sd(
            file.wrapping_add(string_file::INTEGER_ARGUMENTS + 8 * i as u32),
            word,
        );
    }
    for (i, &word) in arguments.floating.iter().enumerate() {
        c.sw(
            file.wrapping_add(string_file::FLOAT_ARGUMENTS + 4 * i as u32),
            word.0 as u64,
        );
    }
    c.sh(
        file.wrapping_add(string_file::FLAGS),
        string_file::WRITE_STRING as u64,
    );
    c.sw(file.wrapping_add(string_file::BASE), destination as u64);
    c.sw(file.wrapping_add(string_file::REENT), reent);
    c.sw(file.wrapping_add(string_file::CURRENT), destination as u64);

    c.g[A0][0] = sx(file);
    c.g[A1][0] = format;
    c.g[A2][0] = sx(file.wrapping_add(string_file::INTEGER_ARGUMENTS));
    // Keep the external vfprintf call, including its journal and installed native override.
    call_ptr(c, VFPRINTF, JOB_RA)?;
    let result = c.g[V0][0];
    let end = c.lw(file.wrapping_add(string_file::CURRENT)) as u32;
    c.sb(end, 0);
    c.g[SP][0] = sx(caller_stack);
    Ok(result)
}

fn sprintf_a(c: &mut Cpu) {
    let destination = abi::arg(c, 0);
    let format = abi::arg64(c, 1);
    let arguments = SprintfArguments {
        integer: [A2, A3, T0, T1, T2, T3].map(|register| c.g[register][0]),
        floating: [12, 14, 16, 18].map(|register| FpuF32(c.f[register])),
    };
    let return_address = c.g[RA][0];
    if let Ok(result) = sprintf(c, destination, format, arguments) {
        c.g[V0][0] = result;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_21f0, font_measure_text_w_a, "Font_MeasureTextW"),
    (0x0041_7828, sprintf_a, "sprintf"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f060;
    const MAGIC: u32 = 0x6e12_000d;
    const FONT: u32 = DATA + 0xa0000;
    const GLYPHS: u32 = DATA + 0xa0100;
    const TEXT: u32 = DATA + 0xa0800;
    const RECTANGLE: u32 = DATA + 0xa1000;
    const RESULT: u32 = DATA + 0xa2000;
    const FORMAT: u32 = DATA + 0xa2200;
    const OUTPUT: u32 = DATA + 0xa2400;
    const ALTERNATE_END: u32 = DATA + 0xa2500;
    const JOURNAL: u32 = DATA + 0xa2800;
    const CONTROL: u32 = DATA + 0xa3000;
    const END_MODE: u32 = CONTROL;
    const UNWIND: u32 = CONTROL + 4;
    const PRINT_RESULT: u32 = CONTROL + 8;
    static PREVIOUS_VFPRINTF: AtomicUsize = AtomicUsize::new(0);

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

    fn fake_vfprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREVIOUS_VFPRINTF, ssx3_ee::s15::f_0041b658__generated);
        }
        let file = c.g[A0][0] as u32;
        let format = c.g[A1][0] as u32;
        let arguments = c.g[A2][0] as u32;
        for (i, field) in [
            string_file::CURRENT,
            string_file::WRITE_SPACE,
            string_file::BASE,
            string_file::SIZE,
            string_file::REENT,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(file + field);
            c.bus.write32(JOURNAL + 4 * i as u32, value);
        }
        let flags = c.bus.read16(file + string_file::FLAGS);
        c.bus.write16(JOURNAL + 0x14, flags);
        // The six full-width words include every consumed t0-t3. The four floating
        // spills include f14; f13/f15 are not spilled or consumed by this wrapper.
        for i in 0..8 {
            let word = c.bus.read64(arguments + 8 * i);
            c.bus.write64(JOURNAL + 0x20 + 8 * i, word);
        }
        for i in 0..4 {
            let word = c.bus.read32(arguments - 0x10 + 4 * i);
            c.bus.write32(JOURNAL + 0x60 + 4 * i, word);
        }
        for i in 0..0x40 {
            let byte = c.bus.read8(format + i);
            c.bus.write8(JOURNAL + 0x80 + i, byte);
        }

        let output = c.bus.read32(file + string_file::CURRENT);
        for (i, byte) in b"abc".iter().enumerate() {
            c.bus.write8(output + i as u32, *byte);
        }
        let end = match c.bus.read32(END_MODE) {
            0 => output + 3,
            1 => ALTERNATE_END,
            _ => format + 5,
        };
        c.bus.write32(file + string_file::CURRENT, end);
        let return_address = c.g[RA][0] as u32;
        fakes::fake(c, VFPRINTF, return_address);
        c.g[V0][0] = c.bus.read64(PRINT_RESULT);
        for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = fakes::mix(VFPRINTF as u64 ^ i as u64);
        }
        for register in 12..20 {
            c.f[register] = fakes::mix(VFPRINTF as u64 ^ register as u64) as u32;
        }
        if c.bus.read32(UNWIND) != 0 {
            c.pc = 0xdead_120d;
        }
    }

    fn capture_sprintf(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write32(RESULT + 8, c.pc);
    }

    fn old_sprintf(c: &mut Cpu) {
        ssx3_ee::s15::f_00417828__generated(c);
        capture_sprintf(c);
    }

    fn new_sprintf(c: &mut Cpu) {
        sprintf_a(c);
        capture_sprintf(c);
    }

    // Empty, integer, wide and floating formats; every register spill and the following
    // stack arguments; output/format aliasing; relocated FILE end pointers; negative/wide
    // results and callee clobbers. Unwinding must omit the final NUL and normal return.
    #[test]
    fn sprintf_boundary() {
        fakes::boundary(old_sprintf, new_sprintf, 48, &|c, seed| {
            setup(c, seed, 0x0041_7828);
            fakes::hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041B658),
                fake_vfprintf,
                &PREVIOUS_VFPRINTF,
            );
            for offset in 0..0x100 {
                c.bus.write8(FORMAT + offset, 0);
                c.bus.write8(OUTPUT + offset, 0xcc);
                c.bus.write8(ALTERNATE_END + offset, 0xdd);
            }
            let formats: [&[u8]; 4] = [b"", b"%d", b"%lld:%llu", b"%*.*f:%g:%x"];
            for (i, &byte) in formats[(seed % 4) as usize].iter().enumerate() {
                c.bus.write8(FORMAT + i as u32, byte);
            }
            c.bus.write32(END_MODE, seed / 4 % 3);
            c.bus.write32(UNWIND, seed / 12 % 2);
            c.bus.write64(
                PRINT_RESULT,
                [0, 3, u64::MAX, 0x1234_5678_8000_0001][(seed % 4) as usize],
            );
            c.g[A0][0] = if seed / 4 % 2 == 0 { OUTPUT } else { FORMAT } as u64;
            c.g[A1][0] = 0x1234_5678_0000_0000 | FORMAT as u64;
            for (i, register) in [A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.g[register][0] = match (seed + i as u32) % 4 {
                    0 => 0,
                    1 => 0xffff_ffff_8123_4567,
                    2 => 0x1234_5678_9abc_def0,
                    _ => (1.25f64 + i as f64).to_bits(),
                };
            }
            for (i, register) in [12, 14, 16, 18].into_iter().enumerate() {
                c.f[register] = [0x3f80_0001, 0xbfa0_0001, 1, 0x7f7f_ffff][(seed as usize + i) % 4];
            }
            let stack = c.g[SP][0] as u32;
            c.bus.write64(stack, 0x7654_3210_0123_4567);
            c.bus.write64(stack + 8, (-3.75f64).to_bits());
        });
    }
}
