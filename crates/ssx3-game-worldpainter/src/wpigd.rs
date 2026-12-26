//! `wpigd` (world painter), native (cluster n26, list `list-n26-worldpainter-wpigd-1`):
//! the world-painter instance-data constructors, the weather state save and the weather blend.
//!
//! The instance-data records are typed objects (`ssx3_game_base::world_painter`): the
//! constructors adopt their block, the blend reads and writes the weather kind's words. The
//! vtable words and the `gp`-relative float literals stay guest words. Calls into code that is
//! still register-level use `call_full` by address with whole 64-bit argument lanes. Floats in
//! the blend use [`FpuF32`] in the old FPU operation order.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves, FPU register
//! leftovers of the constructors, and stale argument registers for callees that ignore them.
//! Kernel services: none.

use crate::abi::{arg64, farg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::world_painter::{
    WpAmbience, WpCamera, WpDanger, WpFog, WpKind, WpLightGlow, WpMix, WpMusicTrigger,
    WpScreenTint, WpSkyBox, WpSpeech, WpSun, WpSurface, WpWeather, read_kind, with_kind,
};

type R<T> = Result<T, Unwound>;

// --- Instance-data layout offsets and descriptors. -------------------------------------------

const WPIGD_VTABLE: u32 = 0x04;
const F32_ONE: u32 = 0x3f80_0000;
const F32_ZERO: u32 = 0x0000_0000;
const F32_SIX: u32 = 0x40c0_0000;
const F32_TEN: u32 = 0x4120_0000;

const LIGHT_GLOW_ONE: [u32; 10] = [0x08, 0x0c, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x28, 0x2c];
const LIGHT_GLOW_ZERO: [u32; 4] = [0x30, 0x34, 0x38, 0x3c];

const SCREEN_TINT_ONE: [u32; 6] = [0x08, 0x0c, 0x10, 0x14, 0x18, 0x1c];
const SCREEN_TINT_ZERO: [u32; 6] = [0x20, 0x24, 0x28, 0x2c, 0x30, 0x34];

const SUN_ZERO_LOW: [u32; 4] = [0x08, 0x0c, 0x10, 0x14];
const SUN_ONE_MID: [u32; 8] = [0x18, 0x1c, 0x20, 0x24, 0x28, 0x2c, 0x30, 0x34];
const SUN_ZERO_HIGH: [u32; 2] = [0x38, 0x3c];
const SUN_ONE_HIGH: [u32; 4] = [0x40, 0x44, 0x48, 0x4c];

const WEATHER_ZERO: [u32; 14] = [
    0x08, 0x0c, 0x18, 0x1c, 0x20, 0x24, 0x28, 0x2c, 0x48, 0x4c, 0x50, 0x54, 0x58, 0x5c,
];
const WEATHER_SIX: [u32; 2] = [0x10, 0x14];
const WEATHER_TEN: [u32; 2] = [0x30, 0x34];
const WEATHER_ONE: [u32; 18] = [
    0x38, 0x3c, 0x40, 0x44, 0x60, 0x64, 0x68, 0x6c, 0x70, 0x74, 0x78, 0x7c, 0x88, 0x8c, 0x90, 0x94,
    0x98, 0x9c,
];
const WEATHER_FOG: [u32; 2] = [0x80, 0x84];

// `gp`-relative literals (`lwc1 [gp - off]`).
const GP_MUSIC_TRIGGER_VALUE: u32 = 0x42fc;
const GP_MIX_VALUE: u32 = 0x42f8;
const GP_AMBIENCE_VALUE: u32 = 0x42f4;
const GP_SPEECH_VALUE: u32 = 0x42f0;
const GP_CAMERA_FRAME: u32 = 0x42ec;
const GP_CAMERA_TRAVEL: u32 = 0x42e8;
const GP_FOG_F0: u32 = 0x42d0;
const GP_FOG_F2: u32 = 0x42d4;
const GP_FOG_F1: u32 = 0x42d8;
const GP_FOG_F3: u32 = 0x42dc;
const GP_FOG_F4: u32 = 0x42e0;
const GP_FOG_F5: u32 = 0x42e4;
const GP_LIGHT_GLOW_VALUE: u32 = 0x42cc;
const GP_SCREEN_TINT_VALUE: u32 = 0x42c8;
const GP_SKY_BOX_VALUE: u32 = 0x42c4;
const GP_SUN_VALUE: u32 = 0x42c0;
const GP_SURFACE_VALUE: u32 = 0x42bc;
const GP_WEATHER_FOG: u32 = 0x42b4;
const GP_WEATHER_VALUE: u32 = 0x42b0;
const GP_DANGER_VALUE: u32 = 0x42ac;

// --- Weather layout. --------------------------------------------------------------------------

const WEATHER_VPTR: u32 = 0x04;
const WEATHER_PAIRS: u32 = 0x08;
const WEATHER_KEY_VALUES: u32 = 0x04;
const WEATHER_VT_HOOK_DELTA: u32 = 0x218;
const WEATHER_VT_HOOK: u32 = 0x21c;
const WEATHER_PAIR_STRIDE: u32 = 8;
const WEATHER_KEY_STRIDE: u32 = 4;

const SAVE_OWNER_VTABLE: u32 = 0x00;
const SAVE_OWNER_SLOT_DELTA: u32 = 0x08;
const SAVE_OWNER_SLOT_FUNC: u32 = 0x0c;
const SAVE_READ_SIZE: u32 = 4;
const SAVE_FIRST_FIELD: u32 = 0x08;
const SAVE_FIELD_STRIDE: u32 = 8;
const SAVE_CALLS: u32 = 38;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd(c: &mut Cpu, at: u32) -> u32 {
    c.bus.read32(at)
}

#[inline]
fn gp_word(c: &mut Cpu, off: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd(c, gp.wrapping_sub(off))
}

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Instance-data constructors. ---------------------------------------------------------------

/// Store the kind's vtable word (it stays a guest word), adopt the block as kind `K` and let `f`
/// set its fields: the constructors write every word of the block, so none of the old bytes matter.
fn construct<K: WpKind>(c: &mut Cpu, this_full: u64, f: impl FnOnce(&mut K)) -> u64 {
    let this = this_full as u32;
    c.sw(this.wrapping_add(WPIGD_VTABLE), K::VTABLE as u64);
    f(c.object::<K>(this));
    this_full
}

/// Set the value words at `offsets` (all inside the kind's values) to `bits`.
fn set_words<K: WpKind>(d: &mut K, offsets: &[u32], bits: u32) {
    for &off in offsets {
        let held = d.set_word(off, bits);
        debug_assert!(held, "value word {off:#x}");
    }
}

/// `tWPIGD_MusicTrigger* tWPIGD_MusicTrigger_ctor(tWPIGD_MusicTrigger* self)` (0x2bc6f8):
/// the literal at `+0`, `-1` sentinels at `+8..+0x14`.
pub fn twpigd_music_trigger_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let value = gp_word(c, GP_MUSIC_TRIGGER_VALUE);
    construct(c, this_full, |d: &mut WpMusicTrigger| {
        d.travel = FpuF32(value);
        d.kind = -1;
        d.last_kind = -1;
        d.value = -1;
        d.last_value = -1;
    })
}

