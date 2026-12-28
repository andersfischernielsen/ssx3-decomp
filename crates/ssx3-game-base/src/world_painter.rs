//! The world painter's query data as typed state (`docs/plans/typed-state.md`): the 14
//! `tWPInGameData_<X>` kinds ("tWPIGD_<X>"), one per painted resource.
//!
//! A query (`cWorldPainterQuery`, 0x18) owns one block of its kind: the distance travelled since
//! the last region lookup (`+0`, -99999.0 for "no position yet"), the vtable (`+4`) and then the
//! painted values, each followed by its value of the last blend (`last_*`). The vtable word stays a
//! guest word (the structs are `partial`): virtual calls still read it.
//!
//! The kind constructors adopt their block; the query's destructor frees it, which writes it back
//! and drops it. Code that runs on every kind (`WorldPainterQuery_UpdateAtPos`, `_ResetList`)
//! changes the travel word through [`with_travel`]; code for one kind reads and writes that
//! kind's fields through [`read_kind`] and [`with_kind`]. All three change the typed object when
//! one lives at the address and the guest bytes otherwise (a fixture's block), and never adopt.
//!
//! The base's 63 virtual getters return the address of a field (`this + offset`); their callers
//! read the field's value from the kind instead ([`WpKind::word`] for code that goes by offset).

use crate::ps2f::FpuF32;
use ssx3_ee_rt::guest_struct::GuestField;
use ssx3_ee_rt::{Cpu, GuestObject};

/// One painted kind: its vtable, its region id and its travel word, and its values by offset.
pub trait WpKind: GuestObject {
    /// The kind's vtable (the word its constructor stores at `+4`).
    const VTABLE: u32;
    /// The region id (`tWorldPainterRegionType::m_id`, 0 MusicTrigger .. 13 Danger).
    const ID: u32;
    /// The block's size in bytes.
    const BYTES: u32;
    /// The distance travelled since the last region lookup.
    fn travel(&mut self) -> &mut FpuF32;
    /// The value word at `offset` (`0x08..SIZE`, word aligned), `None` outside the values.
    fn word(&self, offset: u32) -> Option<u32>;
    /// Set the value word at `offset`; false outside the values.
    fn set_word(&mut self, offset: u32, bits: u32) -> bool;
}

/// Read the word of a field (of `SIZE` bytes, at `field_off`) at `offset`.
fn field_word<T: GuestField>(v: &T, field_off: u32, offset: u32) -> Option<u32> {
    let rel = offset.checked_sub(field_off)? as usize;
    if rel + 4 > T::SIZE || rel % 4 != 0 {
        return None;
    }
    let mut b = [0u8; 16];
    v.to_le(&mut b[..T::SIZE]);
    Some(u32::from_le_bytes(
        b[rel..rel + 4].try_into().expect("4 bytes"),
    ))
}

/// Set the word of a field at `offset`; false when the field does not hold it.
fn set_field_word<T: GuestField>(v: &mut T, field_off: u32, offset: u32, bits: u32) -> bool {
    let Some(rel) = offset.checked_sub(field_off).map(|r| r as usize) else {
        return false;
    };
    if rel + 4 > T::SIZE || rel % 4 != 0 {
        return false;
    }
    let mut b = [0u8; 16];
    v.to_le(&mut b[..T::SIZE]);
    b[rel..rel + 4].copy_from_slice(&bits.to_le_bytes());
    *v = T::from_le(&b[..T::SIZE]);
    true
}

