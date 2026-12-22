//! Per-view colours and virtual property lookups for the world painter.

use crate::abi;
use crate::call::{call_ptr, Unwound, VSlot};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, GP, RA, SP, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_d1d0,
        a_blend_view_colours,
        "WorldPainter_BlendViewColours",
    ),
    (0x002e_e220, a_sun_texture, "WorldPainter_GetSunTexture"),
    (0x002e_e3b8, a_camera08, "WorldPainter_GetCamera08"),
    (0x002e_e400, a_sky_box08, "WorldPainter_GetSkyBox08"),
    (0x002e_e7c8, a_weather68, "WorldPainter_GetWeather68"),
    (0x002e_e810, a_weather70, "WorldPainter_GetWeather70"),
    (0x002e_e858, a_weather78, "WorldPainter_GetWeather78"),
    (0x002e_e9c0, a_fog08, "WorldPainter_GetFog08"),
    (0x002e_ea08, a_fog10, "WorldPainter_GetFog10"),
    (0x002e_eed0, a_light_glow28, "WorldPainter_GetLightGlow28"),
];

const PAINTERS: Addr = Addr(0x004f_a370);
const PAINTER_STRIDE: u32 = 0xf0;
const CAMERA: u32 = 0;
const FOG: u32 = 4;
const LIGHT_GLOW: u32 = 8;
const SKY_BOX: u32 = 0x10;
const SUN: u32 = 0x14;
const WEATHER: u32 = 0x20;
const FIRST_COLOUR: u32 = 0x28;
const SECOND_COLOUR: u32 = 0x38;
const GP_BLEND_WEIGHT: u32 = 0x3978;
const VTABLE: u32 = 4;
const SAVE_AREA: u32 = 0x10;

/// Read all four components before writing either half of the packed result.
/// A colour can start four bytes past a doubleword boundary.
fn blend_colour(c: &mut Cpu, dst: Addr, src: Addr, old: FpuF32, new: FpuF32) -> [u64; 2] {
    let [x, y, z, w] = [0, 4, 8, 12].map(|offset| {
        let a = dst.off(offset).read_fpu(c);
        let b = src.off(offset).read_fpu(c);
        u64::from((a * old + b * new).0)
    });
    let halves = [x | (y << 32), z | (w << 32)];
    dst.write_u64_unaligned(c, halves[0]);
    dst.off(8).write_u64_unaligned(c, halves[1]);
    halves
}

/// Blend the two colours in order. The second input may point into the first output.
fn blend_view_colours(
    c: &mut Cpu,
    view: Addr,
    first: Addr,
    second: Addr,
    force: bool,
) -> ([u64; 2], FpuF32) {
    let weight = Addr(abi::r32(c, GP).wrapping_sub(GP_BLEND_WEIGHT)).read_fpu(c);
    let new = if force { FpuF32::ONE } else { weight };
    let old = FpuF32::ONE - new;
    blend_colour(c, view.off(FIRST_COLOUR), first, old, new);
    let result = blend_colour(c, view.off(SECOND_COLOUR), second, old, new);
    (result, old)
}

fn a_blend_view_colours(c: &mut Cpu) {
    let view = Addr(abi::arg(c, 0));
    let first = Addr(abi::arg(c, 1));
    let second = Addr(abi::arg(c, 2));
    let force = abi::arg64(c, 3) != 0;
    let ([lo, hi], old) = blend_view_colours(c, view, first, second, force);
    abi::set_reg(c, V0, lo);
    abi::set_reg(c, V1, hi);
    abi::set_fret(c, old);
    abi::ret(c);
}