/// `tWPIGD_Mix* tWPIGD_Mix_ctor(tWPIGD_Mix* self)` (0x2bc728).
pub fn twpigd_mix_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let value = gp_word(c, GP_MIX_VALUE);
    construct(c, this_full, |d: &mut WpMix| {
        d.travel = FpuF32(value);
        d.mix_preset = -1;
        d.last_mix_preset = -1;
    })
}

/// `tWPIGD_Ambience* tWPIGD_Ambience_ctor(tWPIGD_Ambience* self)` (0x2bc750).
pub fn twpigd_ambience_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let value = gp_word(c, GP_AMBIENCE_VALUE);
    construct(c, this_full, |d: &mut WpAmbience| {
        d.travel = FpuF32(value);
        d.bank_id = -1;
        d.last_bank_id = -1;
    })
}

/// `tWPIGD_Speech* tWPIGD_Speech_ctor(tWPIGD_Speech* self)` (0x2bc778).
pub fn twpigd_speech_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let value = gp_word(c, GP_SPEECH_VALUE);
    construct(c, this_full, |d: &mut WpSpeech| {
        d.travel = FpuF32(value);
        d.speech_id = -1;
        d.last_speech_id = -1;
    })
}

/// `tWPIGD_Camera* tWPIGD_Camera_ctor(tWPIGD_Camera* self)` (0x2bc7a0): the frame literal as
/// the draw distance (and its last value), the travel literal at `+0`.
pub fn twpigd_camera_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let frame = FpuF32(gp_word(c, GP_CAMERA_FRAME));
    let travel = FpuF32(gp_word(c, GP_CAMERA_TRAVEL));
    construct(c, this_full, |d: &mut WpCamera| {
        d.draw_distance = frame;
        d.travel = travel;
        d.last_draw_distance = frame;
    })
}