macro_rules! wp_kinds {
    ($(
        $(#[$doc:meta])*
        $name:ident: $size:literal, vtable $vt:literal, id $id:literal {
            $($off:literal => $field:ident: $ty:ty,)*
        }
    )*) => {$(
        ssx3_ee_rt::guest_struct! {
            $(#[$doc])*
            pub struct $name: $size {
                0x00 =>
                    /// The distance travelled since the last region lookup (-99999.0: none yet).
                    pub travel: FpuF32,
                $($off => pub $field: $ty,)*
            }
            // The renderer's sun (`ssx3-render` `painter_sun`) reads the sun kind's fields from
            // guest RAM.
            snapshot: true
            partial: true
        }

        impl WpKind for $name {
            const VTABLE: u32 = $vt;
            const ID: u32 = $id;
            const BYTES: u32 = $size;
            fn travel(&mut self) -> &mut FpuF32 {
                &mut self.travel
            }
            fn word(&self, offset: u32) -> Option<u32> {
                None$(.or_else(|| field_word(&self.$field, $off, offset)))*
            }
            fn set_word(&mut self, offset: u32, bits: u32) -> bool {
                false $(|| set_field_word(&mut self.$field, $off, offset, bits))*
            }
        }
    )*

        /// Run `$body` with `$k` bound to the type of the kind living at `$addr`, if any.
        macro_rules! with_live_kind {
            ($c:expr, $addr:expr, |$k:ident| $body:expr, else $other:expr) => {{
                $(if $c.live_object::<$name>($addr).is_some() {
                    type $k = $name;
                    $body
                } else)* {
                    $other
                }
            }};
        }
    };
}

wp_kinds! {
    /// `tWPInGameData_MusicTrigger`.
    WpMusicTrigger: 0x18, vtable 0x0048_5af8, id 0 {
        0x08 => kind: i32,
        0x0c => last_kind: i32,
        0x10 => value: i32,
        0x14 => last_value: i32,
    }
    /// `tWPInGameData_Mix`.
    WpMix: 0x10, vtable 0x0048_58c0, id 1 {
        0x08 => mix_preset: i32,
        0x0c => last_mix_preset: i32,
    }
    /// `tWPInGameData_Ambience`.
    WpAmbience: 0x10, vtable 0x0048_5688, id 2 {
        0x08 => bank_id: i32,
        0x0c => last_bank_id: i32,
    }
    /// `tWPInGameData_Speech`.
    WpSpeech: 0x10, vtable 0x0048_5450, id 3 {
        0x08 => speech_id: i32,
        0x0c => last_speech_id: i32,
    }
    /// `tWPInGameData_Camera`.
    WpCamera: 0x10, vtable 0x0048_5218, id 4 {
        0x08 => draw_distance: FpuF32,
        0x0c => last_draw_distance: FpuF32,
    }
    /// `tWPInGameData_Fog`.
    WpFog: 0x38, vtable 0x0048_4fe0, id 5 {
        0x08 => density: FpuF32,
        0x0c => last_density: FpuF32,
        0x10 => near: FpuF32,
        0x14 => last_near: FpuF32,
        0x18 => far: FpuF32,
        0x1c => last_far: FpuF32,
        0x20 => colour_r: FpuF32,
        0x24 => last_colour_r: FpuF32,
        0x28 => colour_g: FpuF32,
        0x2c => last_colour_g: FpuF32,
        0x30 => colour_b: FpuF32,
        0x34 => last_colour_b: FpuF32,
    }
    /// `tWPInGameData_LightGlow`.
    WpLightGlow: 0x40, vtable 0x0048_4da8, id 6 {
        0x08 => cutoff: FpuF32,
        0x0c => last_cutoff: FpuF32,
        0x10 => cutoff_scale: FpuF32,
        0x14 => last_cutoff_scale: FpuF32,
        0x18 => copy_intensity: FpuF32,
        0x1c => last_copy_intensity: FpuF32,
        0x20 => source_intensity: FpuF32,
        0x24 => last_source_intensity: FpuF32,
        0x28 => frame_intensity: FpuF32,
        0x2c => last_frame_intensity: FpuF32,
        0x30 => blend2: FpuF32,
        0x34 => last_blend2: FpuF32,
        0x38 => blend3: FpuF32,
        0x3c => last_blend3: FpuF32,
    }
    /// `tWPInGameData_ScreenTint`.
    WpScreenTint: 0x38, vtable 0x0048_4b70, id 7 {
        0x08 => scale_r: FpuF32,
        0x0c => last_scale_r: FpuF32,
        0x10 => scale_g: FpuF32,
        0x14 => last_scale_g: FpuF32,
        0x18 => scale_b: FpuF32,
        0x1c => last_scale_b: FpuF32,
        0x20 => offset_r: FpuF32,
        0x24 => last_offset_r: FpuF32,
        0x28 => offset_g: FpuF32,
        0x2c => last_offset_g: FpuF32,
        0x30 => offset_b: FpuF32,
        0x34 => last_offset_b: FpuF32,
    }
    /// `tWPInGameData_SkyBox`.
    WpSkyBox: 0x10, vtable 0x0048_4938, id 8 {
        0x08 => rotation: FpuF32,
        0x0c => last_rotation: FpuF32,
    }
    /// `tWPInGameData_Sun`.
    WpSun: 0x50, vtable 0x0048_4700, id 9 {
        0x08 => pitch_offset: FpuF32,
        0x0c => last_pitch_offset: FpuF32,
        0x10 => yaw_offset: FpuF32,
        0x14 => last_yaw_offset: FpuF32,
        0x18 => colour_r: FpuF32,
        0x1c => last_colour_r: FpuF32,
        0x20 => colour_g: FpuF32,
        0x24 => last_colour_g: FpuF32,
        0x28 => colour_b: FpuF32,
        0x2c => last_colour_b: FpuF32,
        0x30 => intensity: FpuF32,
        0x34 => last_intensity: FpuF32,
        0x38 => sun_type: i32,
        0x3c => last_sun_type: i32,
        0x40 => lens_intensity: FpuF32,
        0x44 => last_lens_intensity: FpuF32,
        0x48 => radius: FpuF32,
        0x4c => last_radius: FpuF32,
    }
    /// `tWPInGameData_Surface`.
    WpSurface: 0x10, vtable 0x0048_44c8, id 10 {
        0x08 => snow_sparkle_density: FpuF32,
        0x0c => last_snow_sparkle_density: FpuF32,
    }
    /// `tWPInGameData_Lighting`: the irradiance names (`tWPNameField`, two words: the name, or
    /// its id and `0x123400` once resolved) and two intensity offsets.
    WpLighting: 0x58, vtable 0x0048_4290, id 11 {
        0x08 => light_name: [u32; 2],
        0x10 => last_light_name: [u32; 2],
        0x18 => shadow_name: [u32; 2],
        0x20 => last_shadow_name: [u32; 2],
        0x28 => tunnel_name: [u32; 2],
        0x30 => last_tunnel_name: [u32; 2],
        0x38 => object_name: [u32; 2],
        0x40 => last_object_name: [u32; 2],
        0x48 => ambient_offset: FpuF32,
        0x4c => last_ambient_offset: FpuF32,
        0x50 => rim_offset: FpuF32,
        0x54 => last_rim_offset: FpuF32,
    }
    /// `tWPInGameData_Weather`.
    WpWeather: 0xa0, vtable 0x0048_4058, id 12 {
        0x08 => snow_intensity: FpuF32,
        0x0c => last_snow_intensity: FpuF32,
        0x10 => flake_size: FpuF32,
        0x14 => last_flake_size: FpuF32,
        0x18 => wind_intensity: FpuF32,
        0x1c => last_wind_intensity: FpuF32,
        0x20 => wind_rotation: FpuF32,
        0x24 => last_wind_rotation: FpuF32,
        0x28 => player_wind_intensity: FpuF32,
        0x2c => last_player_wind_intensity: FpuF32,
        0x30 => temperature: FpuF32,
        0x34 => last_temperature: FpuF32,
        0x38 => snow_flurries: FpuF32,
        0x3c => last_snow_flurries: FpuF32,
        0x40 => snow_gravity: FpuF32,
        0x44 => last_snow_gravity: FpuF32,
        0x48 => fluff_intensity: FpuF32,
        0x4c => last_fluff_intensity: FpuF32,
        0x50 => fluff_wind_intensity: FpuF32,
        0x54 => last_fluff_wind_intensity: FpuF32,
        0x58 => lightning_chance: FpuF32,
        0x5c => last_lightning_chance: FpuF32,
        0x60 => flake_colour_a: FpuF32,
        0x64 => last_flake_colour_a: FpuF32,
        0x68 => flake_colour_r: FpuF32,
        0x6c => last_flake_colour_r: FpuF32,
        0x70 => flake_colour_g: FpuF32,
        0x74 => last_flake_colour_g: FpuF32,
        0x78 => flake_colour_b: FpuF32,
        0x7c => last_flake_colour_b: FpuF32,
        0x80 => fluff_colour_a: FpuF32,
        0x84 => last_fluff_colour_a: FpuF32,
        0x88 => fluff_colour_r: FpuF32,
        0x8c => last_fluff_colour_r: FpuF32,
        0x90 => fluff_colour_g: FpuF32,
        0x94 => last_fluff_colour_g: FpuF32,
        0x98 => fluff_colour_b: FpuF32,
        0x9c => last_fluff_colour_b: FpuF32,
    }
    /// `tWPInGameData_Danger`.
    WpDanger: 0x18, vtable 0x0048_3e20, id 13 {
        0x08 => level: i32,
        0x0c => last_level: i32,
        0x10 => point_rate: FpuF32,
        0x14 => last_point_rate: FpuF32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// What every kind shares: the travel word (the vtable after it stays a guest word).
    pub struct WpBase: 0x8 {
        0x00 => pub travel: FpuF32,
    }
    partial: true
}

/// Change the travel word of the query data at `addr`, whatever its kind: the typed kind when one
/// lives there, else the guest word.
pub fn with_travel<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut FpuF32) -> R) -> R {
    with_live_kind!(c, addr, |K| c.with_view::<K, _>(addr, |k| f(k.travel())),
        else c.with_view::<WpBase, _>(addr, |b| f(&mut b.travel)))
}

/// Read the query data at `addr` as kind `K` (the typed kind when one lives there, else the
/// guest bytes).
pub fn read_kind<K: WpKind, R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&K) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the query data at `addr` as kind `K` (the typed kind when one lives there, else the
/// guest bytes, written back at once).
pub fn with_kind<K: WpKind, R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut K) -> R) -> R {
    c.with_view(addr, f)
}

