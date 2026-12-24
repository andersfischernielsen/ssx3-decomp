//! `misc` (misc): `LensFX_UpdateSunPosition` (0x002f4db8, n47).
//!
//! `LensFX_UpdateSunPosition` is typed. The sun direction's two `Math_SinCos` results are Rust
//! values (`ssx3_game_util::math_sincos::sin_cos`, the owned core), the camera-space sun position
//! is computed in Rust (the old body's VU0 negate/add and FPU row transform, in the same operation
//! order, on [`FpuF32`]: the VU and FPU share the truncating multiply and add), and the one
//! guest buffer is the 16-byte position and the 16-byte projected point lent to the renderer's
//! camera-interface slots `+0x2d8` (off-screen test) and `+0x2e0` (project), which are virtual
//! calls (a real boundary: the slot writes the projected point through its first argument, read
//! back in place). The world painter's sun getters stay `gcall`s by address (they answer in `v0` /
//! `f0`). The sun sprite's rect and its clamped copy are written at their guest addresses.
//!
//! Not reproduced on purpose: cycle charges, the frame and saved registers (including `f20`..`f22`).
//!
//! `HUD_DrawMeterBar` (0x0021d1a0, n45) is native in `misc_6`.

use crate::abi::{arg, arg64, ret};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_util::math_sincos::sin_cos;

type R<T> = Result<T, Unwound>;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

// --- LensFX_UpdateSunPosition (0x002f4db8). ----------------------------------------------------

/// `WorldPainter_GetSunTexture`, `GetSunAzimuth` and `GetSunElevation`.
const SUN_TEXTURE: u32 = 0x002e_e220;
const SUN_AZIMUTH: u32 = 0x002e_e0b8;
const SUN_ELEVATION: u32 = 0x002e_e070;

/// `gp` offset of the graphics object whose camera interface projects the sun, and the vtable
/// pointer inside it.
const LENS_GRAPHICS_GP: u32 = 0x2a90;
const GRAPHICS_VTABLE: u32 = 0x10d8;
/// Camera-interface slots (`{i16 delta; i16; u32 fn}`): the off-screen test and the projection.
const SLOT_OFF_SCREEN: u32 = 0x2d8;
const SLOT_PROJECT: u32 = 0x2e0;

/// `.lit4` entries (gp-relative, negative): degrees to radians and the default azimuth and
/// elevation (radians) used when the painter gives none.
const LIT_ANGLE_SCALE: u32 = 0x38c0;
const LIT_DEFAULT_AZIMUTH: u32 = 0x38bc;
const LIT_DEFAULT_ELEVATION: u32 = 0x38b8;

/// LensFX fields: the sun sprite's rect (x, y, w, h) and its clamped copy, the depth copied from
/// the projected point, the two visible flags, the projected point and the occlusion state.
const FX_RECT: u32 = 0x00;
const FX_CLAMPED: u32 = 0x10;
const FX_DEPTH: u32 = 0x24;
const FX_VISIBLE_A: u32 = 0x2c;
const FX_VISIBLE_B: u32 = 0x2e;
const FX_SCREEN: u32 = 0x1f0;
const FX_SCREEN_DEPTH: u32 = 0x1f8;
const FX_OCCLUSION: u32 = 0x204;

/// Camera fields: the viewport words (0, 8 and 0xc are read), the view rows (`+0x10` .. `+0x4c`:
/// four rows of four floats, the last the translation) and the far distance.
const CAM_ROWS: u32 = 0x10;
const CAM_TRANSLATION: u32 = 0x40;
const CAM_FAR: u32 = 0x58;

const SUN_DISTANCE_OFFSET: FpuF32 = FpuF32(0x43fa_0000); // 500.0
const SPRITE_HALF: FpuF32 = FpuF32(0x4100_0000); // 8.0
const SPRITE_SIZE: FpuF32 = FpuF32(0x4180_0000); // 16.0

/// A world-painter getter's `f0` answer.
fn sun_getter(c: &mut Cpu, target: u32, view: u32) -> R<FpuF32> {
    gcall(c, target, [view])?;
    Ok(FpuF32(c.f[0]))
}

/// `((a0*b0 + a1*b1) + a2*b2) + a3*b3` in the old body's order.
fn dot4(a: [FpuF32; 4], b: [FpuF32; 4]) -> FpuF32 {
    ((a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]) + a[3] * b[3]
}

