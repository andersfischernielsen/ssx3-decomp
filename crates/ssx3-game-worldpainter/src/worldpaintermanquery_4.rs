//! `src/worldpainter/worldpaintermanquery.cpp`, native (`docs/plans/single-loop.md`, cluster n26,
//! list `list-n26-worldpainter-worldpaintermanquery-4`): the five `tWPInGameData_*`
//! `writeToReplayFrame` savers (light glow, screen tint, sun, lighting, danger), the
//! `WorldPainterQuery_DebugPrintf` variadic stub, the empty `tWPIGD_Base_v67`, and the
//! `this + field` address getters of the world-painter ingame-data blocks.
//!
//! The save states hand the replay frame's write slot a pointer into the query data (a typed
//! kind, `ssx3_game_base::world_painter`): the span is written back around the call
//! (`Cpu::peek_span`). The objects stay in guest RAM at their layouts; the getters return `this + off` as a
//! sign-extended 32-bit address. The save states call the replay frame's virtual write slot
//! (`{i16 delta; i16; u32 fn}` at `vt + 0x8`) once per field and once for the object's first
//! word. The write slot takes three arguments `(this, src, size)`: the receiver is
//! `frame + delta` as a sign-extended 32-bit address, `src` is the field address (or the
//! whole 64-bit incoming object pointer for the self transfers at offset 0), and `size` is
//! 4 or 8. Calls into code that is still register-level go through `call_ptr` with whole
//! 64-bit lanes for the object pointer where the old body forwards it.
//!
//! The debug-printf stub returns its first argument as the whole 64-bit register and writes
//! nothing outside its own frame below `sp`.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the debug
//! stub's register save area below `sp`, and stale argument lanes the write-slot callee does
//! not take (`a3`). Kernel services: none.

use crate::abi::{ret, set_ret};
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Replay frame and transfer sizes. ----------------------------------------------------------

/// The replay frame's vtable pointer is its first word.
const FRAME_VTABLE: u32 = 0x00;
/// The write slot's `{i16 delta; i16; u32 fn}` at `vt + 0x8` (slot 1).
const FRAME_WRITE_DELTA: u32 = 0x08;
const FRAME_WRITE_FN: u32 = 0x0c;
/// A four-byte field and an eight-byte name block.
const TRANSFER_WORD: u32 = 4;
const TRANSFER_NAME: u32 = 8;

// --- tWPInGameData field offsets. --------------------------------------------------------------