/// The value word at `offset` of the query data at `addr`, whatever its kind: the typed kind's
/// word when one lives there (and holds `offset`), else the guest word.
pub fn wp_word(c: &mut Cpu, addr: u32, offset: u32) -> u32 {
    let at = addr.wrapping_add(offset);
    with_live_kind!(c, addr, |K| c
        .read_object::<K, _>(addr, |k| k.word(offset))
        .unwrap_or_else(|| c.bus.read32(at)),
        else c.lw(at) as u32)
}

/// Set the value word at `offset` of the query data at `addr`, whatever its kind.
pub fn set_wp_word(c: &mut Cpu, addr: u32, offset: u32, bits: u32) {
    let at = addr.wrapping_add(offset);
    with_live_kind!(c, addr, |K| {
        if !c.with_view::<K, _>(addr, |k| k.set_word(offset, bits)) {
            c.sw(at, bits as u64);
        }
    }, else c.sw(at, bits as u64))
}

// --- The manager, its sections and the queries (`typed-leftovers`). ---------------------------

ssx3_ee_rt::guest_struct! {
    /// `cWorldPainterMan` (0x8, every byte a field): the section cache.
    pub struct WpMan: 0x8 {
        0x0 =>
            /// `m_uiNumSections`: `Update`'s loop bound (unsigned).
            pub num_sections: u32,
        0x4 =>
            /// `m_pCache`: the first section (the `new[]` block + 0x10), or 0.
            pub cache: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cWorldPainterSection` (0xc, every byte a field): one region file's state.
    pub struct WpSection: 0xc {
        0x0 =>
            /// `m_iState`: 0 unloaded, 1 loading, 2 loaded, 3 resolved (read with `lh`).
            pub state: i16,
        0x2 =>
            /// `m_iStreamed`: 1 when the data came from `load1` (not freed by unload).
            pub streamed: i16,
        0x4 =>
            /// `m_iAsyncHandle`: -1 when none.
            pub async_handle: i32,
        0x8 =>
            /// `m_pWPHeader`: the region file (a file image, guest).
            pub header: u32,
    }
}

/// The address of section `i` of the cache at `cache` (`m_iCurrSection` is never checked: an index
/// past the array is a view at the address the raw code computed).
pub fn section_addr(cache: u32, i: u32) -> u32 {
    cache.wrapping_add(i.wrapping_mul(0xc))
}

/// Adopt the manager at `at` (the top of its constructor).
pub fn adopt_wp_man(c: &mut Cpu, at: u32) {
    c.object::<WpMan>(at);
}

/// Adopt the section at `at` (the top of `wpfile_ctor`).
pub fn adopt_wp_section(c: &mut Cpu, at: u32) {
    c.object::<WpSection>(at);
}

/// Read the manager at `at` (typed when live, else the guest words).
pub fn read_wp_man<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&WpMan) -> R) -> R {
    c.read_object(at, f)
}

/// Change the manager at `at` (typed when live, else the guest words, written back at once).
pub fn with_wp_man<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut WpMan) -> R) -> R {
    c.with_view(at, f)
}

/// Read the section at `at` (typed when live, else the guest words).
pub fn read_wp_section<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&WpSection) -> R) -> R {
    c.read_object(at, f)
}

/// Change the section at `at` (typed when live, else the guest words, written back at once).
pub fn with_wp_section<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut WpSection) -> R) -> R {
    c.with_view(at, f)
}

/// `WpLighting`'s eight name fields: `(offset, index)`, `0x08 + 8k`.
const NAME_FIELDS_AT: u32 = 0x08;
const NAME_FIELDS: u32 = 8;

impl WpLighting {
    /// The name field `k` (`0x08 + 8k`, k < 8: the name, its `last_` copy, ... in layout order).
    pub fn name_field(&self, k: u32) -> Option<[u32; 2]> {
        Some(match k {
            0 => self.light_name,
            1 => self.last_light_name,
            2 => self.shadow_name,
            3 => self.last_shadow_name,
            4 => self.tunnel_name,
            5 => self.last_tunnel_name,
            6 => self.object_name,
            7 => self.last_object_name,
            _ => return None,
        })
    }

    /// Set the name field `k`; false when `k >= 8`.
    pub fn set_name_field(&mut self, k: u32, v: [u32; 2]) -> bool {
        let f = match k {
            0 => &mut self.light_name,
            1 => &mut self.last_light_name,
            2 => &mut self.shadow_name,
            3 => &mut self.last_shadow_name,
            4 => &mut self.tunnel_name,
            5 => &mut self.last_tunnel_name,
            6 => &mut self.object_name,
            7 => &mut self.last_object_name,
            _ => return false,
        };
        *f = v;
        true
    }
}

/// The live `WpLighting` that holds the name field at `at`, and the field's index: the block
/// holding `at` starts at the object and `at` is `0x08 + 8k`.
fn live_name_owner(c: &mut Cpu, at: u32) -> Option<(u32, u32)> {
    let start = c.block_start(at)?;
    let off = at.wrapping_sub(start);
    let end = NAME_FIELDS_AT + 8 * NAME_FIELDS;
    if !(NAME_FIELDS_AT..end).contains(&off) || off % 8 != 0 {
        return None;
    }
    c.live_object::<WpLighting>(start)?;
    Some((start, (off - NAME_FIELDS_AT) / 8))
}

/// Read the `tWPNameField` (8 bytes: an inline name, or `{handle, 0x123400}` once resolved) at
/// `at`: the typed field when `at` is a name of a live `WpLighting`, else the guest words.
pub fn read_name_field(c: &mut Cpu, at: u32) -> [u32; 2] {
    if let Some((start, k)) = live_name_owner(c, at)
        && let Some(v) = c.read_object::<WpLighting, _>(start, |l| l.name_field(k))
    {
        return v;
    }
    [c.lw(at) as u32, c.lw(at.wrapping_add(4)) as u32]
}

/// Set the `tWPNameField` at `at`, as [`read_name_field`] finds it.
pub fn set_name_field(c: &mut Cpu, at: u32, v: [u32; 2]) {
    if let Some((start, k)) = live_name_owner(c, at)
        && c.with_view::<WpLighting, _>(start, |l| l.set_name_field(k, v))
    {
        return;
    }
    c.sw(at, v[0] as u64);
    c.sw(at.wrapping_add(4), v[1] as u64);
}

/// The eight bytes of a name field, in memory order (an inline name is NUL-padded text).
pub fn name_bytes(v: [u32; 2]) -> [u8; 8] {
    let mut b = [0u8; 8];
    b[..4].copy_from_slice(&v[0].to_le_bytes());
    b[4..].copy_from_slice(&v[1].to_le_bytes());
    b
}

/// The query's allocation tag (`new(0x18, "WorldPainterQuery")`).
pub const QUERY_TAG: &str = "WorldPainterQuery";
/// The query's size.
pub const QUERY_SIZE: u32 = 0x18;

ssx3_ee_rt::guest_struct! {
    /// `cWorldPainterQuery` (0x18): the painted kind it reads and the lookup position. The vptr at
    /// `+0x4` stays a guest word (virtual calls read it).
    pub struct WorldPainterQuery: 0x18 {
        0x00 =>
            /// `m_data`: the `tWPInGameData_<X>` block of the query's kind.
            pub data: u32,
        0x08 =>
            /// `m_x`.
            pub x: f32,
        0x0c =>
            /// `m_y`.
            pub y: f32,
        0x10 =>
            /// `m_regionType`: the ctor stores the low byte, then the word.
            pub region_type: u32,
        0x14 =>
            /// `m_next`: the manager's query list.
            pub next: u32,
    }
    // The renderer's sun (`ssx3-render` `painter_sun`) follows `m_data` from guest RAM.
    snapshot: true
    partial: true
}

/// Read the query at `at` (typed when live, else the guest words).
pub fn read_query<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&WorldPainterQuery) -> R) -> R {
    c.read_object(at, f)
}

/// Change the query at `at` (typed when live, else the guest words, written back at once).
pub fn with_query<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut WorldPainterQuery) -> R) -> R {
    c.with_view(at, f)
}

/// The query's `m_data` (the painted block).
pub fn query_data(c: &mut Cpu, query: u32) -> u32 {
    read_query(c, query, |q| q.data)
}

/// Adopt the query at `at` (the top of its constructor).
pub fn adopt_query(c: &mut Cpu, at: u32) {
    c.object::<WorldPainterQuery>(at);
}

/// Write the query at `at` back and drop it (before its block is freed by raw code).
pub fn release_query(c: &mut Cpu, at: u32) {
    c.release_object(at);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts() {
        WpMusicTrigger::check_layout();
        WpMix::check_layout();
        WpAmbience::check_layout();
        WpSpeech::check_layout();
        WpCamera::check_layout();
        WpFog::check_layout();
        WpLightGlow::check_layout();
        WpScreenTint::check_layout();
        WpSkyBox::check_layout();
        WpSun::check_layout();
        WpSurface::check_layout();
        WpLighting::check_layout();
        WpWeather::check_layout();
        WpDanger::check_layout();
        WpBase::check_layout();
        let vtables = [
            WpDanger::VTABLE,
            WpWeather::VTABLE,
            WpLighting::VTABLE,
            WpSurface::VTABLE,
            WpSun::VTABLE,
            WpSkyBox::VTABLE,
            WpScreenTint::VTABLE,
            WpLightGlow::VTABLE,
            WpFog::VTABLE,
            WpCamera::VTABLE,
            WpSpeech::VTABLE,
            WpAmbience::VTABLE,
            WpMix::VTABLE,
            WpMusicTrigger::VTABLE,
        ];
        assert!(
            vtables.windows(2).all(|w| w[1] - w[0] == 0x238),
            "69 slots apart"
        );
    }

    #[test]
    fn words_by_offset() {
        const AT: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        for i in 0..0x28 {
            c.bus.write32(AT + 4 * i, 0x100 + i);
        }
        let mut l = WpLighting::load(&mut c.bus, AT);
        assert_eq!(l.word(0x08), Some(0x102));
        assert_eq!(l.word(0x0c), Some(0x103));
        assert_eq!(l.word(0x54), Some(0x115));
        assert_eq!(
            (l.word(0x04), l.word(0x58), l.word(0x0a)),
            (None, None, None)
        );
        assert!(l.set_word(0x3c, 7) && !l.set_word(0x04, 7));
        assert_eq!(l.object_name, [0x10e, 7]);
    }

    #[test]
    fn shared_access_follows_the_live_kind() {
        const LIVE: u32 = 0x0010_0000;
        const RAW: u32 = 0x0010_0100;
        let mut c = Cpu::detached();
        c.bus.write32(LIVE + 4, WpFog::VTABLE);
        c.object::<WpFog>(LIVE);
        with_travel(&mut c, LIVE, |t| *t = FpuF32(0x4000_0000));
        with_travel(&mut c, RAW, |t| *t = FpuF32(0x3f80_0000));
        set_wp_word(&mut c, LIVE, 0x10, 0x4120_0000);
        set_wp_word(&mut c, RAW, 0x10, 5);
        let fog = c.live_object::<WpFog>(LIVE).expect("adopted");
        assert_eq!(
            (fog.travel, fog.near),
            (FpuF32(0x4000_0000), FpuF32(0x4120_0000))
        );
        assert_eq!(wp_word(&mut c, LIVE, 0x10), 0x4120_0000);
        assert_eq!(
            (c.bus.read32(RAW), c.bus.read32(RAW + 0x10)),
            (0x3f80_0000, 5)
        );
        assert_eq!(
            wp_word(&mut c, LIVE, 4),
            WpFog::VTABLE,
            "the vtable stays a guest word"
        );
    }

    const MAN: u32 = 0x0010_0200;

    #[test]
    fn manager_section_query_layouts() {
        WpMan::check_layout();
        WpSection::check_layout();
        WorldPainterQuery::check_layout();
        let named = |f: &[(&str, usize, usize)]| f.iter().map(|f| f.2).sum::<usize>();
        assert_eq!(named(WpMan::FIELDS), 0x8, "every byte a field");
        assert_eq!(named(WpSection::FIELDS), 0xc, "every byte a field");
        assert!(WorldPainterQuery::PARTIAL && !WpMan::PARTIAL && !WpSection::PARTIAL);
        assert_eq!(section_addr(0x1000, 3), 0x1024);
        assert_eq!(section_addr(0xffff_fff8, 2), 0x10, "wraps");
        assert_eq!(section_addr(0x1000, 0xffff_ffff), 0x1000 - 0xc);
    }

    #[test]
    fn manager_and_section_round_trip_and_fall_back() {
        let mut c = Cpu::detached();
        c.bus.write32(MAN, 7);
        c.bus.write32(MAN + 4, 0x0010_1000);
        // A view reads and writes the same bytes without adopting.
        assert_eq!(
            read_wp_man(&mut c, MAN, |m| (m.num_sections, m.cache)),
            (7, 0x0010_1000)
        );
        with_wp_man(&mut c, MAN, |m| m.num_sections = 9);
        assert_eq!(c.bus.read32(MAN), 9);
        assert!(c.live_object::<WpMan>(MAN).is_none());

        let s = section_addr(0x0010_1000, 1);
        c.bus.write_bytes(s - 4, &[0xaa; 4]);
        c.bus.write_bytes(s + 0xc, &[0xbb; 4]);
        c.bus.write16(s, 3);
        c.bus.write16(s + 2, 0xffff);
        c.bus.write32(s + 4, 0xffff_ffff);
        c.bus.write32(s + 8, 0x3000);
        assert_eq!(
            read_wp_section(&mut c, s, |x| (
                x.state,
                x.streamed,
                x.async_handle,
                x.header
            )),
            (3, -1, -1, 0x3000)
        );
        with_wp_section(&mut c, s, |x| {
            x.state = 2;
            x.header = 0;
        });
        assert_eq!((c.bus.read16(s), c.bus.read32(s + 8)), (2, 0));

        // Adopted: the typed value changes, the neighbours' bytes stay.
        adopt_wp_man(&mut c, MAN);
        adopt_wp_section(&mut c, s);
        with_wp_man(&mut c, MAN, |m| m.cache = 0x4000);
        with_wp_section(&mut c, s, |x| x.async_handle = 5);
        assert_eq!(c.live_object::<WpMan>(MAN).expect("live").cache, 0x4000);
        c.flush_objects();
        assert_eq!(c.bus.read32(MAN + 4), 0x4000);
        assert_eq!(c.bus.read32(s + 4), 5);
        assert_eq!(c.bus.read_bytes(s - 4, 4), [0xaa; 4]);
        assert_eq!(c.bus.read_bytes(s + 0xc, 4), [0xbb; 4]);
    }

    #[test]
    fn name_fields_follow_the_live_lighting() {
        const L: u32 = 0x0010_0400;
        const RAW: u32 = 0x0010_0800;
        let mut c = Cpu::detached();
        c.note_block(L, 0x58);
        c.bus.write32(L + 4, WpLighting::VTABLE);
        c.object::<WpLighting>(L);
        // Every name field of a live lighting, through the typed value.
        for k in 0..8u32 {
            set_name_field(&mut c, L + 8 + 8 * k, [0x100 + k, 0x200 + k]);
        }
        for k in 0..8u32 {
            assert_eq!(
                read_name_field(&mut c, L + 8 + 8 * k),
                [0x100 + k, 0x200 + k]
            );
        }
        let l = c.live_object::<WpLighting>(L).expect("live");
        assert_eq!(l.light_name, [0x100, 0x200]);
        assert_eq!(l.last_object_name, [0x107, 0x207]);
        c.flush_objects();
        assert_eq!(c.bus.read32(L + 0x38), 0x106);
        assert_eq!(c.bus.read32(L + 0x44), 0x207);
        // The words around the fields are not names.
        for off in [0x00, 0x04, 0x07, 0x0c, 0x48, 0x58] {
            assert_eq!(live_name_owner(&mut c, L + off), None, "{off:#x}");
        }
        assert_eq!(live_name_owner(&mut c, L + 0x38), Some((L, 6)));
        // No live lighting: the guest words.
        set_name_field(&mut c, RAW, [0x41424344, 0x45464700]);
        assert_eq!(read_name_field(&mut c, RAW), [0x41424344, 0x45464700]);
        assert_eq!(c.bus.read32(RAW + 4), 0x45464700);
        assert_eq!(name_bytes([0x41424344, 0x45464700]), *b"DCBA\0GFE");
        // A block that is not a live lighting (a fixture's stack temporary in a noted block).
        c.note_block(RAW + 0x100, 0x20);
        set_name_field(&mut c, RAW + 0x108, [9, 8]);
        assert_eq!(read_name_field(&mut c, RAW + 0x108), [9, 8]);
        assert_eq!(c.bus.read32(RAW + 0x10c), 8);
    }

    #[test]
    fn query_is_partial_and_keyed_by_address() {
        const Q: u32 = 0x0010_0c00;
        let mut c = Cpu::detached();
        c.bus.write_bytes(Q - 4, &[0xee; 4]);
        c.bus.write_bytes(Q + 0x18, &[0xdd; 4]);
        c.bus.write32(Q, 0x5000);
        c.bus.write32(Q + 4, 0x485af8);
        c.bus.write32(Q + 8, 1.5f32.to_bits());
        c.bus.write32(Q + 0x10, 0xabcd_ef07);
        assert_eq!(query_data(&mut c, Q), 0x5000);
        assert_eq!(
            read_query(&mut c, Q, |q| (q.x, q.y, q.region_type, q.next)),
            (1.5, 0.0, 0xabcd_ef07, 0)
        );
        with_query(&mut c, Q, |q| {
            q.next = 0x6000;
            q.y = -2.0;
        });
        assert_eq!(c.bus.read32(Q + 0x14), 0x6000);
        assert!(
            c.live_object::<WorldPainterQuery>(Q).is_none(),
            "a view never adopts"
        );

        adopt_query(&mut c, Q);
        with_query(&mut c, Q, |q| q.data = 0x7000);
        c.bus.write32(Q + 4, 0x1111); // the vptr: raw code writes it
        assert_eq!(query_data(&mut c, Q), 0x7000);
        c.flush_objects();
        assert_eq!(c.bus.read32(Q + 4), 0x1111, "the vptr is not owned");
        assert_eq!(c.bus.read32(Q), 0x7000);
        assert_eq!(c.bus.read32(Q + 0xc), (-2.0f32).to_bits());
        release_query(&mut c, Q);
        assert!(c.live_object::<WorldPainterQuery>(Q).is_none());
        assert_eq!(c.bus.read_bytes(Q - 4, 4), [0xee; 4]);
        assert_eq!(c.bus.read_bytes(Q + 0x18, 4), [0xdd; 4]);
        assert_eq!(QUERY_TAG, "WorldPainterQuery");
    }
}
