//! `worldpaintermanquery_2` (worldpainter), native (`docs/plans/single-loop.md`, cluster n26,
//! list `list-n26-worldpainter-worldpaintermanquery-2`): the inherited base getters, the
//! ambience/speech/danger blends, the empty `v67` stubs, the three `IsEqual` compares, the
//! instance-data default initializers and the music-trigger/fog/light-glow/screen-tint
//! replay-frame load transfers.
//!
//! The world-painter query data are typed kinds (`ssx3_game_base::world_painter`): the blends,
//! `IsEqual` compares and default initializers read and write their fields through
//! `read_kind`/`with_kind`. The replay frame stays in guest RAM at its real layout; the
//! transfers lend the state word they read into to the frame's read slot (`lend_span`). The
//! rhs record of the blends and compares is plain guest memory. The blends call the instance
//! vtable slot at `+0x218` (`{ i16 delta; i16; u32 fn }`) with `this + delta`; the slot's `vtable` pointer is
//! re-read from `self + 4` after the first call. The replay-frame transfers are gcc 2.9x virtual
//! calls through the frame's vtable slot at `+0x10`, re-read before every transfer: the slot's
//! function receives `frame + delta` in `a0`, the state field in `a1` (the whole incoming state
//! pointer for the base word at `+0`, the sign-extended `state + offset` otherwise), and the
//! transfer size in `a2`. Calls into code that is still register-level stay `call_full` calls
//! through the function table with whole 64-bit argument lanes, so the call logs match the
//! generated bodies'.
//!
//! Floats in the blends run on [`FpuF32`] in the old operation order (`b = f * f`, `1 - b`,
//! `b * rhs + (1 - b) * self`, `cvt.s.w`/`cvt.w.s`), matching the PS2 FPU.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and stale FPU/scratch register leftovers.
//! The old bodies' `li v0, -1` leftovers in the four music-trigger/mix/ambience/speech default
//! initializers are preserved in their adapters. Unreachable branches: none (the boundary
//! fixtures unwind the virtual calls to reach the early-return paths). Kernel services: none.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, VSlot};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::world_painter::{
    WpAmbience, WpCamera, WpDanger, WpFog, WpKind, WpLightGlow, WpMix, WpMusicTrigger,
    WpScreenTint, WpSkyBox, WpSpeech, WpSun, WpSurface, read_kind, with_kind,
};

type R<T> = Result<T, Unwound>;

// --- World-painter instance layouts. ----------------------------------------------------------

/// The base record's vtable pointer and notify/blend slot.
const WPGD_VTABLE: u32 = 0x04;
const WPGD_BLEND_SLOT: u32 = 0x218;

/// Shared base word and the blend fields.
const BASE_WORD: u32 = 0x00;
const RHS_LEVEL: u32 = 0x04;
const RHS_RATE: u32 = 0x08;
/// The integer value and its last value (the one-word kinds' `+8`/`+0xc`, danger's level).
const LEVEL: u32 = 0x08;
const LAST_LEVEL: u32 = 0x0c;

/// `tWPIGD_MusicTrigger` fields.
const MUSIC_TRIGGER_A: u32 = 0x08;
const MUSIC_TRIGGER_B: u32 = 0x10;

/// Fog's six fields (density, near, far, RGB) and its gp-relative defaults.
const FOG_DENSITY: u32 = 0x08;
const FOG_NEAR: u32 = 0x10;
const FOG_FAR: u32 = 0x18;
const FOG_COLOR_R: u32 = 0x20;
const FOG_COLOR_G: u32 = 0x28;
const FOG_COLOR_B: u32 = 0x30;
const GP_FOG_NEAR: u32 = 0x42a4;
const GP_FOG_FAR: u32 = 0x42a0;
const GP_FOG_COLOR_R: u32 = 0x429c;
const GP_FOG_COLOR_G: u32 = 0x4298;
const GP_FOG_COLOR_B: u32 = 0x4294;
const GP_CAMERA_RANGE: u32 = 0x42a8;

/// LightGlow's seven fields.
const LIGHT_GLOW_CUTOFF: u32 = 0x08;
const LIGHT_GLOW_CUTOFF_SCALE: u32 = 0x10;
const LIGHT_GLOW_COPY_INTENSITY: u32 = 0x18;
const LIGHT_GLOW_SOURCE_INTENSITY: u32 = 0x20;
const LIGHT_GLOW_FRAME_INTENSITY: u32 = 0x28;
const LIGHT_GLOW_BLEND2: u32 = 0x30;
const LIGHT_GLOW_BLEND3: u32 = 0x38;

/// ScreenTint's six fields.
const SCREEN_TINT_SCALE_R: u32 = 0x08;
const SCREEN_TINT_SCALE_G: u32 = 0x10;
const SCREEN_TINT_SCALE_B: u32 = 0x18;
const SCREEN_TINT_OFFSET_R: u32 = 0x20;
const SCREEN_TINT_OFFSET_G: u32 = 0x28;
const SCREEN_TINT_OFFSET_B: u32 = 0x30;

/// Replay-frame vtable and read slot.
const FRAME_VTABLE: u32 = 0x00;
const REPLAY_FRAME_READ_SLOT: u32 = 0x10;
const TRANSFER_BYTES: u64 = 4;

/// The field orders of the four load-state transfers.
const MUSIC_TRIGGER_FIELDS: [u32; 2] = [MUSIC_TRIGGER_A, MUSIC_TRIGGER_B];
const FOG_FIELDS: [u32; 6] = [
    FOG_DENSITY,
    FOG_NEAR,
    FOG_FAR,
    FOG_COLOR_R,
    FOG_COLOR_G,
    FOG_COLOR_B,
];
const LIGHT_GLOW_FIELDS: [u32; 7] = [
    LIGHT_GLOW_CUTOFF,
    LIGHT_GLOW_CUTOFF_SCALE,
    LIGHT_GLOW_COPY_INTENSITY,
    LIGHT_GLOW_SOURCE_INTENSITY,
    LIGHT_GLOW_FRAME_INTENSITY,
    LIGHT_GLOW_BLEND2,
    LIGHT_GLOW_BLEND3,
];
const SCREEN_TINT_FIELDS: [u32; 6] = [
    SCREEN_TINT_SCALE_R,
    SCREEN_TINT_SCALE_G,
    SCREEN_TINT_SCALE_B,
    SCREEN_TINT_OFFSET_R,
    SCREEN_TINT_OFFSET_G,
    SCREEN_TINT_OFFSET_B,
];

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`).
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<()> {
    icall(c, target, &Args::whole(&regs))?;
    Ok(())
}

/// The world-painter instance's notify/blend virtual call (`this + delta`).
fn vcall_blend(c: &mut Cpu, this: u32, vt: u32) -> R<()> {
    let slot = VSlot::read(c, vt as u64, WPGD_BLEND_SLOT);
    call_full(
        c,
        slot.func as u32,
        [slot.this(this as u64), 0, 0, 0, 0, 0, 0, 0],
    )
}

/// One replay-frame read transfer for the state word at `offset`.
fn transfer(c: &mut Cpu, state_full: u64, frame_full: u64, offset: u32) -> R<()> {
    let vt = c.lw((frame_full as u32).wrapping_add(FRAME_VTABLE));
    let slot = VSlot::read(c, vt, REPLAY_FRAME_READ_SLOT);
    let a0 = slot.this(frame_full);
    let a1 = if offset == BASE_WORD {
        state_full
    } else {
        sx((state_full as u32).wrapping_add(offset)) as u64
    };
    // The frame's read slot writes the word through the pointer: lend the kind's object.
    c.lend_span(a1 as u32, TRANSFER_BYTES as u32, |c| {
        call_full(c, slot.func as u32, [a0, a1, TRANSFER_BYTES, 0, 0, 0, 0, 0])
    })
}

/// Each listed field followed by the state's base word.
fn transfer_pairs(c: &mut Cpu, state_full: u64, frame_full: u64, fields: &[u32]) -> R<()> {
    for &offset in fields {
        transfer(c, state_full, frame_full, offset)?;
        transfer(c, state_full, frame_full, BASE_WORD)?;
    }
    Ok(())
}

// --- Inherited base getters. ------------------------------------------------------------------

/// `tWPIGD_Base_GetWeather08` (0x002b_c650): inherited getter returning 0.
pub fn t_wpigd_base_get_weather08_002bc650() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather10` (0x002b_c658): inherited getter returning 0.
pub fn t_wpigd_base_get_weather10_002bc658() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather18` (0x002b_c660): inherited getter returning 0.
pub fn t_wpigd_base_get_weather18_002bc660() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather20` (0x002b_c668): inherited getter returning 0.
pub fn t_wpigd_base_get_weather20_002bc668() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather28` (0x002b_c670): inherited getter returning 0.
pub fn t_wpigd_base_get_weather28_002bc670() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather30` (0x002b_c678): inherited getter returning 0.
pub fn t_wpigd_base_get_weather30_002bc678() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather38` (0x002b_c680): inherited getter returning 0.
pub fn t_wpigd_base_get_weather38_002bc680() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather40` (0x002b_c688): inherited getter returning 0.
pub fn t_wpigd_base_get_weather40_002bc688() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather48` (0x002b_c690): inherited getter returning 0.
pub fn t_wpigd_base_get_weather48_002bc690() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather50` (0x002b_c698): inherited getter returning 0.
pub fn t_wpigd_base_get_weather50_002bc698() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather58` (0x002b_c6a0): inherited getter returning 0.
pub fn t_wpigd_base_get_weather58_002bc6a0() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather60` (0x002b_c6a8): inherited getter returning 0.
pub fn t_wpigd_base_get_weather60_002bc6a8() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather68` (0x002b_c6b0): inherited getter returning 0.
pub fn t_wpigd_base_get_weather68_002bc6b0() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather70` (0x002b_c6b8): inherited getter returning 0.
pub fn t_wpigd_base_get_weather70_002bc6b8() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather78` (0x002b_c6c0): inherited getter returning 0.
pub fn t_wpigd_base_get_weather78_002bc6c0() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather80` (0x002b_c6c8): inherited getter returning 0.
pub fn t_wpigd_base_get_weather80_002bc6c8() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather88` (0x002b_c6d0): inherited getter returning 0.
pub fn t_wpigd_base_get_weather88_002bc6d0() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather90` (0x002b_c6d8): inherited getter returning 0.
pub fn t_wpigd_base_get_weather90_002bc6d8() -> u32 {
    0
}