/// `tWPIGD_Fog* tWPIGD_Fog_ctor(tWPIGD_Fog* self)` (0x2bc7c8): the zero density, and five
/// literal pairs from `+0x10`.
pub fn twpigd_fog_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let f5 = FpuF32(gp_word(c, GP_FOG_F5));
    let f4 = FpuF32(gp_word(c, GP_FOG_F4));
    let f3 = FpuF32(gp_word(c, GP_FOG_F3));
    let f1 = FpuF32(gp_word(c, GP_FOG_F1));
    let f2 = FpuF32(gp_word(c, GP_FOG_F2));
    let f0 = FpuF32(gp_word(c, GP_FOG_F0));
    construct(c, this_full, |d: &mut WpFog| {
        d.travel = f0;
        d.density = FpuF32::ZERO;
        d.last_density = FpuF32::ZERO;
        d.near = f5;
        d.last_near = f5;
        d.far = f4;
        d.last_far = f4;
        d.colour_r = f3;
        d.last_colour_r = f3;
        d.colour_g = f1;
        d.last_colour_g = f1;
        d.colour_b = f2;
        d.last_colour_b = f2;
    })
}

/// `tWPIGD_LightGlow* tWPIGD_LightGlow_ctor(tWPIGD_LightGlow* self)` (0x2bc830):
/// literal at `+0`, ten `1.0`s from `+8`, four zeros from `+0x30`.
pub fn twpigd_light_glow_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let value = gp_word(c, GP_LIGHT_GLOW_VALUE);
    construct(c, this_full, |d: &mut WpLightGlow| {
        d.travel = FpuF32(value);
        set_words(d, &LIGHT_GLOW_ONE, F32_ONE);
        set_words(d, &LIGHT_GLOW_ZERO, F32_ZERO);
    })
}

/// `tWPIGD_ScreenTint* tWPIGD_ScreenTint_ctor(tWPIGD_ScreenTint* self)` (0x2bc890):
/// literal at `+0`, six `1.0`s from `+8`, six zeros from `+0x20`.
pub fn twpigd_screen_tint_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let value = gp_word(c, GP_SCREEN_TINT_VALUE);
    construct(c, this_full, |d: &mut WpScreenTint| {
        d.travel = FpuF32(value);
        set_words(d, &SCREEN_TINT_ONE, F32_ONE);
        set_words(d, &SCREEN_TINT_ZERO, F32_ZERO);
    })
}

/// `tWPIGD_SkyBox* tWPIGD_SkyBox_ctor(tWPIGD_SkyBox* self)` (0x2bc8e8): literal at `+0`,
/// a zero rotation.
pub fn twpigd_sky_box_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let value = gp_word(c, GP_SKY_BOX_VALUE);
    construct(c, this_full, |d: &mut WpSkyBox| {
        d.rotation = FpuF32::ZERO;
        d.travel = FpuF32(value);
        d.last_rotation = FpuF32::ZERO;
    })
}

/// `tWPIGD_Sun* tWPIGD_Sun_ctor(tWPIGD_Sun* self)` (0x2bc910): literal at `+0`, zeros at
/// `+8..+0x14` and `+0x38`/`+0x3c`, ones at `+0x18..+0x34` and `+0x40..+0x4c`.
pub fn twpigd_sun_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let value = gp_word(c, GP_SUN_VALUE);
    construct(c, this_full, |d: &mut WpSun| {
        d.travel = FpuF32(value);
        set_words(d, &SUN_ZERO_LOW, F32_ZERO);
        set_words(d, &SUN_ONE_MID, F32_ONE);
        set_words(d, &SUN_ZERO_HIGH, F32_ZERO);
        set_words(d, &SUN_ONE_HIGH, F32_ONE);
    })
}

/// `tWPIGD_Surface* tWPIGD_Surface_ctor(tWPIGD_Surface* self)` (0x2bc980): literal at `+0`,
/// a sparkle density of `1.0`.
pub fn twpigd_surface_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let value = gp_word(c, GP_SURFACE_VALUE);
    construct(c, this_full, |d: &mut WpSurface| {
        d.snow_sparkle_density = FpuF32::ONE;
        d.travel = FpuF32(value);
        d.last_snow_sparkle_density = FpuF32::ONE;
    })
}