/// `m_Type`.
const MUSIC_TRIGGER_TYPE: u32 = 0x08;
/// `m_Value`.
const MUSIC_TRIGGER_VALUE: u32 = 0x10;
/// `m_MixPreset`.
const MIX_PRESET: u32 = 0x08;
/// `m_BankID`.
const AMBIENCE_BANK_ID: u32 = 0x08;
/// `m_SpeechID`.
const SPEECH_ID: u32 = 0x08;
/// `m_DrawDistance`.
const CAMERA_DRAW_DISTANCE: u32 = 0x08;
/// `m_FogDensity`.
const FOG_DENSITY: u32 = 0x08;
/// `m_FogNear`.
const FOG_NEAR: u32 = 0x10;
/// `m_FogFar`.
const FOG_FAR: u32 = 0x18;
/// `m_FogColourR`.
const FOG_COLOUR_R: u32 = 0x20;
/// `m_FogColourG`.
const FOG_COLOUR_G: u32 = 0x28;
/// `m_FogColourB`.
const FOG_COLOUR_B: u32 = 0x30;
/// `m_LightGlowCutoff`.
const LIGHT_GLOW_CUTOFF: u32 = 0x08;
/// `m_LightGlowCutoffScale`.
const LIGHT_GLOW_CUTOFF_SCALE: u32 = 0x10;
/// `m_LightGlowCopyIntensity`.
const LIGHT_GLOW_COPY_INTENSITY: u32 = 0x18;
/// `m_LightGlowSourceIntensity`.
const LIGHT_GLOW_SOURCE_INTENSITY: u32 = 0x20;
/// `m_LightGlowFrameIntensity`.
const LIGHT_GLOW_FRAME_INTENSITY: u32 = 0x28;
/// `m_LightGlowBlend2`.
const LIGHT_GLOW_BLEND2: u32 = 0x30;
/// `m_LightGlowBlend3`.
const LIGHT_GLOW_BLEND3: u32 = 0x38;
/// `m_ScreenTintScaleR`.
const SCREEN_TINT_SCALE_R: u32 = 0x08;
/// `m_ScreenTintScaleG`.
const SCREEN_TINT_SCALE_G: u32 = 0x10;
/// `m_ScreenTintScaleB`.
const SCREEN_TINT_SCALE_B: u32 = 0x18;
/// `m_ScreenTintOffsetR`.
const SCREEN_TINT_OFFSET_R: u32 = 0x20;
/// `m_ScreenTintOffsetG`.
const SCREEN_TINT_OFFSET_G: u32 = 0x28;
/// `m_ScreenTintOffsetB`.
const SCREEN_TINT_OFFSET_B: u32 = 0x30;
/// `m_SkyBoxRotation`.
const SKY_BOX_ROTATION: u32 = 0x08;
/// `m_SunColorR`.
const SUN_COLOR_R: u32 = 0x18;
/// `m_SunColorG`.
const SUN_COLOR_G: u32 = 0x20;
/// `m_SunColorB`.
const SUN_COLOR_B: u32 = 0x28;
/// `m_SunIntensity`.
const SUN_INTENSITY: u32 = 0x30;
/// `m_SunType`.
const SUN_TYPE: u32 = 0x38;
/// `m_LensIntensity`.
const LENS_INTENSITY: u32 = 0x40;
/// `m_SunRadius`.
const SUN_RADIUS: u32 = 0x48;
/// `m_SnowSparkleDensity`.
const SURFACE_SNOW_SPARKLE_DENSITY: u32 = 0x08;
/// `m_LightIrradianceName`.
const LIGHTING_LIGHT_IRRADIANCE_NAME: u32 = 0x08;
/// `m_ShadowIrradianceName`.
const LIGHTING_SHADOW_IRRADIANCE_NAME: u32 = 0x18;
/// `m_TunnelIrradianceName`.
const LIGHTING_TUNNEL_IRRADIANCE_NAME: u32 = 0x28;
/// `m_ObjectIrradianceName`.
const LIGHTING_OBJECT_IRRADIANCE_NAME: u32 = 0x38;
/// `m_AmbientLightIntensityOffset`.
const LIGHTING_AMBIENT_LIGHT_INTENSITY_OFFSET: u32 = 0x48;
/// `m_RimLightIntensityOffset`.
const LIGHTING_RIM_LIGHT_INTENSITY_OFFSET: u32 = 0x50;
/// `m_SnowIntensity`.
const WEATHER_SNOW_INTENSITY: u32 = 0x08;
/// `m_FlakeSize`.
const WEATHER_FLAKE_SIZE: u32 = 0x10;
/// `m_WindIntensity`.
const WEATHER_WIND_INTENSITY: u32 = 0x18;
/// `m_WindRotation`.
const WEATHER_WIND_ROTATION: u32 = 0x20;
/// `m_PlayerWindIntensity`.
const WEATHER_PLAYER_WIND_INTENSITY: u32 = 0x28;
/// `m_Temperature`.
const WEATHER_TEMPERATURE: u32 = 0x30;
/// `m_SnowFlurries`.
const WEATHER_SNOW_FLURRIES: u32 = 0x38;
/// `m_SnowGravityMultiplier`.
const WEATHER_SNOW_GRAVITY_MULTIPLIER: u32 = 0x40;
/// `m_SnowFluffItensity`.
const WEATHER_SNOW_FLUFF_ITENSITY: u32 = 0x48;
/// `m_SnowFluffWindIntensity`.
const WEATHER_SNOW_FLUFF_WIND_INTENSITY: u32 = 0x50;
/// `m_LightningChance`.
const WEATHER_LIGHTNING_CHANCE: u32 = 0x58;
/// `m_SnowFlakeColourA`.
const WEATHER_SNOW_FLAKE_COLOUR_A: u32 = 0x60;
/// `m_SnowFlakeColourR`.
const WEATHER_SNOW_FLAKE_COLOUR_R: u32 = 0x68;
/// `m_SnowFlakeColourG`.
const WEATHER_SNOW_FLAKE_COLOUR_G: u32 = 0x70;
/// `m_SnowFlakeColourB`.
const WEATHER_SNOW_FLAKE_COLOUR_B: u32 = 0x78;
/// `m_SnowFluffColourA`.
const WEATHER_SNOW_FLUFF_COLOUR_A: u32 = 0x80;
/// `m_SnowFluffColourR`.
const WEATHER_SNOW_FLUFF_COLOUR_R: u32 = 0x88;
/// `m_SnowFluffColourG`.
const WEATHER_SNOW_FLUFF_COLOUR_G: u32 = 0x90;
/// `m_SnowFluffColourB`.
const WEATHER_SNOW_FLUFF_COLOUR_B: u32 = 0x98;
/// `m_Level`.
const DANGER_LEVEL: u32 = 0x08;
/// `m_PointRate`.
const DANGER_POINT_RATE: u32 = 0x10;
/// `m_SunPitchOffset`.
const SUN_PITCH_OFFSET: u32 = 0x08;
/// `m_SunYawOffset`.
const SUN_YAW_OFFSET: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn field_address(this: u32, offset: u32) -> u32 {
    this.wrapping_add(offset)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// result.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// One virtual `frame->write(src, size)` call through the replay frame's write slot.
fn frame_write(c: &mut Cpu, frame: u32, src: u64, size: u32) -> R<()> {
    let vt = rd32(c, field_address(frame, FRAME_VTABLE));
    let delta = c.lh(field_address(vt, FRAME_WRITE_DELTA)) as u32;
    let target = rd32(c, field_address(vt, FRAME_WRITE_FN));
    let receiver = sx(field_address(frame, delta));
    // The callee only reads the words (the kind may live as a typed object): hand it the bytes.
    c.peek_span(src as u32, size, |c| {
        call_full(c, target, [receiver, src, size as u64, 0, 0, 0, 0, 0])
    })?;
    Ok(())
}

/// The save-state body: for each `(field offset, size)`, write the field and then the
/// object's first word (`self`) through the replay frame's write slot.
fn save_fields(c: &mut Cpu, this: u64, frame: u32, fields: &[(u32, u32)]) -> R<()> {
    for &(offset, size) in fields {
        let src = if offset == 0 {
            this
        } else {
            sx(field_address(this as u32, offset))
        };
        frame_write(c, frame, src, size)?;
        frame_write(c, frame, this, TRANSFER_WORD)?;
    }
    Ok(())
}

// --- The replay-frame save states. -------------------------------------------------------------

const LIGHT_GLOW_FIELDS: &[(u32, u32)] = &[
    (LIGHT_GLOW_CUTOFF, TRANSFER_WORD),
    (LIGHT_GLOW_CUTOFF_SCALE, TRANSFER_WORD),
    (LIGHT_GLOW_COPY_INTENSITY, TRANSFER_WORD),
    (LIGHT_GLOW_SOURCE_INTENSITY, TRANSFER_WORD),
    (LIGHT_GLOW_FRAME_INTENSITY, TRANSFER_WORD),
    (LIGHT_GLOW_BLEND2, TRANSFER_WORD),
    (LIGHT_GLOW_BLEND3, TRANSFER_WORD),
];

/// `tWPIGD_LightGlow_SaveState` / `tWPInGameData_LightGlow_writeToReplayFrame` (0x002bf700).
pub fn light_glow_save_state(c: &mut Cpu, this: u64, frame: u32) -> R<()> {
    save_fields(c, this, frame, LIGHT_GLOW_FIELDS)
}

const SCREEN_TINT_FIELDS: &[(u32, u32)] = &[
    (SCREEN_TINT_SCALE_R, TRANSFER_WORD),
    (SCREEN_TINT_SCALE_G, TRANSFER_WORD),
    (SCREEN_TINT_SCALE_B, TRANSFER_WORD),
    (SCREEN_TINT_OFFSET_R, TRANSFER_WORD),
    (SCREEN_TINT_OFFSET_G, TRANSFER_WORD),
    (SCREEN_TINT_OFFSET_B, TRANSFER_WORD),
];

/// `tWPIGD_ScreenTint_SaveState` / `tWPInGameData_ScreenTint_writeToReplayFrame` (0x002bf8b8).
pub fn screen_tint_save_state(c: &mut Cpu, this: u64, frame: u32) -> R<()> {
    save_fields(c, this, frame, SCREEN_TINT_FIELDS)
}

const SUN_FIELDS: &[(u32, u32)] = &[
    (SUN_PITCH_OFFSET, TRANSFER_WORD),
    (SUN_YAW_OFFSET, TRANSFER_WORD),
    (SUN_COLOR_R, TRANSFER_WORD),
    (SUN_COLOR_G, TRANSFER_WORD),
    (SUN_COLOR_B, TRANSFER_WORD),
    (SUN_INTENSITY, TRANSFER_WORD),
    (SUN_TYPE, TRANSFER_WORD),
    (LENS_INTENSITY, TRANSFER_WORD),
    (SUN_RADIUS, TRANSFER_WORD),
];

/// `tWPIGD_Sun_SaveState` / `tWPInGameData_Sun_writeToReplayFrame` (0x002bfaa0).
pub fn twpigd_sun_save_state(c: &mut Cpu, this: u64, frame: u32) -> R<()> {
    save_fields(c, this, frame, SUN_FIELDS)
}

const LIGHTING_FIELDS: &[(u32, u32)] = &[
    (LIGHTING_LIGHT_IRRADIANCE_NAME, TRANSFER_NAME),
    (LIGHTING_SHADOW_IRRADIANCE_NAME, TRANSFER_NAME),
    (LIGHTING_TUNNEL_IRRADIANCE_NAME, TRANSFER_NAME),
    (LIGHTING_OBJECT_IRRADIANCE_NAME, TRANSFER_NAME),
    (LIGHTING_AMBIENT_LIGHT_INTENSITY_OFFSET, TRANSFER_WORD),
    (LIGHTING_RIM_LIGHT_INTENSITY_OFFSET, TRANSFER_WORD),
];

/// `tWPIGD_Lighting_SaveState` / `tWPInGameData_Lighting_writeToReplayFrame` (0x002bfd30).
pub fn lighting_save_state(c: &mut Cpu, this: u64, frame: u32) -> R<()> {
    save_fields(c, this, frame, LIGHTING_FIELDS)
}

const DANGER_FIELDS: &[(u32, u32)] = &[
    (DANGER_LEVEL, TRANSFER_WORD),
    (DANGER_POINT_RATE, TRANSFER_WORD),
];

/// `tWPIGD_Danger_SaveState` / `tWPInGameData_Danger_writeToReplayFrame` (0x002c0308).
pub fn danger_save_state(c: &mut Cpu, this: u64, frame: u32) -> R<()> {
    save_fields(c, this, frame, DANGER_FIELDS)
}

// --- Debug printf stub and the empty base method. ----------------------------------------------

/// `WorldPainterQuery_DebugPrintf` (0x002c0b30): returns its first argument as the whole
/// 64-bit register; the old body only saves its variadic arguments in its own frame below `sp`.
pub fn world_painter_query_debug_printf(value: u64) -> u64 {
    value
}

/// `tWPIGD_Base_v67` (0x002c_1458): empty.
pub fn t_wpigd_base_v67_002c1458() {}

// --- tWPInGameData field-address getters. ------------------------------------------------------

/// `tWPIGD_MusicTrigger_Get08` (0x002c_1490): address of `tWPInGameData::m_Type`.
pub fn t_wpigd_music_trigger_get08_002c1490(this: u32) -> u32 {
    field_address(this, MUSIC_TRIGGER_TYPE)
}

/// `tWPIGD_MusicTrigger_Get10` (0x002c_1498): address of `tWPInGameData::m_Value`.
pub fn t_wpigd_music_trigger_get10_002c1498(this: u32) -> u32 {
    field_address(this, MUSIC_TRIGGER_VALUE)
}

/// `tWPIGD_Mix_Get08` (0x002c_14a0): address of `tWPInGameData::m_MixPreset`.
pub fn t_wpigd_mix_get08_002c14a0(this: u32) -> u32 {
    field_address(this, MIX_PRESET)
}

/// `tWPIGD_Ambience_Get08` (0x002c_14a8): address of `tWPInGameData::m_BankID`.
pub fn t_wpigd_ambience_get08_002c14a8(this: u32) -> u32 {
    field_address(this, AMBIENCE_BANK_ID)
}

/// `tWPIGD_Speech_Get08` (0x002c_14b0): address of `tWPInGameData::m_SpeechID`.
pub fn t_wpigd_speech_get08_002c14b0(this: u32) -> u32 {
    field_address(this, SPEECH_ID)
}

/// `tWPIGD_Camera_Get08` (0x002c_14b8): address of `tWPInGameData::m_DrawDistance`.
pub fn t_wpigd_camera_get08_002c14b8(this: u32) -> u32 {
    field_address(this, CAMERA_DRAW_DISTANCE)
}

/// `tWPIGD_Fog_Get08` (0x002c_14c0): address of `tWPInGameData::m_FogDensity`.
pub fn t_wpigd_fog_get08_002c14c0(this: u32) -> u32 {
    field_address(this, FOG_DENSITY)
}

/// `tWPIGD_Fog_Get10` (0x002c_14c8): address of `tWPInGameData::m_FogNear`.
pub fn t_wpigd_fog_get10_002c14c8(this: u32) -> u32 {
    field_address(this, FOG_NEAR)
}

/// `tWPIGD_Fog_Get18` (0x002c_14d0): address of `tWPInGameData::m_FogFar`.
pub fn t_wpigd_fog_get18_002c14d0(this: u32) -> u32 {
    field_address(this, FOG_FAR)
}

/// `tWPIGD_Fog_Get20` (0x002c_14d8): address of `tWPInGameData::m_FogColourR`.
pub fn t_wpigd_fog_get20_002c14d8(this: u32) -> u32 {
    field_address(this, FOG_COLOUR_R)
}

/// `tWPIGD_Fog_Get28` (0x002c_14e0): address of `tWPInGameData::m_FogColourG`.
pub fn t_wpigd_fog_get28_002c14e0(this: u32) -> u32 {
    field_address(this, FOG_COLOUR_G)
}

/// `tWPIGD_Fog_Get30` (0x002c_14e8): address of `tWPInGameData::m_FogColourB`.
pub fn t_wpigd_fog_get30_002c14e8(this: u32) -> u32 {
    field_address(this, FOG_COLOUR_B)
}

/// `tWPIGD_LightGlow_Get08` (0x002c_14f0): address of `tWPInGameData::m_LightGlowCutoff`.
pub fn t_wpigd_light_glow_get08_002c14f0(this: u32) -> u32 {
    field_address(this, LIGHT_GLOW_CUTOFF)
}

/// `tWPIGD_LightGlow_Get10` (0x002c_14f8): address of `tWPInGameData::m_LightGlowCutoffScale`.
pub fn t_wpigd_light_glow_get10_002c14f8(this: u32) -> u32 {
    field_address(this, LIGHT_GLOW_CUTOFF_SCALE)
}

/// `tWPIGD_LightGlow_Get18` (0x002c_1500): address of `tWPInGameData::m_LightGlowCopyIntensity`.
pub fn t_wpigd_light_glow_get18_002c1500(this: u32) -> u32 {
    field_address(this, LIGHT_GLOW_COPY_INTENSITY)
}

/// `tWPIGD_LightGlow_Get20` (0x002c_1508): address of `tWPInGameData::m_LightGlowSourceIntensity`.
pub fn t_wpigd_light_glow_get20_002c1508(this: u32) -> u32 {
    field_address(this, LIGHT_GLOW_SOURCE_INTENSITY)
}

/// `tWPIGD_LightGlow_Get28` (0x002c_1510): address of `tWPInGameData::m_LightGlowFrameIntensity`.
pub fn t_wpigd_light_glow_get28_002c1510(this: u32) -> u32 {
    field_address(this, LIGHT_GLOW_FRAME_INTENSITY)
}

/// `tWPIGD_LightGlow_Get30` (0x002c_1518): address of `tWPInGameData::m_LightGlowBlend2`.
pub fn t_wpigd_light_glow_get30_002c1518(this: u32) -> u32 {
    field_address(this, LIGHT_GLOW_BLEND2)
}

/// `tWPIGD_LightGlow_Get38` (0x002c_1520): address of `tWPInGameData::m_LightGlowBlend3`.
pub fn t_wpigd_light_glow_get38_002c1520(this: u32) -> u32 {
    field_address(this, LIGHT_GLOW_BLEND3)
}

/// `tWPIGD_ScreenTint_GetTintRed` (0x002c_1528): address of `tWPInGameData::m_ScreenTintScaleR`.
pub fn t_wpigd_screen_tint_get_tint_red_002c1528(this: u32) -> u32 {
    field_address(this, SCREEN_TINT_SCALE_R)
}

/// `tWPIGD_ScreenTint_GetTintGreen` (0x002c_1530): address of `tWPInGameData::m_ScreenTintScaleG`.
pub fn t_wpigd_screen_tint_get_tint_green_002c1530(this: u32) -> u32 {
    field_address(this, SCREEN_TINT_SCALE_G)
}

/// `tWPIGD_ScreenTint_GetTintBlue` (0x002c_1538): address of `tWPInGameData::m_ScreenTintScaleB`.
pub fn t_wpigd_screen_tint_get_tint_blue_002c1538(this: u32) -> u32 {
    field_address(this, SCREEN_TINT_SCALE_B)
}

/// `tWPIGD_ScreenTint_GetFillRed` (0x002c_1540): address of `tWPInGameData::m_ScreenTintOffsetR`.
pub fn t_wpigd_screen_tint_get_fill_red_002c1540(this: u32) -> u32 {
    field_address(this, SCREEN_TINT_OFFSET_R)
}

/// `tWPIGD_ScreenTint_GetFillGreen` (0x002c_1548): address of `tWPInGameData::m_ScreenTintOffsetG`.
pub fn t_wpigd_screen_tint_get_fill_green_002c1548(this: u32) -> u32 {
    field_address(this, SCREEN_TINT_OFFSET_G)
}

/// `tWPIGD_ScreenTint_GetFillBlue` (0x002c_1550): address of `tWPInGameData::m_ScreenTintOffsetB`.
pub fn t_wpigd_screen_tint_get_fill_blue_002c1550(this: u32) -> u32 {
    field_address(this, SCREEN_TINT_OFFSET_B)
}

/// `tWPIGD_SkyBox_Get08` (0x002c_1558): address of `tWPInGameData::m_SkyBoxRotation`.
pub fn t_wpigd_sky_box_get08_002c1558(this: u32) -> u32 {
    field_address(this, SKY_BOX_ROTATION)
}

/// `tWPIGD_Sun_GetRed` (0x002c_1570): address of `tWPInGameData::m_SunColorR`.
pub fn t_wpigd_sun_get_red_002c1570(this: u32) -> u32 {
    field_address(this, SUN_COLOR_R)
}

/// `tWPIGD_Sun_GetGreen` (0x002c_1578): address of `tWPInGameData::m_SunColorG`.
pub fn t_wpigd_sun_get_green_002c1578(this: u32) -> u32 {
    field_address(this, SUN_COLOR_G)
}

/// `tWPIGD_Sun_GetBlue` (0x002c_1580): address of `tWPInGameData::m_SunColorB`.
pub fn t_wpigd_sun_get_blue_002c1580(this: u32) -> u32 {
    field_address(this, SUN_COLOR_B)
}

/// `tWPIGD_Sun_GetIntensity` (0x002c_1588): address of `tWPInGameData::m_SunIntensity`.
pub fn t_wpigd_sun_get_intensity_002c1588(this: u32) -> u32 {
    field_address(this, SUN_INTENSITY)
}

/// `tWPIGD_Sun_GetTexture` (0x002c_1590): address of `tWPInGameData::m_SunType`.
pub fn t_wpigd_sun_get_texture_002c1590(this: u32) -> u32 {
    field_address(this, SUN_TYPE)
}

/// `tWPIGD_Sun_GetFlareIntensity` (0x002c_1598): address of `tWPInGameData::m_LensIntensity`.
pub fn t_wpigd_sun_get_flare_intensity_002c1598(this: u32) -> u32 {
    field_address(this, LENS_INTENSITY)
}

/// `tWPIGD_Sun_GetSize` (0x002c_15a0): address of `tWPInGameData::m_SunRadius`.
pub fn t_wpigd_sun_get_size_002c15a0(this: u32) -> u32 {
    field_address(this, SUN_RADIUS)
}

/// `tWPIGD_Surface_Get08` (0x002c_15a8): address of `tWPInGameData::m_SnowSparkleDensity`.
pub fn t_wpigd_surface_get08_002c15a8(this: u32) -> u32 {
    field_address(this, SURFACE_SNOW_SPARKLE_DENSITY)
}

/// `tWPIGD_Lighting_GetIrradianceName0` (0x002c_15b0): address of `tWPInGameData::m_LightIrradianceName`.
pub fn t_wpigd_lighting_get_irradiance_name0_002c15b0(this: u32) -> u32 {
    field_address(this, LIGHTING_LIGHT_IRRADIANCE_NAME)
}

/// `tWPIGD_Lighting_GetIrradianceName1` (0x002c_15b8): address of `tWPInGameData::m_ShadowIrradianceName`.
pub fn t_wpigd_lighting_get_irradiance_name1_002c15b8(this: u32) -> u32 {
    field_address(this, LIGHTING_SHADOW_IRRADIANCE_NAME)
}

/// `tWPIGD_Lighting_Get28` (0x002c_15c0): address of `tWPInGameData::m_TunnelIrradianceName`.
pub fn t_wpigd_lighting_get28_002c15c0(this: u32) -> u32 {
    field_address(this, LIGHTING_TUNNEL_IRRADIANCE_NAME)
}

/// `tWPIGD_Lighting_Get38` (0x002c_15c8): address of `tWPInGameData::m_ObjectIrradianceName`.
pub fn t_wpigd_lighting_get38_002c15c8(this: u32) -> u32 {
    field_address(this, LIGHTING_OBJECT_IRRADIANCE_NAME)
}

/// `tWPIGD_Lighting_Get48` (0x002c_15d0): address of `tWPInGameData::m_AmbientLightIntensityOffset`.
pub fn t_wpigd_lighting_get48_002c15d0(this: u32) -> u32 {
    field_address(this, LIGHTING_AMBIENT_LIGHT_INTENSITY_OFFSET)
}

/// `tWPIGD_Lighting_Get50` (0x002c_15d8): address of `tWPInGameData::m_RimLightIntensityOffset`.
pub fn t_wpigd_lighting_get50_002c15d8(this: u32) -> u32 {
    field_address(this, LIGHTING_RIM_LIGHT_INTENSITY_OFFSET)
}

/// `tWPIGD_Weather_Get08` (0x002c_15e0): address of `tWPInGameData::m_SnowIntensity`.
pub fn t_wpigd_weather_get08_002c15e0(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_INTENSITY)
}

