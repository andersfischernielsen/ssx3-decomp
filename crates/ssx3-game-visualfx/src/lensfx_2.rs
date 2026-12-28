//! `lensfx_2` (visualfx): the world-painter view getters, irradiance lookups and colour factor
//! from `src/visualfx/lensfx.cpp` (cluster n27, list `list-n27-visualfx-lensfx-2`).
//!
//! `WorldPainter_SampleSurfaceColours` (0x002edb20) is typed (n43): [`world_painter_sample_surface_colours_value`]
//! returns the `(scale, ratio)` colour pair as an owned [`SurfaceColours`] (`None` when the painter
//! is null or its surface/material is not the painted kind, where the old body wrote nothing), and
//! the adapter stores the pair at the out pointers exactly as before. The sampler's 16-byte result
//! (virtual slot `+0x1d0` of the interface at `gp-0x854` -> `+0x10d8`) lands in a lent scratch
//! frame of the old body's size below `sp` (the accepted `with_stack` bridge); everything else is
//! Rust values. The adapter is in the test-only `CANDIDATES` until the orchestrator installs it.
//!
//! The view tables (`D_004FA370`, `0xf0`-byte slots), the irradiance table and the gp-relative
//! literals stay in guest RAM at their real addresses and layouts, reached through the named
//! offsets below. The sun and weather getters follow the view's `cWorldPainterQuery` (a raw table
//! word) to its typed `m_data` (`ssx3_game_base::world_painter::query_data`) and read the painted
//! values from the typed query data (`WpSun`, `WpWeather`) instead of calling the data's virtual
//! getter (which returned `this + offset`). `IrradianceRef_GetEntry` reads and writes its
//! `tWPNameField` typed (`read_name_field`/`set_name_field`) and resolves a name with the value
//! core `irradiance_find_index_named` instead of calling `IrradianceRef_Resolve`. Calls into code
//! that is still register-level (`IrradianceRef_GetEntry` from the irradiance getters,
//! `Irradiance_GetEntry`, the irradiance name getters, `logf` and `expf`) stay `call_full`/
//! `gcall` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies' (same-unit calls included). The whole 64-bit `v0` of the tail-called
//! lookups and name getters is returned. Floats go through [`FpuF32`] in the old operation order
//! (the fade multiply, the colour-factor luminance/gamma curve and the PS2 total-order clamps).
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and volatile FPU scratch leftovers. Kernel
//! services: none.

use crate::abi::{arg, arg64, farg, ret, set_fret};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::world::{current_cache, patch_loaded};
use ssx3_game_base::world_painter::{
    WpSun, WpWeather, name_bytes, query_data, read_kind, read_name_field, set_name_field,
};
use ssx3_game_render::irradiance_samples::irradiance_find_index_named;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const IRRADIANCE_REF_GET_ENTRY_ADDR: u32 = 0x002e_e010;
const IRRADIANCE_GET_ENTRY: u32 = 0x0038_abf8;
const WORLD_PAINTER_GET_IRRADIANCE_NAME0: u32 = 0x002e_f0e8;
const WORLD_PAINTER_GET_IRRADIANCE_NAME1: u32 = 0x002e_f140;
const WORLD_PAINTER_GET_IRRADIANCE_NAME2: u32 = 0x002e_f198;
const LOGF: u32 = 0x0040_da10;
const EXPF: u32 = 0x0040_d758;

// --- Guest data and field offsets. -------------------------------------------------------------

/// The world painter's per-view slot table (`D_004FA370`), 0xf0 bytes per view.
const PAINTERS: u32 = 0x004f_a370;
const PAINTER_STRIDE: u32 = 0xf0;
/// Slot fields: the sun interface holder (`+0x14`), the weather holder (`+0x20`) and the
/// weather fade (`+0x24`, 1 = gone).
const WP_FIELD_SUN: u32 = 0x14;
const WP_FIELD_WEATHER: u32 = 0x20;
const WP_FADE: u32 = 0x24;
/// `gp + 0xa70`: non-zero while the weather lens effects are off.
const GP_WEATHER_DISABLED: u32 = 0xa70;
/// `gp + 0x24c0`: the global irradiance override reference.
const GP_IRRADIANCE_OVERRIDE: u32 = 0x24c0;
/// `gp + 0x12d4`: the default irradiance entry index.
const GP_DEFAULT_IRRADIANCE: u32 = 0x12d4;
/// `IrradianceRef` (`tWPNameField`) fields: resolved index (`+0`) and key (`+4`).
#[cfg(test)]
const REF_INDEX: u32 = 0x0;
#[cfg(test)]
const REF_KEY: u32 = 0x4;
/// The key of a resolved reference (`{handle, 0x123400}`).
const RESOLVED_KEY: u32 = 0x0012_3400;
/// The global irradiance table (`D_005047F8`).
const IRRADIANCE_TABLE: u32 = 0x0050_47f8;
/// gp-relative `.lit4` offsets of the colour-factor constants (`gp - off`).
const GP_WEIGHT_R: u32 = 0x395c;
const GP_WEIGHT_G: u32 = 0x3958;
const GP_WEIGHT_B: u32 = 0x3954;
const GP_COLOUR_LOW: u32 = 0x3950;
const GP_COLOUR_HIGH: u32 = 0x394c;
const GP_GAMMA_DENOM: u32 = 0x3948;
const GP_GAMMA_SCALE: u32 = 0x3944;
const NO_ARGS: [u32; 0] = [];

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