/// `tWPIGD_Base_GetWeather98` (0x002b_c6e0): inherited getter returning 0.
pub fn t_wpigd_base_get_weather98_002bc6e0() -> u32 {
    0
}

/// `tWPIGD_Base_GetDanger08` (0x002b_c6e8): inherited getter returning 0.
pub fn t_wpigd_base_get_danger08_002bc6e8() -> u32 {
    0
}

/// `tWPIGD_Base_GetDanger10` (0x002b_c6f0): inherited getter returning 0.
pub fn t_wpigd_base_get_danger10_002bc6f0() -> u32 {
    0
}

// --- Blends. ----------------------------------------------------------------------------------

/// The integer word `offset` of kind `K` (the typed kind when one lives at `this`).
fn int_word<K: WpKind>(c: &mut Cpu, this: u32, offset: u32) -> i32 {
    read_kind::<K, _>(c, this, |d| d.word(offset)).expect("an integer value word") as i32
}

/// Set the integer word `offset` of kind `K`.
fn set_int_word<K: WpKind>(c: &mut Cpu, this: u32, offset: u32, bits: u32) {
    let held = with_kind::<K, _>(c, this, |d| d.set_word(offset, bits));
    debug_assert!(held, "a value word of the kind");
}

/// The blend of the one-integer kinds (ambience bank, speech id): square the blend factor, notify
/// the instance's vtable slot, blend the integer toward `rhs + 4` (keeping the last value at
/// `+0xc`), and notify again.
fn blend_int<K: WpKind>(c: &mut Cpu, this: u32, rhs: u32, blend: FpuF32) -> R<()> {
    let b = blend * blend;
    let vt = rd32(c, this.wrapping_add(WPGD_VTABLE));
    vcall_blend(c, this, vt)?;
    let rhs_level = rd32(c, rhs.wrapping_add(RHS_LEVEL)) as i32;
    let self_level = int_word::<K>(c, this, LEVEL);
    let vt2 = rd32(c, this.wrapping_add(WPGD_VTABLE));
    let keep = FpuF32::ONE - b;
    let new_level = b * FpuF32::from_i32(rhs_level);
    let old_level = keep * FpuF32::from_i32(self_level);
    let blended = new_level + old_level;
    set_int_word::<K>(c, this, LEVEL, blended.to_i32() as u32);
    let last_level = rd32(c, rhs.wrapping_add(RHS_LEVEL));
    set_int_word::<K>(c, this, LAST_LEVEL, last_level);
    vcall_blend(c, this, vt2)
}

/// `void tWPIGD_Ambience_Blend(self, rhs, blend)` (0x002b_cd68): the bank (`bank_id`) blended
/// toward `rhs + 4`.
pub fn wp_igd_ambience_blend(c: &mut Cpu, this: u32, rhs: u32, blend: FpuF32) -> R<()> {
    blend_int::<WpAmbience>(c, this, rhs, blend)
}

/// `void tWPIGD_Speech_Blend(self, rhs, blend)` (0x002b_ce08): the same blend as the ambience
/// one, on `speech_id`.
pub fn wp_igd_speech_blend(c: &mut Cpu, this: u32, rhs: u32, blend: FpuF32) -> R<()> {
    blend_int::<WpSpeech>(c, this, rhs, blend)
}

/// `void tWPIGD_Danger_Blend(self, rhs, blend)` (0x002b_d968): like the ambience blend (on
/// `level`) plus the float point-rate blend with its last value.
pub fn wp_igd_danger_blend(c: &mut Cpu, this: u32, rhs: u32, blend: FpuF32) -> R<()> {
    let b = blend * blend;
    let vt = rd32(c, this.wrapping_add(WPGD_VTABLE));
    vcall_blend(c, this, vt)?;
    let rhs_level = rd32(c, rhs.wrapping_add(RHS_LEVEL)) as i32;
    let self_level = read_kind::<WpDanger, _>(c, this, |d| d.level);
    let self_rate = read_kind::<WpDanger, _>(c, this, |d| d.point_rate);
    let keep = FpuF32::ONE - b;
    let vt2 = rd32(c, this.wrapping_add(WPGD_VTABLE));
    let new_level = b * FpuF32::from_i32(rhs_level);
    let old_level = keep * FpuF32::from_i32(self_level);
    let old_rate = keep * self_rate;
    let blended = new_level + old_level;
    with_kind::<WpDanger, _>(c, this, |d| d.level = blended.to_i32());
    let last_level = rd32(c, rhs.wrapping_add(RHS_LEVEL));
    with_kind::<WpDanger, _>(c, this, |d| d.last_level = last_level as i32);
    let rhs_rate = FpuF32(rd32(c, rhs.wrapping_add(RHS_RATE)));
    let rate = b * rhs_rate + old_rate;
    with_kind::<WpDanger, _>(c, this, |d| d.point_rate = rate);
    let last_rate = rd32(c, rhs.wrapping_add(RHS_RATE));
    with_kind::<WpDanger, _>(c, this, |d| d.last_point_rate = FpuF32(last_rate));
    vcall_blend(c, this, vt2)
}

// --- Empty v67 stubs. -------------------------------------------------------------------------

/// `tWPIGD_MusicTrigger_v67` (0x002b_da28): empty virtual stub (returns to `ra`).
pub fn t_wpigd_music_trigger_v67_002bda28() {}

/// `tWPIGD_Ambience_v67` (0x002b_da30): empty virtual stub (returns to `ra`).
pub fn t_wpigd_ambience_v67_002bda30() {}

/// `tWPIGD_Camera_v67` (0x002b_da38): empty virtual stub (returns to `ra`).
pub fn t_wpigd_camera_v67_002bda38() {}

/// `tWPIGD_Danger_v67` (0x002b_da40): empty virtual stub (returns to `ra`).
pub fn t_wpigd_danger_v67_002bda40() {}

/// `tWPIGD_Fog_v67` (0x002b_da48): empty virtual stub (returns to `ra`).
pub fn t_wpigd_fog_v67_002bda48() {}

/// `tWPIGD_LightGlow_v67` (0x002b_da50): empty virtual stub (returns to `ra`).
pub fn t_wpigd_light_glow_v67_002bda50() {}

/// `tWPIGD_Lighting_v67` (0x002b_da58): empty virtual stub (returns to `ra`).
pub fn t_wpigd_lighting_v67_002bda58() {}

/// `tWPIGD_Mix_v67` (0x002b_da60): empty virtual stub (returns to `ra`).
pub fn t_wpigd_mix_v67_002bda60() {}

/// `tWPIGD_ScreenTint_v67` (0x002b_da68): empty virtual stub (returns to `ra`).
pub fn t_wpigd_screen_tint_v67_002bda68() {}

/// `tWPIGD_SkyBox_v67` (0x002b_da70): empty virtual stub (returns to `ra`).
pub fn t_wpigd_sky_box_v67_002bda70() {}

/// `tWPIGD_Speech_v67` (0x002b_da78): empty virtual stub (returns to `ra`).
pub fn t_wpigd_speech_v67_002bda78() {}

/// `tWPIGD_Sun_v67` (0x002b_da80): empty virtual stub (returns to `ra`).
pub fn t_wpigd_sun_v67_002bda80() {}

/// `tWPIGD_Surface_v67` (0x002b_da88): empty virtual stub (returns to `ra`).
pub fn t_wpigd_surface_v67_002bda88() {}

/// `tWPIGD_Weather_v67` (0x002b_da90): empty virtual stub (returns to `ra`).
pub fn t_wpigd_weather_v67_002bda90() {}

// --- IsEqual compares. ------------------------------------------------------------------------