/// `tWPIGD_Weather_Get10` (0x002c_15e8): address of `tWPInGameData::m_FlakeSize`.
pub fn t_wpigd_weather_get10_002c15e8(this: u32) -> u32 {
    field_address(this, WEATHER_FLAKE_SIZE)
}

/// `tWPIGD_Weather_Get18` (0x002c_15f0): address of `tWPInGameData::m_WindIntensity`.
pub fn t_wpigd_weather_get18_002c15f0(this: u32) -> u32 {
    field_address(this, WEATHER_WIND_INTENSITY)
}

/// `tWPIGD_Weather_Get20` (0x002c_15f8): address of `tWPInGameData::m_WindRotation`.
pub fn t_wpigd_weather_get20_002c15f8(this: u32) -> u32 {
    field_address(this, WEATHER_WIND_ROTATION)
}

/// `tWPIGD_Weather_Get28` (0x002c_1600): address of `tWPInGameData::m_PlayerWindIntensity`.
pub fn t_wpigd_weather_get28_002c1600(this: u32) -> u32 {
    field_address(this, WEATHER_PLAYER_WIND_INTENSITY)
}

/// `tWPIGD_Weather_Get30` (0x002c_1608): address of `tWPInGameData::m_Temperature`.
pub fn t_wpigd_weather_get30_002c1608(this: u32) -> u32 {
    field_address(this, WEATHER_TEMPERATURE)
}