/// `tWPIGD_Weather* tWPIGD_Weather_ctor(tWPIGD_Weather* self)` (0x2bcaf8): the value literal at
/// `+0` and nineteen pairs from `+8` with `0`, `6`, `10`, `1` and the fog literal.
pub fn twpigd_weather_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let fog = gp_word(c, GP_WEATHER_FOG);
    let value = gp_word(c, GP_WEATHER_VALUE);
    construct(c, this_full, |d: &mut WpWeather| {
        d.travel = FpuF32(value);
        set_words(d, &WEATHER_SIX, F32_SIX);
        set_words(d, &WEATHER_TEN, F32_TEN);
        set_words(d, &WEATHER_ZERO, F32_ZERO);
        set_words(d, &WEATHER_ONE, F32_ONE);
        set_words(d, &WEATHER_FOG, fog);
    })
}

/// `tWPIGD_Danger* tWPIGD_Danger_ctor(tWPIGD_Danger* self)` (0x2bcbd0): literal at `+0`,
/// a zero level and a zero point rate.
pub fn twpigd_danger_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let value = gp_word(c, GP_DANGER_VALUE);
    construct(c, this_full, |d: &mut WpDanger| {
        d.travel = FpuF32(value);
        d.level = 0;
        d.last_level = 0;
        d.point_rate = FpuF32::ZERO;
        d.last_point_rate = FpuF32::ZERO;
    })
}

// --- Weather_SaveState (0x2bfeb0). -------------------------------------------------------------

/// `void tWPIGD_Weather_SaveState(void* self, Stream* stream)` (0x2bfeb0): 38 virtual stream
/// calls, alternating the 19 weather fields `self+8+8k` with `self` itself, each with size 4.
/// The owner's vtable pointer, slot delta and method are re-read before every call; the this
/// pointer is `sx(owner + delta)`, the field pointers are `sx(self + field)` and the odd calls
/// forward the whole incoming `self`.
pub fn weather_save_state(c: &mut Cpu, self_full: u64, owner_full: u64) -> R<()> {
    let self_lo = self_full as u32;
    let owner_lo = owner_full as u32;
    for i in 0..SAVE_CALLS {
        let vt = rd(c, owner_lo.wrapping_add(SAVE_OWNER_VTABLE));
        let delta = c.lh(vt.wrapping_add(SAVE_OWNER_SLOT_DELTA)) as u32;
        let target = rd(c, vt.wrapping_add(SAVE_OWNER_SLOT_FUNC));
        let a0 = sx(owner_lo.wrapping_add(delta));
        let a1 = if i % 2 == 0 {
            let field = SAVE_FIRST_FIELD.wrapping_add(SAVE_FIELD_STRIDE.wrapping_mul(i / 2));
            sx(self_lo.wrapping_add(field))
        } else {
            self_full
        };
        // The stream copies the four bytes at `a1` out of the guest block.
        c.peek_span(a1 as u32, SAVE_READ_SIZE, |c| {
            call_full(c, target, [a0, a1, SAVE_READ_SIZE as u64, 0, 0, 0, 0, 0])
        })?;
    }
    Ok(())
}

// --- Weather_Blend (0x2bd698). -----------------------------------------------------------------

/// Set the value word at `offset` of the weather data at `this`: one typed access per store, as
/// the old body stored (the target keys are guest bytes read between the stores).
fn set_weather_word(c: &mut Cpu, this: u32, offset: u32, bits: u32) {
    with_kind::<WpWeather, _>(c, this, |d| {
        let held = d.set_word(offset, bits);
        debug_assert!(held, "weather word {offset:#x}");
    });
}