/// Whether the kind's integer at `+8` equals the word at `rhs + 4`.
fn is_equal<K: WpKind>(c: &mut Cpu, this: u32, rhs: u32) -> u32 {
    let a = int_word::<K>(c, this, LEVEL) as u32;
    let b = rd32(c, rhs.wrapping_add(RHS_LEVEL));
    (a == b) as u32
}

/// `int tWPIGD_Mix_IsEqual(self, rhs)` (0x002b_dac8): whether `mix_preset == rhs + 4`.
pub fn t_wpigd_mix_is_equal_002bdac8(c: &mut Cpu, this: u32, rhs: u32) -> u32 {
    is_equal::<WpMix>(c, this, rhs)
}

/// `int tWPIGD_Ambience_IsEqual(self, rhs)` (0x002b_dae0): whether `bank_id == rhs + 4`.
pub fn t_wpigd_ambience_is_equal_002bdae0(c: &mut Cpu, this: u32, rhs: u32) -> u32 {
    is_equal::<WpAmbience>(c, this, rhs)
}

/// `int tWPIGD_Speech_IsEqual(self, rhs)` (0x002b_daf8): whether `speech_id == rhs + 4`.
pub fn t_wpigd_speech_is_equal_002bdaf8(c: &mut Cpu, this: u32, rhs: u32) -> u32 {
    is_equal::<WpSpeech>(c, this, rhs)
}

// --- Default initializers. --------------------------------------------------------------------

/// `void tWPIGD_MusicTrigger_SetDefaults(self)` (0x002b_e0b0): zero the travel word and set the
/// two current fields to -1 (leaving the old body's `v0 = -1` in the adapter).
pub fn t_wpigd_music_trigger_set_defaults_002be0b0(c: &mut Cpu, this: u32) {
    with_kind::<WpMusicTrigger, _>(c, this, |d| {
        d.travel = FpuF32::ZERO;
        d.value = -1;
        d.kind = -1;
    });
}

/// `void tWPIGD_Mix_SetDefaults(self)` (0x002b_e0c8): zero the travel word, preset = -1.
pub fn t_wpigd_mix_set_defaults_002be0c8(c: &mut Cpu, this: u32) {
    with_kind::<WpMix, _>(c, this, |d| {
        d.travel = FpuF32::ZERO;
        d.mix_preset = -1;
    });
}

/// `void tWPIGD_Ambience_SetDefaults(self)` (0x002b_e0d8): zero the travel word, bank = -1.
pub fn t_wpigd_ambience_set_defaults_002be0d8(c: &mut Cpu, this: u32) {
    with_kind::<WpAmbience, _>(c, this, |d| {
        d.travel = FpuF32::ZERO;
        d.bank_id = -1;
    });
}

/// `void tWPIGD_Speech_SetDefaults(self)` (0x002b_e0e8): zero the travel word, id = -1.
pub fn t_wpigd_speech_set_defaults_002be0e8(c: &mut Cpu, this: u32) {
    with_kind::<WpSpeech, _>(c, this, |d| {
        d.travel = FpuF32::ZERO;
        d.speech_id = -1;
    });
}

/// `void tWPIGD_Camera_SetDefaults(self)` (0x002b_e0f8): zero the travel word and copy the
/// gp-relative range literal into the draw distance.
pub fn t_wpigd_camera_set_defaults_002be0f8(c: &mut Cpu, this: u32) {
    let gp = c.g[GP][0] as u32;
    let range = FpuF32(rd32(c, gp.wrapping_sub(GP_CAMERA_RANGE)));
    with_kind::<WpCamera, _>(c, this, |d| {
        d.travel = FpuF32::ZERO;
        d.draw_distance = range;
    });
}

/// `void tWPIGD_Fog_SetDefaults(self)` (0x002b_e108): copy the five gp-relative fog literals
/// into near, far and the colour, and zero the travel word and the density.
pub fn t_wpigd_fog_set_defaults_002be108(c: &mut Cpu, this: u32) {
    let gp = c.g[GP][0] as u32;
    let near = FpuF32(rd32(c, gp.wrapping_sub(GP_FOG_NEAR)));
    let far = FpuF32(rd32(c, gp.wrapping_sub(GP_FOG_FAR)));
    let red = FpuF32(rd32(c, gp.wrapping_sub(GP_FOG_COLOR_R)));
    let green = FpuF32(rd32(c, gp.wrapping_sub(GP_FOG_COLOR_G)));
    let blue = FpuF32(rd32(c, gp.wrapping_sub(GP_FOG_COLOR_B)));
    with_kind::<WpFog, _>(c, this, |d| {
        d.near = near;
        d.far = far;
        d.colour_r = red;
        d.colour_g = green;
        d.colour_b = blue;
        d.travel = FpuF32::ZERO;
        d.density = FpuF32::ZERO;
    });
}

/// `void tWPIGD_LightGlow_SetDefaults(self)` (0x002b_e140): set the five light-glow fields to
/// 1.0, zero the two blend words and the travel word.
pub fn t_wpigd_light_glow_set_defaults_002be140(c: &mut Cpu, this: u32) {
    with_kind::<WpLightGlow, _>(c, this, |d| {
        d.travel = FpuF32::ZERO;
        d.frame_intensity = FpuF32::ONE;
        d.cutoff = FpuF32::ONE;
        d.cutoff_scale = FpuF32::ONE;
        d.copy_intensity = FpuF32::ONE;
        d.source_intensity = FpuF32::ONE;
        d.blend2 = FpuF32::ZERO;
        d.blend3 = FpuF32::ZERO;
    });
}

/// `void tWPIGD_ScreenTint_SetDefaults(self)` (0x002be170): set the three scale fields to 1.0,
/// zero the three offset fields and the travel word.
pub fn t_wpigd_screen_tint_set_defaults_002be170(c: &mut Cpu, this: u32) {
    with_kind::<WpScreenTint, _>(c, this, |d| {
        d.travel = FpuF32::ZERO;
        d.scale_b = FpuF32::ONE;
        d.scale_r = FpuF32::ONE;
        d.scale_g = FpuF32::ONE;
        d.offset_r = FpuF32::ZERO;
        d.offset_g = FpuF32::ZERO;
        d.offset_b = FpuF32::ZERO;
    });
}

/// `void tWPIGD_SkyBox_SetDefaults(self)` (0x002be198): zero the travel word and the rotation.
pub fn t_wpigd_sky_box_set_defaults_002be198(c: &mut Cpu, this: u32) {
    with_kind::<WpSkyBox, _>(c, this, |d| {
        d.travel = FpuF32::ZERO;
        d.rotation = FpuF32::ZERO;
    });
}

/// `void tWPIGD_Sun_SetDefaults(self)` (0x002be1a8): set the sun fields to their defaults.
pub fn t_wpigd_sun_set_defaults_002be1a8(c: &mut Cpu, this: u32) {
    with_kind::<WpSun, _>(c, this, |d| {
        d.travel = FpuF32::ZERO;
        d.radius = FpuF32::ONE;
        d.pitch_offset = FpuF32::ZERO;
        d.yaw_offset = FpuF32::ZERO;
        d.colour_r = FpuF32::ONE;
        d.colour_g = FpuF32::ONE;
        d.colour_b = FpuF32::ONE;
        d.intensity = FpuF32::ONE;
        d.sun_type = 0;
        d.lens_intensity = FpuF32::ONE;
    });
}

/// `void tWPIGD_Surface_SetDefaults(self)` (0x002be1e0): zero the travel word, density = 1.0.
pub fn t_wpigd_surface_set_defaults_002be1e0(c: &mut Cpu, this: u32) {
    with_kind::<WpSurface, _>(c, this, |d| {
        d.travel = FpuF32::ZERO;
        d.snow_sparkle_density = FpuF32::ONE;
    });
}

/// `void tWPIGD_Danger_SetDefaults(self)` (0x002be2c8): zero the travel word, level and rate.
pub fn t_wpigd_danger_set_defaults_002be2c8(c: &mut Cpu, this: u32) {
    with_kind::<WpDanger, _>(c, this, |d| {
        d.travel = FpuF32::ZERO;
        d.level = 0;
        d.point_rate = FpuF32::ZERO;
    });
}

// --- Replay-frame loads. ----------------------------------------------------------------------

/// `void tWPIGD_MusicTrigger_LoadState(self, frame)` (0x002be2d8): read the trigger's two
/// fields (`+8`, `+0x10`) and the base word through the frame's read slot.
pub fn twpigd_music_trigger_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    transfer_pairs(c, state_full, frame_full, &MUSIC_TRIGGER_FIELDS)
}

/// `void tWPIGD_Fog_LoadState(self, frame)` (0x002be518): read the six fog fields and the base
/// word through the frame's read slot.
pub fn twpigd_fog_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    transfer_pairs(c, state_full, frame_full, &FOG_FIELDS)
}

/// `void tWPIGD_LightGlow_LoadState(self, frame)` (0x002be698): read the seven light-glow
/// fields and the base word through the frame's read slot.
pub fn twpigd_light_glow_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    transfer_pairs(c, state_full, frame_full, &LIGHT_GLOW_FIELDS)
}