/// The sun's position in camera space: the camera translation row negated (a VU0 multiply by
/// -1), carried through the four view rows (FPU), with `w = 1.0`, plus the direction (`cos a *
/// cos b`, `sin a * cos b`, `sin b`, 0) scaled by `distance` (VU0 multiply and add).
fn sun_world_position(
    c: &mut Cpu,
    cam: u32,
    (sin_a, cos_a): (FpuF32, FpuF32),
    (sin_b, cos_b): (FpuF32, FpuF32),
    distance: FpuF32,
) -> [FpuF32; 4] {
    let minus_one = FpuF32(0xbf80_0000);
    let negated: [FpuF32; 4] = [0, 4, 8, 12].map(|o| {
        let v = rdf(c, cam.wrapping_add(CAM_TRANSLATION + o));
        v * minus_one
    });
    let mut position = [FpuF32::ZERO; 4];
    for (k, out) in position.iter_mut().enumerate() {
        let row = cam.wrapping_add(CAM_ROWS + 0x10 * k as u32);
        let r = [0, 4, 8, 12].map(|o| rdf(c, row.wrapping_add(o)));
        *out = dot4(negated, r);
    }
    position[3] = FpuF32::ONE;
    let direction = [cos_a * cos_b, sin_a * cos_b, sin_b, FpuF32::ZERO];
    let mut sun = [FpuF32::ZERO; 4];
    for k in 0..4 {
        sun[k] = direction[k] * distance + position[k];
    }
    sun
}