/// One compiled scheduling group of the weather blend: the first pair goes through the
/// accumulator, the next `count - 1` old currents are loaded up front and scaled by `1 - w`,
/// then each pair writes `w * key + (1 - w) * old` and copies the key to its target word.
/// With `tail`, the last pair's accumulator uses the separate final register as in the
/// compiled code (same value; read/store order preserved for aliasing targets).
fn blend_group(
    c: &mut Cpu,
    this: u32,
    key: u32,
    w: FpuF32,
    inv: FpuF32,
    first: u32,
    count: u32,
    _tail: bool,
) {
    let cur_off = |i: u32| WEATHER_PAIRS + WEATHER_PAIR_STRIDE * i;
    let key_at = |i: u32| {
        key.wrapping_add(WEATHER_KEY_VALUES)
            .wrapping_add(WEATHER_KEY_STRIDE.wrapping_mul(i))
    };

    let first_key = FpuF32(rd(c, key_at(first)));
    let curs = read_kind::<WpWeather, _>(c, this, |d| {
        std::array::from_fn::<FpuF32, 7, _>(|j| {
            d.word(cur_off(first + j as u32))
                .map_or(FpuF32::ZERO, FpuF32)
        })
    });
    let scaled_first_key = w * first_key;
    let scaled_first_cur = inv * curs[0];

    let mut old = [FpuF32::ZERO; 7];
    for j in 1..count {
        old[j as usize] = inv * curs[j as usize];
    }

    let new_first = scaled_first_key + scaled_first_cur;
    set_weather_word(c, this, cur_off(first), new_first.0);
    let first_target = rd(c, key_at(first));
    set_weather_word(c, this, cur_off(first) + 4, first_target);

    for j in 1..count {
        let i = first + j;
        let k = FpuF32(rd(c, key_at(i)));
        let new = w * k + old[j as usize];
        set_weather_word(c, this, cur_off(i), new.0);
        let target = rd(c, key_at(i));
        set_weather_word(c, this, cur_off(i) + 4, target);
    }
}