/// `tWPIGD_Weather_Get38` (0x002c_1610): address of `tWPInGameData::m_SnowFlurries`.
pub fn t_wpigd_weather_get38_002c1610(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_FLURRIES)
}

/// `tWPIGD_Weather_Get40` (0x002c_1618): address of `tWPInGameData::m_SnowGravityMultiplier`.
pub fn t_wpigd_weather_get40_002c1618(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_GRAVITY_MULTIPLIER)
}

/// `tWPIGD_Weather_Get48` (0x002c_1620): address of `tWPInGameData::m_SnowFluffItensity`.
pub fn t_wpigd_weather_get48_002c1620(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_FLUFF_ITENSITY)
}

/// `tWPIGD_Weather_Get50` (0x002c_1628): address of `tWPInGameData::m_SnowFluffWindIntensity`.
pub fn t_wpigd_weather_get50_002c1628(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_FLUFF_WIND_INTENSITY)
}

/// `tWPIGD_Weather_Get58` (0x002c_1630): address of `tWPInGameData::m_LightningChance`.
pub fn t_wpigd_weather_get58_002c1630(this: u32) -> u32 {
    field_address(this, WEATHER_LIGHTNING_CHANCE)
}

/// `tWPIGD_Weather_Get60` (0x002c_1638): address of `tWPInGameData::m_SnowFlakeColourA`.
pub fn t_wpigd_weather_get60_002c1638(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_FLAKE_COLOUR_A)
}

/// `tWPIGD_Weather_Get68` (0x002c_1640): address of `tWPInGameData::m_SnowFlakeColourR`.
pub fn t_wpigd_weather_get68_002c1640(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_FLAKE_COLOUR_R)
}

/// `tWPIGD_Weather_Get70` (0x002c_1648): address of `tWPInGameData::m_SnowFlakeColourG`.
pub fn t_wpigd_weather_get70_002c1648(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_FLAKE_COLOUR_G)
}

/// `tWPIGD_Weather_Get78` (0x002c_1650): address of `tWPInGameData::m_SnowFlakeColourB`.
pub fn t_wpigd_weather_get78_002c1650(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_FLAKE_COLOUR_B)
}

/// `tWPIGD_Weather_Get80` (0x002c_1658): address of `tWPInGameData::m_SnowFluffColourA`.
pub fn t_wpigd_weather_get80_002c1658(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_FLUFF_COLOUR_A)
}

/// `tWPIGD_Weather_Get88` (0x002c_1660): address of `tWPInGameData::m_SnowFluffColourR`.
pub fn t_wpigd_weather_get88_002c1660(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_FLUFF_COLOUR_R)
}

/// `tWPIGD_Weather_Get90` (0x002c_1668): address of `tWPInGameData::m_SnowFluffColourG`.
pub fn t_wpigd_weather_get90_002c1668(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_FLUFF_COLOUR_G)
}

/// `tWPIGD_Weather_Get98` (0x002c_1670): address of `tWPInGameData::m_SnowFluffColourB`.
pub fn t_wpigd_weather_get98_002c1670(this: u32) -> u32 {
    field_address(this, WEATHER_SNOW_FLUFF_COLOUR_B)
}

/// `tWPIGD_Danger_Get08` (0x002c_1678): address of `tWPInGameData::m_Level`.
pub fn t_wpigd_danger_get08_002c1678(this: u32) -> u32 {
    field_address(this, DANGER_LEVEL)
}

/// `tWPIGD_Danger_Get10` (0x002c_1680): address of `tWPInGameData::m_PointRate`.
pub fn t_wpigd_danger_get10_002c1680(this: u32) -> u32 {
    field_address(this, DANGER_POINT_RATE)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_light_glow_save_state(c: &mut Cpu) {
    adapt(c, e_light_glow_save_state)
}

fn e_light_glow_save_state(c: &mut Cpu, a: &Args) -> Done {
    light_glow_save_state(c, a.d(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_screen_tint_save_state(c: &mut Cpu) {
    adapt(c, e_screen_tint_save_state)
}

fn e_screen_tint_save_state(c: &mut Cpu, a: &Args) -> Done {
    screen_tint_save_state(c, a.d(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_twpigd_sun_save_state(c: &mut Cpu) {
    adapt(c, e_twpigd_sun_save_state)
}

fn e_twpigd_sun_save_state(c: &mut Cpu, a: &Args) -> Done {
    twpigd_sun_save_state(c, a.d(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_lighting_save_state(c: &mut Cpu) {
    adapt(c, e_lighting_save_state)
}

fn e_lighting_save_state(c: &mut Cpu, a: &Args) -> Done {
    lighting_save_state(c, a.d(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_danger_save_state(c: &mut Cpu) {
    adapt(c, e_danger_save_state)
}

fn e_danger_save_state(c: &mut Cpu, a: &Args) -> Done {
    danger_save_state(c, a.d(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_world_painter_query_debug_printf(c: &mut Cpu) {
    let v = world_painter_query_debug_printf(c.g[A0][0]);
    c.g[V0][0] = v;
    ret(c);
}

fn a_t_wpigd_base_v67_002c1458(c: &mut Cpu) {
    t_wpigd_base_v67_002c1458();
    ret(c);
}

fn a_t_wpigd_music_trigger_get08_002c1490(c: &mut Cpu) {
    adapt(c, e_t_wpigd_music_trigger_get08_002c1490)
}

fn e_t_wpigd_music_trigger_get08_002c1490(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_music_trigger_get08_002c1490(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_music_trigger_get10_002c1498(c: &mut Cpu) {
    adapt(c, e_t_wpigd_music_trigger_get10_002c1498)
}

fn e_t_wpigd_music_trigger_get10_002c1498(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_music_trigger_get10_002c1498(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_mix_get08_002c14a0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_mix_get08_002c14a0)
}

fn e_t_wpigd_mix_get08_002c14a0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_mix_get08_002c14a0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_ambience_get08_002c14a8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_ambience_get08_002c14a8)
}

fn e_t_wpigd_ambience_get08_002c14a8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_ambience_get08_002c14a8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_speech_get08_002c14b0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_speech_get08_002c14b0)
}

fn e_t_wpigd_speech_get08_002c14b0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_speech_get08_002c14b0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_camera_get08_002c14b8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_camera_get08_002c14b8)
}

fn e_t_wpigd_camera_get08_002c14b8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_camera_get08_002c14b8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_fog_get08_002c14c0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_fog_get08_002c14c0)
}

fn e_t_wpigd_fog_get08_002c14c0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_fog_get08_002c14c0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_fog_get10_002c14c8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_fog_get10_002c14c8)
}

fn e_t_wpigd_fog_get10_002c14c8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_fog_get10_002c14c8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_fog_get18_002c14d0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_fog_get18_002c14d0)
}

fn e_t_wpigd_fog_get18_002c14d0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_fog_get18_002c14d0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_fog_get20_002c14d8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_fog_get20_002c14d8)
}

fn e_t_wpigd_fog_get20_002c14d8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_fog_get20_002c14d8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_fog_get28_002c14e0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_fog_get28_002c14e0)
}

fn e_t_wpigd_fog_get28_002c14e0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_fog_get28_002c14e0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_fog_get30_002c14e8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_fog_get30_002c14e8)
}

