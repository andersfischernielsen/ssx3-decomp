//! Per-view colours and the world painter's property getters (the typed kinds' fields of the
//! view's query data).

use crate::abi;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::world_painter::{
    WpCamera, WpFog, WpLightGlow, WpSkyBox, WpSun, WpWeather, query_data, read_kind,
};

/// WorldPainter_GetSunTexture called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sun_texture(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ee220;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sun_texture)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let texture = world_painter_get_sun_texture(c, x0);
        abi::set_ret(c, texture as u32);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_GetSkyBox08 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sky_box08(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ee400;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sky_box08)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let value = world_painter_get_sky_box08(c, x0);
        abi::set_fret(c, value);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_GetWeather68 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_weather68(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ee7c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_weather68)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let value = world_painter_get_weather68(c, x0);
        abi::set_fret(c, value);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_GetWeather70 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_weather70(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ee810;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_weather70)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let value = world_painter_get_weather70(c, x0);
        abi::set_fret(c, value);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_GetWeather78 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_weather78(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ee858;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_weather78)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let value = world_painter_get_weather78(c, x0);
        abi::set_fret(c, value);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_BlendViewColours called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_blend_view_colours(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ed1d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_blend_view_colours)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            x1 as u64,
            x2 as u64,
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let view = Addr(x0);
        let first = Addr(x1);
        let second = Addr(x2);
        let force = ssx3_ee_rt::cpu::sx(x3) != 0;
        let ([lo, hi], old) = blend_view_colours(c, view, first, second, force);
        abi::set_reg(c, V0, lo);
        abi::set_reg(c, V1, hi);
        abi::set_fret(c, old);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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

/// The two 64-bit words `blend_colour` returns (`v0`, `v1`).
type ColourPair = [u64; 2];

/// Blend the two colours in order. The second input may point into the first output.
fn blend_view_colours(
    c: &mut Cpu,
    view: Addr,
    first: Addr,
    second: Addr,
    force: bool,
) -> (ColourPair, FpuF32) {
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

/// The painted data (`m_data`) of the query that view `view`'s render-state entry keeps at
/// `holder`: the entry's query pointer (a raw table word), then the query's typed `data`
/// ([`query_data`]: the live `WorldPainterQuery` when one lives there, else the guest word). The
/// kind it holds is the one the painter's field is for, read with [`read_kind`].
pub(crate) fn view_query_data(c: &mut Cpu, view: u32, holder: u32) -> u32 {
    let query = PAINTERS
        .off(view.wrapping_mul(PAINTER_STRIDE))
        .off(holder)
        .lw(c) as u32;
    query_data(c, query)
}

/// The texture identifier is signed (`WpSun::sun_type`).
fn world_painter_get_sun_texture(c: &mut Cpu, view: u32) -> i32 {
    let data = view_query_data(c, view, SUN);
    read_kind::<WpSun, _>(c, data, |k| k.sun_type)
}

fn a_sun_texture(c: &mut Cpu) {
    adapt(c, e_sun_texture)
}

fn e_sun_texture(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_painter_get_sun_texture(c, a.w(0)) as u32))
}

