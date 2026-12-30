//! `seg_1ba100` (BX library), native: the audio log stub, the two speech-host getters, the
//! world-painter data relocation and section resolve, the in-game data equality compares, and
//! the lighting/weather default initialisers.
//!
//! The world-painter records and `cWorldPainterSection` stay in guest RAM at their real layouts
//! and are reached through the named offsets below (mirroring the C++ field names); the
//! in-game data (`tWPInGameData_<X>`) is typed state, read and written through its kind
//! (`ssx3_game_base::world_painter`), and the compares' other side (`tWPData_<X>`) stays guest. Calls into
//! code that is still register-level (`QuadTree_InitFreeList`, `WPData_Relocate`, `EA_MemFree`)
//! stay `gcall` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies' (same-unit calls included). Floats compare through [`FpuF32::eq_s`] in the
//! PS2 `c.eq.s` total order; the default initialisers store the literal bit patterns into the kind.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (including
//! `Audio_DebugPrintf`'s private 0x80-byte spill frame, whose only writes are to its own dead
//! frame), stale argument registers for callees that ignore them, and stale FPU/FCC leftovers.
//! Kernel services: none.

use crate::abi::ret;
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::world_painter::{
    WpCamera, WpDanger, WpFog, WpKind, WpLightGlow, WpLighting, WpMusicTrigger, WpScreenTint,
    WpSkyBox, WpSun, WpSurface, WpWeather, read_kind, with_kind,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `QuadTree_InitFreeList(tree)` (0x2c17c0).
const QUAD_TREE_INIT_FREE_LIST: u32 = 0x002c_17c0;
/// `EA_MemFree(ptr)` (0x317e98).
const EA_MEM_FREE: u32 = 0x0031_7e98;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cWorldPainterSection` fields: state halfword at +0, streamed/keep halfword at +2, header
/// pointer at +8. The header starts with its magic (0x10), record count and offset array.
const WP_STATE: u32 = 0x00;
const WP_STREAMED: u32 = 0x02;
const WP_HEADER: u32 = 0x08;
const WP_HEADER_MAGIC: u32 = 0x10;
const WP_HEADER_COUNT: u32 = 0x04;
const WP_HEADER_ENTRIES: u32 = 0x08;
const WP_ENTRY_STRIDE: u32 = 4;
const SECTION_RESOLVED: u64 = 3;

/// `WPData_Relocate` record: head offset at +0, record count at +4, record-array offset at +8;
/// the array is a sequence of 8-byte records whose word at +4 is a -1 sentinel or an offset.
const WP_RELOC_HEAD: u32 = 0x00;
const WP_RELOC_COUNT: u32 = 0x04;
const WP_RELOC_ARRAY: u32 = 0x08;
const WP_RELOC_WORD: u32 = 0x04;
const WP_RELOC_STRIDE: u32 = 8;

/// `tWPInGameData_MusicTrigger` and `tWPData_MusicTrigger`.
#[cfg(test)]
const IG_MUSIC_TRIGGER_TYPE: u32 = 0x08;
#[cfg(test)]
const IG_MUSIC_TRIGGER_VALUE: u32 = 0x10;
const DATA_MUSIC_TRIGGER_TYPE: u32 = 0x04;
const DATA_MUSIC_TRIGGER_VALUE: u32 = 0x08;

/// `tWPInGameData_Camera` and `tWPData_Camera`.
#[cfg(test)]
const IG_CAMERA_DRAW_DISTANCE: u32 = 0x08;
const DATA_CAMERA_DRAW_DISTANCE: u32 = 0x04;

/// `tWPInGameData_Fog` and `tWPData_Fog`.
#[cfg(test)]
const IG_FOG_DENSITY: u32 = 0x08;
#[cfg(test)]
const IG_FOG_NEAR: u32 = 0x10;
#[cfg(test)]
const IG_FOG_FAR: u32 = 0x18;
#[cfg(test)]
const IG_FOG_COLOUR_R: u32 = 0x20;
#[cfg(test)]
const IG_FOG_COLOUR_G: u32 = 0x28;
#[cfg(test)]
const IG_FOG_COLOUR_B: u32 = 0x30;
const DATA_FOG_DENSITY: u32 = 0x04;
const DATA_FOG_NEAR: u32 = 0x08;
const DATA_FOG_FAR: u32 = 0x0c;
const DATA_FOG_COLOUR_R: u32 = 0x10;
const DATA_FOG_COLOUR_G: u32 = 0x14;
const DATA_FOG_COLOUR_B: u32 = 0x18;

/// `tWPInGameData_LightGlow` and `tWPData_LightGlow`.
#[cfg(test)]
const IG_LIGHT_GLOW_CUTOFF: u32 = 0x08;
#[cfg(test)]
const IG_LIGHT_GLOW_CUTOFF_SCALE: u32 = 0x10;
#[cfg(test)]
const IG_LIGHT_GLOW_COPY_INTENSITY: u32 = 0x18;
#[cfg(test)]
const IG_LIGHT_GLOW_SOURCE_INTENSITY: u32 = 0x20;
#[cfg(test)]
const IG_LIGHT_GLOW_FRAME_INTENSITY: u32 = 0x28;
#[cfg(test)]
const IG_LIGHT_GLOW_BLEND2: u32 = 0x30;
#[cfg(test)]
const IG_LIGHT_GLOW_BLEND3: u32 = 0x38;
const DATA_LIGHT_GLOW_CUTOFF: u32 = 0x04;
const DATA_LIGHT_GLOW_CUTOFF_SCALE: u32 = 0x08;
const DATA_LIGHT_GLOW_COPY_INTENSITY: u32 = 0x0c;
const DATA_LIGHT_GLOW_SOURCE_INTENSITY: u32 = 0x10;
const DATA_LIGHT_GLOW_FRAME_INTENSITY: u32 = 0x14;
const DATA_LIGHT_GLOW_BLEND2: u32 = 0x18;
const DATA_LIGHT_GLOW_BLEND3: u32 = 0x1c;

/// `tWPInGameData_ScreenTint` and `tWPData_ScreenTint`.
#[cfg(test)]
const IG_SCREEN_TINT_SCALE_R: u32 = 0x08;
#[cfg(test)]
const IG_SCREEN_TINT_SCALE_G: u32 = 0x10;
#[cfg(test)]
const IG_SCREEN_TINT_SCALE_B: u32 = 0x18;
#[cfg(test)]
const IG_SCREEN_TINT_OFFSET_R: u32 = 0x20;
#[cfg(test)]
const IG_SCREEN_TINT_OFFSET_G: u32 = 0x28;
#[cfg(test)]
const IG_SCREEN_TINT_OFFSET_B: u32 = 0x30;
const DATA_SCREEN_TINT_SCALE_R: u32 = 0x04;
const DATA_SCREEN_TINT_SCALE_G: u32 = 0x08;
const DATA_SCREEN_TINT_SCALE_B: u32 = 0x0c;
const DATA_SCREEN_TINT_OFFSET_R: u32 = 0x10;
const DATA_SCREEN_TINT_OFFSET_G: u32 = 0x14;
const DATA_SCREEN_TINT_OFFSET_B: u32 = 0x18;

/// `tWPInGameData_SkyBox` and `tWPData_SkyBox`.
#[cfg(test)]
const IG_SKY_BOX_ROTATION: u32 = 0x08;
const DATA_SKY_BOX_ROTATION: u32 = 0x04;

/// `tWPInGameData_Sun` and `tWPData_Sun`.
#[cfg(test)]
const IG_SUN_PITCH_OFFSET: u32 = 0x08;
#[cfg(test)]
const IG_SUN_YAW_OFFSET: u32 = 0x10;
#[cfg(test)]
const IG_SUN_COLOUR_R: u32 = 0x18;
#[cfg(test)]
const IG_SUN_COLOUR_G: u32 = 0x20;
#[cfg(test)]
const IG_SUN_COLOUR_B: u32 = 0x28;
#[cfg(test)]
const IG_SUN_INTENSITY: u32 = 0x30;
#[cfg(test)]
const IG_SUN_TYPE: u32 = 0x38;
#[cfg(test)]
const IG_SUN_LENS_INTENSITY: u32 = 0x40;
#[cfg(test)]
const IG_SUN_RADIUS: u32 = 0x48;
const DATA_SUN_PITCH_OFFSET: u32 = 0x04;
const DATA_SUN_YAW_OFFSET: u32 = 0x08;
const DATA_SUN_COLOUR_R: u32 = 0x0c;
const DATA_SUN_COLOUR_G: u32 = 0x10;
const DATA_SUN_COLOUR_B: u32 = 0x14;
const DATA_SUN_INTENSITY: u32 = 0x18;
const DATA_SUN_TYPE: u32 = 0x1c;
const DATA_SUN_LENS_INTENSITY: u32 = 0x20;
const DATA_SUN_RADIUS: u32 = 0x24;

/// `tWPInGameData_Surface` and `tWPData_Surface`.
#[cfg(test)]
const IG_SURFACE_DENSITY: u32 = 0x08;
const DATA_SURFACE_DENSITY: u32 = 0x04;

/// `tWPInGameData_Weather` and `tWPData_Weather`.
#[cfg(test)]
const IG_WEATHER_SNOW_INTENSITY: u32 = 0x08;
#[cfg(test)]
const IG_WEATHER_FLAKE_SIZE: u32 = 0x10;
#[cfg(test)]
const IG_WEATHER_WIND_INTENSITY: u32 = 0x18;
#[cfg(test)]
const IG_WEATHER_WIND_ROTATION: u32 = 0x20;
#[cfg(test)]
const IG_WEATHER_PLAYER_WIND_INTENSITY: u32 = 0x28;
#[cfg(test)]
const IG_WEATHER_TEMPERATURE: u32 = 0x30;
#[cfg(test)]
const IG_WEATHER_SNOW_FLURRIES: u32 = 0x38;
#[cfg(test)]
const IG_WEATHER_SNOW_GRAVITY: u32 = 0x40;
#[cfg(test)]
const IG_WEATHER_SNOW_FLUFF_INTENSITY: u32 = 0x48;
#[cfg(test)]
const IG_WEATHER_SNOW_FLUFF_WIND_INTENSITY: u32 = 0x50;
#[cfg(test)]
const IG_WEATHER_LIGHTNING_CHANCE: u32 = 0x58;
#[cfg(test)]
const IG_WEATHER_SNOW_FLAKE_COLOUR_A: u32 = 0x60;
#[cfg(test)]
const IG_WEATHER_SNOW_FLAKE_COLOUR_R: u32 = 0x68;
#[cfg(test)]
const IG_WEATHER_SNOW_FLAKE_COLOUR_G: u32 = 0x70;
#[cfg(test)]
const IG_WEATHER_SNOW_FLAKE_COLOUR_B: u32 = 0x78;
#[cfg(test)]
const IG_WEATHER_SNOW_FLUFF_COLOUR_A: u32 = 0x80;
#[cfg(test)]
const IG_WEATHER_SNOW_FLUFF_COLOUR_R: u32 = 0x88;
#[cfg(test)]
const IG_WEATHER_SNOW_FLUFF_COLOUR_G: u32 = 0x90;
#[cfg(test)]
const IG_WEATHER_SNOW_FLUFF_COLOUR_B: u32 = 0x98;
const DATA_WEATHER_SNOW_INTENSITY: u32 = 0x04;
const DATA_WEATHER_FLAKE_SIZE: u32 = 0x08;
const DATA_WEATHER_WIND_INTENSITY: u32 = 0x0c;
const DATA_WEATHER_WIND_ROTATION: u32 = 0x10;
const DATA_WEATHER_PLAYER_WIND_INTENSITY: u32 = 0x14;
const DATA_WEATHER_TEMPERATURE: u32 = 0x18;
const DATA_WEATHER_SNOW_FLURRIES: u32 = 0x1c;
const DATA_WEATHER_SNOW_GRAVITY: u32 = 0x20;
const DATA_WEATHER_SNOW_FLUFF_INTENSITY: u32 = 0x24;
const DATA_WEATHER_SNOW_FLUFF_WIND_INTENSITY: u32 = 0x28;
const DATA_WEATHER_LIGHTNING_CHANCE: u32 = 0x2c;
const DATA_WEATHER_SNOW_FLAKE_COLOUR_A: u32 = 0x30;
const DATA_WEATHER_SNOW_FLAKE_COLOUR_R: u32 = 0x34;
const DATA_WEATHER_SNOW_FLAKE_COLOUR_G: u32 = 0x38;
const DATA_WEATHER_SNOW_FLAKE_COLOUR_B: u32 = 0x3c;
const DATA_WEATHER_SNOW_FLUFF_COLOUR_A: u32 = 0x40;
const DATA_WEATHER_SNOW_FLUFF_COLOUR_R: u32 = 0x44;
const DATA_WEATHER_SNOW_FLUFF_COLOUR_G: u32 = 0x48;
const DATA_WEATHER_SNOW_FLUFF_COLOUR_B: u32 = 0x4c;

/// `tWPInGameData_Danger` and `tWPData_Danger`.
#[cfg(test)]
const IG_DANGER_LEVEL: u32 = 0x08;
#[cfg(test)]
const IG_DANGER_POINT_RATE: u32 = 0x10;
const DATA_DANGER_LEVEL: u32 = 0x04;
const DATA_DANGER_POINT_RATE: u32 = 0x08;

/// `tWPInGameData_Lighting`: the gp-relative null name at `D_004A53D0` (`gp + 0x22e0`,
/// generated as `ldl/ldr` at +0x22e7/+0x22e0) and the literal constants.
const GP_NULL_NAME: u32 = 0x22e0;
const F32_0_75: u32 = 0x3f40_0000;

/// `tWPInGameData_Weather` gp-relative fog default (`gp - 0x4290`) and literal constants.
const GP_WEATHER_FOG_LITERAL: u32 = 0x4290;
const F32_6: u32 = 0x40c0_0000;
const F32_10: u32 = 0x4120_0000;

/// A compared field: either a PS2 float compare (`c.eq.s`) or a word compare, with the
/// `tWPData_*` offset (the typed `tWPInGameData_*` side is read from the kind).
#[derive(Clone, Copy)]
enum CompareField {
    Float(u32),
    Word(u32),
}

use CompareField::{Float, Word};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

const MUSIC_TRIGGER_FIELDS: [CompareField; 2] = [
    Word(DATA_MUSIC_TRIGGER_TYPE),
    Word(DATA_MUSIC_TRIGGER_VALUE),
];

const CAMERA_FIELDS: [CompareField; 1] = [Float(DATA_CAMERA_DRAW_DISTANCE)];

const FOG_FIELDS: [CompareField; 6] = [
    Float(DATA_FOG_DENSITY),
    Float(DATA_FOG_NEAR),
    Float(DATA_FOG_FAR),
    Float(DATA_FOG_COLOUR_R),
    Float(DATA_FOG_COLOUR_G),
    Float(DATA_FOG_COLOUR_B),
];

const LIGHT_GLOW_FIELDS: [CompareField; 7] = [
    Float(DATA_LIGHT_GLOW_CUTOFF),
    Float(DATA_LIGHT_GLOW_CUTOFF_SCALE),
    Float(DATA_LIGHT_GLOW_COPY_INTENSITY),
    Float(DATA_LIGHT_GLOW_SOURCE_INTENSITY),
    Float(DATA_LIGHT_GLOW_FRAME_INTENSITY),
    Float(DATA_LIGHT_GLOW_BLEND2),
    Float(DATA_LIGHT_GLOW_BLEND3),
];

const SCREEN_TINT_FIELDS: [CompareField; 6] = [
    Float(DATA_SCREEN_TINT_SCALE_R),
    Float(DATA_SCREEN_TINT_SCALE_G),
    Float(DATA_SCREEN_TINT_SCALE_B),
    Float(DATA_SCREEN_TINT_OFFSET_R),
    Float(DATA_SCREEN_TINT_OFFSET_G),
    Float(DATA_SCREEN_TINT_OFFSET_B),
];

const SKY_BOX_FIELDS: [CompareField; 1] = [Float(DATA_SKY_BOX_ROTATION)];

const SUN_FIELDS: [CompareField; 9] = [
    Float(DATA_SUN_PITCH_OFFSET),
    Float(DATA_SUN_YAW_OFFSET),
    Float(DATA_SUN_COLOUR_R),
    Float(DATA_SUN_COLOUR_G),
    Float(DATA_SUN_COLOUR_B),
    Float(DATA_SUN_INTENSITY),
    Word(DATA_SUN_TYPE),
    Float(DATA_SUN_LENS_INTENSITY),
    Float(DATA_SUN_RADIUS),
];

const SURFACE_FIELDS: [CompareField; 1] = [Float(DATA_SURFACE_DENSITY)];

const WEATHER_FIELDS: [CompareField; 19] = [
    Float(DATA_WEATHER_SNOW_INTENSITY),
    Float(DATA_WEATHER_FLAKE_SIZE),
    Float(DATA_WEATHER_WIND_INTENSITY),
    Float(DATA_WEATHER_WIND_ROTATION),
    Float(DATA_WEATHER_PLAYER_WIND_INTENSITY),
    Float(DATA_WEATHER_TEMPERATURE),
    Float(DATA_WEATHER_SNOW_FLURRIES),
    Float(DATA_WEATHER_SNOW_GRAVITY),
    Float(DATA_WEATHER_SNOW_FLUFF_INTENSITY),
    Float(DATA_WEATHER_SNOW_FLUFF_WIND_INTENSITY),
    Float(DATA_WEATHER_LIGHTNING_CHANCE),
    Float(DATA_WEATHER_SNOW_FLAKE_COLOUR_A),
    Float(DATA_WEATHER_SNOW_FLAKE_COLOUR_R),
    Float(DATA_WEATHER_SNOW_FLAKE_COLOUR_G),
    Float(DATA_WEATHER_SNOW_FLAKE_COLOUR_B),
    Float(DATA_WEATHER_SNOW_FLUFF_COLOUR_A),
    Float(DATA_WEATHER_SNOW_FLUFF_COLOUR_R),
    Float(DATA_WEATHER_SNOW_FLUFF_COLOUR_G),
    Float(DATA_WEATHER_SNOW_FLUFF_COLOUR_B),
];

const DANGER_FIELDS: [CompareField; 2] = [Word(DATA_DANGER_LEVEL), Float(DATA_DANGER_POINT_RATE)];

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// Compare the record fields in order, stopping at the first mismatch (the generated unrolled
/// `lwc1`/`c.eq.s` and `lw` compares). The `tWPInGameData_*` words come from the kind `K` (as
/// `this_words` lists them in the table's order), the `tWPData_*` words from guest memory.
fn record_equal<K: WpKind, const N: usize>(
    c: &mut Cpu,
    this: u32,
    data: u32,
    fields: &[CompareField; N],
    this_words: impl FnOnce(&K) -> [u32; N],
) -> u32 {
    let mine = read_kind::<K, _>(c, this, this_words);
    for (&field, x) in fields.iter().zip(mine) {
        match field {
            Float(ob) => {
                let y = rdf(c, data.wrapping_add(ob));
                if !FpuF32(x).eq_s(y) {
                    return 0;
                }
            }
            Word(ob) => {
                let y = rd32(c, data.wrapping_add(ob));
                if x != y {
                    return 0;
                }
            }
        }
    }
    1
}

// --- Audio_DebugPrintf (0x2b9100). -------------------------------------------------------------

/// `void Audio_DebugPrintf(int unused, ...)` (0x2b9100): the old body spills its register and
/// float arguments into a private 0x80-byte stack frame (`sp-0x80..sp`) and returns; nothing
/// reads them, so the native body is empty.
pub fn audio_debug_printf() {}

// --- SpeechHostBase getters (0x2bacf0, 0x2bacf8). -----------------------------------------------

/// `int SpeechHostBase_GetSpeechCategory()` (0x2bacf0): constant -1 (whole 64-bit word).
pub fn speech_host_base_get_speech_category_002bacf0() -> u64 {
    u64::MAX
}

/// `float* SpeechHostBase_GetSpeechCategoryVolume()` (0x2bacf8): constant 0.
pub fn speech_host_base_get_speech_category_volume_002bacf8() -> u64 {
    0
}

// --- WPData_Relocate (0x2baf08). ---------------------------------------------------------------

/// `void WPData_Relocate(WPData* data)` (0x2baf08): rebase the head offset at `+0` and pass it
/// to `QuadTree_InitFreeList`, rebase the record-array offset at `+8`, then walk the signed
/// count at `+4` records of 8 bytes: a -1 word at `+4` becomes 0, any other word becomes
/// `data + word` (sign-extended). Returns the old body's leftover `v0` (the rebased array base
/// when the count is non-positive, 0 after a completed walk). The count and the array pointer
/// are re-read from guest memory at each step, after the call and between records, as the
/// generated body does.
pub fn wp_data_relocate(c: &mut Cpu, this: u32) -> R<u64> {
    let head_off = rd32(c, this.wrapping_add(WP_RELOC_HEAD));
    let head = sx(this.wrapping_add(head_off));
    c.sw(this.wrapping_add(WP_RELOC_HEAD), head);
    gcall(c, QUAD_TREE_INIT_FREE_LIST, [head as u32])?;

    let array_off = rd32(c, this.wrapping_add(WP_RELOC_ARRAY));
    let count = c.lw(this.wrapping_add(WP_RELOC_COUNT));
    let base = sx(this.wrapping_add(array_off));
    c.sw(this.wrapping_add(WP_RELOC_ARRAY), base);
    if (count as i64) <= 0 {
        return Ok(base);
    }
    let mut record = base as u32;
    let mut i: i32 = 0;
    loop {
        let word = c.lw(record.wrapping_add(WP_RELOC_WORD));
        if word == u64::MAX {
            c.sw(record.wrapping_add(WP_RELOC_WORD), 0);
        } else {
            let value = sx(this.wrapping_add(word as u32));
            c.sw(record.wrapping_add(WP_RELOC_WORD), value);
        }
        let count_now = c.lw(this.wrapping_add(WP_RELOC_COUNT));
        i = (i as u32).wrapping_add(1) as i32;
        let more = (i as i64) < (count_now as i64);
        record = record.wrapping_add(WP_RELOC_STRIDE);
        if !more {
            return Ok(0);
        }
    }
}

// --- cWorldPainterSection_resolve (0x2bb5f0). --------------------------------------------------

/// `void cWorldPainterSection::resolve(self)` (0x2bb5f0, the old `wp_file_relocate` name): when
/// the header pointer at `self+8` is non-null and its magic word at `+0` is 0x10, keep it;
/// otherwise free it with `EA_MemFree` when the keep/streamed halfword at `+2` is zero, clear
/// the header pointer, and stop. With a header, walk its signed count at `+4`: each -1 entry
/// at `+8+4i` becomes 0, any other entry becomes `header + entry` and is passed to
/// `WPData_Relocate`. The header pointer and count are re-read from guest memory at their
/// original points (before rebasing, after the call, and for the loop test). Ends by storing
/// 3 as the state halfword at `self+0` and leaves 3 in `v0`.
pub fn wp_file_relocate(c: &mut Cpu, this: u32) -> R<u64> {
    let data = rd32(c, this.wrapping_add(WP_HEADER));
    if data != 0 {
        let magic = rd32(c, data);
        let mut current = data;
        if magic != WP_HEADER_MAGIC {
            if c.lh(this.wrapping_add(WP_STREAMED)) == 0 {
                gcall(c, EA_MEM_FREE, [data])?;
            }
            c.sw(this.wrapping_add(WP_HEADER), 0);
            current = 0;
        }
        if current != 0 {
            let count = c.lw(current.wrapping_add(WP_HEADER_COUNT));
            let mut entry = current.wrapping_add(WP_HEADER_ENTRIES);
            if (count as i64) > 0 {
                let mut i: i32 = 0;
                loop {
                    let word = c.lw(entry);
                    if word != u64::MAX {
                        let data_now = rd32(c, this.wrapping_add(WP_HEADER));
                        let rebased = sx(data_now.wrapping_add(word as u32));
                        c.sw(entry, rebased);
                        call_wp_data_relocate(c, rebased as u32)?;
                    } else {
                        c.sw(entry, 0);
                    }
                    let data_now = rd32(c, this.wrapping_add(WP_HEADER));
                    i = (i as u32).wrapping_add(1) as i32;
                    let count_now = c.lw(data_now.wrapping_add(WP_HEADER_COUNT));
                    let more = (i as i64) < (count_now as i64);
                    entry = entry.wrapping_add(WP_ENTRY_STRIDE);
                    if !more {
                        break;
                    }
                }
            }
        }
    }
    c.sh(this.wrapping_add(WP_STATE), SECTION_RESOLVED);
    Ok(SECTION_RESOLVED)
}

// --- IsEqual compares (0x2bda98 .. 0x2be078). --------------------------------------------------

/// `bool tWPInGameData_MusicTrigger_isEqual(this, data)` (0x2bda98): the type word and the
/// value word match.
pub fn wp_igd_music_trigger_is_equal(c: &mut Cpu, this: u32, data: u32) -> u32 {
    record_equal(
        c,
        this,
        data,
        &MUSIC_TRIGGER_FIELDS,
        |d: &WpMusicTrigger| [d.kind as u32, d.value as u32],
    )
}

/// `bool tWPInGameData_Camera_isEqual(this, data)` (0x2bdb10): the draw-distance float matches.
pub fn camera_is_equal(c: &mut Cpu, this: u32, data: u32) -> u32 {
    record_equal(c, this, data, &CAMERA_FIELDS, |d: &WpCamera| {
        [d.draw_distance.0]
    })
}

/// `bool tWPInGameData_Fog_isEqual(this, data)` (0x2bdb38): the six fog floats match.
pub fn twpin_fog_is_equal(c: &mut Cpu, this: u32, data: u32) -> u32 {
    record_equal(c, this, data, &FOG_FIELDS, |d: &WpFog| {
        [
            d.density.0,
            d.near.0,
            d.far.0,
            d.colour_r.0,
            d.colour_g.0,
            d.colour_b.0,
        ]
    })
}

/// `bool tWPInGameData_LightGlow_isEqual(this, data)` (0x2bdbd0): the seven light-glow floats
/// match.
pub fn light_glow_is_equal(c: &mut Cpu, this: u32, data: u32) -> u32 {
    record_equal(c, this, data, &LIGHT_GLOW_FIELDS, |d: &WpLightGlow| {
        [
            d.cutoff.0,
            d.cutoff_scale.0,
            d.copy_intensity.0,
            d.source_intensity.0,
            d.frame_intensity.0,
            d.blend2.0,
            d.blend3.0,
        ]
    })
}

/// `bool tWPInGameData_ScreenTint_isEqual(this, data)` (0x2bdc78): the six screen-tint floats
/// match.
pub fn twpin_screen_tint_is_equal(c: &mut Cpu, this: u32, data: u32) -> u32 {
    record_equal(c, this, data, &SCREEN_TINT_FIELDS, |d: &WpScreenTint| {
        [
            d.scale_r.0,
            d.scale_g.0,
            d.scale_b.0,
            d.offset_r.0,
            d.offset_g.0,
            d.offset_b.0,
        ]
    })
}

/// `bool tWPInGameData_SkyBox_isEqual(this, data)` (0x2bdd10): the rotation float matches.
pub fn sky_box_is_equal(c: &mut Cpu, this: u32, data: u32) -> u32 {
    record_equal(c, this, data, &SKY_BOX_FIELDS, |d: &WpSkyBox| {
        [d.rotation.0]
    })
}

/// `bool tWPInGameData_Sun_isEqual(this, data)` (0x2bdd38): the six colour/intensity floats,
/// the integer sun type, and the lens intensity and radius floats match.
pub fn twpin_sun_is_equal(c: &mut Cpu, this: u32, data: u32) -> u32 {
    record_equal(c, this, data, &SUN_FIELDS, |d: &WpSun| {
        [
            d.pitch_offset.0,
            d.yaw_offset.0,
            d.colour_r.0,
            d.colour_g.0,
            d.colour_b.0,
            d.intensity.0,
            d.sun_type as u32,
            d.lens_intensity.0,
            d.radius.0,
        ]
    })
}

/// `bool tWPInGameData_Surface_isEqual(this, data)` (0x2bde08): the snow-sparkle density float
/// matches.
pub fn surface_is_equal(c: &mut Cpu, this: u32, data: u32) -> u32 {
    record_equal(c, this, data, &SURFACE_FIELDS, |d: &WpSurface| {
        [d.snow_sparkle_density.0]
    })
}

/// `bool tWPInGameData_Weather_isEqual(this, data)` (0x2bdee0): the nineteen weather floats
/// match.
pub fn twpin_weather_is_equal(c: &mut Cpu, this: u32, data: u32) -> u32 {
    record_equal(c, this, data, &WEATHER_FIELDS, |d: &WpWeather| {
        [
            d.snow_intensity.0,
            d.flake_size.0,
            d.wind_intensity.0,
            d.wind_rotation.0,
            d.player_wind_intensity.0,
            d.temperature.0,
            d.snow_flurries.0,
            d.snow_gravity.0,
            d.fluff_intensity.0,
            d.fluff_wind_intensity.0,
            d.lightning_chance.0,
            d.flake_colour_a.0,
            d.flake_colour_r.0,
            d.flake_colour_g.0,
            d.flake_colour_b.0,
            d.fluff_colour_a.0,
            d.fluff_colour_r.0,
            d.fluff_colour_g.0,
            d.fluff_colour_b.0,
        ]
    })
}

/// `bool tWPInGameData_Danger_isEqual(this, data)` (0x2be078): the level word and the point-rate
/// float match.
pub fn wp_igd_danger_is_equal(c: &mut Cpu, this: u32, data: u32) -> u32 {
    record_equal(c, this, data, &DANGER_FIELDS, |d: &WpDanger| {
        [d.level as u32, d.point_rate.0]
    })
}

// --- setDefaults (0x2be1f8, 0x2be258). ---------------------------------------------------------

/// Load the unaligned 8-byte null name at `gp + 0x22e0` (`ldl gp+0x22e7; ldr gp+0x22e0`), as the
/// old body re-reads it for every copy.
fn lighting_null_name(c: &mut Cpu) -> u64 {
    let gp = c.g[GP][0] as u32;
    Addr(gp.wrapping_add(GP_NULL_NAME)).read_u64_unaligned(c)
}

/// `void tWPInGameData_Lighting::setDefaults(this)` (0x2be1f8): the four irradiance names
/// (light, shadow, tunnel, object) set to the gp null name (loaded again for each); the ambient
/// offset set to 1.0 and the rim offset to 0.75; and the travel word cleared. Returns the old
/// body's leftover `v0`: the null name loaded by the fourth `ldl`/`ldr` pair.
pub fn tw_ingame_lighting_set_defaults(c: &mut Cpu, this: u32) -> u64 {
    let slots: [fn(&mut WpLighting, [u32; 2]); 4] = [
        |d, n| d.light_name = n,
        |d, n| d.shadow_name = n,
        |d, n| d.tunnel_name = n,
        |d, n| d.object_name = n,
    ];
    let mut v0 = 0;
    for set in slots {
        v0 = lighting_null_name(c);
        let name = [v0 as u32, (v0 >> 32) as u32];
        with_kind::<WpLighting, _>(c, this, |d| set(d, name));
    }
    with_kind::<WpLighting, _>(c, this, |d| {
        d.ambient_offset = FpuF32::ONE;
        d.rim_offset = FpuF32(F32_0_75);
        d.travel = FpuF32(0);
    });
    v0
}

/// `void tWPInGameData_Weather_setDefaults(this)` (0x2be258): store the weather defaults in the
/// record at `this`: 6.0 for the flake size, 10.0 for the temperature, the gp literal at
/// `gp - 0x4290` for the fluff alpha, 1.0 for the twelve scalar/colour fields, and zero for the
/// travel word and the five integer fields.
pub fn wp_in_game_weather_set_defaults(c: &mut Cpu, this: u32) {
    let gp = c.g[GP][0] as u32;
    let fog = rdf(c, gp.wrapping_sub(GP_WEATHER_FOG_LITERAL));
    let one = FpuF32::ONE;
    let zero = FpuF32(0);
    with_kind::<WpWeather, _>(c, this, |d| {
        d.flake_size = FpuF32(F32_6);
        d.temperature = FpuF32(F32_10);
        d.fluff_colour_a = fog;
        d.fluff_colour_b = one;
        d.travel = zero;
        d.snow_intensity = zero;
        d.wind_intensity = zero;
        d.wind_rotation = zero;
        d.player_wind_intensity = zero;
        d.snow_flurries = one;
        d.snow_gravity = one;
        d.fluff_intensity = zero;
        d.fluff_wind_intensity = zero;
        d.lightning_chance = zero;
        d.flake_colour_a = one;
        d.flake_colour_r = one;
        d.flake_colour_g = one;
        d.flake_colour_b = one;
        d.fluff_colour_r = one;
        d.fluff_colour_g = one;
    });
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_audio_debug_printf(c: &mut Cpu) {
    audio_debug_printf();
    ret(c);
}

fn a_speech_host_base_get_speech_category_002bacf0(c: &mut Cpu) {
    c.g[V0][0] = speech_host_base_get_speech_category_002bacf0();
    ret(c);
}

fn a_speech_host_base_get_speech_category_volume_002bacf8(c: &mut Cpu) {
    c.g[V0][0] = speech_host_base_get_speech_category_volume_002bacf8();
    ret(c);
}

fn a_wp_data_relocate(c: &mut Cpu) {
    adapt(c, e_wp_data_relocate)
}

fn e_wp_data_relocate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(wp_data_relocate(c, a.w(0))?))
}

fn a_wp_file_relocate(c: &mut Cpu) {
    adapt(c, e_wp_file_relocate)
}

fn e_wp_file_relocate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(wp_file_relocate(c, a.w(0))?))
}

fn a_wp_igd_music_trigger_is_equal(c: &mut Cpu) {
    adapt(c, e_wp_igd_music_trigger_is_equal)
}

fn e_wp_igd_music_trigger_is_equal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wp_igd_music_trigger_is_equal(c, a.w(0), a.w(1))))
}

fn a_camera_is_equal(c: &mut Cpu) {
    adapt(c, e_camera_is_equal)
}

fn e_camera_is_equal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_is_equal(c, a.w(0), a.w(1))))
}

fn a_twpin_fog_is_equal(c: &mut Cpu) {
    adapt(c, e_twpin_fog_is_equal)
}

fn e_twpin_fog_is_equal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(twpin_fog_is_equal(c, a.w(0), a.w(1))))
}

fn a_light_glow_is_equal(c: &mut Cpu) {
    adapt(c, e_light_glow_is_equal)
}

fn e_light_glow_is_equal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(light_glow_is_equal(c, a.w(0), a.w(1))))
}

fn a_twpin_screen_tint_is_equal(c: &mut Cpu) {
    adapt(c, e_twpin_screen_tint_is_equal)
}

fn e_twpin_screen_tint_is_equal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(twpin_screen_tint_is_equal(c, a.w(0), a.w(1))))
}

fn a_sky_box_is_equal(c: &mut Cpu) {
    adapt(c, e_sky_box_is_equal)
}

fn e_sky_box_is_equal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sky_box_is_equal(c, a.w(0), a.w(1))))
}

fn a_twpin_sun_is_equal(c: &mut Cpu) {
    adapt(c, e_twpin_sun_is_equal)
}

fn e_twpin_sun_is_equal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(twpin_sun_is_equal(c, a.w(0), a.w(1))))
}

fn a_surface_is_equal(c: &mut Cpu) {
    adapt(c, e_surface_is_equal)
}

fn e_surface_is_equal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(surface_is_equal(c, a.w(0), a.w(1))))
}

fn a_twpin_weather_is_equal(c: &mut Cpu) {
    adapt(c, e_twpin_weather_is_equal)
}

fn e_twpin_weather_is_equal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(twpin_weather_is_equal(c, a.w(0), a.w(1))))
}

fn a_wp_igd_danger_is_equal(c: &mut Cpu) {
    adapt(c, e_wp_igd_danger_is_equal)
}

fn e_wp_igd_danger_is_equal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wp_igd_danger_is_equal(c, a.w(0), a.w(1))))
}

fn a_tw_ingame_lighting_set_defaults(c: &mut Cpu) {
    adapt(c, e_tw_ingame_lighting_set_defaults)
}

fn e_tw_ingame_lighting_set_defaults(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tw_ingame_lighting_set_defaults(c, a.w(0))))
}

fn a_wp_in_game_weather_set_defaults(c: &mut Cpu) {
    adapt(c, e_wp_in_game_weather_set_defaults)
}

fn e_wp_in_game_weather_set_defaults(c: &mut Cpu, a: &Args) -> Done {
    wp_in_game_weather_set_defaults(c, a.w(0));
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// WPData_Relocate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wp_data_relocate(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002baf08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wp_data_relocate)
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
        let ra = c.g[RA][0];
        let r = wp_data_relocate(c, x0);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Audio_DebugPrintf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_debug_printf(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b9100;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_debug_printf)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        audio_debug_printf();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002b_9100, a_audio_debug_printf, "Audio_DebugPrintf"),
    (
        0x002b_acf0,
        a_speech_host_base_get_speech_category_002bacf0,
        "SpeechHostBase_GetSpeechCategory",
    ),
    (
        0x002b_acf8,
        a_speech_host_base_get_speech_category_volume_002bacf8,
        "SpeechHostBase_GetSpeechCategoryVolume",
    ),
    (0x002b_af08, a_wp_data_relocate, "WPData_Relocate"),
    (
        0x002b_b5f0,
        a_wp_file_relocate,
        "cWorldPainterSection_resolve",
    ),
    (
        0x002b_da98,
        a_wp_igd_music_trigger_is_equal,
        "tWPInGameData_MusicTrigger_isEqual",
    ),
    (
        0x002b_db10,
        a_camera_is_equal,
        "tWPInGameData_Camera_isEqual",
    ),
    (
        0x002b_db38,
        a_twpin_fog_is_equal,
        "tWPInGameData_Fog_isEqual",
    ),
    (
        0x002b_dbd0,
        a_light_glow_is_equal,
        "tWPInGameData_LightGlow_isEqual",
    ),
    (
        0x002b_dc78,
        a_twpin_screen_tint_is_equal,
        "tWPInGameData_ScreenTint_isEqual",
    ),
    (
        0x002b_dd10,
        a_sky_box_is_equal,
        "tWPInGameData_SkyBox_isEqual",
    ),
    (
        0x002b_dd38,
        a_twpin_sun_is_equal,
        "tWPInGameData_Sun_isEqual",
    ),
    (
        0x002b_de08,
        a_surface_is_equal,
        "tWPInGameData_Surface_isEqual",
    ),
    (
        0x002b_dee0,
        a_twpin_weather_is_equal,
        "tWPInGameData_Weather_isEqual",
    ),
    (
        0x002b_e078,
        a_wp_igd_danger_is_equal,
        "tWPInGameData_Danger_isEqual",
    ),
    (
        0x002b_e1f8,
        a_tw_ingame_lighting_set_defaults,
        "tWPInGameData_Lighting_setDefaults",
    ),
    (
        0x002b_e258,
        a_wp_in_game_weather_set_defaults,
        "tWPInGameData_Weather_setDefaults",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ps2f::FpuF32;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    const MUSIC_TRIGGER_IG: [u32; 2] = [IG_MUSIC_TRIGGER_TYPE, IG_MUSIC_TRIGGER_VALUE];
    const CAMERA_IG: [u32; 1] = [IG_CAMERA_DRAW_DISTANCE];
    const FOG_IG: [u32; 6] = [
        IG_FOG_DENSITY,
        IG_FOG_NEAR,
        IG_FOG_FAR,
        IG_FOG_COLOUR_R,
        IG_FOG_COLOUR_G,
        IG_FOG_COLOUR_B,
    ];
    const LIGHT_GLOW_IG: [u32; 7] = [
        IG_LIGHT_GLOW_CUTOFF,
        IG_LIGHT_GLOW_CUTOFF_SCALE,
        IG_LIGHT_GLOW_COPY_INTENSITY,
        IG_LIGHT_GLOW_SOURCE_INTENSITY,
        IG_LIGHT_GLOW_FRAME_INTENSITY,
        IG_LIGHT_GLOW_BLEND2,
        IG_LIGHT_GLOW_BLEND3,
    ];
    const SCREEN_TINT_IG: [u32; 6] = [
        IG_SCREEN_TINT_SCALE_R,
        IG_SCREEN_TINT_SCALE_G,
        IG_SCREEN_TINT_SCALE_B,
        IG_SCREEN_TINT_OFFSET_R,
        IG_SCREEN_TINT_OFFSET_G,
        IG_SCREEN_TINT_OFFSET_B,
    ];
    const SKY_BOX_IG: [u32; 1] = [IG_SKY_BOX_ROTATION];
    const SUN_IG: [u32; 9] = [
        IG_SUN_PITCH_OFFSET,
        IG_SUN_YAW_OFFSET,
        IG_SUN_COLOUR_R,
        IG_SUN_COLOUR_G,
        IG_SUN_COLOUR_B,
        IG_SUN_INTENSITY,
        IG_SUN_TYPE,
        IG_SUN_LENS_INTENSITY,
        IG_SUN_RADIUS,
    ];
    const SURFACE_IG: [u32; 1] = [IG_SURFACE_DENSITY];
    const WEATHER_IG: [u32; 19] = [
        IG_WEATHER_SNOW_INTENSITY,
        IG_WEATHER_FLAKE_SIZE,
        IG_WEATHER_WIND_INTENSITY,
        IG_WEATHER_WIND_ROTATION,
        IG_WEATHER_PLAYER_WIND_INTENSITY,
        IG_WEATHER_TEMPERATURE,
        IG_WEATHER_SNOW_FLURRIES,
        IG_WEATHER_SNOW_GRAVITY,
        IG_WEATHER_SNOW_FLUFF_INTENSITY,
        IG_WEATHER_SNOW_FLUFF_WIND_INTENSITY,
        IG_WEATHER_LIGHTNING_CHANCE,
        IG_WEATHER_SNOW_FLAKE_COLOUR_A,
        IG_WEATHER_SNOW_FLAKE_COLOUR_R,
        IG_WEATHER_SNOW_FLAKE_COLOUR_G,
        IG_WEATHER_SNOW_FLAKE_COLOUR_B,
        IG_WEATHER_SNOW_FLUFF_COLOUR_A,
        IG_WEATHER_SNOW_FLUFF_COLOUR_R,
        IG_WEATHER_SNOW_FLUFF_COLOUR_G,
        IG_WEATHER_SNOW_FLUFF_COLOUR_B,
    ];
    const DANGER_IG: [u32; 2] = [IG_DANGER_LEVEL, IG_DANGER_POINT_RATE];

    /// Make the kind `K` live at the record `A` (its block then holds other words).
    fn adopt<K: WpKind>(c: &mut Cpu) {
        c.object::<K>(A);
    }

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `seg_1ba100`).
    const GATE: u32 = DATA + 0x42b0;
    const MAGIC: u32 = 0x5e29_0017;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CTRL: u32 = FIX + 0x100;
    const CTRL_COUNT: u32 = CTRL;
    const CTRL_UNWIND: u32 = CTRL + 4;
    const CTRL_MUT_AT: u32 = CTRL + 8;
    const CTRL_MUT_ADDR: u32 = CTRL + 12;
    const CTRL_MUT_VAL: u32 = CTRL + 16;
    const A: u32 = FIX + 0x1000;
    const B: u32 = FIX + 0x2000;
    const UNWIND_PC: u32 = 0xdead_ff00;

    fn fake_quad_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(CTRL_COUNT);
        c.bus.write32(CTRL_COUNT, n.wrapping_add(1));
        if c.bus.read32(CTRL_MUT_AT) == n {
            let addr = c.bus.read32(CTRL_MUT_ADDR);
            let val = c.bus.read32(CTRL_MUT_VAL);
            if addr != 0 {
                c.bus.write32(addr, val);
            }
        }
        if c.bus.read32(CTRL_UNWIND) == n {
            c.g[V0][0] = 0x00de_ad00_0000_0000 ^ (c.g[A0][0] & 0xffff_ffff);
            c.pc = UNWIND_PC;
            return;
        }
        // The callee's port (the slot the fake was hooked over), so that a replay runs it too.
        fall_back(c);
    }

    fn fake_wp_data_relocate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(CTRL_COUNT);
        c.bus.write32(CTRL_COUNT, n.wrapping_add(1));
        if c.bus.read32(CTRL_MUT_AT) == n {
            let addr = c.bus.read32(CTRL_MUT_ADDR);
            let val = c.bus.read32(CTRL_MUT_VAL);
            if addr != 0 {
                c.bus.write32(addr, val);
            }
        }
        if c.bus.read32(CTRL_UNWIND) == n {
            c.g[V0][0] = 0x00fe_ed00_0000_0000 ^ (c.g[A0][0] & 0xffff_ffff);
            c.pc = UNWIND_PC;
            return;
        }
        c.g[V0][0] = c.g[A0][0] ^ 0x5a5a_5a5a;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ea_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(CTRL_COUNT);
        c.bus.write32(CTRL_COUNT, n.wrapping_add(1));
        if c.bus.read32(CTRL_MUT_AT) == n {
            let addr = c.bus.read32(CTRL_MUT_ADDR);
            let val = c.bus.read32(CTRL_MUT_VAL);
            if addr != 0 {
                c.bus.write32(addr, val);
            }
        }
        if c.bus.read32(CTRL_UNWIND) == n {
            c.g[V0][0] = 0x00ba_d000_0000_0000 ^ (c.g[A0][0] & 0xffff_ffff);
            c.pc = UNWIND_PC;
            return;
        }
        c.g[V0][0] = c.g[A0][0] ^ 0x1111_1111;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        hook(0x002c_17c0, fake_quad_init);
        hook(0x002b_af08, fake_wp_data_relocate);
        hook(0x0031_7e98, fake_ea_mem_free);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = 0x0040_0000u64.wrapping_add(8 * seed as u64);
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write32(CTRL_COUNT, 0);
        c.bus.write32(CTRL_UNWIND, u32::MAX);
        c.bus.write32(CTRL_MUT_AT, u32::MAX);
        c.bus.write32(CTRL_MUT_ADDR, 0);
        c.bus.write32(CTRL_MUT_VAL, 0);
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
            _ => (r.next_u32() as u64) << 32,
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

    macro_rules! pair_record {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn edge_float(r: &mut Rng) -> u32 {
        match r.next_u32() % 15 {
            0 => 0x0000_0000,
            1 => 0x8000_0000,
            2 => 0x0000_0001,
            3 => 0x8000_0001,
            4 => 0x3f80_0000,
            5 => 0xbf80_0000,
            6 => 0x7fc0_0000,
            7 => 0x7f80_0000,
            8 => 0xff80_0000,
            9 => 0x7f7f_ffff,
            _ => r.edge_f32(),
        }
    }

    fn differing_float(x: u32) -> u32 {
        let alt = x ^ 0x8000_0000;
        if FpuF32(x).eq_s(FpuF32(alt)) {
            0x3f80_0000
        } else {
            alt
        }
    }

    /// Two records (`A`, `B`) with matching fields (`ig` lists the offsets of the typed side's
    /// words in `A`); for `seed % (len + 1) == k < len`, field `k` of `B` differs, and `k == len`
    /// is the full match, so every early exit and the success return are reached. Half of the
    /// time `A` is a live kind object (`adopt`) whose block then holds other words.
    fn record_setup(
        c: &mut Cpu,
        seed: u32,
        fields: &[CompareField],
        ig: &[u32],
        entry: u32,
        adopt: fn(&mut Cpu),
    ) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, A, 0x100 / 4);
        fill(c, &mut r, B, 0x100 / 4);
        let n = fields.len() as u32;
        let fail = seed % (n + 1);
        for (i, (field, &oa)) in fields.iter().zip(ig).enumerate() {
            let (is_float, ob) = match *field {
                CompareField::Float(ob) => (true, ob),
                CompareField::Word(ob) => (false, ob),
            };
            let x = if is_float {
                edge_float(&mut r)
            } else {
                r.next_u32()
            };
            let y = if i as u32 == fail {
                if is_float { differing_float(x) } else { x ^ 1 }
            } else {
                x
            };
            c.bus.write32(A + oa, x);
            c.bus.write32(B + ob, y);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | A as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | B as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        if r.next_u32() % 2 == 0 {
            adopt(c);
            fill(c, &mut r, A, 0x100 / 4);
        }
    }

    // --- Audio_DebugPrintf. -------------------------------------------------------------------
    // Straight line; the old body writes only its own 0x80-byte frame below `sp` (excluded from
    // the RAM comparison) and leaves `v0` untouched.

    pair_u64!(new_audio_debug_printf, a_audio_debug_printf);

    #[test]
    fn audio_debug_printf_boundary() {
        fakes::boundary_mapped(
            new_audio_debug_printf,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_9100);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[14] = r.edge_f32();
                c.f[16] = r.edge_f32();
                c.f[18] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SpeechHostBase getters. --------------------------------------------------------------
    // Straight-line leaves returning the full 64-bit constant; no branches, random arguments
    // ignored, high halves of the incoming registers irrelevant.

    pair_u64!(
        new_speech_category,
        a_speech_host_base_get_speech_category_002bacf0
    );

    #[test]
    fn speech_host_base_get_speech_category_002bacf0_boundary() {
        fakes::boundary_mapped(
            new_speech_category,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_acf0);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        new_speech_volume,
        a_speech_host_base_get_speech_category_volume_002bacf8
    );

    #[test]
    fn speech_host_base_get_speech_category_volume_002bacf8_boundary() {
        fakes::boundary_mapped(
            new_speech_volume,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_acf8);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WPData_Relocate. ---------------------------------------------------------------------
    // Branches reached: head offset zero/positive/wrapping-negative; count negative, zero, and
    // 1..5; each record word -1 (cleared) or an offset (rebased); count mutated to zero by the
    // callee so the post-call re-read is exercised; callee unwind (seed % 7 == 1) returning
    // early with the head already stored and the array not yet stored. Not reached: the old
    // loop's cycle-driven event back edge (60 Hz fixtures never make an event due).

    pair_u64!(new_wp_data_relocate, a_wp_data_relocate);

    #[test]
    fn wp_data_relocate_boundary() {
        arm();
        fakes::boundary_mapped(
            new_wp_data_relocate,
            140,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_af08);
                let this = FIX + 0x1000;
                fill(c, &mut r, this, 0x100 / 4);
                let head_off = match seed % 5 {
                    0 => 0,
                    1 => 0x40,
                    2 => 0xffff_fff0,
                    3 => 0xffff_ffc0,
                    _ => 0x80,
                };
                c.bus.write32(this, head_off);
                let count: i32 = match seed % 8 {
                    0 => -1,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    _ => 5,
                };
                c.bus.write32(this + 4, count as u32);
                c.bus.write32(this + 8, 0x400);
                let base = this + 0x400;
                for i in 0..6u32 {
                    let rec = base + 8 * i;
                    c.bus.write32(rec, r.next_u32());
                    let word = match (seed + i) % 4 {
                        0 => 0xffff_ffff,
                        1 => 0,
                        2 => 0x10 * (i + 1),
                        _ => r.next_u32() % 0x100,
                    };
                    c.bus.write32(rec + 4, word);
                }
                if seed % 7 == 0 {
                    c.bus.write32(CTRL_MUT_AT, 0);
                    c.bus.write32(CTRL_MUT_ADDR, this + 4);
                    c.bus.write32(CTRL_MUT_VAL, 0);
                } else if seed % 7 == 1 {
                    c.bus.write32(CTRL_UNWIND, 0);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cWorldPainterSection_resolve. --------------------------------------------------------
    // Branches reached: null header; header magic 0x10; mismatch with keep/streamed halfword
    // zero (calls EA_MemFree) or nonzero (no call); count negative/zero/positive; -1 and offset
    // entries mixed; the header pointer mutated to a one-record object by the first relocation
    // call so the post-call re-read ends the loop; unwind from EA_MemFree and from
    // WPData_Relocate (both return before the state-3 store). Not reached: the old loop's
    // cycle-driven event back edge (60 Hz fixtures never make an event due).

    pair_u64!(new_wp_file_relocate, a_wp_file_relocate);

    #[test]
    fn wp_file_relocate_boundary() {
        arm();
        fakes::boundary_mapped(
            new_wp_file_relocate,
            280,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_b5f0);
                let section = FIX + 0x1000;
                let obj = FIX + 0x2000;
                let alt = FIX + 0x3000;
                fill(c, &mut r, section, 0x10 / 4);
                let keep: u16 = match (seed / 3) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff,
                    _ => 0x0080,
                };
                c.bus.write16(section + 2, keep);
                let data_null = seed % 8 == 0;
                let magic: u32 = match seed % 3 {
                    0 => 0x10,
                    1 => 0x11,
                    _ => 0,
                };
                let count: i32 = match seed % 6 {
                    0 => -1,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => 4,
                };
                for i in 0..8u32 {
                    c.bus.write32(obj + 4 * i, r.next_u32());
                    c.bus.write32(alt + 4 * i, r.next_u32());
                }
                c.bus.write32(obj, magic);
                c.bus.write32(obj + 4, count as u32);
                c.bus.write32(alt, 0x10);
                c.bus.write32(alt + 4, 1);
                c.bus.write32(section + 8, if data_null { 0 } else { obj });
                for i in 0..4u32 {
                    let e = if (seed / 5 + i) % 2 == 0 {
                        0xffff_ffff
                    } else {
                        0x20 * (i + 1)
                    };
                    c.bus.write32(obj + 8 + 4 * i, e);
                    c.bus.write32(alt + 8 + 4 * i, 0xffff_ffff);
                }
                if magic == 0x10 && !data_null && count > 1 && seed % 11 == 3 {
                    c.bus.write32(CTRL_MUT_AT, 0);
                    c.bus.write32(CTRL_MUT_ADDR, section + 8);
                    c.bus.write32(CTRL_MUT_VAL, alt);
                }
                if magic != 0x10 && !data_null && keep == 0 && seed % 7 == 2 {
                    c.bus.write32(CTRL_UNWIND, 0);
                } else if magic == 0x10 && !data_null && count > 0 && seed % 13 == 5 {
                    c.bus.write32(CTRL_UNWIND, 0);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | section as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IsEqual compares. --------------------------------------------------------------------
    // Each fixture reaches every early-exit pair (a mismatch at field k) and the full match
    // (seed % (fields + 1) == fields), with edge floats (zeros, denormals, exponent 255, NaN,
    // max), word edge values, and noncanonical pointer high halves ignored.

    pair_record!(new_music_trigger_is_equal, a_wp_igd_music_trigger_is_equal);

    #[test]
    fn wp_igd_music_trigger_is_equal_boundary() {
        fakes::boundary_mapped(
            new_music_trigger_is_equal,
            96,
            &|c, seed| {
                record_setup(
                    c,
                    seed,
                    &MUSIC_TRIGGER_FIELDS,
                    &MUSIC_TRIGGER_IG,
                    0x002b_da98,
                    adopt::<WpMusicTrigger>,
                )
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_record!(new_camera_is_equal, a_camera_is_equal);

    #[test]
    fn camera_is_equal_boundary() {
        fakes::boundary_mapped(
            new_camera_is_equal,
            96,
            &|c, seed| {
                record_setup(
                    c,
                    seed,
                    &CAMERA_FIELDS,
                    &CAMERA_IG,
                    0x002b_db10,
                    adopt::<WpCamera>,
                )
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_record!(new_fog_is_equal, a_twpin_fog_is_equal);

    #[test]
    fn twpin_fog_is_equal_boundary() {
        fakes::boundary_mapped(
            new_fog_is_equal,
            168,
            &|c, seed| record_setup(c, seed, &FOG_FIELDS, &FOG_IG, 0x002b_db38, adopt::<WpFog>),
            fakes::kernel_map,
            &[],
        );
    }

    pair_record!(new_light_glow_is_equal, a_light_glow_is_equal);

    #[test]
    fn light_glow_is_equal_boundary() {
        fakes::boundary_mapped(
            new_light_glow_is_equal,
            160,
            &|c, seed| {
                record_setup(
                    c,
                    seed,
                    &LIGHT_GLOW_FIELDS,
                    &LIGHT_GLOW_IG,
                    0x002b_dbd0,
                    adopt::<WpLightGlow>,
                )
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_record!(new_screen_tint_is_equal, a_twpin_screen_tint_is_equal);

    #[test]
    fn twpin_screen_tint_is_equal_boundary() {
        fakes::boundary_mapped(
            new_screen_tint_is_equal,
            168,
            &|c, seed| {
                record_setup(
                    c,
                    seed,
                    &SCREEN_TINT_FIELDS,
                    &SCREEN_TINT_IG,
                    0x002b_dc78,
                    adopt::<WpScreenTint>,
                )
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_record!(new_sky_box_is_equal, a_sky_box_is_equal);

    #[test]
    fn sky_box_is_equal_boundary() {
        fakes::boundary_mapped(
            new_sky_box_is_equal,
            96,
            &|c, seed| {
                record_setup(
                    c,
                    seed,
                    &SKY_BOX_FIELDS,
                    &SKY_BOX_IG,
                    0x002b_dd10,
                    adopt::<WpSkyBox>,
                )
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_record!(new_sun_is_equal, a_twpin_sun_is_equal);

    #[test]
    fn twpin_sun_is_equal_boundary() {
        fakes::boundary_mapped(
            new_sun_is_equal,
            220,
            &|c, seed| record_setup(c, seed, &SUN_FIELDS, &SUN_IG, 0x002b_dd38, adopt::<WpSun>),
            fakes::kernel_map,
            &[],
        );
    }

    pair_record!(new_surface_is_equal, a_surface_is_equal);

    #[test]
    fn surface_is_equal_boundary() {
        fakes::boundary_mapped(
            new_surface_is_equal,
            96,
            &|c, seed| {
                record_setup(
                    c,
                    seed,
                    &SURFACE_FIELDS,
                    &SURFACE_IG,
                    0x002b_de08,
                    adopt::<WpSurface>,
                )
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_record!(new_weather_is_equal, a_twpin_weather_is_equal);

    #[test]
    fn twpin_weather_is_equal_boundary() {
        fakes::boundary_mapped(
            new_weather_is_equal,
            400,
            &|c, seed| {
                record_setup(
                    c,
                    seed,
                    &WEATHER_FIELDS,
                    &WEATHER_IG,
                    0x002b_dee0,
                    adopt::<WpWeather>,
                )
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_record!(new_danger_is_equal, a_wp_igd_danger_is_equal);

    #[test]
    fn wp_igd_danger_is_equal_boundary() {
        fakes::boundary_mapped(
            new_danger_is_equal,
            96,
            &|c, seed| {
                record_setup(
                    c,
                    seed,
                    &DANGER_FIELDS,
                    &DANGER_IG,
                    0x002b_e078,
                    adopt::<WpDanger>,
                )
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPInGameData_Lighting_setDefaults. --------------------------------------------------
    // Straight line; the four unaligned 8-byte name copies re-read `gp + 0x22e0`, the record
    // base is 4-byte aligned in both modulo-8 alignments (exercising the sdl/sdr path and the
    // aligned plain swc1/sw stores), and high pointer halves are ignored.

    macro_rules! pair_defaults {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    pair_defaults!(new_lighting_set_defaults, a_tw_ingame_lighting_set_defaults);

    #[test]
    fn tw_ingame_lighting_set_defaults_boundary() {
        fakes::boundary_mapped(
            new_lighting_set_defaults,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_e1f8);
                c.bus.write32(GAME_GP + 0x22e0, r.next_u32());
                c.bus.write32(GAME_GP + 0x22e4, r.next_u32());
                let this = FIX + 0x1000 + 4 * (seed % 8);
                for i in 0..0x100 / 4 {
                    c.bus.write32(this + 4 * i, r.next_u32());
                }
                if r.next_u32() % 2 == 0 {
                    c.object::<WpLighting>(this);
                    fill(c, &mut r, this, 0x100 / 4);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPInGameData_Weather_setDefaults. ---------------------------------------------------
    // Straight line; the gp literal at `gp - 0x4290` is read before the stores, every field
    // target is seeded with random words, the base is 4-byte aligned in both modulo-8
    // alignments, and high pointer halves are ignored.

    pair_defaults!(new_weather_set_defaults, a_wp_in_game_weather_set_defaults);

    #[test]
    fn wp_in_game_weather_set_defaults_boundary() {
        fakes::boundary_mapped(
            new_weather_set_defaults,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_e258);
                let lit = edge_float(&mut r);
                c.bus.write32(GAME_GP.wrapping_sub(0x4290), lit);
                let this = FIX + 0x1000 + 4 * (seed % 8);
                for i in 0..0x100 / 4 {
                    c.bus.write32(this + 4 * i, r.next_u32());
                }
                if r.next_u32() % 2 == 0 {
                    c.object::<WpWeather>(this);
                    fill(c, &mut r, this, 0x100 / 4);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