fn e_t_wpigd_fog_get30_002c14e8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_fog_get30_002c14e8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_light_glow_get08_002c14f0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_light_glow_get08_002c14f0)
}

fn e_t_wpigd_light_glow_get08_002c14f0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_light_glow_get08_002c14f0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_light_glow_get10_002c14f8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_light_glow_get10_002c14f8)
}

fn e_t_wpigd_light_glow_get10_002c14f8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_light_glow_get10_002c14f8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_light_glow_get18_002c1500(c: &mut Cpu) {
    adapt(c, e_t_wpigd_light_glow_get18_002c1500)
}

fn e_t_wpigd_light_glow_get18_002c1500(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_light_glow_get18_002c1500(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_light_glow_get20_002c1508(c: &mut Cpu) {
    adapt(c, e_t_wpigd_light_glow_get20_002c1508)
}

fn e_t_wpigd_light_glow_get20_002c1508(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_light_glow_get20_002c1508(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_light_glow_get28_002c1510(c: &mut Cpu) {
    adapt(c, e_t_wpigd_light_glow_get28_002c1510)
}

fn e_t_wpigd_light_glow_get28_002c1510(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_light_glow_get28_002c1510(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_light_glow_get30_002c1518(c: &mut Cpu) {
    adapt(c, e_t_wpigd_light_glow_get30_002c1518)
}

fn e_t_wpigd_light_glow_get30_002c1518(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_light_glow_get30_002c1518(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_light_glow_get38_002c1520(c: &mut Cpu) {
    adapt(c, e_t_wpigd_light_glow_get38_002c1520)
}

fn e_t_wpigd_light_glow_get38_002c1520(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_light_glow_get38_002c1520(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_screen_tint_get_tint_red_002c1528(c: &mut Cpu) {
    adapt(c, e_t_wpigd_screen_tint_get_tint_red_002c1528)
}

fn e_t_wpigd_screen_tint_get_tint_red_002c1528(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_screen_tint_get_tint_red_002c1528(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_screen_tint_get_tint_green_002c1530(c: &mut Cpu) {
    adapt(c, e_t_wpigd_screen_tint_get_tint_green_002c1530)
}

fn e_t_wpigd_screen_tint_get_tint_green_002c1530(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_screen_tint_get_tint_green_002c1530(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_screen_tint_get_tint_blue_002c1538(c: &mut Cpu) {
    adapt(c, e_t_wpigd_screen_tint_get_tint_blue_002c1538)
}

fn e_t_wpigd_screen_tint_get_tint_blue_002c1538(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_screen_tint_get_tint_blue_002c1538(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_screen_tint_get_fill_red_002c1540(c: &mut Cpu) {
    adapt(c, e_t_wpigd_screen_tint_get_fill_red_002c1540)
}

fn e_t_wpigd_screen_tint_get_fill_red_002c1540(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_screen_tint_get_fill_red_002c1540(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_screen_tint_get_fill_green_002c1548(c: &mut Cpu) {
    adapt(c, e_t_wpigd_screen_tint_get_fill_green_002c1548)
}

fn e_t_wpigd_screen_tint_get_fill_green_002c1548(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_screen_tint_get_fill_green_002c1548(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_screen_tint_get_fill_blue_002c1550(c: &mut Cpu) {
    adapt(c, e_t_wpigd_screen_tint_get_fill_blue_002c1550)
}

fn e_t_wpigd_screen_tint_get_fill_blue_002c1550(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_screen_tint_get_fill_blue_002c1550(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_sky_box_get08_002c1558(c: &mut Cpu) {
    adapt(c, e_t_wpigd_sky_box_get08_002c1558)
}

fn e_t_wpigd_sky_box_get08_002c1558(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_sky_box_get08_002c1558(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_sun_get_red_002c1570(c: &mut Cpu) {
    adapt(c, e_t_wpigd_sun_get_red_002c1570)
}

fn e_t_wpigd_sun_get_red_002c1570(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_sun_get_red_002c1570(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_sun_get_green_002c1578(c: &mut Cpu) {
    adapt(c, e_t_wpigd_sun_get_green_002c1578)
}

fn e_t_wpigd_sun_get_green_002c1578(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_sun_get_green_002c1578(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_sun_get_blue_002c1580(c: &mut Cpu) {
    adapt(c, e_t_wpigd_sun_get_blue_002c1580)
}

fn e_t_wpigd_sun_get_blue_002c1580(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_sun_get_blue_002c1580(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_sun_get_intensity_002c1588(c: &mut Cpu) {
    adapt(c, e_t_wpigd_sun_get_intensity_002c1588)
}

fn e_t_wpigd_sun_get_intensity_002c1588(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_sun_get_intensity_002c1588(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_sun_get_texture_002c1590(c: &mut Cpu) {
    adapt(c, e_t_wpigd_sun_get_texture_002c1590)
}

fn e_t_wpigd_sun_get_texture_002c1590(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_sun_get_texture_002c1590(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_sun_get_flare_intensity_002c1598(c: &mut Cpu) {
    adapt(c, e_t_wpigd_sun_get_flare_intensity_002c1598)
}

fn e_t_wpigd_sun_get_flare_intensity_002c1598(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_sun_get_flare_intensity_002c1598(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_sun_get_size_002c15a0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_sun_get_size_002c15a0)
}

fn e_t_wpigd_sun_get_size_002c15a0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_sun_get_size_002c15a0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_surface_get08_002c15a8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_surface_get08_002c15a8)
}

fn e_t_wpigd_surface_get08_002c15a8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_surface_get08_002c15a8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_lighting_get_irradiance_name0_002c15b0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_lighting_get_irradiance_name0_002c15b0)
}

fn e_t_wpigd_lighting_get_irradiance_name0_002c15b0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_lighting_get_irradiance_name0_002c15b0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_lighting_get_irradiance_name1_002c15b8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_lighting_get_irradiance_name1_002c15b8)
}

fn e_t_wpigd_lighting_get_irradiance_name1_002c15b8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_lighting_get_irradiance_name1_002c15b8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_lighting_get28_002c15c0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_lighting_get28_002c15c0)
}

fn e_t_wpigd_lighting_get28_002c15c0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_lighting_get28_002c15c0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_lighting_get38_002c15c8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_lighting_get38_002c15c8)
}

fn e_t_wpigd_lighting_get38_002c15c8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_lighting_get38_002c15c8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_lighting_get48_002c15d0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_lighting_get48_002c15d0)
}

fn e_t_wpigd_lighting_get48_002c15d0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_lighting_get48_002c15d0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_lighting_get50_002c15d8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_lighting_get50_002c15d8)
}

fn e_t_wpigd_lighting_get50_002c15d8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_lighting_get50_002c15d8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get08_002c15e0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get08_002c15e0)
}

fn e_t_wpigd_weather_get08_002c15e0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get08_002c15e0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get10_002c15e8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get10_002c15e8)
}

fn e_t_wpigd_weather_get10_002c15e8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get10_002c15e8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get18_002c15f0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get18_002c15f0)
}

fn e_t_wpigd_weather_get18_002c15f0(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get18_002c15f0(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get20_002c15f8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get20_002c15f8)
}

fn e_t_wpigd_weather_get20_002c15f8(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get20_002c15f8(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get28_002c1600(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get28_002c1600)
}

fn e_t_wpigd_weather_get28_002c1600(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get28_002c1600(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get30_002c1608(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get30_002c1608)
}

fn e_t_wpigd_weather_get30_002c1608(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get30_002c1608(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get38_002c1610(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get38_002c1610)
}

fn e_t_wpigd_weather_get38_002c1610(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get38_002c1610(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get40_002c1618(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get40_002c1618)
}

fn e_t_wpigd_weather_get40_002c1618(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get40_002c1618(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get48_002c1620(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get48_002c1620)
}

fn e_t_wpigd_weather_get48_002c1620(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get48_002c1620(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get50_002c1628(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get50_002c1628)
}

fn e_t_wpigd_weather_get50_002c1628(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get50_002c1628(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get58_002c1630(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get58_002c1630)
}

fn e_t_wpigd_weather_get58_002c1630(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get58_002c1630(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get60_002c1638(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get60_002c1638)
}

fn e_t_wpigd_weather_get60_002c1638(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get60_002c1638(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get68_002c1640(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get68_002c1640)
}

fn e_t_wpigd_weather_get68_002c1640(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get68_002c1640(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get70_002c1648(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get70_002c1648)
}

fn e_t_wpigd_weather_get70_002c1648(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get70_002c1648(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get78_002c1650(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get78_002c1650)
}

fn e_t_wpigd_weather_get78_002c1650(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get78_002c1650(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get80_002c1658(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get80_002c1658)
}

fn e_t_wpigd_weather_get80_002c1658(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get80_002c1658(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get88_002c1660(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get88_002c1660)
}

fn e_t_wpigd_weather_get88_002c1660(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get88_002c1660(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get90_002c1668(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get90_002c1668)
}

fn e_t_wpigd_weather_get90_002c1668(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get90_002c1668(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_weather_get98_002c1670(c: &mut Cpu) {
    adapt(c, e_t_wpigd_weather_get98_002c1670)
}

fn e_t_wpigd_weather_get98_002c1670(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_weather_get98_002c1670(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_danger_get08_002c1678(c: &mut Cpu) {
    adapt(c, e_t_wpigd_danger_get08_002c1678)
}

fn e_t_wpigd_danger_get08_002c1678(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_danger_get08_002c1678(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_t_wpigd_danger_get10_002c1680(c: &mut Cpu) {
    adapt(c, e_t_wpigd_danger_get10_002c1680)
}

fn e_t_wpigd_danger_get10_002c1680(c: &mut Cpu, a: &Args) -> Done {
    let v = t_wpigd_danger_get10_002c1680(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_f700,
        a_light_glow_save_state,
        "tWPIGD_LightGlow_SaveState",
    ),
    (
        0x002b_f8b8,
        a_screen_tint_save_state,
        "tWPIGD_ScreenTint_SaveState",
    ),
    (0x002b_faa0, a_twpigd_sun_save_state, "tWPIGD_Sun_SaveState"),
    (
        0x002b_fd30,
        a_lighting_save_state,
        "tWPIGD_Lighting_SaveState",
    ),
    (0x002c_0308, a_danger_save_state, "tWPIGD_Danger_SaveState"),
    (
        0x002c_0b30,
        a_world_painter_query_debug_printf,
        "WorldPainterQuery_DebugPrintf",
    ),
    (0x002c_1458, a_t_wpigd_base_v67_002c1458, "tWPIGD_Base_v67"),
    (
        0x002c_1490,
        a_t_wpigd_music_trigger_get08_002c1490,
        "tWPIGD_MusicTrigger_Get08",
    ),
    (
        0x002c_1498,
        a_t_wpigd_music_trigger_get10_002c1498,
        "tWPIGD_MusicTrigger_Get10",
    ),
    (
        0x002c_14a0,
        a_t_wpigd_mix_get08_002c14a0,
        "tWPIGD_Mix_Get08",
    ),
    (
        0x002c_14a8,
        a_t_wpigd_ambience_get08_002c14a8,
        "tWPIGD_Ambience_Get08",
    ),
    (
        0x002c_14b0,
        a_t_wpigd_speech_get08_002c14b0,
        "tWPIGD_Speech_Get08",
    ),
    (
        0x002c_14b8,
        a_t_wpigd_camera_get08_002c14b8,
        "tWPIGD_Camera_Get08",
    ),
    (
        0x002c_14c0,
        a_t_wpigd_fog_get08_002c14c0,
        "tWPIGD_Fog_Get08",
    ),
    (
        0x002c_14c8,
        a_t_wpigd_fog_get10_002c14c8,
        "tWPIGD_Fog_Get10",
    ),
    (
        0x002c_14d0,
        a_t_wpigd_fog_get18_002c14d0,
        "tWPIGD_Fog_Get18",
    ),
    (
        0x002c_14d8,
        a_t_wpigd_fog_get20_002c14d8,
        "tWPIGD_Fog_Get20",
    ),
    (
        0x002c_14e0,
        a_t_wpigd_fog_get28_002c14e0,
        "tWPIGD_Fog_Get28",
    ),
    (
        0x002c_14e8,
        a_t_wpigd_fog_get30_002c14e8,
        "tWPIGD_Fog_Get30",
    ),
    (
        0x002c_14f0,
        a_t_wpigd_light_glow_get08_002c14f0,
        "tWPIGD_LightGlow_Get08",
    ),
    (
        0x002c_14f8,
        a_t_wpigd_light_glow_get10_002c14f8,
        "tWPIGD_LightGlow_Get10",
    ),
    (
        0x002c_1500,
        a_t_wpigd_light_glow_get18_002c1500,
        "tWPIGD_LightGlow_Get18",
    ),
    (
        0x002c_1508,
        a_t_wpigd_light_glow_get20_002c1508,
        "tWPIGD_LightGlow_Get20",
    ),
    (
        0x002c_1510,
        a_t_wpigd_light_glow_get28_002c1510,
        "tWPIGD_LightGlow_Get28",
    ),
    (
        0x002c_1518,
        a_t_wpigd_light_glow_get30_002c1518,
        "tWPIGD_LightGlow_Get30",
    ),
    (
        0x002c_1520,
        a_t_wpigd_light_glow_get38_002c1520,
        "tWPIGD_LightGlow_Get38",
    ),
    (
        0x002c_1528,
        a_t_wpigd_screen_tint_get_tint_red_002c1528,
        "tWPIGD_ScreenTint_GetTintRed",
    ),
    (
        0x002c_1530,
        a_t_wpigd_screen_tint_get_tint_green_002c1530,
        "tWPIGD_ScreenTint_GetTintGreen",
    ),
    (
        0x002c_1538,
        a_t_wpigd_screen_tint_get_tint_blue_002c1538,
        "tWPIGD_ScreenTint_GetTintBlue",
    ),
    (
        0x002c_1540,
        a_t_wpigd_screen_tint_get_fill_red_002c1540,
        "tWPIGD_ScreenTint_GetFillRed",
    ),
    (
        0x002c_1548,
        a_t_wpigd_screen_tint_get_fill_green_002c1548,
        "tWPIGD_ScreenTint_GetFillGreen",
    ),
    (
        0x002c_1550,
        a_t_wpigd_screen_tint_get_fill_blue_002c1550,
        "tWPIGD_ScreenTint_GetFillBlue",
    ),
    (
        0x002c_1558,
        a_t_wpigd_sky_box_get08_002c1558,
        "tWPIGD_SkyBox_Get08",
    ),
    (
        0x002c_1570,
        a_t_wpigd_sun_get_red_002c1570,
        "tWPIGD_Sun_GetRed",
    ),
    (
        0x002c_1578,
        a_t_wpigd_sun_get_green_002c1578,
        "tWPIGD_Sun_GetGreen",
    ),
    (
        0x002c_1580,
        a_t_wpigd_sun_get_blue_002c1580,
        "tWPIGD_Sun_GetBlue",
    ),
    (
        0x002c_1588,
        a_t_wpigd_sun_get_intensity_002c1588,
        "tWPIGD_Sun_GetIntensity",
    ),
    (
        0x002c_1590,
        a_t_wpigd_sun_get_texture_002c1590,
        "tWPIGD_Sun_GetTexture",
    ),
    (
        0x002c_1598,
        a_t_wpigd_sun_get_flare_intensity_002c1598,
        "tWPIGD_Sun_GetFlareIntensity",
    ),
    (
        0x002c_15a0,
        a_t_wpigd_sun_get_size_002c15a0,
        "tWPIGD_Sun_GetSize",
    ),
    (
        0x002c_15a8,
        a_t_wpigd_surface_get08_002c15a8,
        "tWPIGD_Surface_Get08",
    ),
    (
        0x002c_15b0,
        a_t_wpigd_lighting_get_irradiance_name0_002c15b0,
        "tWPIGD_Lighting_GetIrradianceName0",
    ),
    (
        0x002c_15b8,
        a_t_wpigd_lighting_get_irradiance_name1_002c15b8,
        "tWPIGD_Lighting_GetIrradianceName1",
    ),
    (
        0x002c_15c0,
        a_t_wpigd_lighting_get28_002c15c0,
        "tWPIGD_Lighting_Get28",
    ),
    (
        0x002c_15c8,
        a_t_wpigd_lighting_get38_002c15c8,
        "tWPIGD_Lighting_Get38",
    ),
    (
        0x002c_15d0,
        a_t_wpigd_lighting_get48_002c15d0,
        "tWPIGD_Lighting_Get48",
    ),
    (
        0x002c_15d8,
        a_t_wpigd_lighting_get50_002c15d8,
        "tWPIGD_Lighting_Get50",
    ),
    (
        0x002c_15e0,
        a_t_wpigd_weather_get08_002c15e0,
        "tWPIGD_Weather_Get08",
    ),
    (
        0x002c_15e8,
        a_t_wpigd_weather_get10_002c15e8,
        "tWPIGD_Weather_Get10",
    ),
    (
        0x002c_15f0,
        a_t_wpigd_weather_get18_002c15f0,
        "tWPIGD_Weather_Get18",
    ),
    (
        0x002c_15f8,
        a_t_wpigd_weather_get20_002c15f8,
        "tWPIGD_Weather_Get20",
    ),
    (
        0x002c_1600,
        a_t_wpigd_weather_get28_002c1600,
        "tWPIGD_Weather_Get28",
    ),
    (
        0x002c_1608,
        a_t_wpigd_weather_get30_002c1608,
        "tWPIGD_Weather_Get30",
    ),
    (
        0x002c_1610,
        a_t_wpigd_weather_get38_002c1610,
        "tWPIGD_Weather_Get38",
    ),
    (
        0x002c_1618,
        a_t_wpigd_weather_get40_002c1618,
        "tWPIGD_Weather_Get40",
    ),
    (
        0x002c_1620,
        a_t_wpigd_weather_get48_002c1620,
        "tWPIGD_Weather_Get48",
    ),
    (
        0x002c_1628,
        a_t_wpigd_weather_get50_002c1628,
        "tWPIGD_Weather_Get50",
    ),
    (
        0x002c_1630,
        a_t_wpigd_weather_get58_002c1630,
        "tWPIGD_Weather_Get58",
    ),
    (
        0x002c_1638,
        a_t_wpigd_weather_get60_002c1638,
        "tWPIGD_Weather_Get60",
    ),
    (
        0x002c_1640,
        a_t_wpigd_weather_get68_002c1640,
        "tWPIGD_Weather_Get68",
    ),
    (
        0x002c_1648,
        a_t_wpigd_weather_get70_002c1648,
        "tWPIGD_Weather_Get70",
    ),
    (
        0x002c_1650,
        a_t_wpigd_weather_get78_002c1650,
        "tWPIGD_Weather_Get78",
    ),
    (
        0x002c_1658,
        a_t_wpigd_weather_get80_002c1658,
        "tWPIGD_Weather_Get80",
    ),
    (
        0x002c_1660,
        a_t_wpigd_weather_get88_002c1660,
        "tWPIGD_Weather_Get88",
    ),
    (
        0x002c_1668,
        a_t_wpigd_weather_get90_002c1668,
        "tWPIGD_Weather_Get90",
    ),
    (
        0x002c_1670,
        a_t_wpigd_weather_get98_002c1670,
        "tWPIGD_Weather_Get98",
    ),
    (
        0x002c_1678,
        a_t_wpigd_danger_get08_002c1678,
        "tWPIGD_Danger_Get08",
    ),
    (
        0x002c_1680,
        a_t_wpigd_danger_get10_002c1680,
        "tWPIGD_Danger_Get10",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world_painter::{
        WpDanger, WpKind, WpLightGlow, WpLighting, WpScreenTint, WpSun,
    };

    const SEEDS: u32 = 120;
    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row
    /// `worldpaintermanquery_4`). No gated fakes are needed; the fixture still marks the word.
    const GATE: u32 = DATA + 0x3c20;
    const MAGIC: u32 = 0x5e26_0010;

    /// Private fixture range: 0x1d0_0000 .. 0x1d4_0000.
    const RESULT: u32 = 0x1d0_0000;
    const OBJECT: u32 = 0x1d0_0100;
    const FRAME: u32 = 0x1d0_1000;
    const VT: u32 = 0x1d0_1100;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        r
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

    /// A leaf's arguments: varied `a0` low words (wrapping, sign-bit and random) with
    /// non-canonical high words, and random remaining lanes.
    fn leaf_args(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let low = match seed % 5 {
            0 => 0,
            1 => 0xffff_fff0,
            2 => 0x8000_0000,
            3 => 0x7fff_ffc0,
            _ => r.next_u32(),
        };
        c.g[A0][0] = high_bits(r, seed) | low as u64;
        c.g[A1][0] = full64(r);
        c.g[A2][0] = full64(r);
        c.g[A3][0] = full64(r);
        c.g[T0][0] = full64(r);
        c.g[T1][0] = full64(r);
        c.g[T2][0] = full64(r);
        c.g[T3][0] = full64(r);
        for i in [12, 14, 16, 18] {
            c.f[i] = r.next_u32();
        }
    }

    /// The debug stub's arguments: whole 64-bit registers and float lanes.
    fn stub_args(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        for reg in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[reg][0] = full64(r);
        }
        for i in [12, 14, 16, 18] {
            c.f[i] = r.next_u32();
        }
    }

    /// A replay frame at `FRAME` whose write slot has a random `this` delta and `FAKE`,
    /// an object at `OBJECT` with non-canonical high words on both pointer arguments.
    fn save_fixture<K: WpKind>(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        c.bus.write32(FRAME, VT);
        c.bus
            .write16(VT + FRAME_WRITE_DELTA, delta_for(seed, &mut r) as u16);
        c.bus.write32(VT + FRAME_WRITE_FN, FAKE);
        fill(c, &mut r, OBJECT, 0x40);
        if (seed / 2) % 2 == 1 {
            // The kind is a live typed object holding other words than its block.
            c.object::<K>(OBJECT);
            fill(c, &mut r, OBJECT, 0x40);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | OBJECT as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | FRAME as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = 0;
    }

    /// A leaf function (no calls): `boundary_mapped` with the kernel map and no skips;
    /// the wrapper stores the whole 64-bit `v0` at `RESULT` so it is compared.
    macro_rules! leaf_case {
        ($test:ident, $new:ident, $addr:expr, $adapter:ident, $setup:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $new,
                    SEEDS,
                    &|c, seed| {
                        let mut r = prepare(c, seed, $addr);
                        $setup(c, &mut r, seed);
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    /// A save state with vtable-slot calls: same fixture, faked write slot, `v0` recorded.
    macro_rules! save_case {
        ($test:ident, $new:ident, $addr:expr, $adapter:ident, $kind:ty) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            #[test]
            fn $test() {
                fakes::boundary($new, SEEDS, &|c, seed| {
                    save_fixture::<$kind>(c, seed, $addr);
                });
            }
        };
    }

    // --- Save states. --------------------------------------------------------------------------
    // Branches: none (straight-line transfer lists); the fixtures exercise zero, positive,
    // negative, 0x7ffc and i16::MIN vtable `this` deltas, non-canonical high words on the
    // object and frame pointers (the self transfers forward the whole object lane).

    save_case!(
        light_glow_save_state_boundary,
        new_002bf700,
        0x002b_f700,
        a_light_glow_save_state,
        WpLightGlow
    );
    save_case!(
        screen_tint_save_state_boundary,
        new_002bf8b8,
        0x002b_f8b8,
        a_screen_tint_save_state,
        WpScreenTint
    );
    save_case!(
        twpigd_sun_save_state_boundary,
        new_002bfaa0,
        0x002b_faa0,
        a_twpigd_sun_save_state,
        WpSun
    );
    save_case!(
        lighting_save_state_boundary,
        new_002bfd30,
        0x002b_fd30,
        a_lighting_save_state,
        WpLighting
    );
    save_case!(
        danger_save_state_boundary,
        new_002c0308,
        0x002c_0308,
        a_danger_save_state,
        WpDanger
    );

    // --- Debug printf stub and empty base method. ----------------------------------------------
    // Branches: none; whole 64-bit `a0` (and its high word) is returned; the register-save
    // area below `sp` is inside the skipped stack window.

    leaf_case!(
        world_painter_query_debug_printf_boundary,
        new_002c0b30,
        0x002c_0b30,
        a_world_painter_query_debug_printf,
        stub_args
    );
    leaf_case!(
        t_wpigd_base_v67_boundary,
        new_002c1458,
        0x002c_1458,
        a_t_wpigd_base_v67_002c1458,
        leaf_args
    );

    // --- Field-address getters. ----------------------------------------------------------------
    // Branches: none; the fixtures vary the `a0` low word (zero, wrapping, sign boundary and
    // random) and its high word, and check the sign-extended 32-bit result.

    leaf_case!(
        t_wpigd_music_trigger_get08_002c1490_boundary,
        new_002c1490,
        0x002c_1490,
        a_t_wpigd_music_trigger_get08_002c1490,
        leaf_args
    );
    leaf_case!(
        t_wpigd_music_trigger_get10_002c1498_boundary,
        new_002c1498,
        0x002c_1498,
        a_t_wpigd_music_trigger_get10_002c1498,
        leaf_args
    );
    leaf_case!(
        t_wpigd_mix_get08_002c14a0_boundary,
        new_002c14a0,
        0x002c_14a0,
        a_t_wpigd_mix_get08_002c14a0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_ambience_get08_002c14a8_boundary,
        new_002c14a8,
        0x002c_14a8,
        a_t_wpigd_ambience_get08_002c14a8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_speech_get08_002c14b0_boundary,
        new_002c14b0,
        0x002c_14b0,
        a_t_wpigd_speech_get08_002c14b0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_camera_get08_002c14b8_boundary,
        new_002c14b8,
        0x002c_14b8,
        a_t_wpigd_camera_get08_002c14b8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_fog_get08_002c14c0_boundary,
        new_002c14c0,
        0x002c_14c0,
        a_t_wpigd_fog_get08_002c14c0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_fog_get10_002c14c8_boundary,
        new_002c14c8,
        0x002c_14c8,
        a_t_wpigd_fog_get10_002c14c8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_fog_get18_002c14d0_boundary,
        new_002c14d0,
        0x002c_14d0,
        a_t_wpigd_fog_get18_002c14d0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_fog_get20_002c14d8_boundary,
        new_002c14d8,
        0x002c_14d8,
        a_t_wpigd_fog_get20_002c14d8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_fog_get28_002c14e0_boundary,
        new_002c14e0,
        0x002c_14e0,
        a_t_wpigd_fog_get28_002c14e0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_fog_get30_002c14e8_boundary,
        new_002c14e8,
        0x002c_14e8,
        a_t_wpigd_fog_get30_002c14e8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_light_glow_get08_002c14f0_boundary,
        new_002c14f0,
        0x002c_14f0,
        a_t_wpigd_light_glow_get08_002c14f0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_light_glow_get10_002c14f8_boundary,
        new_002c14f8,
        0x002c_14f8,
        a_t_wpigd_light_glow_get10_002c14f8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_light_glow_get18_002c1500_boundary,
        new_002c1500,
        0x002c_1500,
        a_t_wpigd_light_glow_get18_002c1500,
        leaf_args
    );
    leaf_case!(
        t_wpigd_light_glow_get20_002c1508_boundary,
        new_002c1508,
        0x002c_1508,
        a_t_wpigd_light_glow_get20_002c1508,
        leaf_args
    );
    leaf_case!(
        t_wpigd_light_glow_get28_002c1510_boundary,
        new_002c1510,
        0x002c_1510,
        a_t_wpigd_light_glow_get28_002c1510,
        leaf_args
    );
    leaf_case!(
        t_wpigd_light_glow_get30_002c1518_boundary,
        new_002c1518,
        0x002c_1518,
        a_t_wpigd_light_glow_get30_002c1518,
        leaf_args
    );
    leaf_case!(
        t_wpigd_light_glow_get38_002c1520_boundary,
        new_002c1520,
        0x002c_1520,
        a_t_wpigd_light_glow_get38_002c1520,
        leaf_args
    );
    leaf_case!(
        t_wpigd_screen_tint_get_tint_red_002c1528_boundary,
        new_002c1528,
        0x002c_1528,
        a_t_wpigd_screen_tint_get_tint_red_002c1528,
        leaf_args
    );
    leaf_case!(
        t_wpigd_screen_tint_get_tint_green_002c1530_boundary,
        new_002c1530,
        0x002c_1530,
        a_t_wpigd_screen_tint_get_tint_green_002c1530,
        leaf_args
    );
    leaf_case!(
        t_wpigd_screen_tint_get_tint_blue_002c1538_boundary,
        new_002c1538,
        0x002c_1538,
        a_t_wpigd_screen_tint_get_tint_blue_002c1538,
        leaf_args
    );
    leaf_case!(
        t_wpigd_screen_tint_get_fill_red_002c1540_boundary,
        new_002c1540,
        0x002c_1540,
        a_t_wpigd_screen_tint_get_fill_red_002c1540,
        leaf_args
    );
    leaf_case!(
        t_wpigd_screen_tint_get_fill_green_002c1548_boundary,
        new_002c1548,
        0x002c_1548,
        a_t_wpigd_screen_tint_get_fill_green_002c1548,
        leaf_args
    );
    leaf_case!(
        t_wpigd_screen_tint_get_fill_blue_002c1550_boundary,
        new_002c1550,
        0x002c_1550,
        a_t_wpigd_screen_tint_get_fill_blue_002c1550,
        leaf_args
    );
    leaf_case!(
        t_wpigd_sky_box_get08_002c1558_boundary,
        new_002c1558,
        0x002c_1558,
        a_t_wpigd_sky_box_get08_002c1558,
        leaf_args
    );
    leaf_case!(
        t_wpigd_sun_get_red_002c1570_boundary,
        new_002c1570,
        0x002c_1570,
        a_t_wpigd_sun_get_red_002c1570,
        leaf_args
    );
    leaf_case!(
        t_wpigd_sun_get_green_002c1578_boundary,
        new_002c1578,
        0x002c_1578,
        a_t_wpigd_sun_get_green_002c1578,
        leaf_args
    );
    leaf_case!(
        t_wpigd_sun_get_blue_002c1580_boundary,
        new_002c1580,
        0x002c_1580,
        a_t_wpigd_sun_get_blue_002c1580,
        leaf_args
    );
    leaf_case!(
        t_wpigd_sun_get_intensity_002c1588_boundary,
        new_002c1588,
        0x002c_1588,
        a_t_wpigd_sun_get_intensity_002c1588,
        leaf_args
    );
    leaf_case!(
        t_wpigd_sun_get_texture_002c1590_boundary,
        new_002c1590,
        0x002c_1590,
        a_t_wpigd_sun_get_texture_002c1590,
        leaf_args
    );
    leaf_case!(
        t_wpigd_sun_get_flare_intensity_002c1598_boundary,
        new_002c1598,
        0x002c_1598,
        a_t_wpigd_sun_get_flare_intensity_002c1598,
        leaf_args
    );
    leaf_case!(
        t_wpigd_sun_get_size_002c15a0_boundary,
        new_002c15a0,
        0x002c_15a0,
        a_t_wpigd_sun_get_size_002c15a0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_surface_get08_002c15a8_boundary,
        new_002c15a8,
        0x002c_15a8,
        a_t_wpigd_surface_get08_002c15a8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_lighting_get_irradiance_name0_002c15b0_boundary,
        new_002c15b0,
        0x002c_15b0,
        a_t_wpigd_lighting_get_irradiance_name0_002c15b0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_lighting_get_irradiance_name1_002c15b8_boundary,
        new_002c15b8,
        0x002c_15b8,
        a_t_wpigd_lighting_get_irradiance_name1_002c15b8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_lighting_get28_002c15c0_boundary,
        new_002c15c0,
        0x002c_15c0,
        a_t_wpigd_lighting_get28_002c15c0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_lighting_get38_002c15c8_boundary,
        new_002c15c8,
        0x002c_15c8,
        a_t_wpigd_lighting_get38_002c15c8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_lighting_get48_002c15d0_boundary,
        new_002c15d0,
        0x002c_15d0,
        a_t_wpigd_lighting_get48_002c15d0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_lighting_get50_002c15d8_boundary,
        new_002c15d8,
        0x002c_15d8,
        a_t_wpigd_lighting_get50_002c15d8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get08_002c15e0_boundary,
        new_002c15e0,
        0x002c_15e0,
        a_t_wpigd_weather_get08_002c15e0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get10_002c15e8_boundary,
        new_002c15e8,
        0x002c_15e8,
        a_t_wpigd_weather_get10_002c15e8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get18_002c15f0_boundary,
        new_002c15f0,
        0x002c_15f0,
        a_t_wpigd_weather_get18_002c15f0,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get20_002c15f8_boundary,
        new_002c15f8,
        0x002c_15f8,
        a_t_wpigd_weather_get20_002c15f8,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get28_002c1600_boundary,
        new_002c1600,
        0x002c_1600,
        a_t_wpigd_weather_get28_002c1600,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get30_002c1608_boundary,
        new_002c1608,
        0x002c_1608,
        a_t_wpigd_weather_get30_002c1608,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get38_002c1610_boundary,
        new_002c1610,
        0x002c_1610,
        a_t_wpigd_weather_get38_002c1610,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get40_002c1618_boundary,
        new_002c1618,
        0x002c_1618,
        a_t_wpigd_weather_get40_002c1618,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get48_002c1620_boundary,
        new_002c1620,
        0x002c_1620,
        a_t_wpigd_weather_get48_002c1620,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get50_002c1628_boundary,
        new_002c1628,
        0x002c_1628,
        a_t_wpigd_weather_get50_002c1628,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get58_002c1630_boundary,
        new_002c1630,
        0x002c_1630,
        a_t_wpigd_weather_get58_002c1630,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get60_002c1638_boundary,
        new_002c1638,
        0x002c_1638,
        a_t_wpigd_weather_get60_002c1638,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get68_002c1640_boundary,
        new_002c1640,
        0x002c_1640,
        a_t_wpigd_weather_get68_002c1640,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get70_002c1648_boundary,
        new_002c1648,
        0x002c_1648,
        a_t_wpigd_weather_get70_002c1648,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get78_002c1650_boundary,
        new_002c1650,
        0x002c_1650,
        a_t_wpigd_weather_get78_002c1650,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get80_002c1658_boundary,
        new_002c1658,
        0x002c_1658,
        a_t_wpigd_weather_get80_002c1658,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get88_002c1660_boundary,
        new_002c1660,
        0x002c_1660,
        a_t_wpigd_weather_get88_002c1660,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get90_002c1668_boundary,
        new_002c1668,
        0x002c_1668,
        a_t_wpigd_weather_get90_002c1668,
        leaf_args
    );
    leaf_case!(
        t_wpigd_weather_get98_002c1670_boundary,
        new_002c1670,
        0x002c_1670,
        a_t_wpigd_weather_get98_002c1670,
        leaf_args
    );
    leaf_case!(
        t_wpigd_danger_get08_002c1678_boundary,
        new_002c1678,
        0x002c_1678,
        a_t_wpigd_danger_get08_002c1678,
        leaf_args
    );
    leaf_case!(
        t_wpigd_danger_get10_002c1680_boundary,
        new_002c1680,
        0x002c_1680,
        a_t_wpigd_danger_get10_002c1680,
        leaf_args
    );
}