/// A float getter of one painted kind: the field of the view's query data.
macro_rules! float_getters {
    ($($(#[$doc:meta])* $adapter:ident, $name:ident: $holder:expr, $kind:ty, $field:ident;)*) => {$(
        $(#[$doc])*
        fn $name(c: &mut Cpu, view: u32) -> FpuF32 {
            let data = view_query_data(c, view, $holder);
            read_kind::<$kind, _>(c, data, |k| k.$field)
        }

        fn $adapter(c: &mut Cpu) {
            let value = $name(c, abi::arg(c, 0));
            abi::set_fret(c, value);
            abi::ret(c);
        }
    )*};
}

float_getters! {
    /// Camera property at +0x08.
    a_camera08, world_painter_get_camera08: CAMERA, WpCamera, draw_distance;
    /// Sky box property at +0x08.
    a_sky_box08, world_painter_get_sky_box08: SKY_BOX, WpSkyBox, rotation;
    /// Weather property at +0x68.
    a_weather68, world_painter_get_weather68: WEATHER, WpWeather, flake_colour_r;
    /// Weather property at +0x70.
    a_weather70, world_painter_get_weather70: WEATHER, WpWeather, flake_colour_g;
    /// Weather property at +0x78.
    a_weather78, world_painter_get_weather78: WEATHER, WpWeather, flake_colour_b;
    /// Fog property at +0x08.
    a_fog08, world_painter_get_fog08: FOG, WpFog, density;
    /// Fog property at +0x10.
    a_fog10, world_painter_get_fog10: FOG, WpFog, near;
    /// Light glow property at +0x28.
    a_light_glow28, world_painter_get_light_glow28: LIGHT_GLOW, WpLightGlow, frame_intensity;
}

#[cfg(test)]
mod tests {
    use super::wp_fixture::getter_boundary;
    use super::*;
    use crate::difftest::{DATA, GAME_GP, fakes};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP};

    const GATE: u32 = DATA + 0x67_1000;
    const EXIT: u32 = GATE + 0x100;
    const OBJECT: u32 = GATE + 0x354;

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
        fn typed(c: &mut Cpu) {
            a_blend_view_colours(c);
            journal(c, EXIT);
        }
        fakes::boundary_mapped(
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

    // The getters read the kind's field of the view's query data; the old bodies call the real
    // virtual getter (no receiver adjustment), a call the typed side does without. Half of the
    // seeds keep the data as a live typed object whose block holds other words.
    getter_boundary!(
        world_painter_get_sun_texture_boundary,
        WpSun,
        entry 0x002e_e220,
        old ssx3_game_base::difftest::fakes::deleted_body,
        typed a_sun_texture,
        holder SUN,
        slot 0x108,
        getter 0x002c_1590,
        result record_v0,
    );

    getter_boundary!(
        world_painter_get_camera08_boundary,
        WpCamera,
        entry 0x002e_e3b8,
        old ssx3_game_base::difftest::fakes::deleted_body,
        typed a_camera08,
        holder CAMERA,
        slot 0x30,
        getter 0x002c_14b8,
        result record_f0,
    );

    getter_boundary!(
        world_painter_get_sky_box08_boundary,
        WpSkyBox,
        entry 0x002e_e400,
        old ssx3_game_base::difftest::fakes::deleted_body,
        typed a_sky_box08,
        holder SKY_BOX,
        slot 0xd0,
        getter 0x002c_1558,
        result record_f0,
    );

    getter_boundary!(
        world_painter_get_weather68_boundary,
        WpWeather,
        entry 0x002e_e7c8,
        old ssx3_game_base::difftest::fakes::deleted_body,
        typed a_weather68,
        holder WEATHER,
        slot 0x1b8,
        getter 0x002c_1640,
        result record_f0,
    );

    getter_boundary!(
        world_painter_get_weather70_boundary,
        WpWeather,
        entry 0x002e_e810,
        old ssx3_game_base::difftest::fakes::deleted_body,
        typed a_weather70,
        holder WEATHER,
        slot 0x1c0,
        getter 0x002c_1648,
        result record_f0,
    );

    getter_boundary!(
        world_painter_get_weather78_boundary,
        WpWeather,
        entry 0x002e_e858,
        old ssx3_game_base::difftest::fakes::deleted_body,
        typed a_weather78,
        holder WEATHER,
        slot 0x1c8,
        getter 0x002c_1650,
        result record_f0,
    );

    getter_boundary!(
        world_painter_get_fog08_boundary,
        WpFog,
        entry 0x002e_e9c0,
        old ssx3_game_base::difftest::fakes::deleted_body,
        typed a_fog08,
        holder FOG,
        slot 0x38,
        getter 0x002c_14c0,
        result record_f0,
    );

    getter_boundary!(
        world_painter_get_fog10_boundary,
        WpFog,
        entry 0x002e_ea08,
        old ssx3_game_base::difftest::fakes::deleted_body,
        typed a_fog10,
        holder FOG,
        slot 0x40,
        getter 0x002c_14c8,
        result record_f0,
    );

    getter_boundary!(
        world_painter_get_light_glow28_boundary,
        WpLightGlow,
        entry 0x002e_eed0,
        old ssx3_game_base::difftest::fakes::deleted_body,
        typed a_light_glow28,
        holder LIGHT_GLOW,
        slot 0x88,
        getter 0x002c_1510,
        result record_f0,
    );
}

/// The fixture the world-painter getter tests share (this unit's and the renderstateman units').
#[cfg(test)]
pub(crate) mod wp_fixture {
    use super::{PAINTER_STRIDE, PAINTERS};
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, Rng, adopt_stale, fill};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, V0};
    use ssx3_game_base::world_painter::{WorldPainterQuery, WpKind};

    /// Where a test records its result.
    pub const RESULT: u32 = DATA + 0x67_2000;
    const QUERY: u32 = RESULT + 0x100;
    /// The query data block (`m_data`) and the vtable the old body reads its getter from.
    const BLOCK: u32 = RESULT + 0x200;
    const VTABLE: u32 = RESULT + 0x400;

    /// The old bodies call the data's real virtual getter (`tWPIGD_*_Get*`, 0x2c1490..0x2c1690);
    /// the typed side reads the kind's field instead, so the call is not compared.
    pub fn drop_getters(_: &mut Cpu, call: &[u64; 7]) -> Map {
        if (0x002c_1490..0x002c_1690).contains(&(call[0] as u32)) {
            Map::Drop(0)
        } else {
            Map::Keep
        }
    }

    pub fn nothing(_: &mut Cpu, _: u32) {}

    /// A float getter's result.
    pub fn record_f0(c: &mut Cpu) {
        c.bus.write32(RESULT, c.f[0]);
        c.bus.write32(RESULT + 8, c.pc);
    }

    /// A getter's whole 64-bit `v0`.
    pub fn record_v0(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write32(RESULT + 8, c.pc);
    }

    /// The view index of `seed`: the table entries 0, 1, 3, the wrapped 0x8000_0001 and -1.
    pub fn view_index(seed: u32) -> u32 {
        [0u32, 1, 3, 0x8000_0001, 0xffff_ffff][(seed % 5) as usize]
    }

    /// The address of the render-state entry of `seed`'s view.
    pub fn entry_of(seed: u32) -> u32 {
        PAINTERS
            .0
            .wrapping_add(view_index(seed).wrapping_mul(PAINTER_STRIDE))
    }

    /// Argument words and values for the kind `K` painted in view `seed % 5`'s entry: the entry's
    /// query `holder` points at a query whose `m_data` is the block; the vtable slot `slot` holds
    /// the real getter, `getter`, with no receiver adjustment (the C++ getters `return &m_X`).
    /// Odd seeds adopt the block as a live `K` first (and invert its block bytes), so a raw read
    /// of the block would give another result; seeds 2 and 3 (mod 4) adopt the query the same way.
    pub fn view<K: WpKind>(
        c: &mut Cpu,
        seed: u32,
        entry: u32,
        holder: u32,
        slot: u32,
        getter: u32,
    ) -> Rng {
        let mut r = fakes::machine(c, seed, entry as u64, 0);
        c.pc = entry;
        let index = view_index(seed);
        let high = match seed / 5 % 3 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            _ => 0xffff_ffff_0000_0000,
        };
        c.g[A0][0] = high | index as u64;
        c.bus.write32(entry_of(seed).wrapping_add(holder), QUERY);
        c.bus.write32(QUERY, BLOCK);
        fill(c, &mut r, BLOCK, 0xa0 / 4);
        for off in (8..0xa0).step_by(4) {
            let word = match (seed + off / 4) % 5 {
                0 => 0,
                1 => 0x3f80_0000,
                2 => 0xbf80_0000,
                3 => r.edge_f32(),
                _ => r.next_u32(),
            };
            c.bus.write32(BLOCK + off, word);
        }
        c.bus.write32(BLOCK + 4, VTABLE);
        c.bus.write16(VTABLE + slot, 0);
        c.bus.write32(VTABLE + slot + 4, getter);
        if seed % 2 == 1 {
            adopt_stale::<K>(c, BLOCK);
        }
        // Seeds 2, 3 (mod 4): the query is a live typed `WorldPainterQuery` too (its block bytes
        // inverted), so a raw read of `m_data` would give another block.
        if (seed / 2) % 2 == 1 {
            adopt_stale::<WorldPainterQuery>(c, QUERY);
        }
        r
    }

    /// One getter's boundary test: the old body (`old`) against the typed adapter (`typed`) over
    /// 60 seeds of [`view`], `extra` setting up anything else.
    macro_rules! getter_boundary {
        (
            $test:ident, $kind:ty,
            entry $entry:literal,
            old $old:path,
            typed $typed:path,
            holder $holder:expr,
            slot $slot:expr,
            getter $getter:literal,
            result $result:ident $(,)?
        ) => {
            getter_boundary!(
                $test, $kind, entry $entry, old $old, typed $typed, holder $holder, slot $slot,
                getter $getter, result $result,
                extra $crate::view_colours::wp_fixture::nothing,
            );
        };
        (
            $test:ident, $kind:ty,
            entry $entry:literal,
            old $old:path,
            typed $typed:path,
            holder $holder:expr,
            slot $slot:expr,
            getter $getter:literal,
            result $result:ident,
            extra $extra:expr $(,)?
        ) => {
            #[test]
            fn $test() {
                fn typed(c: &mut ssx3_ee_rt::Cpu) {
                    $typed(c);
                    $crate::view_colours::wp_fixture::$result(c);
                }
                $crate::difftest::fakes::boundary_mapped(
                    typed,
                    60,
                    &|c, seed| {
                        $crate::view_colours::wp_fixture::view::<$kind>(
                            c, seed, $entry, $holder, $slot, $getter,
                        );
                        ($extra)(c, seed);
                    },
                    $crate::view_colours::wp_fixture::drop_getters,
                    &[],
                );
            }
        };
    }
    pub(crate) use getter_boundary;
}