/// `void tWPIGD_Weather::Blend(const tWPIGD_Weather* target, float t)` (0x2bd698): call the
/// vtable hook at `+0x218`, blend the 19 `{current, target}` pairs at `self+8` toward the 19
/// keys at `target+4` with `w = t * t`, then call the hook again.
pub fn twpigd_weather_blend(c: &mut Cpu, self_full: u64, target_full: u64, t: FpuF32) -> R<()> {
    let this = self_full as u32;
    let target = target_full as u32;
    let vt = rd(c, this.wrapping_add(WEATHER_VPTR));
    let w = t * t;
    let delta = c.lh(vt.wrapping_add(WEATHER_VT_HOOK_DELTA)) as u32;
    let hook = rd(c, vt.wrapping_add(WEATHER_VT_HOOK));
    let a0 = sx(this.wrapping_add(delta));
    call_full(c, hook, [a0, 0, 0, 0, 0, 0, 0, 0])?;

    let inv = FpuF32::ONE - w;
    blend_group(c, this, target, w, inv, 0, 7, false);
    blend_group(c, this, target, w, inv, 7, 7, false);
    blend_group(c, this, target, w, inv, 14, 5, true);

    let vt = rd(c, this.wrapping_add(WEATHER_VPTR));
    let delta = c.lh(vt.wrapping_add(WEATHER_VT_HOOK_DELTA)) as u32;
    let hook = rd(c, vt.wrapping_add(WEATHER_VT_HOOK));
    let a0 = sx(this.wrapping_add(delta));
    call_full(c, hook, [a0, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

macro_rules! ctor_adapter {
    ($adapter:ident, $typed:ident $(,)?) => {
        fn $adapter(c: &mut Cpu) {
            let this = arg64(c, 0);
            let v = $typed(c, this);
            c.g[V0][0] = v;
            ret(c);
        }
    };
}

ctor_adapter!(a_twpigd_music_trigger_ctor, twpigd_music_trigger_ctor);
ctor_adapter!(a_twpigd_mix_ctor, twpigd_mix_ctor);
ctor_adapter!(a_twpigd_ambience_ctor, twpigd_ambience_ctor);
ctor_adapter!(a_twpigd_speech_ctor, twpigd_speech_ctor);
ctor_adapter!(a_twpigd_camera_ctor, twpigd_camera_ctor);
ctor_adapter!(a_twpigd_fog_ctor, twpigd_fog_ctor);
ctor_adapter!(a_twpigd_light_glow_ctor, twpigd_light_glow_ctor);
ctor_adapter!(a_twpigd_screen_tint_ctor, twpigd_screen_tint_ctor);
ctor_adapter!(a_twpigd_sky_box_ctor, twpigd_sky_box_ctor);
ctor_adapter!(a_twpigd_sun_ctor, twpigd_sun_ctor);
ctor_adapter!(a_twpigd_surface_ctor, twpigd_surface_ctor);
ctor_adapter!(a_twpigd_weather_ctor, twpigd_weather_ctor);
ctor_adapter!(a_twpigd_danger_ctor, twpigd_danger_ctor);

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_weather_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = weather_save_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_twpigd_weather_blend(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_weather_blend(c, arg64(c, 0), arg64(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_c6f8,
        a_twpigd_music_trigger_ctor,
        "tWPIGD_MusicTrigger_ctor",
    ),
    (0x002b_c728, a_twpigd_mix_ctor, "tWPIGD_Mix_ctor"),
    (0x002b_c750, a_twpigd_ambience_ctor, "tWPIGD_Ambience_ctor"),
    (0x002b_c778, a_twpigd_speech_ctor, "tWPIGD_Speech_ctor"),
    (0x002b_c7a0, a_twpigd_camera_ctor, "tWPIGD_Camera_ctor"),
    (0x002b_c7c8, a_twpigd_fog_ctor, "tWPIGD_Fog_ctor"),
    (
        0x002b_c830,
        a_twpigd_light_glow_ctor,
        "tWPIGD_LightGlow_ctor",
    ),
    (
        0x002b_c890,
        a_twpigd_screen_tint_ctor,
        "tWPIGD_ScreenTint_ctor",
    ),
    (0x002b_c8e8, a_twpigd_sky_box_ctor, "tWPIGD_SkyBox_ctor"),
    (0x002b_c910, a_twpigd_sun_ctor, "tWPIGD_Sun_ctor"),
    (0x002b_c980, a_twpigd_surface_ctor, "tWPIGD_Surface_ctor"),
    (0x002b_caf8, a_twpigd_weather_ctor, "tWPIGD_Weather_ctor"),
    (0x002b_cbd0, a_twpigd_danger_ctor, "tWPIGD_Danger_ctor"),
    (
        0x002b_feb0,
        a_weather_save_state,
        "tWPIGD_Weather_SaveState",
    ),
    (0x002b_d698, a_twpigd_weather_blend, "tWPIGD_Weather_Blend"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `wpigd`).
    const GATE: u32 = DATA + 0x3c60;
    const MAGIC: u32 = 0x5e26_0014;

    // This module's private fixture range: 0x1d8_0000 .. 0x1dc_0000.
    const FIX: u32 = 0x1d8_0000;
    const RESULT: u32 = FIX;
    const OBJ: u32 = FIX + 0x1000;
    const SELF: u32 = FIX + 0x2000;
    const OWNER: u32 = FIX + 0x3000;
    const VT: u32 = FIX + 0x4000;
    const TARGET: u32 = FIX + 0x5000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => r.next_u32() as i16,
        }
    }

    fn put_lit(c: &mut Cpu, r: &mut Rng, off: u32) {
        put32(c, GAME_GP.wrapping_sub(off), r.next_u32());
    }

    /// Half of the seeds: a typed object of kind `K` lives at `at` before the call, and its
    /// block then holds other words (the typed side has to read the object, not a stale block;
    /// the old side is run on released objects).
    fn live<K: WpKind>(c: &mut Cpu, r: &mut Rng, at: u32, seed: u32) {
        if seed % 2 == 1 {
            c.object::<K>(at);
            fill(c, r, at, K::BYTES / 4);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        r
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- tWPIGD_MusicTrigger_ctor. -------------------------------------------------------------
    // Branches: none (straight line); the object pointer carries ignored high halves and the
    // literal, neighbour words and `-1` sentinels are checked in RAM.

    pair_u64!(
        old_music_trigger_ctor,
        new_music_trigger_ctor,
        ssx3_ee::s08::f_002bc6f8__generated,
        a_twpigd_music_trigger_ctor
    );

    #[test]
    fn twpigd_music_trigger_ctor_boundary() {
        fakes::boundary_mapped(
            old_music_trigger_ctor,
            new_music_trigger_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c6f8);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpMusicTrigger>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_MUSIC_TRIGGER_VALUE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Mix_ctor. ----------------------------------------------------------------------
    // Branches: none (straight line); high halves of the object pointer are ignored.

    pair_u64!(
        old_mix_ctor,
        new_mix_ctor,
        ssx3_ee::s08::f_002bc728__generated,
        a_twpigd_mix_ctor
    );

    #[test]
    fn twpigd_mix_ctor_boundary() {
        fakes::boundary_mapped(
            old_mix_ctor,
            new_mix_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c728);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpMix>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_MIX_VALUE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Ambience_ctor. -----------------------------------------------------------------
    // Branches: none (straight line).

    pair_u64!(
        old_ambience_ctor,
        new_ambience_ctor,
        ssx3_ee::s08::f_002bc750__generated,
        a_twpigd_ambience_ctor
    );

    #[test]
    fn twpigd_ambience_ctor_boundary() {
        fakes::boundary_mapped(
            old_ambience_ctor,
            new_ambience_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c750);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpAmbience>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_AMBIENCE_VALUE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Speech_ctor. -------------------------------------------------------------------
    // Branches: none (straight line).

    pair_u64!(
        old_speech_ctor,
        new_speech_ctor,
        ssx3_ee::s08::f_002bc778__generated,
        a_twpigd_speech_ctor
    );

    #[test]
    fn twpigd_speech_ctor_boundary() {
        fakes::boundary_mapped(
            old_speech_ctor,
            new_speech_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c778);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpSpeech>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_SPEECH_VALUE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Camera_ctor. -------------------------------------------------------------------
    // Branches: none (straight line); the two distinct literals at `+8`/`+0xc` and `+0`.

    pair_u64!(
        old_camera_ctor,
        new_camera_ctor,
        ssx3_ee::s08::f_002bc7a0__generated,
        a_twpigd_camera_ctor
    );

    #[test]
    fn twpigd_camera_ctor_boundary() {
        fakes::boundary_mapped(
            old_camera_ctor,
            new_camera_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c7a0);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpCamera>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_CAMERA_FRAME);
                put_lit(c, &mut r, GP_CAMERA_TRAVEL);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Fog_ctor. ----------------------------------------------------------------------
    // Branches: none (straight line); six distinct literals and the zero pair.

    pair_u64!(
        old_fog_ctor,
        new_fog_ctor,
        ssx3_ee::s08::f_002bc7c8__generated,
        a_twpigd_fog_ctor
    );

    #[test]
    fn twpigd_fog_ctor_boundary() {
        fakes::boundary_mapped(
            old_fog_ctor,
            new_fog_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c7c8);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpFog>(c, &mut r, OBJ, seed);
                for off in [
                    GP_FOG_F0, GP_FOG_F1, GP_FOG_F2, GP_FOG_F3, GP_FOG_F4, GP_FOG_F5,
                ] {
                    put_lit(c, &mut r, off);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_LightGlow_ctor. ----------------------------------------------------------------
    // Branches: none (straight line); literal, ten `1.0`s and four zeros.

    pair_u64!(
        old_light_glow_ctor,
        new_light_glow_ctor,
        ssx3_ee::s08::f_002bc830__generated,
        a_twpigd_light_glow_ctor
    );

    #[test]
    fn twpigd_light_glow_ctor_boundary() {
        fakes::boundary_mapped(
            old_light_glow_ctor,
            new_light_glow_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c830);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpLightGlow>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_LIGHT_GLOW_VALUE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_ScreenTint_ctor. ---------------------------------------------------------------
    // Branches: none (straight line); literal, six `1.0`s and six zeros.

    pair_u64!(
        old_screen_tint_ctor,
        new_screen_tint_ctor,
        ssx3_ee::s08::f_002bc890__generated,
        a_twpigd_screen_tint_ctor
    );

    #[test]
    fn twpigd_screen_tint_ctor_boundary() {
        fakes::boundary_mapped(
            old_screen_tint_ctor,
            new_screen_tint_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c890);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpScreenTint>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_SCREEN_TINT_VALUE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_SkyBox_ctor. -------------------------------------------------------------------
    // Branches: none (straight line).

    pair_u64!(
        old_sky_box_ctor,
        new_sky_box_ctor,
        ssx3_ee::s08::f_002bc8e8__generated,
        a_twpigd_sky_box_ctor
    );

    #[test]
    fn twpigd_sky_box_ctor_boundary() {
        fakes::boundary_mapped(
            old_sky_box_ctor,
            new_sky_box_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c8e8);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpSkyBox>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_SKY_BOX_VALUE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Sun_ctor. ----------------------------------------------------------------------
    // Branches: none (straight line); literal, zero blocks and one blocks.

    pair_u64!(
        old_sun_ctor,
        new_sun_ctor,
        ssx3_ee::s08::f_002bc910__generated,
        a_twpigd_sun_ctor
    );

    #[test]
    fn twpigd_sun_ctor_boundary() {
        fakes::boundary_mapped(
            old_sun_ctor,
            new_sun_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c910);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpSun>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_SUN_VALUE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Surface_ctor. ------------------------------------------------------------------
    // Branches: none (straight line).

    pair_u64!(
        old_surface_ctor,
        new_surface_ctor,
        ssx3_ee::s08::f_002bc980__generated,
        a_twpigd_surface_ctor
    );

    #[test]
    fn twpigd_surface_ctor_boundary() {
        fakes::boundary_mapped(
            old_surface_ctor,
            new_surface_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_c980);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpSurface>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_SURFACE_VALUE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Weather_ctor. ------------------------------------------------------------------
    // Branches: none (straight line); the full nineteen-pair block with both literals.

    pair_u64!(
        old_weather_ctor,
        new_weather_ctor,
        ssx3_ee::s08::f_002bcaf8__generated,
        a_twpigd_weather_ctor
    );

    #[test]
    fn twpigd_weather_ctor_boundary() {
        fakes::boundary_mapped(
            old_weather_ctor,
            new_weather_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_caf8);
                fill(c, &mut r, OBJ, 0x100 / 4);
                live::<WpWeather>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_WEATHER_FOG);
                put_lit(c, &mut r, GP_WEATHER_VALUE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Danger_ctor. -------------------------------------------------------------------
    // Branches: none (straight line).

    pair_u64!(
        old_danger_ctor,
        new_danger_ctor,
        ssx3_ee::s08::f_002bcbd0__generated,
        a_twpigd_danger_ctor
    );

    #[test]
    fn twpigd_danger_ctor_boundary() {
        fakes::boundary_mapped(
            old_danger_ctor,
            new_danger_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_cbd0);
                fill(c, &mut r, OBJ, 0x80 / 4);
                live::<WpDanger>(c, &mut r, OBJ, seed);
                put_lit(c, &mut r, GP_DANGER_VALUE);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Weather_SaveState. -------------------------------------------------------------
    // Branches: the 38-call loop; signed vtable deltas (0, +-4, extremes, random), alternating
    // field pointers `self+8+8k` and whole incoming `self`, owner/self high halves, and the
    // vtable re-read on each iteration.

    pair_u64!(
        old_weather_save_state,
        new_weather_save_state,
        ssx3_ee::s08::f_002bfeb0__generated,
        a_weather_save_state
    );

    #[test]
    fn weather_save_state_boundary() {
        fakes::boundary_mapped(
            old_weather_save_state,
            new_weather_save_state,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_feb0);
                fill(c, &mut r, SELF, 0x100 / 4);
                live::<WpWeather>(c, &mut r, SELF, seed / 2);
                fill(c, &mut r, OWNER, 0x40 / 4);
                fill(c, &mut r, VT, 0x40 / 4);
                put32(c, OWNER.wrapping_add(SAVE_OWNER_VTABLE), VT);
                put16(
                    c,
                    VT.wrapping_add(SAVE_OWNER_SLOT_DELTA),
                    delta_for(seed, &mut r) as u16,
                );
                put32(c, VT.wrapping_add(SAVE_OWNER_SLOT_FUNC), fakes::FAKE);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | OWNER as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Weather_Blend. -----------------------------------------------------------------
    // Branches: two vtable hook calls around the three compiled groups; signed deltas; edge
    // and random `t`; self/target high halves; target separate, equal to self and overlapping
    // self (`self` and `self+0x40`) to check the read/store order under aliases.

    pair_u64!(
        old_weather_blend,
        new_weather_blend,
        ssx3_ee::s08::f_002bd698__generated,
        a_twpigd_weather_blend
    );

    #[test]
    fn twpigd_weather_blend_boundary() {
        fakes::boundary_mapped(
            old_weather_blend,
            new_weather_blend,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_d698);
                fill(c, &mut r, SELF, 0x200 / 4);
                // A live object only where the keys do not alias it.
                if matches!(seed % 4, 0 | 3) {
                    live::<WpWeather>(c, &mut r, SELF, (seed / 8) % 2);
                }
                let target = match seed % 4 {
                    0 => TARGET,
                    1 => SELF,
                    2 => SELF.wrapping_add(0x40),
                    _ => TARGET.wrapping_add(0x100),
                };
                fill(c, &mut r, target, 0x100 / 4);
                fill(c, &mut r, VT, 0x260 / 4);
                put32(c, SELF.wrapping_add(WEATHER_VPTR), VT);
                put16(
                    c,
                    VT.wrapping_add(WEATHER_VT_HOOK_DELTA),
                    delta_for(seed, &mut r) as u16,
                );
                put32(c, VT.wrapping_add(WEATHER_VT_HOOK), fakes::FAKE);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | target as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = match seed % 8 {
                    0 => 0.0f32.to_bits(),
                    1 => 1.0f32.to_bits(),
                    2 => 0.5f32.to_bits(),
                    3 => (-0.5f32).to_bits(),
                    4 => 2.0f32.to_bits(),
                    5 => 0.25f32.to_bits(),
                    _ => r.edge_f32(),
                };
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }
}