/// `void tWPIGD_ScreenTint_LoadState(self, frame)` (0x002be850): read the six screen-tint
/// fields and the base word through the frame's read slot.
pub fn twpigd_screen_tint_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    transfer_pairs(c, state_full, frame_full, &SCREEN_TINT_FIELDS)
}

// --- Adapters. --------------------------------------------------------------------------------

macro_rules! empty_adapter {
    ($name:ident, $body:ident) => {
        fn $name(c: &mut Cpu) {
            $body();
            ret(c);
        }
    };
}

fn a_t_wpigd_base_get_weather08_002bc650(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather08_002bc650)
}

fn e_t_wpigd_base_get_weather08_002bc650(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather08_002bc650();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather10_002bc658(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather10_002bc658)
}

fn e_t_wpigd_base_get_weather10_002bc658(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather10_002bc658();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather18_002bc660(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather18_002bc660)
}

fn e_t_wpigd_base_get_weather18_002bc660(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather18_002bc660();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather20_002bc668(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather20_002bc668)
}

fn e_t_wpigd_base_get_weather20_002bc668(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather20_002bc668();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather28_002bc670(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather28_002bc670)
}

fn e_t_wpigd_base_get_weather28_002bc670(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather28_002bc670();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather30_002bc678(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather30_002bc678)
}

fn e_t_wpigd_base_get_weather30_002bc678(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather30_002bc678();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather38_002bc680(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather38_002bc680)
}

fn e_t_wpigd_base_get_weather38_002bc680(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather38_002bc680();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather40_002bc688(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather40_002bc688)
}

fn e_t_wpigd_base_get_weather40_002bc688(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather40_002bc688();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather48_002bc690(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather48_002bc690)
}

fn e_t_wpigd_base_get_weather48_002bc690(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather48_002bc690();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather50_002bc698(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather50_002bc698)
}

fn e_t_wpigd_base_get_weather50_002bc698(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather50_002bc698();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather58_002bc6a0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather58_002bc6a0)
}

fn e_t_wpigd_base_get_weather58_002bc6a0(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather58_002bc6a0();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather60_002bc6a8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather60_002bc6a8)
}

fn e_t_wpigd_base_get_weather60_002bc6a8(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather60_002bc6a8();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather68_002bc6b0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather68_002bc6b0)
}

fn e_t_wpigd_base_get_weather68_002bc6b0(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather68_002bc6b0();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather70_002bc6b8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather70_002bc6b8)
}

fn e_t_wpigd_base_get_weather70_002bc6b8(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather70_002bc6b8();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather78_002bc6c0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather78_002bc6c0)
}

fn e_t_wpigd_base_get_weather78_002bc6c0(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather78_002bc6c0();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather80_002bc6c8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather80_002bc6c8)
}

fn e_t_wpigd_base_get_weather80_002bc6c8(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather80_002bc6c8();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather88_002bc6d0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather88_002bc6d0)
}

fn e_t_wpigd_base_get_weather88_002bc6d0(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather88_002bc6d0();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather90_002bc6d8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather90_002bc6d8)
}

fn e_t_wpigd_base_get_weather90_002bc6d8(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather90_002bc6d8();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_weather98_002bc6e0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_weather98_002bc6e0)
}

fn e_t_wpigd_base_get_weather98_002bc6e0(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_weather98_002bc6e0();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_danger08_002bc6e8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_danger08_002bc6e8)
}

fn e_t_wpigd_base_get_danger08_002bc6e8(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_danger08_002bc6e8();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_danger10_002bc6f0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_danger10_002bc6f0)
}

fn e_t_wpigd_base_get_danger10_002bc6f0(c: &mut Cpu, _: &Args) -> Done {
    let v = t_wpigd_base_get_danger10_002bc6f0();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_wp_igd_ambience_blend(c: &mut Cpu) {
    adapt(c, e_wp_igd_ambience_blend)
}

fn e_wp_igd_ambience_blend(c: &mut Cpu, a: &Args) -> Done {
    wp_igd_ambience_blend(c, a.w(0), a.w(1), a.f(0))?;
    Ok(Out::VOID)
}

fn a_wp_igd_speech_blend(c: &mut Cpu) {
    adapt(c, e_wp_igd_speech_blend)
}

fn e_wp_igd_speech_blend(c: &mut Cpu, a: &Args) -> Done {
    wp_igd_speech_blend(c, a.w(0), a.w(1), a.f(0))?;
    Ok(Out::VOID)
}

fn a_wp_igd_danger_blend(c: &mut Cpu) {
    adapt(c, e_wp_igd_danger_blend)
}

fn e_wp_igd_danger_blend(c: &mut Cpu, a: &Args) -> Done {
    wp_igd_danger_blend(c, a.w(0), a.w(1), a.f(0))?;
    Ok(Out::VOID)
}

empty_adapter!(
    a_t_wpigd_music_trigger_v67_002bda28,
    t_wpigd_music_trigger_v67_002bda28
);
empty_adapter!(
    a_t_wpigd_ambience_v67_002bda30,
    t_wpigd_ambience_v67_002bda30
);
empty_adapter!(a_t_wpigd_camera_v67_002bda38, t_wpigd_camera_v67_002bda38);
empty_adapter!(a_t_wpigd_danger_v67_002bda40, t_wpigd_danger_v67_002bda40);
empty_adapter!(a_t_wpigd_fog_v67_002bda48, t_wpigd_fog_v67_002bda48);
empty_adapter!(
    a_t_wpigd_light_glow_v67_002bda50,
    t_wpigd_light_glow_v67_002bda50
);
empty_adapter!(
    a_t_wpigd_lighting_v67_002bda58,
    t_wpigd_lighting_v67_002bda58
);
empty_adapter!(a_t_wpigd_mix_v67_002bda60, t_wpigd_mix_v67_002bda60);
empty_adapter!(
    a_t_wpigd_screen_tint_v67_002bda68,
    t_wpigd_screen_tint_v67_002bda68
);
empty_adapter!(a_t_wpigd_sky_box_v67_002bda70, t_wpigd_sky_box_v67_002bda70);
empty_adapter!(a_t_wpigd_speech_v67_002bda78, t_wpigd_speech_v67_002bda78);
empty_adapter!(a_t_wpigd_sun_v67_002bda80, t_wpigd_sun_v67_002bda80);
empty_adapter!(a_t_wpigd_surface_v67_002bda88, t_wpigd_surface_v67_002bda88);
empty_adapter!(a_t_wpigd_weather_v67_002bda90, t_wpigd_weather_v67_002bda90);

fn a_t_wpigd_mix_is_equal_002bdac8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_mix_is_equal_002bdac8)
}

fn e_t_wpigd_mix_is_equal_002bdac8(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(t_wpigd_mix_is_equal_002bdac8(c, a.w(0), a.w(1))))
}

fn a_t_wpigd_ambience_is_equal_002bdae0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_ambience_is_equal_002bdae0)
}

fn e_t_wpigd_ambience_is_equal_002bdae0(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(t_wpigd_ambience_is_equal_002bdae0(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_t_wpigd_speech_is_equal_002bdaf8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_speech_is_equal_002bdaf8)
}

fn e_t_wpigd_speech_is_equal_002bdaf8(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(t_wpigd_speech_is_equal_002bdaf8(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_t_wpigd_music_trigger_set_defaults_002be0b0(c: &mut Cpu) {
    t_wpigd_music_trigger_set_defaults_002be0b0(c, arg(c, 0));
    c.g[V0][0] = u64::MAX;
    ret(c);
}

fn a_t_wpigd_mix_set_defaults_002be0c8(c: &mut Cpu) {
    t_wpigd_mix_set_defaults_002be0c8(c, arg(c, 0));
    c.g[V0][0] = u64::MAX;
    ret(c);
}

fn a_t_wpigd_ambience_set_defaults_002be0d8(c: &mut Cpu) {
    t_wpigd_ambience_set_defaults_002be0d8(c, arg(c, 0));
    c.g[V0][0] = u64::MAX;
    ret(c);
}

fn a_t_wpigd_speech_set_defaults_002be0e8(c: &mut Cpu) {
    t_wpigd_speech_set_defaults_002be0e8(c, arg(c, 0));
    c.g[V0][0] = u64::MAX;
    ret(c);
}

fn a_t_wpigd_camera_set_defaults_002be0f8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_camera_set_defaults_002be0f8)
}

fn e_t_wpigd_camera_set_defaults_002be0f8(c: &mut Cpu, a: &Args) -> Done {
    t_wpigd_camera_set_defaults_002be0f8(c, a.w(0));
    Ok(Out::VOID)
}

fn a_t_wpigd_fog_set_defaults_002be108(c: &mut Cpu) {
    adapt(c, e_t_wpigd_fog_set_defaults_002be108)
}

fn e_t_wpigd_fog_set_defaults_002be108(c: &mut Cpu, a: &Args) -> Done {
    t_wpigd_fog_set_defaults_002be108(c, a.w(0));
    Ok(Out::VOID)
}

fn a_t_wpigd_light_glow_set_defaults_002be140(c: &mut Cpu) {
    adapt(c, e_t_wpigd_light_glow_set_defaults_002be140)
}

fn e_t_wpigd_light_glow_set_defaults_002be140(c: &mut Cpu, a: &Args) -> Done {
    t_wpigd_light_glow_set_defaults_002be140(c, a.w(0));
    Ok(Out::VOID)
}

fn a_t_wpigd_screen_tint_set_defaults_002be170(c: &mut Cpu) {
    adapt(c, e_t_wpigd_screen_tint_set_defaults_002be170)
}

fn e_t_wpigd_screen_tint_set_defaults_002be170(c: &mut Cpu, a: &Args) -> Done {
    t_wpigd_screen_tint_set_defaults_002be170(c, a.w(0));
    Ok(Out::VOID)
}

fn a_t_wpigd_sky_box_set_defaults_002be198(c: &mut Cpu) {
    adapt(c, e_t_wpigd_sky_box_set_defaults_002be198)
}

fn e_t_wpigd_sky_box_set_defaults_002be198(c: &mut Cpu, a: &Args) -> Done {
    t_wpigd_sky_box_set_defaults_002be198(c, a.w(0));
    Ok(Out::VOID)
}

fn a_t_wpigd_sun_set_defaults_002be1a8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_sun_set_defaults_002be1a8)
}