/// Select the view's interface, call its property getter and read the returned word.
/// The view index is consumed by the table lookup. The method sees the adjusted
/// receiver, vtable and original object, with the remaining argument lanes intact.
fn property(c: &mut Cpu, view: u32, field: u32, slot: u32, resume: u32) -> Result<u32, Unwound> {
    let sp = abi::r32(c, SP);
    let ra = abi::reg(c, RA);
    abi::set_word(c, SP, sp.wrapping_sub(SAVE_AREA));
    let painter = PAINTERS.off(abi::mult(c, view, PAINTER_STRIDE));
    let holder = painter.off(field).lw(c);
    let object = Addr(holder as u32).lw(c);
    let table = Addr(object as u32).off(VTABLE).lw(c);
    let method = VSlot::read(c, table, slot);

    abi::set_reg(c, V0, method.func);
    abi::set_reg(c, V1, holder);
    abi::set_reg(c, A0, method.this(object));
    abi::set_reg(c, A1, table);
    abi::set_reg(c, A2, object);
    call_ptr(c, method.func as u32, resume)?;

    let value = Addr(abi::r32(c, V0)).read_u32(c);
    abi::set_word(c, SP, sp);
    abi::set_reg(c, RA, ra);
    Ok(value)
}

/// The texture identifier is signed. All other properties return a float
/// and leave the method's entire pointer in v0.
fn a_sun_texture(c: &mut Cpu) {
    if let Ok(texture) = property(c, abi::arg(c, 0), SUN, 0x108, 0x002e_e258) {
        abi::set_ret(c, texture);
        abi::ret(c);
    }
}

fn float_property(c: &mut Cpu, field: u32, slot: u32, resume: u32) {
    if let Ok(bits) = property(c, abi::arg(c, 0), field, slot, resume) {
        abi::set_fret(c, FpuF32(bits));
        abi::ret(c);
    }
}

/// Camera property at +0x08.
fn a_camera08(c: &mut Cpu) {
    float_property(c, CAMERA, 0x30, 0x002e_e3f0);
}

/// Sky box property at +0x08.
fn a_sky_box08(c: &mut Cpu) {
    float_property(c, SKY_BOX, 0xd0, 0x002e_e438);
}

/// Weather property at +0x68.
fn a_weather68(c: &mut Cpu) {
    float_property(c, WEATHER, 0x1b8, 0x002e_e800);
}

/// Weather property at +0x70.
fn a_weather70(c: &mut Cpu) {
    float_property(c, WEATHER, 0x1c0, 0x002e_e848);
}

/// Weather property at +0x78.
fn a_weather78(c: &mut Cpu) {
    float_property(c, WEATHER, 0x1c8, 0x002e_e890);
}

/// Fog property at +0x08.
fn a_fog08(c: &mut Cpu) {
    float_property(c, FOG, 0x38, 0x002e_e9f8);
}

/// Fog property at +0x10.
fn a_fog10(c: &mut Cpu) {
    float_property(c, FOG, 0x40, 0x002e_ea40);
}