#[inline]
fn gp_low(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

#[inline]
fn read_f(c: &mut Cpu, addr: u32) -> FpuF32 {
    FpuF32(c.bus.read32(addr))
}

/// The query data of slot `view`'s `field` holder (`WP_FIELD_SUN`, `WP_FIELD_WEATHER`): the
/// holder is the view's `cWorldPainterQuery` (a raw table word), its data the query's typed
/// `m_data`.
fn painter_data(c: &mut Cpu, slot: u32, field: u32) -> u32 {
    let query = c.lw(slot.wrapping_add(field)) as u32;
    query_data(c, query)
}

/// The painter slot of `view`.
fn painter_slot(view: u32) -> u32 {
    PAINTERS.wrapping_add(view.wrapping_mul(PAINTER_STRIDE))
}

/// A value of the view's sun data (the getter's `this + offset`, read from the kind).
fn sun_value(c: &mut Cpu, view: u32, field: impl FnOnce(&WpSun) -> FpuF32) -> FpuF32 {
    let data = painter_data(c, painter_slot(view), WP_FIELD_SUN);
    read_kind::<WpSun, _>(c, data, field)
}

/// A value of the view's weather data.
fn weather_value(c: &mut Cpu, view: u32, field: impl FnOnce(&WpWeather) -> FpuF32) -> FpuF32 {
    let data = painter_data(c, painter_slot(view), WP_FIELD_WEATHER);
    read_kind::<WpWeather, _>(c, data, field)
}

/// A weather value times `(1.0 - slot.fade)`.
fn weather_faded(c: &mut Cpu, view: u32, field: impl FnOnce(&WpWeather) -> FpuF32) -> FpuF32 {
    let slot = painter_slot(view);
    let value = weather_value(c, view, field);
    let fade = read_f(c, slot.wrapping_add(WP_FADE));
    value * (FpuF32::ONE - fade)
}

fn weather_off(c: &mut Cpu) -> bool {
    c.lw(gp_low(c).wrapping_add(GP_WEATHER_DISABLED)) != 0
}

// --- WorldPainter_GetSunFlareIntensity (0x2ee268). --------------------------------------------

/// `float WorldPainter_GetSunFlareIntensity(int view)`: sun slot 34 on the view's sun object.
pub fn world_painter_sun_flare_intensity(c: &mut Cpu, view: u32) -> FpuF32 {
    sun_value(c, view, |d| d.lens_intensity)
}

// --- Irradiance_GetOverride (0x2ee2f8). -------------------------------------------------------

/// `Irradiance* Irradiance_GetOverride(void)`: look up the global irradiance override reference.
pub fn irradiance_get_override(c: &mut Cpu) -> R<u64> {
    let addr = sx(gp_low(c).wrapping_add(GP_IRRADIANCE_OVERRIDE));
    call_full(
        c,
        IRRADIANCE_REF_GET_ENTRY_ADDR,
        [addr, 0, 0, 0, 0, 0, 0, 0],
    )
}

// --- WorldPainter_GetIrradiance0/1/2 (0x2ee318/0x2ee340/0x2ee368). ----------------------------

/// `Irradiance* WorldPainter_GetIrradiance0(int view)`: resolve name 0 for this view.
pub fn world_painter_get_irradiance0(c: &mut Cpu, view: u64) -> R<u64> {
    let name_ref = call_full(
        c,
        WORLD_PAINTER_GET_IRRADIANCE_NAME0,
        [view, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        IRRADIANCE_REF_GET_ENTRY_ADDR,
        [name_ref, 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `Irradiance* WorldPainter_GetIrradiance1(int view)`: resolve name 1 for this view.
pub fn world_painter_get_irradiance1(c: &mut Cpu, view: u64) -> R<u64> {
    let name_ref = call_full(
        c,
        WORLD_PAINTER_GET_IRRADIANCE_NAME1,
        [view, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        IRRADIANCE_REF_GET_ENTRY_ADDR,
        [name_ref, 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `Irradiance* WorldPainter_GetIrradiance2(int view)`: resolve name 2 for this view.
pub fn world_painter_get_irradiance2(c: &mut Cpu, view: u64) -> R<u64> {
    let name_ref = call_full(
        c,
        WORLD_PAINTER_GET_IRRADIANCE_NAME2,
        [view, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        IRRADIANCE_REF_GET_ENTRY_ADDR,
        [name_ref, 0, 0, 0, 0, 0, 0, 0],
    )
}

// --- WorldPainter_GetWeather30 (0x2ee6f0). ----------------------------------------------------

/// `float WorldPainter_GetWeather30(int view)`: weather slot 30 on the view's weather object.
pub fn world_painter_get_weather30(c: &mut Cpu, view: u32) -> FpuF32 {
    weather_value(c, view, |d| d.temperature)
}

// --- WorldPainter_GetSun* (0x2ee070 .. 0x2ee2b0). ---------------------------------------------

/// `float WorldPainter_GetSunElevation(int view)`: sun slot 27.
pub fn world_painter_get_sun_elevation(c: &mut Cpu, view: u32) -> FpuF32 {
    sun_value(c, view, |d| d.pitch_offset)
}

/// `float WorldPainter_GetSunAzimuth(int view)`: sun slot 28.
pub fn world_painter_get_sun_azimuth(c: &mut Cpu, view: u32) -> FpuF32 {
    sun_value(c, view, |d| d.yaw_offset)
}

/// `float WorldPainter_GetSunRed(int view)`: sun slot 29.
pub fn world_painter_get_sun_red(c: &mut Cpu, view: u32) -> FpuF32 {
    sun_value(c, view, |d| d.colour_r)
}

/// `float WorldPainter_GetSunGreen(int view)`: sun slot 30.
pub fn world_painter_get_sun_green(c: &mut Cpu, view: u32) -> FpuF32 {
    sun_value(c, view, |d| d.colour_g)
}

/// `float WorldPainter_GetSunBlue(int view)`: sun slot 31.
pub fn world_painter_get_sun_blue(c: &mut Cpu, view: u32) -> FpuF32 {
    sun_value(c, view, |d| d.colour_b)
}

/// `float WorldPainter_GetSunIntensity(int view)`: sun slot 32.
pub fn world_painter_get_sun_intensity(c: &mut Cpu, view: u32) -> FpuF32 {
    sun_value(c, view, |d| d.intensity)
}

/// `float WorldPainter_GetSunSize(int view)`: sun slot 35.
pub fn world_painter_get_sun_size(c: &mut Cpu, view: u32) -> FpuF32 {
    sun_value(c, view, |d| d.radius)
}

// --- WorldPainter_SampleSurfaceColours (0x2edb20). ---------------------------------------------

/// `gp - 0x854`: the sampler object; interface at `+0x10d8`, method slot `+0x1d0`.
const SS_GP_SAMPLER: u32 = (-0x854i32) as u32;
const SS_SAMPLER_IFACE: u32 = 0x10d8;
const SS_SAMPLE_SLOT: u32 = 0x1d0;
/// Painter fields: layer kinds (3 bits per layer), the rectangle and quad sampled by kind 5 and 1
/// layers, the surface index byte, the material index short and one sampler id short per layer.
const SS_LAYER_KINDS: u32 = 0xc;
const SS_RECT: u32 = 0x10;
const SS_QUAD: u32 = 0x20;
const SS_LAYER_IDS: u32 = 0x1a0;
const SS_KIND_RECT: u32 = 5;
const SS_KIND_QUAD: u32 = 1;
/// Per-channel weights (`D_004FAB00`, four floats).
const SS_WEIGHTS: u32 = 0x004f_ab00;
/// `1000.0`: added before the quad sample is split into texel and fraction.
const SS_TEXEL_BIAS: FpuF32 = FpuF32(0x447a_0000);
const SS_HALF: FpuF32 = FpuF32(0x3f00_0000);
/// The scratch the sampler writes its 16-byte colour into: the old frame from `frame+0x20` up to
/// its saved `ra` (`frame+0x50`).
const SS_SAMPLE_BUFFER: u32 = 0x30;

/// The colour pair `WorldPainter_SampleSurfaceColours` produces: `scale = (B - A) * weights *
/// 2 A.x` and `ratio = scale / B` with the x components of both set to 0.5.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceColours {
    pub scale: [FpuF32; 4],
    pub ratio: [FpuF32; 4],
}

/// One sampler call: `out` receives the 16-byte colour, read back as four floats.
fn sample_colour(c: &mut Cpu, out: u32, x: FpuF32, y: FpuF32, layer_id: Addr) -> R<[FpuF32; 4]> {
    c.f[12] = x.0;
    c.f[13] = y.0;
    let sampler = Addr(gp_low(c).wrapping_add(SS_GP_SAMPLER)).lw(c);
    let iface = Addr((sampler as u32).wrapping_add(SS_SAMPLER_IFACE)).lw(c);
    let slot = VSlot::read(c, iface, SS_SAMPLE_SLOT);
    let id = layer_id.lh(c) as u32;
    gcall(c, slot.func as u32, [out, slot.this(sampler) as u32, id, 1])?;
    let at = Addr(out);
    Ok([0, 4, 8, 12].map(|o| at.off(o).read_fpu(c)))
}

fn sample_layers(
    c: &mut Cpu,
    this: u32,
    u: FpuF32,
    v: FpuF32,
    out: u32,
) -> R<Option<SurfaceColours>> {
    let cache = current_cache(c);
    if this == 0 || !patch_loaded(c, cache, this) {
        return Ok(None);
    }
    let rd = |c: &mut Cpu, off: u32| Addr(this.wrapping_add(off)).read_fpu(c);
    let mut a = [FpuF32::ZERO; 4];
    let mut b = [FpuF32::ZERO; 4];
    for layer in 0..3u32 {
        let shift = 3 * layer;
        let layer_id = Addr(this.wrapping_add(SS_LAYER_IDS + 2 * layer));
        let kinds = Addr(this.wrapping_add(SS_LAYER_KINDS)).lw(c) as u32;
        if ((kinds as i32 >> shift) as u32) & 7 == SS_KIND_RECT {
            // Colour A: the rectangle at the clamped (u, v).
            let one = FpuF32::ONE;
            let mut cu = FpuF32::ZERO;
            if FpuF32::ZERO.le(u) {
                cu = u.min(one);
            }
            let size_x = rd(c, SS_RECT + 8);
            let origin_x = rd(c, SS_RECT);
            let x = origin_x + size_x * cu;
            let mut cv = FpuF32::ZERO;
            if FpuF32::ZERO.le(v) {
                cv = v.min(one);
            }
            let size_y = rd(c, SS_RECT + 0xc);
            let origin_y = rd(c, SS_RECT + 4);
            let y = origin_y + size_y * cv;
            a = sample_colour(c, out, x, y, layer_id)?;
        }
        // The sampler can repaint the layer kinds: read them again.
        let kinds = Addr(this.wrapping_add(SS_LAYER_KINDS)).lw(c) as u32;
        if ((kinds as i32 >> shift) as u32) & 7 == SS_KIND_QUAD {
            // Colour B: the quad at (u, v), as the fraction of `x + 1000`.
            let [p0x, p0y, p1x, p1y, p2x, p2y, p3x, p3y] =
                [0, 4, 8, 0xc, 0x10, 0x14, 0x18, 0x1c].map(|o| rd(c, SS_QUAD + o));
            let x02 = p0x + (p2x - p0x) * u;
            let x13 = p1x + (p3x - p1x) * u;
            let y01 = p0y + (p1y - p0y) * v;
            let y23 = p2y + (p3y - p2y) * v;
            let x = x02 + (x13 - x02) * v + SS_TEXEL_BIAS;
            let y = y01 + (y23 - y01) * u + SS_TEXEL_BIAS;
            let fx = x - FpuF32::from_i32(x.to_i32());
            let fy = y - FpuF32::from_i32(y.to_i32());
            b = sample_colour(c, out, fx, fy, layer_id)?;
        }
    }
    let w = [0, 4, 8, 0xc].map(|o| Addr(SS_WEIGHTS.wrapping_add(o)).read_fpu(c));
    let two_ax = a[0] + a[0];
    let mut scale = [0, 1, 2, 3].map(|k| (b[k] - a[k]) * w[k] * two_ax);
    // The ratio divides the raw scale; only then do both x components become 0.5.
    let mut ratio = [0, 1, 2, 3].map(|k| scale[k].div(b[k]));
    scale[0] = SS_HALF;
    ratio[0] = SS_HALF;
    Ok(Some(SurfaceColours { scale, ratio }))
}

/// `WorldPainter_SampleSurfaceColours` as a value: when the painter is non-null and its surface
/// and material are both of the painted kind, sample colour A from the layer of kind 5 (its
/// rectangle at the clamped `(u, v)`) and colour B from the layer of kind 1 (its quad at
/// `(u, v)`); a later layer of the same kind overrides an earlier one and a missing kind leaves
/// the colour at zero. `None` otherwise (the old body wrote nothing). The sampler writes its
/// result through a lent scratch frame below `sp` (restored on a normal return).
pub fn world_painter_sample_surface_colours_value(
    c: &mut Cpu,
    this: u32,
    u: FpuF32,
    v: FpuF32,
) -> R<Option<SurfaceColours>> {
    let sp = c.g[SP][0];
    let out = (sp as u32).wrapping_sub(SS_SAMPLE_BUFFER);
    c.g[SP][0] = sx(out);
    let r = sample_layers(c, this, u, v, out);
    if r.is_ok() {
        c.g[SP][0] = sp;
    }
    r
}

/// Store a colour with the unaligned doubleword pairs the old copy used.
fn store_colour(c: &mut Cpu, dst: u32, v: [FpuF32; 4]) {
    let half = |lo: FpuF32, hi: FpuF32| u64::from(lo.0) | (u64::from(hi.0) << 32);
    Addr(dst).write_u64_unaligned(c, half(v[0], v[1]));
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, half(v[2], v[3]));
}

/// `void WorldPainter_SampleSurfaceColours(WorldPainter* this, Vec4* scale, Vec4* ratio, float u
/// /*f12*/, float v /*f13*/)`: the pair of [`world_painter_sample_surface_colours_value`] stored
/// at the two out pointers, scale first.
pub fn world_painter_sample_surface_colours(
    c: &mut Cpu,
    this: u32,
    scale_out: u32,
    ratio_out: u32,
    u: FpuF32,
    v: FpuF32,
) -> R<()> {
    if let Some(colours) = world_painter_sample_surface_colours_value(c, this, u, v)? {
        store_colour(c, scale_out, colours.scale);
        store_colour(c, ratio_out, colours.ratio);
    }
    Ok(())
}

// --- WorldPainter_ComputeColourFactor (0x2edf00). ---------------------------------------------

/// `float WorldPainter_ComputeColourFactor(const float* col)`: luminance of `col[1..4]` with
/// the gp literals, then 0 below 0.1, 1 above 0.45 and `clamp(exp(log((lum - 0.1) / |0.35|) *
/// 0.6001176), 0, 1)` between them.
pub fn world_painter_compute_colour_factor(c: &mut Cpu, col: u32) -> R<FpuF32> {
    let gp = gp_low(c);
    let w_r = read_f(c, gp.wrapping_sub(GP_WEIGHT_R));
    let w_g = read_f(c, gp.wrapping_sub(GP_WEIGHT_G));
    let r = read_f(c, col.wrapping_add(4));
    let g = read_f(c, col.wrapping_add(8));
    let rg = r * w_r;
    let b = read_f(c, col.wrapping_add(0xc));
    let gg = g * w_g;
    let w_b = read_f(c, gp.wrapping_sub(GP_WEIGHT_B));
    let low = read_f(c, gp.wrapping_sub(GP_COLOUR_LOW));
    let bb = b * w_b;
    let lum = (rg + gg) + bb;
    if lum.le(low) {
        return Ok(FpuF32::ZERO);
    }
    let high = read_f(c, gp.wrapping_sub(GP_COLOUR_HIGH));
    if high.le(lum) {
        return Ok(FpuF32::ONE);
    }
    let denom = read_f(c, gp.wrapping_sub(GP_GAMMA_DENOM)).abs();
    let scale = read_f(c, gp.wrapping_sub(GP_GAMMA_SCALE));
    let d = lum - low;
    c.f[12] = d.div(denom).0;
    gcall(c, LOGF, NO_ARGS)?;
    let logv = FpuF32(c.f[0]);
    c.f[12] = (logv * scale).0;
    gcall(c, EXPF, NO_ARGS)?;
    let e = FpuF32(c.f[0]);
    if FpuF32::ZERO.le(e) {
        Ok(e.min(FpuF32::ONE))
    } else {
        Ok(FpuF32::ZERO)
    }
}

// --- IrradianceRef_GetEntry (0x2ee010). -------------------------------------------------------

/// `Irradiance* IrradianceRef_GetEntry(IrradianceRef* ref)`: a reference with key `0x123400`
/// uses its stored index; an unnamed reference (first byte zero) uses the default index from
/// `gp + 0x12d4`; any other is resolved first and the resolved field `{index, 0x123400}` stored
/// back. Then `Irradiance_GetEntry(table, index)` (still by address).
///
/// The reference (`tWPNameField`) is often a name of a typed `WpLighting` (the irradiance-name
/// getters answer its address): it is read and written through
/// [`read_name_field`]/[`set_name_field`]. The old `IrradianceRef_Resolve` call (and its
/// `Irradiance_FindIndex`/`strcmp`) is the value core
/// [`irradiance_find_index_named`] on the name's eight bytes; the index is the sign-extended word,
/// as the old body re-read it with `lw`.
pub fn irradiance_ref_get_entry(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let field = read_name_field(c, this);
    let index = if field[1] == RESOLVED_KEY {
        sx(field[0])
    } else if field[0] & 0xff == 0 {
        c.lw(gp_low(c).wrapping_add(GP_DEFAULT_IRRADIANCE))
    } else {
        let handle = irradiance_find_index_named(c, Addr(IRRADIANCE_TABLE), name_bytes(field));
        set_name_field(c, this, [handle, RESOLVED_KEY]);
        sx(handle)
    };
    let table = sx(IRRADIANCE_TABLE);
    call_full(c, IRRADIANCE_GET_ENTRY, [table, index, 0, 0, 0, 0, 0, 0])
}

// --- WorldPainter_GetWeather08/10/18/38/48/50/40/58/60. ----------------------------------------

/// `float WorldPainter_GetWeather08(int view)`: 0 while weather is off; else `*weather08 *
/// (1.0 - fade)`.
pub fn world_painter_get_weather08(c: &mut Cpu, view: u32) -> FpuF32 {
    if weather_off(c) {
        return FpuF32::ZERO;
    }
    weather_faded(c, view, |d| d.snow_intensity)
}

/// `float WorldPainter_GetWeather10(int view)`: weather slot 0x160.
pub fn world_painter_get_weather10(c: &mut Cpu, view: u32) -> FpuF32 {
    weather_value(c, view, |d| d.flake_size)
}

/// `float WorldPainter_GetWeather18(int view)`: `*weather18 * (1.0 - fade)`.
pub fn world_painter_get_weather18(c: &mut Cpu, view: u32) -> FpuF32 {
    weather_faded(c, view, |d| d.wind_intensity)
}

/// `float WorldPainter_GetWeather38(int view)`: weather slot 0x188.
pub fn world_painter_get_weather38(c: &mut Cpu, view: u32) -> FpuF32 {
    weather_value(c, view, |d| d.snow_flurries)
}

/// `float WorldPainter_GetWeather48(int view)`: 0 while weather is off; else weather slot 0x198.
pub fn world_painter_get_weather48(c: &mut Cpu, view: u32) -> FpuF32 {
    if weather_off(c) {
        return FpuF32::ZERO;
    }
    weather_value(c, view, |d| d.fluff_intensity)
}

/// `float WorldPainter_GetWeather50(int view)`: weather slot 0x1a0.
pub fn world_painter_get_weather50(c: &mut Cpu, view: u32) -> FpuF32 {
    weather_value(c, view, |d| d.fluff_wind_intensity)
}

/// `float WorldPainter_GetWeather40(int view)`: weather slot 0x190.
pub fn world_painter_get_weather40(c: &mut Cpu, view: u32) -> FpuF32 {
    weather_value(c, view, |d| d.snow_gravity)
}

/// `float WorldPainter_GetWeather58(int view)`: weather slot 0x1a8.
pub fn world_painter_get_weather58(c: &mut Cpu, view: u32) -> FpuF32 {
    weather_value(c, view, |d| d.lightning_chance)
}

/// `float WorldPainter_GetWeather60(int view)`: weather slot 0x1b0.
pub fn world_painter_get_weather60(c: &mut Cpu, view: u32) -> FpuF32 {
    weather_value(c, view, |d| d.flake_colour_a)
}

// --- Adapters. --------------------------------------------------------------------------------

fn done_f0(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        done_value(c, ra, v);
    }
}

fn done_value(c: &mut Cpu, ra: u64, v: FpuF32) {
    set_fret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_world_painter_sun_flare_intensity(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_sun_flare_intensity(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_irradiance_get_override(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = irradiance_get_override(c);
    done_u64(c, ra, r);
}

fn a_world_painter_get_irradiance0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_irradiance0(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_world_painter_get_irradiance1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_irradiance1(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_world_painter_get_irradiance2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_irradiance2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_world_painter_get_weather30(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather30(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_sun_elevation(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_elevation(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_sun_azimuth(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_azimuth(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_sun_red(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_red(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_sun_green(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_green(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_sun_blue(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_blue(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_sun_intensity(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_intensity(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_sun_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_size(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_compute_colour_factor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_compute_colour_factor(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_irradiance_ref_get_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = irradiance_ref_get_entry(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_world_painter_get_weather08(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather08(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_weather10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather10(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_weather18(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather18(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_weather38(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather38(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_weather48(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather48(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_weather50(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather50(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_weather40(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather40(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_weather58(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather58(c, arg(c, 0));
    done_value(c, ra, r);
}

fn a_world_painter_get_weather60(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather60(c, arg(c, 0));
    done_value(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_e268,
        a_world_painter_sun_flare_intensity,
        "WorldPainter_GetSunFlareIntensity",
    ),
    (
        0x002e_e2f8,
        a_irradiance_get_override,
        "Irradiance_GetOverride",
    ),
    (
        0x002e_e318,
        a_world_painter_get_irradiance0,
        "WorldPainter_GetIrradiance0",
    ),
    (
        0x002e_e340,
        a_world_painter_get_irradiance1,
        "WorldPainter_GetIrradiance1",
    ),
    (
        0x002e_e368,
        a_world_painter_get_irradiance2,
        "WorldPainter_GetIrradiance2",
    ),
    (
        0x002e_e6f0,
        a_world_painter_get_weather30,
        "WorldPainter_GetWeather30",
    ),
    (
        0x002e_e070,
        a_world_painter_get_sun_elevation,
        "WorldPainter_GetSunElevation",
    ),
    (
        0x002e_e0b8,
        a_world_painter_get_sun_azimuth,
        "WorldPainter_GetSunAzimuth",
    ),
    (
        0x002e_e100,
        a_world_painter_get_sun_red,
        "WorldPainter_GetSunRed",
    ),
    (
        0x002e_e148,
        a_world_painter_get_sun_green,
        "WorldPainter_GetSunGreen",
    ),
    (
        0x002e_e190,
        a_world_painter_get_sun_blue,
        "WorldPainter_GetSunBlue",
    ),
    (
        0x002e_e1d8,
        a_world_painter_get_sun_intensity,
        "WorldPainter_GetSunIntensity",
    ),
    (
        0x002e_e2b0,
        a_world_painter_get_sun_size,
        "WorldPainter_GetSunSize",
    ),
    (
        0x002e_df00,
        a_world_painter_compute_colour_factor,
        "WorldPainter_ComputeColourFactor",
    ),
    (
        0x002e_e010,
        a_irradiance_ref_get_entry,
        "IrradianceRef_GetEntry",
    ),
    (
        0x002e_e448,
        a_world_painter_get_weather08,
        "WorldPainter_GetWeather08",
    ),
    (
        0x002e_e4c0,
        a_world_painter_get_weather10,
        "WorldPainter_GetWeather10",
    ),
    (
        0x002e_e508,
        a_world_painter_get_weather18,
        "WorldPainter_GetWeather18",
    ),
    (
        0x002e_e5b8,
        a_world_painter_get_weather38,
        "WorldPainter_GetWeather38",
    ),
    (
        0x002e_e600,
        a_world_painter_get_weather48,
        "WorldPainter_GetWeather48",
    ),
    (
        0x002e_e660,
        a_world_painter_get_weather50,
        "WorldPainter_GetWeather50",
    ),
    (
        0x002e_e6a8,
        a_world_painter_get_weather40,
        "WorldPainter_GetWeather40",
    ),
    (
        0x002e_e738,
        a_world_painter_get_weather58,
        "WorldPainter_GetWeather58",
    ),
    (
        0x002e_e780,
        a_world_painter_get_weather60,
        "WorldPainter_GetWeather60",
    ),
    (
        0x002e_db20,
        a_world_painter_sample_surface_colours,
        "WorldPainter_SampleSurfaceColours",
    ),
];

fn a_world_painter_sample_surface_colours(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, scale, ratio) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let (u, v) = (farg(c, 0), farg(c, 1));
    if world_painter_sample_surface_colours(c, this, scale, ratio, u, v).is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// Authored adapters, installed by tests only (address, adapter, name).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;
    use ssx3_game_base::world_painter::{WpLighting, adopt_query};

    const SS_GP_TABLES: u32 = 0x16c8;
    const SS_MATERIAL_INDEX: u32 = 0x156;
    const SS_SURFACE_INDEX: u32 = 0x155;
    const SS_SURFACE_KIND: u32 = 0x24;
    const SS_MATERIAL_KIND: u32 = 0x3f0;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `lensfx_2`).
    const GATE: u32 = DATA + 0x3ed0;
    const MAGIC: u32 = 0x5e27_0025;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const RESULT: u32 = DATA + 0x174_0000;
    const CFG: u32 = DATA + 0x174_0100;
    const JOURNAL: u32 = DATA + 0x174_0200;
    const HOLDER: u32 = DATA + 0x174_2000;
    const OBJ: u32 = DATA + 0x174_3000;
    const VT: u32 = DATA + 0x174_4000;
    /// Object field: the vtable pointer.
    const OBJ_VTABLE: u32 = 0x4;
    const COLOUR: u32 = DATA + 0x174_5000;
    const REF: u32 = DATA + 0x174_6000;

    /// The offset the fixture's getter adds to its receiver (the real getters return `this + off`).
    const CFG_GETTER_OFF: u32 = 0x04;
    const CFG_NAME0_RET: u32 = 0x10;
    const CFG_NAME1_RET: u32 = 0x18;
    const CFG_NAME2_RET: u32 = 0x20;
    const CFG_ENTRY_RET: u32 = 0x40;
    const CFG_LOG_XOR: u32 = 0x50;
    const CFG_EXP_XOR: u32 = 0x54;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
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

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at.wrapping_add(4 * i), 0);
        }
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

    fn edge_word(seed: u32, r: &mut Rng) -> u32 {
        match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x8000_0000,
            4 => 0x7fff_ffff,
            5 => r.next_u32(),
            6 => r.edge_f32(),
            _ => seed.wrapping_mul(0x9e37_79b9),
        }
    }

    fn journal(c: &mut Cpu, vals: &[u64]) {
        let n = c.bus.read32(JOURNAL);
        let at = JOURNAL + 0x20 + n * 0x20;
        for (i, v) in vals.iter().take(4).enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
        c.bus.write32(JOURNAL, n + 1);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_irradiance_ref_get_entry(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_irradiance_ref_get_entry),
                ssx3_ee::s09::f_002ee010__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_ENTRY_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_name(c: &mut Cpu, off: u32) {
        journal(c, &[c.g[A0][0]]);
        c.g[V0][0] = c.bus.read64(CFG + off);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_painter_get_irradiance_name0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_painter_get_irradiance_name0),
                ssx3_ee::s09::f_002ef0e8__generated,
            );
        }
        fake_name(c, CFG_NAME0_RET);
    }

    fn fake_world_painter_get_irradiance_name1(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_painter_get_irradiance_name1),
                ssx3_ee::s09::f_002ef140__generated,
            );
        }
        fake_name(c, CFG_NAME1_RET);
    }

    fn fake_world_painter_get_irradiance_name2(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_painter_get_irradiance_name2),
                ssx3_ee::s09::f_002ef198__generated,
            );
        }
        fake_name(c, CFG_NAME2_RET);
    }

    fn fake_irradiance_get_entry(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_irradiance_get_entry),
                ssx3_ee::s12::f_0038abf8__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_ENTRY_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_logf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_logf), ssx3_ee::s15::f_0040da10__generated);
        }
        c.f[0] = c.f[12] ^ c.bus.read32(CFG + CFG_LOG_XOR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_expf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_expf), ssx3_ee::s15::f_0040d758__generated);
        }
        c.f[0] = c.f[12] ^ c.bus.read32(CFG + CFG_EXP_XOR);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EE010),
                fake_irradiance_ref_get_entry,
                prev_cell(fake_irradiance_ref_get_entry),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EF0E8),
                fake_world_painter_get_irradiance_name0,
                prev_cell(fake_world_painter_get_irradiance_name0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EF140),
                fake_world_painter_get_irradiance_name1,
                prev_cell(fake_world_painter_get_irradiance_name1),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EF198),
                fake_world_painter_get_irradiance_name2,
                prev_cell(fake_world_painter_get_irradiance_name2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038ABF8),
                fake_irradiance_get_entry,
                prev_cell(fake_irradiance_get_entry),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040DA10),
                fake_logf,
                prev_cell(fake_logf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040D758),
                fake_expf,
                prev_cell(fake_expf),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn vt_miss(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
    }

    /// The fixture's getter: the real ones return `this + offset` of their kind with no receiver
    /// adjustment. The typed side does not call it, so the call is left out of the comparison.
    fn getter_map(c: &mut Cpu, args: &[u64; 7]) -> fakes::Map {
        if args[0] as u32 == fakes::FAKE {
            let this = args[1] as u32;
            let off = c.bus.read32(CFG + CFG_GETTER_OFF);
            return fakes::Map::Drop(sx(this.wrapping_add(off)));
        }
        fakes::Map::Keep
    }

    /// The query data kind a getter reads.
    #[derive(Clone, Copy)]
    enum Data {
        Sun,
        Weather,
    }

    /// The old body runs on the block: a live typed object (the data, the query) is written back
    /// first.
    fn released(c: &mut Cpu, old: fn(&mut Cpu)) {
        c.release_object(OBJ);
        c.release_object(HOLDER);
        old(c);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        clear(c, CFG, 0x100 / 4);
        clear(c, JOURNAL, 0x200 / 4);
        arm(c);
        c.hooks.miss = vt_miss;
        r
    }

    /// A getter's fixture: the view's holder (the query) points at the data object, whose vtable
    /// slot `vt_off` is the fixture's getter (no receiver adjustment). Half of the seeds adopt the
    /// object, then write other words into its block: the typed side must read the object, not the
    /// block. Independently, half of the seeds adopt the query and write another `m_data` into its
    /// block: the typed side must follow the query's typed `data`.
    fn setup_getter(c: &mut Cpu, seed: u32, entry: u32, data: Data, vt_off: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        let view = (seed % 8) as u32;
        let slot = PAINTERS.wrapping_add(view.wrapping_mul(PAINTER_STRIDE));
        let (field, first_slot, size) = match data {
            Data::Sun => (WP_FIELD_SUN, 27, WpSun::SIZE),
            Data::Weather => (WP_FIELD_WEATHER, 43, WpWeather::SIZE),
        };
        put32(c, CFG + CFG_GETTER_OFF, (vt_off / 8 - first_slot) * 8 + 8);
        for k in 0..size / 4 {
            put32(c, OBJ + 4 * k, r.edge_f32());
        }
        put32(c, slot + field, HOLDER);
        put32(c, HOLDER, OBJ);
        put32(c, OBJ + OBJ_VTABLE, VT);
        fill(c, &mut r, VT, 0x200 / 4);
        put16(c, VT.wrapping_add(vt_off), 0);
        put32(c, VT.wrapping_add(vt_off + 4), fakes::FAKE);
        put32(c, slot + WP_FADE, r.edge_f32());
        if seed % 2 == 1 {
            match data {
                Data::Sun => {
                    c.object::<WpSun>(OBJ);
                }
                Data::Weather => {
                    c.object::<WpWeather>(OBJ);
                }
            }
            for k in 2..size / 4 {
                put32(c, OBJ + 4 * k, r.edge_f32());
            }
        }
        if (seed / 2) % 2 == 1 {
            adopt_query(c, HOLDER);
            put32(c, HOLDER, OBJ ^ 0x40);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | view as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
        r
    }

    fn setup_irradiance_wrapper(c: &mut Cpu, seed: u32, entry: u32, name_ret_off: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        put64(
            c,
            CFG + name_ret_off,
            high_bits(&mut r, seed) | r.next_u32() as u64,
        );
        put64(c, CFG + CFG_ENTRY_RET, full64(&mut r));
        c.g[A0][0] = high_bits(&mut r, seed) | u64::from(seed % 6);
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
        r
    }

    macro_rules! pair_f0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let f = c.f[0];
                c.bus.write32(RESULT, f);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let f = c.f[0];
                c.bus.write32(RESULT, f);
            }
        };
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

    // --- WorldPainter_GetSunFlareIntensity. ----------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed object holding other words than its
    // block, edge float bits. The old body's virtual getter call is dropped from the comparison.

    pair_f0!(
        old_sun_flare_intensity,
        new_sun_flare_intensity,
        |c| released(c, ssx3_ee::s09::f_002ee268__generated),
        a_world_painter_sun_flare_intensity
    );

    #[test]
    fn world_painter_sun_flare_intensity_boundary() {
        fakes::boundary_mapped(
            old_sun_flare_intensity,
            new_sun_flare_intensity,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e268, Data::Sun, 0x110);
            },
            getter_map,
            &[],
        );
    }

    // --- Irradiance_GetOverride. ---------------------------------------------------------------
    // Branches: none; gp edge values (including gp + 0x24c0 wrapping negative), whole 64-bit a0
    // sign-extended and journaled by the fake, whole 64-bit v0 marker preserved.

    pair_u64!(
        old_irradiance_get_override,
        new_irradiance_get_override,
        ssx3_ee::s09::f_002ee2f8__generated,
        a_irradiance_get_override
    );

    #[test]
    fn irradiance_get_override_boundary() {
        fakes::boundary(
            old_irradiance_get_override,
            new_irradiance_get_override,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_e2f8);
                let gp = match seed % 4 {
                    0 => GAME_GP,
                    1 => 0x7fff_dc00,
                    2 => 0,
                    _ => r.next_u32(),
                };
                c.g[GP][0] = sx(gp);
                put64(c, CFG + CFG_ENTRY_RET, full64(&mut r));
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- WorldPainter_GetIrradiance0/1/2. ------------------------------------------------------
    // Branches: none; the name getter returns a whole 64-bit pointer (with varied high bits and
    // ignored incoming lanes), forwarded whole to IrradianceRef_GetEntry whose whole v0 is
    // returned. The fake journals the whole forwarded a0.

    pair_u64!(
        old_get_irradiance0,
        new_get_irradiance0,
        ssx3_ee::s09::f_002ee318__generated,
        a_world_painter_get_irradiance0
    );

    #[test]
    fn world_painter_get_irradiance0_boundary() {
        fakes::boundary(old_get_irradiance0, new_get_irradiance0, 48, &|c, seed| {
            setup_irradiance_wrapper(c, seed, 0x002e_e318, CFG_NAME0_RET);
        });
    }

    pair_u64!(
        old_get_irradiance1,
        new_get_irradiance1,
        ssx3_ee::s09::f_002ee340__generated,
        a_world_painter_get_irradiance1
    );

    #[test]
    fn world_painter_get_irradiance1_boundary() {
        fakes::boundary(old_get_irradiance1, new_get_irradiance1, 48, &|c, seed| {
            setup_irradiance_wrapper(c, seed, 0x002e_e340, CFG_NAME1_RET);
        });
    }

    pair_u64!(
        old_get_irradiance2,
        new_get_irradiance2,
        ssx3_ee::s09::f_002ee368__generated,
        a_world_painter_get_irradiance2
    );

    #[test]
    fn world_painter_get_irradiance2_boundary() {
        fakes::boundary(old_get_irradiance2, new_get_irradiance2, 48, &|c, seed| {
            setup_irradiance_wrapper(c, seed, 0x002e_e368, CFG_NAME2_RET);
        });
    }

    // --- WorldPainter_GetWeather30. ------------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_weather30,
        new_weather30,
        |c| released(c, ssx3_ee::s09::f_002ee6f0__generated),
        a_world_painter_get_weather30
    );

    #[test]
    fn world_painter_get_weather30_boundary() {
        fakes::boundary_mapped(
            old_weather30,
            new_weather30,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e6f0, Data::Weather, 0x180);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetSunElevation. ---------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_sun_elevation,
        new_sun_elevation,
        |c| released(c, ssx3_ee::s09::f_002ee070__generated),
        a_world_painter_get_sun_elevation
    );

    #[test]
    fn world_painter_get_sun_elevation_boundary() {
        fakes::boundary_mapped(
            old_sun_elevation,
            new_sun_elevation,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e070, Data::Sun, 0xd8);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetSunAzimuth. -----------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_sun_azimuth,
        new_sun_azimuth,
        |c| released(c, ssx3_ee::s09::f_002ee0b8__generated),
        a_world_painter_get_sun_azimuth
    );

    #[test]
    fn world_painter_get_sun_azimuth_boundary() {
        fakes::boundary_mapped(
            old_sun_azimuth,
            new_sun_azimuth,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e0b8, Data::Sun, 0xe0);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetSunRed. ---------------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_sun_red,
        new_sun_red,
        |c| released(c, ssx3_ee::s09::f_002ee100__generated),
        a_world_painter_get_sun_red
    );

    #[test]
    fn world_painter_get_sun_red_boundary() {
        fakes::boundary_mapped(
            old_sun_red,
            new_sun_red,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e100, Data::Sun, 0xe8);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetSunGreen. -------------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_sun_green,
        new_sun_green,
        |c| released(c, ssx3_ee::s09::f_002ee148__generated),
        a_world_painter_get_sun_green
    );

    #[test]
    fn world_painter_get_sun_green_boundary() {
        fakes::boundary_mapped(
            old_sun_green,
            new_sun_green,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e148, Data::Sun, 0xf0);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetSunBlue. --------------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_sun_blue,
        new_sun_blue,
        |c| released(c, ssx3_ee::s09::f_002ee190__generated),
        a_world_painter_get_sun_blue
    );

    #[test]
    fn world_painter_get_sun_blue_boundary() {
        fakes::boundary_mapped(
            old_sun_blue,
            new_sun_blue,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e190, Data::Sun, 0xf8);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetSunIntensity. ---------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_sun_intensity,
        new_sun_intensity,
        |c| released(c, ssx3_ee::s09::f_002ee1d8__generated),
        a_world_painter_get_sun_intensity
    );

    #[test]
    fn world_painter_get_sun_intensity_boundary() {
        fakes::boundary_mapped(
            old_sun_intensity,
            new_sun_intensity,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e1d8, Data::Sun, 0x100);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetSunSize. --------------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_sun_size,
        new_sun_size,
        |c| released(c, ssx3_ee::s09::f_002ee2b0__generated),
        a_world_painter_get_sun_size
    );

    #[test]
    fn world_painter_get_sun_size_boundary() {
        fakes::boundary_mapped(
            old_sun_size,
            new_sun_size,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e2b0, Data::Sun, 0x118);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_ComputeColourFactor. -----------------------------------------------------
    // Branches: luminance <= 0.1 (dark, result 0), 0.45 <= luminance (bright, result 1), and the
    // gamma curve between them with all three clamp outcomes: expf result in [0, 1] (min),
    // > 1 (min to 1) and negative (0). The gp literals are the real `.lit4` words; the fake logf
    // and expf results depend on their f12 argument (plus a mantissa-only log xor and the
    // exponent/sign exp xor), so a wrong argument or operation order changes the result.

    pair_f0!(
        old_compute_colour_factor,
        new_compute_colour_factor,
        ssx3_ee::s09::f_002edf00__generated,
        a_world_painter_compute_colour_factor
    );

    #[test]
    fn world_painter_compute_colour_factor_boundary() {
        fakes::boundary(
            old_compute_colour_factor,
            new_compute_colour_factor,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_df00);
                for (off, bits) in [
                    (GP_WEIGHT_R, 0x3e99_1687u32),
                    (GP_WEIGHT_G, 0x3f16_45a2),
                    (GP_WEIGHT_B, 0x3de9_78d5),
                    (GP_COLOUR_LOW, 0x3dcc_cccd),
                    (GP_COLOUR_HIGH, 0x3ee6_6666),
                    (GP_GAMMA_DENOM, 0x3eb3_3333),
                    (GP_GAMMA_SCALE, 0x3f19_a14e),
                ] {
                    put32(c, GAME_GP.wrapping_sub(off), bits);
                }
                let (cr, cg, cb) = match seed % 8 {
                    0 => (0.0f32, 0.0f32, 0.0f32),
                    1 => (0.05, 0.02, 0.01),
                    2 => (1.0, 1.0, 1.0),
                    3 => (0.8, 0.5, 0.4),
                    4 => (0.3, 0.3, 0.3),
                    5 => (0.5, 0.2, 0.1),
                    6 => (0.2, 0.4, 0.6),
                    _ => (0.4, 0.1, 0.2),
                };
                put32(c, COLOUR, r.next_u32());
                put32(c, COLOUR + 4, cr.to_bits());
                put32(c, COLOUR + 8, cg.to_bits());
                put32(c, COLOUR + 0xc, cb.to_bits());
                let exp_xor = match (seed / 8) % 3 {
                    0 => 0u32,
                    1 => 0x8000_0000,
                    _ => 0x4000_0000,
                };
                let log_xor = ((seed / 24) % 4) * 0x0012_3456;
                put32(c, CFG + CFG_LOG_XOR, log_xor);
                put32(c, CFG + CFG_EXP_XOR, exp_xor);
                c.g[A0][0] = high_bits(&mut r, seed) | COLOUR as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- IrradianceRef_GetEntry. ---------------------------------------------------------------
    // Branches: resolved key 0x123400 (stored index, no resolve); unresolved with first byte zero
    // (default index from gp + 0x12d4, with nonzero later name bytes); unresolved with nonzero
    // first byte (1, 0x80, 0xff, 0x42): the old body calls the real `IrradianceRef_Resolve` port
    // (its `Irradiance_FindIndex` and `strcmp` calls are dropped from the old side's log; the typed
    // side runs the name core) and re-reads the index it stored. The irradiance database at
    // 0x5047f8 holds 0, 1, 3, 4 or -1 names, NUL-terminated within their eight bytes (junk after
    // the NUL on odd seeds), with the reference's name at each position or nowhere (index 0).
    // Index/default words cover 0, +-1, sign-bit words and random values; the whole v0 marker
    // from Irradiance_GetEntry is returned. A third of the seeds place the reference in a live
    // `WpLighting` name field (each of the eight) and then write other words into its block: the
    // typed side must read and write the typed field.

    pair_u64!(
        old_get_entry,
        new_get_entry,
        ssx3_ee::s09::f_002ee010__generated,
        a_irradiance_ref_get_entry
    );

    /// The resolver the typed side folds into the name core.
    const IRRADIANCE_REF_RESOLVE: u32 = 0x002e_dfd0;
    const IRRADIANCE_FIND_INDEX: u32 = 0x0038_ac50;
    const STRCMP: u32 = 0x0041_65a8;
    /// The database's eight-byte names and the `WpLighting` block of the typed seeds.
    const DB_NAMES: u32 = DATA + 0x174_7000;
    const LIGHTING: u32 = DATA + 0x174_8000;

    fn drop_resolve(_: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            IRRADIANCE_REF_RESOLVE | IRRADIANCE_FIND_INDEX | STRCMP => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn irradiance_ref_get_entry_boundary() {
        fakes::boundary_mapped(
            old_get_entry,
            new_get_entry,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_e010);
                let typed = seed % 9 >= 6;
                let refp = if typed {
                    LIGHTING + 0x08 + 8 * (seed % 8)
                } else {
                    REF
                };
                let index = edge_word(seed, &mut r);
                let default = index ^ 0x5a5a_0001;
                put32(c, GAME_GP.wrapping_add(GP_DEFAULT_IRRADIANCE), default);
                put64(c, CFG + CFG_ENTRY_RET, full64(&mut r));
                fill(c, &mut r, refp, 0x10 / 4);
                match seed % 3 {
                    0 => {
                        put32(c, refp + REF_KEY, RESOLVED_KEY);
                        put32(c, refp + REF_INDEX, index);
                    }
                    1 => {
                        put32(c, refp + REF_KEY, RESOLVED_KEY ^ 1);
                        put32(c, refp + REF_INDEX, index);
                        put8(c, refp, 0);
                        put8(c, refp + 1, 0x7f);
                    }
                    _ => {
                        // The key word's low byte is zero: the name ends within its eight bytes.
                        put32(c, refp + REF_KEY, RESOLVED_KEY ^ 0x8000_0000);
                        put32(c, refp + REF_INDEX, index);
                        let first = [1u8, 0x80, 0xff, 0x42][((seed / 3) % 4) as usize];
                        put8(c, refp, first);
                    }
                }
                // The irradiance database the resolver searches.
                let count = [0u32, 1, 3, 4, u32::MAX][((seed / 5) % 5) as usize];
                put32(c, IRRADIANCE_TABLE + 4, count);
                put32(c, IRRADIANCE_TABLE + 0xc, DB_NAMES);
                let mut key = [0u8; 8];
                key.copy_from_slice(&c.bus.read_bytes(refp, 8));
                let hit = ((seed / 7) % 5) as usize;
                for i in 0..4usize {
                    let mut name = [0u8; 8];
                    let len = 1 + (r.next_u32() % 6) as usize;
                    for b in name[..len].iter_mut() {
                        *b = b'a' + (r.next_u32() % 3) as u8;
                    }
                    if i == hit {
                        name = key;
                    }
                    let end = name.iter().position(|&b| b == 0).unwrap_or(7);
                    if seed % 2 == 1 {
                        for b in name[end + 1..].iter_mut() {
                            *b = b'z';
                        }
                    }
                    c.bus.write_bytes(DB_NAMES + 8 * i as u32, &name);
                }
                if typed {
                    c.note_block(LIGHTING, WpLighting::SIZE);
                    c.object::<WpLighting>(LIGHTING);
                    put32(c, refp, r.next_u32());
                    put32(c, refp + 4, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | refp as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            drop_resolve,
            &[],
        );
    }

    // --- WorldPainter_GetWeather08. ------------------------------------------------------------
    // Branches: gp+0xa70 nonzero (1, 0xffffffff) returns 0 with no call; zero calls weather slot
    // 0x158 and returns *pointer * (1 - fade), with the fake mutating the slot fade during the
    // call so the fade must be read afterwards.

    pair_f0!(
        old_weather08,
        new_weather08,
        |c| released(c, ssx3_ee::s09::f_002ee448__generated),
        a_world_painter_get_weather08
    );

    #[test]
    fn world_painter_get_weather08_boundary() {
        fakes::boundary_mapped(
            old_weather08,
            new_weather08,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e448, Data::Weather, 0x158);
                let value = match seed % 8 {
                    0 => 1,
                    4 => 0xffff_ffff,
                    _ => 0,
                };
                put32(c, GAME_GP.wrapping_add(GP_WEATHER_DISABLED), value);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetWeather10. ------------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_weather10,
        new_weather10,
        |c| released(c, ssx3_ee::s09::f_002ee4c0__generated),
        a_world_painter_get_weather10
    );

    #[test]
    fn world_painter_get_weather10_boundary() {
        fakes::boundary_mapped(
            old_weather10,
            new_weather10,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e4c0, Data::Weather, 0x160);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetWeather18. ------------------------------------------------------------
    // Branches: none; returns the weather value * (1 - fade); half of the seeds with a live typed
    // weather object holding other words than its block.

    pair_f0!(
        old_weather18,
        new_weather18,
        |c| released(c, ssx3_ee::s09::f_002ee508__generated),
        a_world_painter_get_weather18
    );

    #[test]
    fn world_painter_get_weather18_boundary() {
        fakes::boundary_mapped(
            old_weather18,
            new_weather18,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e508, Data::Weather, 0x168);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetWeather38. ------------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_weather38,
        new_weather38,
        |c| released(c, ssx3_ee::s09::f_002ee5b8__generated),
        a_world_painter_get_weather38
    );

    #[test]
    fn world_painter_get_weather38_boundary() {
        fakes::boundary_mapped(
            old_weather38,
            new_weather38,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e5b8, Data::Weather, 0x188);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetWeather48. ------------------------------------------------------------
    // Branches: gp+0xa70 nonzero (1, 0xffffffff) returns 0 with no call; zero calls weather slot
    // 0x198 and returns the pointed float.

    pair_f0!(
        old_weather48,
        new_weather48,
        |c| released(c, ssx3_ee::s09::f_002ee600__generated),
        a_world_painter_get_weather48
    );

    #[test]
    fn world_painter_get_weather48_boundary() {
        fakes::boundary_mapped(
            old_weather48,
            new_weather48,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e600, Data::Weather, 0x198);
                let value = match seed % 8 {
                    0 => 1,
                    4 => 0xffff_ffff,
                    _ => 0,
                };
                put32(c, GAME_GP.wrapping_add(GP_WEATHER_DISABLED), value);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetWeather50. ------------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_weather50,
        new_weather50,
        |c| released(c, ssx3_ee::s09::f_002ee660__generated),
        a_world_painter_get_weather50
    );

    #[test]
    fn world_painter_get_weather50_boundary() {
        fakes::boundary_mapped(
            old_weather50,
            new_weather50,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e660, Data::Weather, 0x1a0);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetWeather40. ------------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_weather40,
        new_weather40,
        |c| released(c, ssx3_ee::s09::f_002ee6a8__generated),
        a_world_painter_get_weather40
    );

    #[test]
    fn world_painter_get_weather40_boundary() {
        fakes::boundary_mapped(
            old_weather40,
            new_weather40,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e6a8, Data::Weather, 0x190);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetWeather58. ------------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_weather58,
        new_weather58,
        |c| released(c, ssx3_ee::s09::f_002ee738__generated),
        a_world_painter_get_weather58
    );

    #[test]
    fn world_painter_get_weather58_boundary() {
        fakes::boundary_mapped(
            old_weather58,
            new_weather58,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e738, Data::Weather, 0x1a8);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_GetWeather60. ------------------------------------------------------------
    // Branches: none; views 0..7, odd seeds with a live typed
    // object holding other words than its block, edge float bits.

    pair_f0!(
        old_weather60,
        new_weather60,
        |c| released(c, ssx3_ee::s09::f_002ee780__generated),
        a_world_painter_get_weather60
    );

    #[test]
    fn world_painter_get_weather60_boundary() {
        fakes::boundary_mapped(
            old_weather60,
            new_weather60,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e780, Data::Weather, 0x1b0);
            },
            getter_map,
            &[],
        );
    }

    // --- WorldPainter_SampleSurfaceColours. ----------------------------------------------------
    // Branches: null painter (seed % 16 == 0); negative material, wrong surface kind and wrong
    // material kind (gate 0..2 of 8); layer kinds 5, 1, 5, 1, none and 7 per layer (rect and quad
    // sampled up to three times, later layers override); (u, v) edge values and below/inside/above
    // the clamp; scale/ratio outputs word-aligned at offset 0, 4 or 8. The sampler fake writes a
    // call-index-dependent 16-byte colour through `a0`. Not reached: a sampler that unwinds (the
    // deterministic fakes never unwind).

    const SS_THIS: u32 = DATA + 0x175_0000;
    const SS_TABLES: u32 = DATA + 0x175_1000;
    const SS_BASE: u32 = DATA + 0x175_2000;
    const SS_SAMPLER_OBJ: u32 = DATA + 0x175_4000;
    const SS_SCALE: u32 = DATA + 0x175_6000;
    const SS_RATIO: u32 = DATA + 0x175_6100;

    fn sample_miss(c: &mut Cpu, target: u32) {
        let out = c.g[A0][0] as u32;
        fakes::fake_call(c, target);
        if target == fakes::FAKE {
            let h = c.g[ssx3_ee_rt::cpu::reg::V1][0];
            for k in 0..4u32 {
                let m = fakes::mix(h ^ (u64::from(k) << 56));
                let bits = if m % 8 == 0 {
                    (m >> 8) as u32
                } else {
                    (((m >> 8) as u32 % 8192) as f32 / 1024.0 - 4.0).to_bits()
                };
                c.bus.write32(out.wrapping_add(4 * k), bits);
            }
        }
    }

    fn old_sample_surface_colours(c: &mut Cpu) {
        ssx3_ee::s09::f_002edb20__generated(c);
    }

    fn setup_sample_surface_colours(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x2edb20, 0);
        c.hooks.miss = sample_miss;
        c.pc = 0x002e_db20;
        let gp_at = |off: u32| (GAME_GP).wrapping_add(off);
        c.bus.write32(gp_at(SS_GP_TABLES), SS_TABLES);
        c.bus.write32(SS_TABLES, SS_BASE);
        hold_live::<World>(c, SS_TABLES);
        let surface = r.next_u32() % 4;
        let material = r.next_u32() % 4;
        c.bus.write8(SS_THIS + SS_SURFACE_INDEX, surface as u8);
        let gate = r.next_u32() % 8;
        let index = if gate == 0 {
            0x8000 | material
        } else {
            material
        };
        c.bus.write16(SS_THIS + SS_MATERIAL_INDEX, index as u16);
        for k in 0..4 {
            c.bus.write32(SS_BASE + 8 * k + SS_SURFACE_KIND, 6);
            c.bus.write32(SS_BASE + 0x18 * k + SS_MATERIAL_KIND, 3);
        }
        if gate == 1 {
            c.bus.write32(SS_BASE + 8 * surface + SS_SURFACE_KIND, 7);
        }
        if gate == 2 {
            c.bus
                .write32(SS_BASE + 0x18 * material + SS_MATERIAL_KIND, 2);
        }
        let mut kinds = r.next_u32() & !0x1ff;
        for i in 0..3 {
            let k = [5u32, 1, 5, 1, 0, 7][(r.next_u32() % 6) as usize];
            kinds |= k << (3 * i);
        }
        c.bus.write32(SS_THIS + SS_LAYER_KINDS, kinds);
        for i in 0..3 {
            c.bus
                .write16(SS_THIS + SS_LAYER_IDS + 2 * i, r.next_u32() as u16);
        }
        for k in 0..12 {
            c.bus.write32(SS_THIS + SS_RECT + 4 * k, r.f32(64.0));
        }
        c.bus.write32(gp_at(SS_GP_SAMPLER), SS_SAMPLER_OBJ);
        let iface = fakes::vtable(c, &mut r, &[SS_SAMPLE_SLOT]);
        c.bus.write32(SS_SAMPLER_OBJ + SS_SAMPLER_IFACE, iface);
        for k in 0..4 {
            c.bus.write32(SS_WEIGHTS + 4 * k, r.f32(2.0));
        }
        let scale = SS_SCALE + 4 * (r.next_u32() % 3);
        let ratio = SS_RATIO + 4 * (r.next_u32() % 3);
        c.g[A0][0] = if seed % 16 == 0 { 0 } else { sx(SS_THIS) };
        c.g[A1][0] = sx(scale);
        c.g[A2][0] = sx(ratio);
        let uv = |r: &mut Rng| match r.next_u32() % 4 {
            0 => r.edge_f32(),
            _ => r.f32(1.5),
        };
        c.f[12] = uv(&mut r);
        c.f[13] = uv(&mut r);
    }

    #[test]
    fn world_painter_sample_surface_colours_boundary() {
        fakes::boundary(
            old_sample_surface_colours,
            a_world_painter_sample_surface_colours,
            160,
            &setup_sample_surface_colours,
        );
    }
}