fn e_t_wpigd_sun_set_defaults_002be1a8(c: &mut Cpu, a: &Args) -> Done {
    t_wpigd_sun_set_defaults_002be1a8(c, a.w(0));
    Ok(Out::VOID)
}

fn a_t_wpigd_surface_set_defaults_002be1e0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_surface_set_defaults_002be1e0)
}

fn e_t_wpigd_surface_set_defaults_002be1e0(c: &mut Cpu, a: &Args) -> Done {
    t_wpigd_surface_set_defaults_002be1e0(c, a.w(0));
    Ok(Out::VOID)
}

fn a_t_wpigd_danger_set_defaults_002be2c8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_danger_set_defaults_002be2c8)
}

fn e_t_wpigd_danger_set_defaults_002be2c8(c: &mut Cpu, a: &Args) -> Done {
    t_wpigd_danger_set_defaults_002be2c8(c, a.w(0));
    Ok(Out::VOID)
}

fn a_twpigd_music_trigger_load_state(c: &mut Cpu) {
    adapt(c, e_twpigd_music_trigger_load_state)
}

fn e_twpigd_music_trigger_load_state(c: &mut Cpu, a: &Args) -> Done {
    twpigd_music_trigger_load_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_twpigd_fog_load_state(c: &mut Cpu) {
    adapt(c, e_twpigd_fog_load_state)
}

fn e_twpigd_fog_load_state(c: &mut Cpu, a: &Args) -> Done {
    twpigd_fog_load_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_twpigd_light_glow_load_state(c: &mut Cpu) {
    adapt(c, e_twpigd_light_glow_load_state)
}

fn e_twpigd_light_glow_load_state(c: &mut Cpu, a: &Args) -> Done {
    twpigd_light_glow_load_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_twpigd_screen_tint_load_state(c: &mut Cpu) {
    adapt(c, e_twpigd_screen_tint_load_state)
}

fn e_twpigd_screen_tint_load_state(c: &mut Cpu, a: &Args) -> Done {
    twpigd_screen_tint_load_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_c650,
        a_t_wpigd_base_get_weather08_002bc650,
        "tWPIGD_Base_GetWeather08",
    ),
    (
        0x002b_c658,
        a_t_wpigd_base_get_weather10_002bc658,
        "tWPIGD_Base_GetWeather10",
    ),
    (
        0x002b_c660,
        a_t_wpigd_base_get_weather18_002bc660,
        "tWPIGD_Base_GetWeather18",
    ),
    (
        0x002b_c668,
        a_t_wpigd_base_get_weather20_002bc668,
        "tWPIGD_Base_GetWeather20",
    ),
    (
        0x002b_c670,
        a_t_wpigd_base_get_weather28_002bc670,
        "tWPIGD_Base_GetWeather28",
    ),
    (
        0x002b_c678,
        a_t_wpigd_base_get_weather30_002bc678,
        "tWPIGD_Base_GetWeather30",
    ),
    (
        0x002b_c680,
        a_t_wpigd_base_get_weather38_002bc680,
        "tWPIGD_Base_GetWeather38",
    ),
    (
        0x002b_c688,
        a_t_wpigd_base_get_weather40_002bc688,
        "tWPIGD_Base_GetWeather40",
    ),
    (
        0x002b_c690,
        a_t_wpigd_base_get_weather48_002bc690,
        "tWPIGD_Base_GetWeather48",
    ),
    (
        0x002b_c698,
        a_t_wpigd_base_get_weather50_002bc698,
        "tWPIGD_Base_GetWeather50",
    ),
    (
        0x002b_c6a0,
        a_t_wpigd_base_get_weather58_002bc6a0,
        "tWPIGD_Base_GetWeather58",
    ),
    (
        0x002b_c6a8,
        a_t_wpigd_base_get_weather60_002bc6a8,
        "tWPIGD_Base_GetWeather60",
    ),
    (
        0x002b_c6b0,
        a_t_wpigd_base_get_weather68_002bc6b0,
        "tWPIGD_Base_GetWeather68",
    ),
    (
        0x002b_c6b8,
        a_t_wpigd_base_get_weather70_002bc6b8,
        "tWPIGD_Base_GetWeather70",
    ),
    (
        0x002b_c6c0,
        a_t_wpigd_base_get_weather78_002bc6c0,
        "tWPIGD_Base_GetWeather78",
    ),
    (
        0x002b_c6c8,
        a_t_wpigd_base_get_weather80_002bc6c8,
        "tWPIGD_Base_GetWeather80",
    ),
    (
        0x002b_c6d0,
        a_t_wpigd_base_get_weather88_002bc6d0,
        "tWPIGD_Base_GetWeather88",
    ),
    (
        0x002b_c6d8,
        a_t_wpigd_base_get_weather90_002bc6d8,
        "tWPIGD_Base_GetWeather90",
    ),
    (
        0x002b_c6e0,
        a_t_wpigd_base_get_weather98_002bc6e0,
        "tWPIGD_Base_GetWeather98",
    ),
    (
        0x002b_c6e8,
        a_t_wpigd_base_get_danger08_002bc6e8,
        "tWPIGD_Base_GetDanger08",
    ),
    (
        0x002b_c6f0,
        a_t_wpigd_base_get_danger10_002bc6f0,
        "tWPIGD_Base_GetDanger10",
    ),
    (
        0x002b_cd68,
        a_wp_igd_ambience_blend,
        "tWPIGD_Ambience_Blend",
    ),
    (0x002b_ce08, a_wp_igd_speech_blend, "tWPIGD_Speech_Blend"),
    (0x002b_d968, a_wp_igd_danger_blend, "tWPIGD_Danger_Blend"),
    (
        0x002b_da28,
        a_t_wpigd_music_trigger_v67_002bda28,
        "tWPIGD_MusicTrigger_v67",
    ),
    (
        0x002b_da30,
        a_t_wpigd_ambience_v67_002bda30,
        "tWPIGD_Ambience_v67",
    ),
    (
        0x002b_da38,
        a_t_wpigd_camera_v67_002bda38,
        "tWPIGD_Camera_v67",
    ),
    (
        0x002b_da40,
        a_t_wpigd_danger_v67_002bda40,
        "tWPIGD_Danger_v67",
    ),
    (0x002b_da48, a_t_wpigd_fog_v67_002bda48, "tWPIGD_Fog_v67"),
    (
        0x002b_da50,
        a_t_wpigd_light_glow_v67_002bda50,
        "tWPIGD_LightGlow_v67",
    ),
    (
        0x002b_da58,
        a_t_wpigd_lighting_v67_002bda58,
        "tWPIGD_Lighting_v67",
    ),
    (0x002b_da60, a_t_wpigd_mix_v67_002bda60, "tWPIGD_Mix_v67"),
    (
        0x002b_da68,
        a_t_wpigd_screen_tint_v67_002bda68,
        "tWPIGD_ScreenTint_v67",
    ),
    (
        0x002b_da70,
        a_t_wpigd_sky_box_v67_002bda70,
        "tWPIGD_SkyBox_v67",
    ),
    (
        0x002b_da78,
        a_t_wpigd_speech_v67_002bda78,
        "tWPIGD_Speech_v67",
    ),
    (0x002b_da80, a_t_wpigd_sun_v67_002bda80, "tWPIGD_Sun_v67"),
    (
        0x002b_da88,
        a_t_wpigd_surface_v67_002bda88,
        "tWPIGD_Surface_v67",
    ),
    (
        0x002b_da90,
        a_t_wpigd_weather_v67_002bda90,
        "tWPIGD_Weather_v67",
    ),
    (
        0x002b_dac8,
        a_t_wpigd_mix_is_equal_002bdac8,
        "tWPIGD_Mix_IsEqual",
    ),
    (
        0x002b_dae0,
        a_t_wpigd_ambience_is_equal_002bdae0,
        "tWPIGD_Ambience_IsEqual",
    ),
    (
        0x002b_daf8,
        a_t_wpigd_speech_is_equal_002bdaf8,
        "tWPIGD_Speech_IsEqual",
    ),
    (
        0x002b_e0b0,
        a_t_wpigd_music_trigger_set_defaults_002be0b0,
        "tWPIGD_MusicTrigger_SetDefaults",
    ),
    (
        0x002b_e0c8,
        a_t_wpigd_mix_set_defaults_002be0c8,
        "tWPIGD_Mix_SetDefaults",
    ),
    (
        0x002b_e0d8,
        a_t_wpigd_ambience_set_defaults_002be0d8,
        "tWPIGD_Ambience_SetDefaults",
    ),
    (
        0x002b_e0e8,
        a_t_wpigd_speech_set_defaults_002be0e8,
        "tWPIGD_Speech_SetDefaults",
    ),
    (
        0x002b_e0f8,
        a_t_wpigd_camera_set_defaults_002be0f8,
        "tWPIGD_Camera_SetDefaults",
    ),
    (
        0x002b_e108,
        a_t_wpigd_fog_set_defaults_002be108,
        "tWPIGD_Fog_SetDefaults",
    ),
    (
        0x002b_e140,
        a_t_wpigd_light_glow_set_defaults_002be140,
        "tWPIGD_LightGlow_SetDefaults",
    ),
    (
        0x002b_e170,
        a_t_wpigd_screen_tint_set_defaults_002be170,
        "tWPIGD_ScreenTint_SetDefaults",
    ),
    (
        0x002b_e198,
        a_t_wpigd_sky_box_set_defaults_002be198,
        "tWPIGD_SkyBox_SetDefaults",
    ),
    (
        0x002b_e1a8,
        a_t_wpigd_sun_set_defaults_002be1a8,
        "tWPIGD_Sun_SetDefaults",
    ),
    (
        0x002b_e1e0,
        a_t_wpigd_surface_set_defaults_002be1e0,
        "tWPIGD_Surface_SetDefaults",
    ),
    (
        0x002b_e2c8,
        a_t_wpigd_danger_set_defaults_002be2c8,
        "tWPIGD_Danger_SetDefaults",
    ),
    (
        0x002b_e2d8,
        a_twpigd_music_trigger_load_state,
        "tWPIGD_MusicTrigger_LoadState",
    ),
    (0x002b_e518, a_twpigd_fog_load_state, "tWPIGD_Fog_LoadState"),
    (
        0x002b_e698,
        a_twpigd_light_glow_load_state,
        "tWPIGD_LightGlow_LoadState",
    ),
    (
        0x002b_e850,
        a_twpigd_screen_tint_load_state,
        "tWPIGD_ScreenTint_LoadState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::GuestObject;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row
    /// `worldpaintermanquery_2`).
    const GATE: u32 = DATA + 0x3c00;
    const MAGIC: u32 = 0x5e26_000e;

    /// Private fixture range: `0x1c8_0000 .. 0x1cc_0000` (below the 32 MiB RAM end).
    const F: u32 = 0x01c8_0000;
    const RESULT: u32 = F;
    const CTRL: u32 = F + 0x100;
    const CTRL_UNWIND_AT: u32 = CTRL;
    const CTRL_COUNT: u32 = CTRL + 4;
    const CTRL_MUT_AT: u32 = CTRL + 8;
    const CTRL_MUT_ADDR: u32 = CTRL + 12;
    const CTRL_MUT_VAL: u32 = CTRL + 16;
    const SELF: u32 = F + 0x1000;
    const RHS: u32 = F + 0x2000;
    const STREAM: u32 = F + 0x3000;
    const VT: u32 = F + 0x4000;
    const VT2: u32 = F + 0x4400;
    const UNWIND_PC: u32 = 0xdead_ff00;
    /// Danger's point rate.
    const POINT_RATE: u32 = 0x10;

    /// The query data at `SELF` as a live typed kind `K`: adopted from the block as it is, then
    /// the block's words (travel and values, not the vtable) overwritten with others. The old
    /// body runs on the typed values (the harness writes the objects back first); the typed side
    /// must read the object and not the stale block.
    fn go_live<K: GuestObject>(c: &mut Cpu, r: &mut Rng, size: u32) {
        c.object::<K>(SELF);
        for off in (0..size).step_by(4) {
            if off != WPGD_VTABLE {
                put32(c, SELF + off, r.next_u32());
            }
        }
    }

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
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put32(c, GATE, MAGIC);
        put64(c, RESULT, 0);
        put32(c, CTRL_UNWIND_AT, u32::MAX);
        put32(c, CTRL_COUNT, 0);
        put32(c, CTRL_MUT_AT, u32::MAX);
        put32(c, CTRL_MUT_ADDR, 0);
        put32(c, CTRL_MUT_VAL, 0);
        r
    }

    /// Deterministic fake virtual call; optionally mutate a word after the selected call (to
    /// prove vtable/field reloads) and unwind at a selected call index.
    fn miss_vcall(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CTRL_COUNT);
        c.bus.write32(CTRL_COUNT, n.wrapping_add(1));
        fakes::fake_call(c, target);
        if c.bus.read32(CTRL_MUT_AT) == n {
            let addr = c.bus.read32(CTRL_MUT_ADDR);
            let val = c.bus.read32(CTRL_MUT_VAL);
            if addr != 0 {
                c.bus.write32(addr, val);
            }
        }
        if c.bus.read32(CTRL_UNWIND_AT) == n {
            c.pc = UNWIND_PC;
        }
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! leaf_case {
        ($test:ident, $new:ident, $adm:ident, $entry:expr) => {
            pair_u64!($new, $adm);

            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $new,
                    16,
                    &|c, seed| {
                        let mut r = prepare(c, seed, $entry);
                        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                        c.g[A1][0] = high_bits(&mut r, seed / 2) | RHS as u64;
                        c.g[A2][0] = (seed as u64).wrapping_mul(0x0101_0101_0000_0001);
                        c.g[A3][0] = 0xdead_beef_0000_0000 ^ seed as u64;
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    macro_rules! equal_case {
        ($test:ident, $new:ident, $adm:ident, $entry:expr, $kind:ty) => {
            pair_u64!($new, $adm);

            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $new,
                    24,
                    &|c, seed| {
                        let mut r = prepare(c, seed, $entry);
                        fill(c, &mut r, SELF, 0x20 / 4);
                        fill(c, &mut r, RHS, 0x20 / 4);
                        let a = match seed % 6 {
                            0 => 0,
                            1 => 0x8000_0000,
                            2 => 0xffff_ffff,
                            _ => r.next_u32(),
                        };
                        let b = match seed % 4 {
                            0 => a,
                            1 => a ^ 0x8000_0000,
                            2 => a.wrapping_add(1),
                            _ => r.next_u32(),
                        };
                        put32(c, SELF + 0x08, a);
                        put32(c, RHS + 0x04, b);
                        if seed % 2 == 1 {
                            go_live::<$kind>(c, &mut r, <$kind>::SIZE);
                        }
                        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                        c.g[A1][0] = high_bits(&mut r, seed / 2) | RHS as u64;
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    macro_rules! defaults_case {
        ($test:ident, $new:ident, $adm:ident, $entry:expr, $kind:ty) => {
            pair_u64!($new, $adm);

            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $new,
                    24,
                    &|c, seed| {
                        let mut r = prepare(c, seed, $entry);
                        fill(c, &mut r, SELF, 0x80 / 4);
                        for (i, off) in [0x42a8u32, 0x42a4, 0x42a0, 0x429c, 0x4298, 0x4294]
                            .into_iter()
                            .enumerate()
                        {
                            let v = 0x1357_0000u32
                                .wrapping_add((seed as u32) << 8)
                                .wrapping_add(i as u32);
                            put32(c, GAME_GP.wrapping_sub(off), v);
                        }
                        if seed % 2 == 1 {
                            go_live::<$kind>(c, &mut r, <$kind>::SIZE);
                        }
                        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                        c.g[A1][0] = full64(&mut r);
                        c.g[A2][0] = full64(&mut r);
                        c.g[A3][0] = full64(&mut r);
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    // --- Inherited base getters. --------------------------------------------------------------
    // Straight-line leaves (no calls; boundary_mapped with the kernel map and no skipped ranges).
    // No branches; all return 0 and ignore random arguments.

    leaf_case!(
        t_wpigd_base_get_weather08_002bc650_boundary,
        new_weather08,
        a_t_wpigd_base_get_weather08_002bc650,
        0x002b_c650
    );
    leaf_case!(
        t_wpigd_base_get_weather10_002bc658_boundary,
        new_weather10,
        a_t_wpigd_base_get_weather10_002bc658,
        0x002b_c658
    );
    leaf_case!(
        t_wpigd_base_get_weather18_002bc660_boundary,
        new_weather18,
        a_t_wpigd_base_get_weather18_002bc660,
        0x002b_c660
    );
    leaf_case!(
        t_wpigd_base_get_weather20_002bc668_boundary,
        new_weather20,
        a_t_wpigd_base_get_weather20_002bc668,
        0x002b_c668
    );
    leaf_case!(
        t_wpigd_base_get_weather28_002bc670_boundary,
        new_weather28,
        a_t_wpigd_base_get_weather28_002bc670,
        0x002b_c670
    );
    leaf_case!(
        t_wpigd_base_get_weather30_002bc678_boundary,
        new_weather30,
        a_t_wpigd_base_get_weather30_002bc678,
        0x002b_c678
    );
    leaf_case!(
        t_wpigd_base_get_weather38_002bc680_boundary,
        new_weather38,
        a_t_wpigd_base_get_weather38_002bc680,
        0x002b_c680
    );
    leaf_case!(
        t_wpigd_base_get_weather40_002bc688_boundary,
        new_weather40,
        a_t_wpigd_base_get_weather40_002bc688,
        0x002b_c688
    );
    leaf_case!(
        t_wpigd_base_get_weather48_002bc690_boundary,
        new_weather48,
        a_t_wpigd_base_get_weather48_002bc690,
        0x002b_c690
    );
    leaf_case!(
        t_wpigd_base_get_weather50_002bc698_boundary,
        new_weather50,
        a_t_wpigd_base_get_weather50_002bc698,
        0x002b_c698
    );
    leaf_case!(
        t_wpigd_base_get_weather58_002bc6a0_boundary,
        new_weather58,
        a_t_wpigd_base_get_weather58_002bc6a0,
        0x002b_c6a0
    );
    leaf_case!(
        t_wpigd_base_get_weather60_002bc6a8_boundary,
        new_weather60,
        a_t_wpigd_base_get_weather60_002bc6a8,
        0x002b_c6a8
    );
    leaf_case!(
        t_wpigd_base_get_weather68_002bc6b0_boundary,
        new_weather68,
        a_t_wpigd_base_get_weather68_002bc6b0,
        0x002b_c6b0
    );
    leaf_case!(
        t_wpigd_base_get_weather70_002bc6b8_boundary,
        new_weather70,
        a_t_wpigd_base_get_weather70_002bc6b8,
        0x002b_c6b8
    );
    leaf_case!(
        t_wpigd_base_get_weather78_002bc6c0_boundary,
        new_weather78,
        a_t_wpigd_base_get_weather78_002bc6c0,
        0x002b_c6c0
    );
    leaf_case!(
        t_wpigd_base_get_weather80_002bc6c8_boundary,
        new_weather80,
        a_t_wpigd_base_get_weather80_002bc6c8,
        0x002b_c6c8
    );
    leaf_case!(
        t_wpigd_base_get_weather88_002bc6d0_boundary,
        new_weather88,
        a_t_wpigd_base_get_weather88_002bc6d0,
        0x002b_c6d0
    );
    leaf_case!(
        t_wpigd_base_get_weather90_002bc6d8_boundary,
        new_weather90,
        a_t_wpigd_base_get_weather90_002bc6d8,
        0x002b_c6d8
    );
    leaf_case!(
        t_wpigd_base_get_weather98_002bc6e0_boundary,
        new_weather98,
        a_t_wpigd_base_get_weather98_002bc6e0,
        0x002b_c6e0
    );
    leaf_case!(
        t_wpigd_base_get_danger08_002bc6e8_boundary,
        new_danger08,
        a_t_wpigd_base_get_danger08_002bc6e8,
        0x002b_c6e8
    );
    leaf_case!(
        t_wpigd_base_get_danger10_002bc6f0_boundary,
        new_danger10,
        a_t_wpigd_base_get_danger10_002bc6f0,
        0x002b_c6f0
    );

    // --- Blends. ------------------------------------------------------------------------------
    // Branches reached: first virtual call returns or unwinds; second call returns or unwinds;
    // first call may switch `self+4` to a second vtable (second call reads it fresh); rhs level
    // and self level/rate reads around the stores; rhs pointer aliases `self`/`self+4/+8/+c`;
    // blend edge values (0, 1, 0.5, -1, -0, max, random) and integer/float boundary fields.

    fn blend_fixture<K: GuestObject>(c: &mut Cpu, seed: u32, entry: u32, size: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, SELF, 0x80 / 4);
        fill(c, &mut r, RHS, 0x40 / 4);
        fill(c, &mut r, VT, 0x240 / 4);
        fill(c, &mut r, VT2, 0x240 / 4);
        put32(c, SELF + WPGD_VTABLE, VT);
        let delta = delta_for(seed, &mut r);
        put16(c, VT + WPGD_BLEND_SLOT, delta as u16);
        put32(c, VT + WPGD_BLEND_SLOT + 4, FAKE);
        let delta2 = delta_for(seed + 3, &mut r);
        put16(c, VT2 + WPGD_BLEND_SLOT, delta2 as u16);
        put32(c, VT2 + WPGD_BLEND_SLOT + 4, FAKE);
        // Odd seeds: the kind is a live object; `rhs` is raw guest memory, so it stays off it.
        let live = seed % 2 == 1;
        let rhs = match seed % 6 {
            _ if live => RHS,
            0 => SELF,
            1 => SELF + 0x04,
            2 => SELF + 0x08,
            3 => SELF + 0x0c,
            _ => RHS,
        };
        if seed % 4 == 0 {
            let levels = [0u32, 1, 0x7fff_ffff, 0x8000_0000];
            put32(c, SELF + LEVEL, levels[(seed / 4) as usize % levels.len()]);
            put32(c, SELF + POINT_RATE, r.edge_f32());
        }
        let blends = [
            0x0000_0000u32,
            0x3f80_0000,
            0x3f00_0000,
            0xbf80_0000,
            0x8000_0000,
            0x7f7f_ffff,
            r.edge_f32(),
            r.next_u32(),
        ];
        c.f[12] = blends[seed as usize % blends.len()];
        c.f[13] = r.edge_f32();
        put32(c, CTRL_MUT_AT, if seed % 5 == 0 { 0 } else { u32::MAX });
        put32(c, CTRL_MUT_ADDR, SELF + WPGD_VTABLE);
        put32(c, CTRL_MUT_VAL, VT2);
        put32(
            c,
            CTRL_UNWIND_AT,
            match seed % 4 {
                0 => 0,
                1 => 1,
                _ => u32::MAX,
            },
        );
        put32(c, CTRL_COUNT, 0);
        c.hooks.miss = miss_vcall;
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | rhs as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        if live {
            go_live::<K>(c, &mut r, size);
        }
        r
    }

    pair_u64!(new_ambience_blend, a_wp_igd_ambience_blend);

    #[test]
    fn wp_igd_ambience_blend_boundary() {
        fakes::boundary(new_ambience_blend, 80, &|c, seed| {
            blend_fixture::<WpAmbience>(c, seed, 0x002b_cd68, WpAmbience::SIZE);
        });
    }

    pair_u64!(new_speech_blend, a_wp_igd_speech_blend);

    #[test]
    fn wp_igd_speech_blend_boundary() {
        fakes::boundary(new_speech_blend, 80, &|c, seed| {
            blend_fixture::<WpSpeech>(c, seed, 0x002b_ce08, WpSpeech::SIZE);
        });
    }

    pair_u64!(new_danger_blend, a_wp_igd_danger_blend);

    #[test]
    fn wp_igd_danger_blend_boundary() {
        fakes::boundary(new_danger_blend, 80, &|c, seed| {
            blend_fixture::<WpDanger>(c, seed, 0x002b_d968, WpDanger::SIZE);
        });
    }

    // --- Empty v67 stubs. ---------------------------------------------------------------------
    // Straight-line leaves (no calls; boundary_mapped with the kernel map and no skipped ranges).
    // No branches; preserve incoming v0 and return to ra.

    leaf_case!(
        t_wpigd_music_trigger_v67_002bda28_boundary,
        new_music_trigger_v67,
        a_t_wpigd_music_trigger_v67_002bda28,
        0x002b_da28
    );
    leaf_case!(
        t_wpigd_ambience_v67_002bda30_boundary,
        new_ambience_v67,
        a_t_wpigd_ambience_v67_002bda30,
        0x002b_da30
    );
    leaf_case!(
        t_wpigd_camera_v67_002bda38_boundary,
        new_camera_v67,
        a_t_wpigd_camera_v67_002bda38,
        0x002b_da38
    );
    leaf_case!(
        t_wpigd_danger_v67_002bda40_boundary,
        new_danger_v67,
        a_t_wpigd_danger_v67_002bda40,
        0x002b_da40
    );
    leaf_case!(
        t_wpigd_fog_v67_002bda48_boundary,
        new_fog_v67,
        a_t_wpigd_fog_v67_002bda48,
        0x002b_da48
    );
    leaf_case!(
        t_wpigd_light_glow_v67_002bda50_boundary,
        new_light_glow_v67,
        a_t_wpigd_light_glow_v67_002bda50,
        0x002b_da50
    );
    leaf_case!(
        t_wpigd_lighting_v67_002bda58_boundary,
        new_lighting_v67,
        a_t_wpigd_lighting_v67_002bda58,
        0x002b_da58
    );
    leaf_case!(
        t_wpigd_mix_v67_002bda60_boundary,
        new_mix_v67,
        a_t_wpigd_mix_v67_002bda60,
        0x002b_da60
    );
    leaf_case!(
        t_wpigd_screen_tint_v67_002bda68_boundary,
        new_screen_tint_v67,
        a_t_wpigd_screen_tint_v67_002bda68,
        0x002b_da68
    );
    leaf_case!(
        t_wpigd_sky_box_v67_002bda70_boundary,
        new_sky_box_v67,
        a_t_wpigd_sky_box_v67_002bda70,
        0x002b_da70
    );
    leaf_case!(
        t_wpigd_speech_v67_002bda78_boundary,
        new_speech_v67,
        a_t_wpigd_speech_v67_002bda78,
        0x002b_da78
    );
    leaf_case!(
        t_wpigd_sun_v67_002bda80_boundary,
        new_sun_v67,
        a_t_wpigd_sun_v67_002bda80,
        0x002b_da80
    );
    leaf_case!(
        t_wpigd_surface_v67_002bda88_boundary,
        new_surface_v67,
        a_t_wpigd_surface_v67_002bda88,
        0x002b_da88
    );
    leaf_case!(
        t_wpigd_weather_v67_002bda90_boundary,
        new_weather_v67,
        a_t_wpigd_weather_v67_002bda90,
        0x002b_da90
    );

    // --- IsEqual compares. --------------------------------------------------------------------
    // Branches: equal (returns 1) and unequal (returns 0), including 0, 0x80000000, 0xffffffff and
    // random words; noncanonical pointer high halves are ignored.

    equal_case!(
        t_wpigd_mix_is_equal_002bdac8_boundary,
        new_mix_is_equal,
        a_t_wpigd_mix_is_equal_002bdac8,
        0x002b_dac8,
        WpMix
    );
    equal_case!(
        t_wpigd_ambience_is_equal_002bdae0_boundary,
        new_ambience_is_equal,
        a_t_wpigd_ambience_is_equal_002bdae0,
        0x002b_dae0,
        WpAmbience
    );
    equal_case!(
        t_wpigd_speech_is_equal_002bdaf8_boundary,
        new_speech_is_equal,
        a_t_wpigd_speech_is_equal_002bdaf8,
        0x002b_daf8,
        WpSpeech
    );

    // --- Default initializers. ----------------------------------------------------------------
    // Straight-line leaves (no calls; boundary_mapped with the kernel map and no skipped ranges).
    // No branches; every store target is distinct and all gp-relative literals are seeded with
    // distinct values.

    defaults_case!(
        t_wpigd_music_trigger_set_defaults_002be0b0_boundary,
        new_music_trigger_defaults,
        a_t_wpigd_music_trigger_set_defaults_002be0b0,
        0x002b_e0b0,
        WpMusicTrigger
    );
    defaults_case!(
        t_wpigd_mix_set_defaults_002be0c8_boundary,
        new_mix_defaults,
        a_t_wpigd_mix_set_defaults_002be0c8,
        0x002b_e0c8,
        WpMix
    );
    defaults_case!(
        t_wpigd_ambience_set_defaults_002be0d8_boundary,
        new_ambience_defaults,
        a_t_wpigd_ambience_set_defaults_002be0d8,
        0x002b_e0d8,
        WpAmbience
    );
    defaults_case!(
        t_wpigd_speech_set_defaults_002be0e8_boundary,
        new_speech_defaults,
        a_t_wpigd_speech_set_defaults_002be0e8,
        0x002b_e0e8,
        WpSpeech
    );
    defaults_case!(
        t_wpigd_camera_set_defaults_002be0f8_boundary,
        new_camera_defaults,
        a_t_wpigd_camera_set_defaults_002be0f8,
        0x002b_e0f8,
        WpCamera
    );
    defaults_case!(
        t_wpigd_fog_set_defaults_002be108_boundary,
        new_fog_defaults,
        a_t_wpigd_fog_set_defaults_002be108,
        0x002b_e108,
        WpFog
    );
    defaults_case!(
        t_wpigd_light_glow_set_defaults_002be140_boundary,
        new_light_glow_defaults,
        a_t_wpigd_light_glow_set_defaults_002be140,
        0x002b_e140,
        WpLightGlow
    );
    defaults_case!(
        t_wpigd_screen_tint_set_defaults_002be170_boundary,
        new_screen_tint_defaults,
        a_t_wpigd_screen_tint_set_defaults_002be170,
        0x002b_e170,
        WpScreenTint
    );
    defaults_case!(
        t_wpigd_sky_box_set_defaults_002be198_boundary,
        new_sky_box_defaults,
        a_t_wpigd_sky_box_set_defaults_002be198,
        0x002b_e198,
        WpSkyBox
    );
    defaults_case!(
        t_wpigd_sun_set_defaults_002be1a8_boundary,
        new_sun_defaults,
        a_t_wpigd_sun_set_defaults_002be1a8,
        0x002b_e1a8,
        WpSun
    );
    defaults_case!(
        t_wpigd_surface_set_defaults_002be1e0_boundary,
        new_surface_defaults,
        a_t_wpigd_surface_set_defaults_002be1e0,
        0x002b_e1e0,
        WpSurface
    );
    defaults_case!(
        t_wpigd_danger_set_defaults_002be2c8_boundary,
        new_danger_defaults,
        a_t_wpigd_danger_set_defaults_002be2c8,
        0x002b_e2c8,
        WpDanger
    );

    // --- Replay-frame loads. ------------------------------------------------------------------
    // Branches reached: every transfer returns (next transfer follows) or unwinds (early return),
    // including an unwind at the last transfer; a call-0 mutation switches the frame's vtable to
    // a second table (the next transfer reads it fresh); six signed delta variants; whole
    // noncanonical state pointer in `a0` passed full for the base word and sign-extended for
    // field words; noncanonical frame pointer high bits ignored.

    fn replay_fixture<K: GuestObject>(
        c: &mut Cpu,
        seed: u32,
        entry: u32,
        calls: u32,
        size: u32,
    ) -> Rng {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, SELF, 0x100 / 4);
        fill(c, &mut r, STREAM, 0x20 / 4);
        fill(c, &mut r, VT, 0x40 / 4);
        fill(c, &mut r, VT2, 0x40 / 4);
        put32(c, STREAM + FRAME_VTABLE, VT);
        let d1 = delta_for(seed, &mut r);
        put16(c, VT + REPLAY_FRAME_READ_SLOT, d1 as u16);
        put32(c, VT + REPLAY_FRAME_READ_SLOT + 4, FAKE);
        let d2 = delta_for(seed + 3, &mut r);
        put16(c, VT2 + REPLAY_FRAME_READ_SLOT, d2 as u16);
        put32(c, VT2 + REPLAY_FRAME_READ_SLOT + 4, FAKE);
        put32(c, CTRL_MUT_AT, if seed % 3 == 0 { 0 } else { u32::MAX });
        put32(c, CTRL_MUT_ADDR, STREAM + FRAME_VTABLE);
        put32(c, CTRL_MUT_VAL, VT2);
        put32(
            c,
            CTRL_UNWIND_AT,
            match seed % 5 {
                0 => 0,
                1 => 1,
                2 => calls - 1,
                _ => u32::MAX,
            },
        );
        put32(c, CTRL_COUNT, 0);
        c.hooks.miss = miss_vcall;
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        if seed % 2 == 1 {
            go_live::<K>(c, &mut r, size);
        }
        r
    }

    pair_u64!(new_music_trigger_load, a_twpigd_music_trigger_load_state);

    #[test]
    fn twpigd_music_trigger_load_state_boundary() {
        fakes::boundary(new_music_trigger_load, 64, &|c, seed| {
            replay_fixture::<WpMusicTrigger>(c, seed, 0x002b_e2d8, 4, WpMusicTrigger::SIZE);
        });
    }

    pair_u64!(new_fog_load, a_twpigd_fog_load_state);

    #[test]
    fn twpigd_fog_load_state_boundary() {
        fakes::boundary(new_fog_load, 64, &|c, seed| {
            replay_fixture::<WpFog>(c, seed, 0x002b_e518, 12, WpFog::SIZE);
        });
    }

    pair_u64!(new_light_glow_load, a_twpigd_light_glow_load_state);

    #[test]
    fn twpigd_light_glow_load_state_boundary() {
        fakes::boundary(new_light_glow_load, 64, &|c, seed| {
            replay_fixture::<WpLightGlow>(c, seed, 0x002b_e698, 14, WpLightGlow::SIZE);
        });
    }

    pair_u64!(new_screen_tint_load, a_twpigd_screen_tint_load_state);

    #[test]
    fn twpigd_screen_tint_load_state_boundary() {
        fakes::boundary(new_screen_tint_load, 64, &|c, seed| {
            replay_fixture::<WpScreenTint>(c, seed, 0x002b_e850, 12, WpScreenTint::SIZE);
        });
    }
}