/// Light glow property at +0x28.
fn a_light_glow28(c: &mut Cpu) {
    float_property(c, LIGHT_GLOW, 0x88, 0x002e_ef08);
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{elf_image, fakes, DATA, GAME_GP, SP as STACK};
    use ssx3_ee::{s08, s09};
    use ssx3_ee_rt::cpu::reg::A3;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x67_1000;
    const MAGIC: u32 = 0x2ee2_20ae;
    const MODE: u32 = GATE + 4;
    const ENTRY: u32 = GATE + 0x20;
    const EXIT: u32 = GATE + 0x100;
    const HOLDER: u32 = GATE + 0x214;
    const OBJECT: u32 = GATE + 0x354;
    const UNWIND: u32 = 0xdead_7820;

    fn journal(c: &mut Cpu, at: u32) {
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            c.bus.write128(at + 16 * i as u32, abi::gpr128(c, reg));
        }
        c.bus.write32(at + 0x40, c.pc);
        c.bus.write32(at + 0x44, c.f[0]);
        c.bus.write64(at + 0x48, c.lo[0]);
        c.bus.write64(at + 0x50, c.hi[0]);
    }

    // Disjoint inputs, either input overlapping its destination, the second
    // reading the just-written first colour, and both inputs sharing storage.
    #[test]
    fn world_painter_blend_view_colours_boundary() {
        fn old(c: &mut Cpu) {
            s09::f_002ed1d0__generated(c);
            journal(c, EXIT);
        }
        fn typed(c: &mut Cpu) {
            a_blend_view_colours(c);
            journal(c, EXIT);
        }
        fakes::boundary_mapped(
            old,
            typed,
            72,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x002e_d1d0, 0);
                c.pc = 0x002e_d1d0;
                let view = OBJECT + 4 * (seed / 18 % 2);
                let (first, second) = match seed % 6 {
                    0 => (view + 0x60, view + 0x90),
                    1 => (view + 0x28, view + 0x34),
                    2 => (view + 0x24, view + 0x38),
                    3 => (view + 0x38, view + 0x28),
                    4 => (view + 0x60, view + 0x60),
                    _ => (view + 0x2c, view + 0x34),
                };
                for offset in (0x20..0xa4).step_by(4) {
                    let bits = if seed < 36 { r.f32(50.0) } else { r.edge_f32() };
                    c.bus.write32(view + offset, bits);
                }
                let weight = if seed < 36 { 0.3125f32 } else { -0.75 };
                c.bus.write32(GAME_GP - 0x3978, weight.to_bits());
                c.g[A0][0] = 0xaabb_ccdd_0000_0000 | u64::from(view);
                c.g[A1][0] = 0x7654_3210_0000_0000 | u64::from(first);
                c.g[A2][0] = 0xfedc_ba98_0000_0000 | u64::from(second);
                c.g[A3][0] = [0, 1, 1u64 << 32][(seed / 6 % 3) as usize];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // First case in each group invokes the actual method. The other four
    // cross preserve/replace v0 with return/unwind at the one virtual call.
    fn answer(c: &mut Cpu, target: u32, method: GuestFn) {
        assert_eq!(c.pc, target);
        assert_eq!(abi::r32(c, SP), STACK - 0x10);
        journal(c, ENTRY);
        for i in 0..8 {
            c.bus.write64(ENTRY + 0x58 + i as u32 * 8, abi::arg64(c, i));
        }
        for f in 12..=15 {
            c.bus.write32(ENTRY + 0x98 + (f - 12) as u32 * 4, c.f[f]);
        }
        let mode = c.bus.read32(MODE);
        if mode == 0 {
            return method(c);
        }
        if mode == 2 || mode == 4 {
            // Return a wide pointer to a word the virtual method just changed.
            let at = abi::arg(c, 0) + 0x24;
            c.bus.write32(at, 0xc3a5_3377);
            c.g[V0][0] = 0xbadc_0ffe_0000_0000 | u64::from(at);
            c.g[V1][0] = 0xaabb_ccdd_1234_5678;
            c.f[0] = 0x7f88_0123;
        }
        if mode >= 3 {
            c.pc = UNWIND;
        } else {
            abi::ret(c);
        }
    }

    fn check_exit(c: &mut Cpu) {
        assert_ne!(c.bus.read32(ENTRY + 0x40), 0);
        if c.bus.read32(MODE) >= 3 {
            assert_eq!(c.pc, UNWIND);
            assert_eq!(abi::r32(c, SP), STACK - 0x10);
        }
        journal(c, EXIT);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32, field: u32, table: u32, slot: u32, target: u32) {
        fakes::machine(c, seed, entry as u64, 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(MODE, seed % 5);
        // Check the constructor's table against the ELF before varying the
        // receiver delta. The high view bit changes HI without moving the slot.
        let (view, delta, alias) = match seed / 5 {
            0 => (3u32, 0i16, 0u32),
            1 => (0x8000_0001, -8, 0xa000_0000),
            _ => (0, 12, 0x8000_0000),
        };
        if seed == 0 {
            elf_image(c);
            assert_eq!(c.bus.read16(table + slot), 0);
            assert_eq!(c.bus.read32(table + slot + 4), target);
        }
        c.g[A0][0] = 0x7788_1234_0000_0000 | u64::from(view);
        let painter = 0x004f_a370 + view.wrapping_mul(0xf0);
        c.bus.write32(painter + field, HOLDER | alias);
        c.bus.write32(HOLDER, OBJECT | alias);
        c.bus.write32(OBJECT + 4, table | alias);
        c.bus.write16(table + slot, delta as u16);
        c.bus.write32(table + slot + 4, target);
        for offset in (8..0x90).step_by(4) {
            c.bus.write32(OBJECT + offset, 0x4321_abcd ^ offset);
        }
    }

    macro_rules! check_property {
        ($entry:expr, $old:ident, $typed:ident, $field:expr, $table:expr, $slot:expr,
            $target:expr, $hook:ident, $callee:ident $(,)?) => {{
            fn fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell(fake), s08::$callee);
                }
                answer(c, $target, s08::$callee);
            }
            fn old(c: &mut Cpu) {
                s09::$old(c);
                check_exit(c);
            }
            fn typed(c: &mut Cpu) {
                $typed(c);
                check_exit(c);
            }
            fakes::hook(addr_of_mut!(s08::$hook), fake, fakes::prev_cell(fake));
            fakes::boundary(old, typed, 15, &|c, seed| {
                setup(c, seed, $entry, $field, $table, $slot, $target)
            });
        }};
    }

    #[test]
    fn world_painter_get_sun_texture_boundary() {
        check_property!(
            0x002e_e220,
            f_002ee220__generated,
            a_sun_texture,
            0x14,
            0x0048_4700,
            0x108,
            0x002c_1590,
            OVERRIDE_002C1590,
            f_002c1590__generated,
        );
    }

    #[test]
    fn world_painter_get_camera08_boundary() {
        check_property!(
            0x002e_e3b8,
            f_002ee3b8__generated,
            a_camera08,
            0,
            0x0048_5218,
            0x30,
            0x002c_14b8,
            OVERRIDE_002C14B8,
            f_002c14b8__generated,
        );
    }

    #[test]
    fn world_painter_get_sky_box08_boundary() {
        check_property!(
            0x002e_e400,
            f_002ee400__generated,
            a_sky_box08,
            0x10,
            0x0048_4938,
            0xd0,
            0x002c_1558,
            OVERRIDE_002C1558,
            f_002c1558__generated,
        );
    }

    #[test]
    fn world_painter_get_weather68_boundary() {
        check_property!(
            0x002e_e7c8,
            f_002ee7c8__generated,
            a_weather68,
            0x20,
            0x0048_4058,
            0x1b8,
            0x002c_1640,
            OVERRIDE_002C1640,
            f_002c1640__generated,
        );
    }

    #[test]
    fn world_painter_get_weather70_boundary() {
        check_property!(
            0x002e_e810,
            f_002ee810__generated,
            a_weather70,
            0x20,
            0x0048_4058,
            0x1c0,
            0x002c_1648,
            OVERRIDE_002C1648,
            f_002c1648__generated,
        );
    }

    #[test]
    fn world_painter_get_weather78_boundary() {
        check_property!(
            0x002e_e858,
            f_002ee858__generated,
            a_weather78,
            0x20,
            0x0048_4058,
            0x1c8,
            0x002c_1650,
            OVERRIDE_002C1650,
            f_002c1650__generated,
        );
    }

    #[test]
    fn world_painter_get_fog08_boundary() {
        check_property!(
            0x002e_e9c0,
            f_002ee9c0__generated,
            a_fog08,
            4,
            0x0048_4fe0,
            0x38,
            0x002c_14c0,
            OVERRIDE_002C14C0,
            f_002c14c0__generated,
        );
    }

    #[test]
    fn world_painter_get_fog10_boundary() {
        check_property!(
            0x002e_ea08,
            f_002eea08__generated,
            a_fog10,
            4,
            0x0048_4fe0,
            0x40,
            0x002c_14c8,
            OVERRIDE_002C14C8,
            f_002c14c8__generated,
        );
    }

    #[test]
    fn world_painter_get_light_glow28_boundary() {
        check_property!(
            0x002e_eed0,
            f_002eeed0__generated,
            a_light_glow28,
            8,
            0x0048_4da8,
            0x88,
            0x002c_1510,
            OVERRIDE_002C1510,
            f_002c1510__generated,
        );
    }
}