/// `void LensFX_UpdateSunPosition(LensFX* fx, Camera* cam, bool alt)` (0x2f4db8): position the sun
/// sprite. Painter view `alt ? 7 : 6` (`alt` is a whole register); a sun texture of -1 hides the
/// sun. Otherwise the sun direction comes from the painter's azimuth and elevation (scaled to
/// radians; the `.lit4` defaults when both are 0) through `Math_SinCos`, the sun is put
/// `cam + 0x58 - 500` units from the camera position, and the camera interface decides whether it
/// is on screen (slot `+0x2d8`) and projects it (slot `+0x2e0`). On screen: both visible flags 1,
/// the projected point at `+0x1f0`, the 16x16 rect centred on it at `+0` and its copy at `+0x10`
/// with x and y clamped to `[0, viewport edge - 16]` (the first viewport word plus the third, and
/// plus the fourth); off screen: the flags and the occlusion state cleared.
pub fn lens_fx_update_sun_position(c: &mut Cpu, fx: u32, cam: u32, alt: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let renderer = rd32(c, gp.wrapping_add(LENS_GRAPHICS_GP));
    gcall(c, SUN_TEXTURE, [6])?;
    if c.g[V0][0] == u64::MAX {
        // No sun.
        c.sh(fx.wrapping_add(FX_VISIBLE_B), 0);
        c.sh(fx.wrapping_add(FX_VISIBLE_A), 0);
        return Ok(());
    }
    let far = rdf(c, cam.wrapping_add(CAM_FAR));
    let view = if alt == 0 { 6 } else { 7 };
    let scale = rdf(c, gp.wrapping_sub(LIT_ANGLE_SCALE));
    let distance = far - SUN_DISTANCE_OFFSET;
    let azimuth = sun_getter(c, SUN_AZIMUTH, view)? * scale;
    let elevation = sun_getter(c, SUN_ELEVATION, view)? * scale;
    let (azimuth, elevation) = if !azimuth.eq_s(FpuF32::ZERO) || !elevation.eq_s(FpuF32::ZERO) {
        (azimuth, elevation)
    } else {
        (
            rdf(c, gp.wrapping_sub(LIT_DEFAULT_AZIMUTH)),
            rdf(c, gp.wrapping_sub(LIT_DEFAULT_ELEVATION)),
        )
    };
    let around = sin_cos(azimuth);
    let up = sin_cos(elevation);
    let sun = sun_world_position(c, cam, around, up, distance);

    // The sun's position and the projected point live in one buffer lent to the camera
    // interface's slots (virtual calls: a real boundary), `sun` at +0 and the point at +0x10.
    let screen = with_buffer(c, 0x20, |c, sun_at| {
        let point_at = sun_at.wrapping_add(0x10);
        for (k, v) in sun.iter().enumerate() {
            wrf(c, sun_at.wrapping_add(4 * k as u32), *v);
        }
        let vt = rd32(c, renderer.wrapping_add(GRAPHICS_VTABLE));
        let delta = c.lh(vt.wrapping_add(SLOT_OFF_SCREEN)) as u32;
        let method = rd32(c, vt.wrapping_add(SLOT_OFF_SCREEN + 4));
        gcall(c, method, [renderer.wrapping_add(delta), sun_at])?;
        if c.g[V0][0] != 0 {
            wr32(c, fx.wrapping_add(FX_OCCLUSION), 0);
            c.sh(fx.wrapping_add(FX_VISIBLE_A), 0);
            c.sh(fx.wrapping_add(FX_VISIBLE_B), 0);
            return Ok(None);
        }
        c.sh(fx.wrapping_add(FX_VISIBLE_B), 1);
        c.sh(fx.wrapping_add(FX_VISIBLE_A), 1);
        let vt = rd32(c, renderer.wrapping_add(GRAPHICS_VTABLE));
        let delta = c.lh(vt.wrapping_add(SLOT_PROJECT)) as u32;
        let method = rd32(c, vt.wrapping_add(SLOT_PROJECT + 4));
        gcall(c, method, [point_at, renderer.wrapping_add(delta), sun_at])?;
        let mut point = [0u32; 4];
        for (k, w) in point.iter_mut().enumerate() {
            *w = rd32(c, point_at.wrapping_add(4 * k as u32));
        }
        Ok(Some(point))
    })?;
    let Some(point) = screen else {
        return Ok(());
    };

    // The projected point, the 16x16 rect centred on it, and the rect clamped to the viewport.
    for (k, w) in point.iter().enumerate() {
        wr32(c, fx.wrapping_add(FX_SCREEN + 4 * k as u32), *w);
    }
    let x = FpuF32(point[0]) - SPRITE_HALF;
    let y = FpuF32(point[1]) - SPRITE_HALF;
    wrf(c, fx.wrapping_add(FX_RECT + 8), SPRITE_SIZE);
    wrf(c, fx.wrapping_add(FX_RECT + 0xc), SPRITE_SIZE);
    wrf(c, fx.wrapping_add(FX_RECT), x);
    wrf(c, fx.wrapping_add(FX_RECT + 4), y);
    let low = Addr(fx.wrapping_add(FX_RECT)).read_u64_unaligned(c);
    let high = Addr(fx.wrapping_add(FX_RECT + 8)).read_u64_unaligned(c);
    Addr(fx.wrapping_add(FX_CLAMPED)).write_u64_unaligned(c, low);
    Addr(fx.wrapping_add(FX_CLAMPED + 8)).write_u64_unaligned(c, high);
    let view_x = rdf(c, cam);
    let width = rdf(c, cam.wrapping_add(8));
    let height = rdf(c, cam.wrapping_add(0xc));
    // Each coordinate: 0 when negative, else the smaller of it and (edge - 16).
    let clamp = |v: FpuF32, edge: FpuF32| {
        if FpuF32::ZERO.le(v) {
            v.min(edge - SPRITE_SIZE)
        } else {
            FpuF32::ZERO
        }
    };
    wrf(c, fx.wrapping_add(FX_CLAMPED), clamp(x, view_x + width));
    wrf(
        c,
        fx.wrapping_add(FX_CLAMPED + 4),
        clamp(y, view_x + height),
    );
    let depth = rd32(c, fx.wrapping_add(FX_SCREEN_DEPTH));
    wr32(c, fx.wrapping_add(FX_DEPTH), depth);
    Ok(())
}

/// A scratch buffer of `bytes` below `sp` for one call, restored on normal completion.
fn with_buffer<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = ssx3_ee_rt::cpu::sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

fn a_lens_fx_update_sun_position(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lens_fx_update_sun_position(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002f_4db8,
    a_lens_fx_update_sun_position,
    "LensFX_UpdateSunPosition",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// Gate word, magic and fixture block (inside `DATA + 0x174_0000 .. + 0x178_0000`).
    const GATE: u32 = DATA + 0x4ea0;
    const MAGIC: u32 = 0x5e47_f204;
    const F: u32 = DATA + 0x174_0000;
    const ENTRY: u32 = 0x002f_4db8;

    const FX: u32 = F;
    const CAM: u32 = F + 0x1000;
    const GFX: u32 = F + 0x2000;
    const VT: u32 = F + 0x4000;
    /// Fixture answers: the texture, the azimuth and elevation of views 6 and 7, the off-screen
    /// answer and the projected point.
    const CFG: u32 = F + 0x5000;
    const CFG_TEXTURE: u32 = CFG;
    const CFG_ANGLES: u32 = CFG + 0x10;
    const CFG_OFF_SCREEN: u32 = CFG + 0x30;
    const CFG_POINT: u32 = CFG + 0x40;
    /// The position the slots were given, as the two fakes saw it.
    const JOURNAL: u32 = F + 0x5200;

    /// The two camera-interface slots point at functions nothing else here calls (the world
    /// painter's sun red and green getters), faked.
    const OFF_SCREEN_TARGET: u32 = 0x002e_e100;
    const PROJECT_TARGET: u32 = 0x002e_e148;

    macro_rules! sun_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    /// A getter answers a float in `f0` from the fixture (the view picks the column).
    fn angle_answer(c: &mut Cpu, target: u32, column: u32) {
        let view = c.g[A0][0] as u32;
        let at = CFG_ANGLES + 8 * (view & 1) + 4 * column;
        c.f[0] = c.bus.read32(at);
        fakes::fake_call(c, target);
    }

    /// Journal the sun position a slot was given (a1 for the off-screen test, a2 for the
    /// projection), in the fixture (outside the stack window the oracle skips).
    fn journal_sun(c: &mut Cpu, at: u32, sun: u32) {
        for k in 0..4 {
            let w = c.bus.read32(sun.wrapping_add(4 * k));
            c.bus.write32(JOURNAL + at + 4 * k, w);
        }
    }

    sun_fakes! {
        sf_texture s09 OVERRIDE_002EE220 f_002ee220__generated |c| fakes::fake_call(c, 0x002e_e220);
        sf_azimuth s09 OVERRIDE_002EE0B8 f_002ee0b8__generated |c| angle_answer(c, 0x002e_e0b8, 0);
        sf_elevation s09 OVERRIDE_002EE070 f_002ee070__generated |c| angle_answer(c, 0x002e_e070, 1);
        // The owned `sin_cos` core replaces the old body's two calls: run it for real, unrecorded.
        sf_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| fakes::fold(c, ssx3_ee::s10::f_0031be50__generated);
        sf_off_screen s09 OVERRIDE_002EE100 f_002ee100__generated |c| {
            let sun = c.g[A1][0] as u32;
            journal_sun(c, 0, sun);
            fakes::fake_call(c, OFF_SCREEN_TARGET)
        };
        sf_project s09 OVERRIDE_002EE148 f_002ee148__generated |c| {
            // The projection writes its point through `a0`.
            let out = c.g[A0][0] as u32;
            let sun = c.g[A2][0] as u32;
            journal_sun(c, 0x10, sun);
            for k in 0..4 {
                let w = c.bus.read32(CFG_POINT + 4 * k);
                c.bus.write32(out.wrapping_add(4 * k), w);
            }
            fakes::fake_call(c, PROJECT_TARGET)
        };
    }

    fn uf(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        (lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)).to_bits()
    }

    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            // The sun texture: -1 (no sun) for some seeds.
            0x002e_e220 => Map::AsWith(*r, c.bus.read32(CFG_TEXTURE) as i32 as i64 as u64),
            // The slots take no float: the old body's `f12` leftover (the angle) is not compared.
            OFF_SCREEN_TARGET => {
                let mut a = *r;
                a[5] = 0;
                a[6] = 0;
                Map::AsWith(a, c.bus.read32(CFG_OFF_SCREEN) as u64)
            }
            PROJECT_TARGET => {
                let mut a = *r;
                a[5] = 0;
                a[6] = 0;
                Map::As(a)
            }
            _ => Map::Keep,
        }
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e47_f204_0000, 0);
        // The folded `Math_SinCos` reads its `.lit4` constants from the image.
        elf_image(c);
        c.pc = ENTRY;
        arm(c);
        // `.lit4`: degrees to radians, the default azimuth and elevation.
        c.bus.write32(
            GAME_GP - LIT_ANGLE_SCALE,
            (std::f32::consts::PI / 180.0).to_bits(),
        );
        c.bus
            .write32(GAME_GP - LIT_DEFAULT_AZIMUTH, uf(&mut r, 0.5, 3.0));
        c.bus
            .write32(GAME_GP - LIT_DEFAULT_ELEVATION, uf(&mut r, 0.1, 1.4));
        // The camera interface: the graphics object, its vtable and the two slots.
        c.bus.write32(GAME_GP + LENS_GRAPHICS_GP, GFX);
        c.bus.write32(GFX + GRAPHICS_VTABLE, VT);
        for (slot, target) in [
            (SLOT_OFF_SCREEN, OFF_SCREEN_TARGET),
            (SLOT_PROJECT, PROJECT_TARGET),
        ] {
            let delta = (r.next_u32() as i16) as u16;
            c.bus.write16(VT + slot, delta);
            c.bus.write32(VT + slot + 4, target);
        }
        // The painter: no sun for a quarter of the seeds; angles in degrees, zero for some seeds
        // (both zero: the `.lit4` default angles).
        let texture = if seed % 4 == 0 {
            u32::MAX
        } else {
            r.next_u32() % 8
        };
        c.bus.write32(CFG_TEXTURE, texture);
        for view in 0..2u32 {
            let az = if seed % 3 == 0 {
                0
            } else {
                uf(&mut r, -360.0, 360.0)
            };
            let el = if seed % 5 < 2 {
                0
            } else {
                uf(&mut r, -90.0, 90.0)
            };
            c.bus.write32(CFG_ANGLES + 8 * view, az);
            c.bus.write32(CFG_ANGLES + 8 * view + 4, el);
        }
        c.bus.write32(
            CFG_OFF_SCREEN,
            if seed % 4 == 3 {
                1 + r.next_u32() % 5
            } else {
                0
            },
        );
        // The projected point: inside, outside and across the viewport edges.
        c.bus.write32(CFG_POINT, uf(&mut r, -100.0, 800.0));
        c.bus.write32(CFG_POINT + 4, uf(&mut r, -100.0, 600.0));
        c.bus.write32(CFG_POINT + 8, uf(&mut r, 0.0, 1.0));
        c.bus.write32(CFG_POINT + 12, uf(&mut r, 0.0, 1.0));
        // The camera: the viewport words, the view rows with the translation, the far distance.
        for i in 0..4 {
            c.bus.write32(CAM + 4 * i, uf(&mut r, 0.0, 640.0));
        }
        for i in 4..0x16 {
            c.bus.write32(CAM + 4 * i, uf(&mut r, -2.0, 2.0));
        }
        for i in 0..3 {
            c.bus
                .write32(CAM + CAM_TRANSLATION + 4 * i, uf(&mut r, -1000.0, 1000.0));
        }
        c.bus.write32(CAM + CAM_FAR, uf(&mut r, 1000.0, 5000.0));
        fill(c, &mut r, FX, 0x220 / 4);
        c.g[A0][0] = sx(FX);
        c.g[A1][0] = sx(CAM);
        c.g[A2][0] = match seed % 7 {
            0..=2 => 0,
            3 => (r.next_u32() as u64) << 32,
            _ => r.next_u32() as u64 | 1,
        };
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s09::f_002f4db8__generated(c);
    }

    fn new(c: &mut Cpu) {
        a_lens_fx_update_sun_position(c);
    }

    /// `LensFX_UpdateSunPosition` against the generated body, the painter's getters and the two
    /// camera-interface slots faked (compared by their arguments; the slots journal the sun
    /// position they get and the projection writes its point), `Math_SinCos` folded (the typed
    /// side uses the owned core).
    ///
    /// Branches reached: no sun (texture -1); view 6 and view 7 (`alt` zero, nonzero in the low
    /// word, nonzero only in the high word); painter angles with the azimuth zero, the elevation
    /// zero, both nonzero, and both zero (the `.lit4` default angles); off screen (flags and
    /// occlusion cleared) and on screen: the projected point at several places around the
    /// viewport (negative coordinates, both edges, in between), clamping each coordinate to 0 or
    /// the edge minus 16 or leaving it; both slot deltas of either sign.
    #[test]
    fn lens_fx_update_sun_position_boundary() {
        fakes::boundary_mapped(old, new, 300, &setup, map, &[]);
    }
}
