//! `lensfx_2` (visualfx): the world-painter view getters, irradiance lookups and colour factor
//! from `src/visualfx/lensfx.cpp` (cluster n27, list `list-n27-visualfx-lensfx-2`).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back across calls; the old register-level body stays in `ssx3-game`):
//!
//! - `WorldPainter_SampleSurfaceColours` (0x002edb20): its `0x110`-byte frame holds the 16-byte
//!   sampler output at `frame+0x20`, written through `a0` by the sampler object's virtual method
//!   (`gp-0x854` -> interface `+0x10d8`, slot `+0x1d0`, called at 0x2edc84/0x2edd78), copied
//!   into the A/B colour vectors at `frame+0`/`frame+0x10`, and read back by the body's
//!   arithmetic after the two-layer loop. Frontier: the 16-byte callee-written colour vector at
//!   `frame+0x20` (and its copies into `frame+0`/`frame+0x10`).
//!
//! The view tables (`D_004FA370`, `0xf0`-byte slots), the irradiance table/reference fields and
//! the gp-relative literals stay in guest RAM at their real addresses and layouts, reached
//! through the named offsets below. Calls into code that is still register-level
//! (`IrradianceRef_GetEntry`, `IrradianceRef_Resolve`, `Irradiance_GetEntry`, the irradiance
//! name getters, `logf`, `expf` and the virtual weather/sun slot targets) stay `call_full`/
//! `gcall` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies' (same-unit calls included). The whole 64-bit `a0` of
//! `IrradianceRef_GetEntry` is forwarded to `IrradianceRef_Resolve`, and the whole 64-bit `v0`
//! of the tail-called lookups and name getters is returned. Floats go through [`FpuF32`] in the
//! old operation order (the fade multiply, the colour-factor luminance/gamma curve and the PS2
//! total-order clamps). Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, and volatile FPU scratch
//! leftovers. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_fret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const IRRADIANCE_REF_GET_ENTRY_ADDR: u32 = 0x002e_e010;
const IRRADIANCE_REF_RESOLVE: u32 = 0x002e_dfd0;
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
/// Object field: the vtable pointer.
const OBJ_VTABLE: u32 = 0x4;
/// `gp + 0xa70`: non-zero while the weather lens effects are off.
const GP_WEATHER_DISABLED: u32 = 0xa70;
/// `gp + 0x24c0`: the global irradiance override reference.
const GP_IRRADIANCE_OVERRIDE: u32 = 0x24c0;
/// `gp + 0x12d4`: the default irradiance entry index.
const GP_DEFAULT_IRRADIANCE: u32 = 0x12d4;
/// `IrradianceRef` fields: resolved index (`+0`) and key (`+4`).
const REF_INDEX: u32 = 0x0;
const REF_KEY: u32 = 0x4;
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

/// Call the virtual method of `obj` whose `{delta, fn}` pair is at `vt_off` of the vtable
/// pointer at `obj + 4`, with `this = obj + delta`, and return the low word of `v0`.
fn virtual_call_ptr(c: &mut Cpu, obj: u32, vt_off: u32) -> R<u32> {
    let vt = c.lw(obj.wrapping_add(OBJ_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(vt_off)) as u32;
    let target = c.lw(vt.wrapping_add(vt_off + 4)) as u32;
    let this = sx(obj.wrapping_add(delta));
    call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(c.g[V0][0] as u32)
}

/// `*(virtual slot obj->vt + vt_off)` as a float pointer.
fn virtual_float_ptr(c: &mut Cpu, obj: u32, vt_off: u32) -> R<FpuF32> {
    let ptr = virtual_call_ptr(c, obj, vt_off)?;
    Ok(read_f(c, ptr))
}

/// `float*(slot[view].field -> *obj, virtual slot vt_off)`.
fn slot_float(c: &mut Cpu, view: u32, field: u32, vt_off: u32) -> R<FpuF32> {
    let slot = PAINTERS.wrapping_add(view.wrapping_mul(PAINTER_STRIDE));
    let holder = c.lw(slot.wrapping_add(field)) as u32;
    let obj = c.lw(holder) as u32;
    virtual_float_ptr(c, obj, vt_off)
}

/// `float*(weather slot) * (1.0 - slot.fade)`, reading the fade after the call.
fn weather_faded(c: &mut Cpu, view: u32, vt_off: u32) -> R<FpuF32> {
    let slot = PAINTERS.wrapping_add(view.wrapping_mul(PAINTER_STRIDE));
    let holder = c.lw(slot.wrapping_add(WP_FIELD_WEATHER)) as u32;
    let obj = c.lw(holder) as u32;
    let ptr = virtual_call_ptr(c, obj, vt_off)?;
    let fade = read_f(c, slot.wrapping_add(WP_FADE));
    let value = read_f(c, ptr);
    Ok(value * (FpuF32::ONE - fade))
}

fn weather_off(c: &mut Cpu) -> bool {
    c.lw(gp_low(c).wrapping_add(GP_WEATHER_DISABLED)) != 0
}

// --- WorldPainter_GetSunFlareIntensity (0x2ee268). --------------------------------------------

/// `float WorldPainter_GetSunFlareIntensity(int view)`: sun slot 34 on the view's sun object.
pub fn world_painter_sun_flare_intensity(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_SUN, 0x110)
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
pub fn world_painter_get_weather30(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_WEATHER, 0x180)
}

// --- WorldPainter_GetSun* (0x2ee070 .. 0x2ee2b0). ---------------------------------------------

/// `float WorldPainter_GetSunElevation(int view)`: sun slot 27.
pub fn world_painter_get_sun_elevation(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_SUN, 0xd8)
}

/// `float WorldPainter_GetSunAzimuth(int view)`: sun slot 28.
pub fn world_painter_get_sun_azimuth(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_SUN, 0xe0)
}

/// `float WorldPainter_GetSunRed(int view)`: sun slot 29.
pub fn world_painter_get_sun_red(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_SUN, 0xe8)
}

/// `float WorldPainter_GetSunGreen(int view)`: sun slot 30.
pub fn world_painter_get_sun_green(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_SUN, 0xf0)
}

/// `float WorldPainter_GetSunBlue(int view)`: sun slot 31.
pub fn world_painter_get_sun_blue(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_SUN, 0xf8)
}

/// `float WorldPainter_GetSunIntensity(int view)`: sun slot 32.
pub fn world_painter_get_sun_intensity(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_SUN, 0x100)
}

/// `float WorldPainter_GetSunSize(int view)`: sun slot 35.
pub fn world_painter_get_sun_size(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_SUN, 0x118)
}

// --- WorldPainter_SampleSurfaceColours (0x2edb20) is held out of `TYPED` (see module doc). ----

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
/// `gp + 0x12d4`; any other is resolved first (whole 64-bit `a0` forwarded) and its index
/// re-read. Then `Irradiance_GetEntry(table, index)`.
pub fn irradiance_ref_get_entry(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let key = c.lw(this.wrapping_add(REF_KEY));
    let index = if key == RESOLVED_KEY as u64 {
        c.lw(this.wrapping_add(REF_INDEX))
    } else {
        let first = c.lb(this);
        let default = c.lw(gp_low(c).wrapping_add(GP_DEFAULT_IRRADIANCE));
        if first == 0 {
            default
        } else {
            call_full(c, IRRADIANCE_REF_RESOLVE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
            c.lw(this.wrapping_add(REF_INDEX))
        }
    };
    let table = sx(IRRADIANCE_TABLE);
    call_full(c, IRRADIANCE_GET_ENTRY, [table, index, 0, 0, 0, 0, 0, 0])
}

// --- WorldPainter_GetWeather08/10/18/38/48/50/40/58/60. ----------------------------------------

/// `float WorldPainter_GetWeather08(int view)`: 0 while weather is off; else `*weather08 *
/// (1.0 - fade)`.
pub fn world_painter_get_weather08(c: &mut Cpu, view: u32) -> R<FpuF32> {
    if weather_off(c) {
        return Ok(FpuF32::ZERO);
    }
    weather_faded(c, view, 0x158)
}

/// `float WorldPainter_GetWeather10(int view)`: weather slot 0x160.
pub fn world_painter_get_weather10(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_WEATHER, 0x160)
}

/// `float WorldPainter_GetWeather18(int view)`: `*weather18 * (1.0 - fade)`.
pub fn world_painter_get_weather18(c: &mut Cpu, view: u32) -> R<FpuF32> {
    weather_faded(c, view, 0x168)
}

/// `float WorldPainter_GetWeather38(int view)`: weather slot 0x188.
pub fn world_painter_get_weather38(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_WEATHER, 0x188)
}

/// `float WorldPainter_GetWeather48(int view)`: 0 while weather is off; else weather slot 0x198.
pub fn world_painter_get_weather48(c: &mut Cpu, view: u32) -> R<FpuF32> {
    if weather_off(c) {
        return Ok(FpuF32::ZERO);
    }
    slot_float(c, view, WP_FIELD_WEATHER, 0x198)
}

/// `float WorldPainter_GetWeather50(int view)`: weather slot 0x1a0.
pub fn world_painter_get_weather50(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_WEATHER, 0x1a0)
}

/// `float WorldPainter_GetWeather40(int view)`: weather slot 0x190.
pub fn world_painter_get_weather40(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_WEATHER, 0x190)
}

/// `float WorldPainter_GetWeather58(int view)`: weather slot 0x1a8.
pub fn world_painter_get_weather58(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_WEATHER, 0x1a8)
}

/// `float WorldPainter_GetWeather60(int view)`: weather slot 0x1b0.
pub fn world_painter_get_weather60(c: &mut Cpu, view: u32) -> R<FpuF32> {
    slot_float(c, view, WP_FIELD_WEATHER, 0x1b0)
}

// --- Adapters. --------------------------------------------------------------------------------

fn done_f0(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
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
    done_f0(c, ra, r);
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
    done_f0(c, ra, r);
}

fn a_world_painter_get_sun_elevation(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_elevation(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_sun_azimuth(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_azimuth(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_sun_red(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_red(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_sun_green(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_green(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_sun_blue(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_blue(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_sun_intensity(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_intensity(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_sun_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_sun_size(c, arg(c, 0));
    done_f0(c, ra, r);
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
    done_f0(c, ra, r);
}

fn a_world_painter_get_weather10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather10(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_weather18(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather18(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_weather38(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather38(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_weather48(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather48(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_weather50(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather50(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_weather40(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather40(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_weather58(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather58(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_weather60(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_weather60(c, arg(c, 0));
    done_f0(c, ra, r);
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
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `lensfx_2`).
    const GATE: u32 = DATA + 0x3ed0;
    const MAGIC: u32 = 0x5e27_0025;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const RESULT: u32 = DATA + 0x174_0000;
    const CFG: u32 = DATA + 0x174_0100;
    const JOURNAL: u32 = DATA + 0x174_0200;
    const VALUE_BASE: u32 = DATA + 0x174_1000;
    const HOLDER: u32 = DATA + 0x174_2000;
    const OBJ: u32 = DATA + 0x174_3000;
    const VT: u32 = DATA + 0x174_4000;
    const COLOUR: u32 = DATA + 0x174_5000;
    const REF: u32 = DATA + 0x174_6000;

    const CFG_VALUE_PTR: u32 = 0x04;
    const CFG_MUT_ADDR: u32 = 0x08;
    const CFG_MUT_VAL: u32 = 0x0c;
    const CFG_NAME0_RET: u32 = 0x10;
    const CFG_NAME1_RET: u32 = 0x18;
    const CFG_NAME2_RET: u32 = 0x20;
    const CFG_NEW_INDEX: u32 = 0x30;
    const CFG_NEW_KEY: u32 = 0x34;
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

    fn fake_irradiance_ref_resolve(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_irradiance_ref_resolve),
                ssx3_ee::s09::f_002edfd0__generated,
            );
        }
        let a0 = c.g[A0][0];
        journal(c, &[a0]);
        let this = a0 as u32;
        let new_index = c.bus.read32(CFG + CFG_NEW_INDEX);
        let new_key = c.bus.read32(CFG + CFG_NEW_KEY);
        c.bus.write32(this.wrapping_add(REF_INDEX), new_index);
        c.bus.write32(this.wrapping_add(REF_KEY), new_key);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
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
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EDFD0),
                fake_irradiance_ref_resolve,
                prev_cell(fake_irradiance_ref_resolve),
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
        if target == fakes::FAKE {
            fakes::fake_call(c, target);
            let ptr = c.bus.read32(CFG + CFG_VALUE_PTR);
            c.g[V0][0] = sx(ptr);
            let addr = c.bus.read32(CFG + CFG_MUT_ADDR);
            if addr != 0 {
                let val = c.bus.read32(CFG + CFG_MUT_VAL);
                c.bus.write32(addr, val);
            }
            return;
        }
        fakes::fake_call(c, target);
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

    fn setup_getter(c: &mut Cpu, seed: u32, entry: u32, field: u32, vt_off: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        let view = (seed % 8) as u32;
        let slot = PAINTERS.wrapping_add(view.wrapping_mul(PAINTER_STRIDE));
        let delta = delta_for(seed, &mut r);
        let ptr = VALUE_BASE + 4 * ((seed / 8) % 8);
        put32(c, CFG + CFG_VALUE_PTR, ptr);
        for k in 0..8u32 {
            put32(c, VALUE_BASE + 4 * k, r.edge_f32());
        }
        put32(c, slot + field, HOLDER);
        put32(c, HOLDER, OBJ);
        put32(c, OBJ + OBJ_VTABLE, VT);
        fill(c, &mut r, VT, 0x200 / 4);
        put16(c, VT.wrapping_add(vt_off), delta as u16);
        put32(c, VT.wrapping_add(vt_off + 4), fakes::FAKE);
        put32(c, slot + WP_FADE, r.edge_f32());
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
    // Branches: none; views 0..7, signed slot deltas (0, +4, -4, extremes, random), 4-byte
    // aligned value pointers and edge/random float bits.

    pair_f0!(
        old_sun_flare_intensity,
        new_sun_flare_intensity,
        ssx3_ee::s09::f_002ee268__generated,
        a_world_painter_sun_flare_intensity
    );

    #[test]
    fn world_painter_sun_flare_intensity_boundary() {
        fakes::boundary(
            old_sun_flare_intensity,
            new_sun_flare_intensity,
            64,
            &|c, seed| {
                setup_getter(c, seed, 0x002e_e268, WP_FIELD_SUN, 0x110);
            },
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
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_weather30,
        new_weather30,
        ssx3_ee::s09::f_002ee6f0__generated,
        a_world_painter_get_weather30
    );

    #[test]
    fn world_painter_get_weather30_boundary() {
        fakes::boundary(old_weather30, new_weather30, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e6f0, WP_FIELD_WEATHER, 0x180);
        });
    }

    // --- WorldPainter_GetSunElevation. ---------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_sun_elevation,
        new_sun_elevation,
        ssx3_ee::s09::f_002ee070__generated,
        a_world_painter_get_sun_elevation
    );

    #[test]
    fn world_painter_get_sun_elevation_boundary() {
        fakes::boundary(old_sun_elevation, new_sun_elevation, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e070, WP_FIELD_SUN, 0xd8);
        });
    }

    // --- WorldPainter_GetSunAzimuth. -----------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_sun_azimuth,
        new_sun_azimuth,
        ssx3_ee::s09::f_002ee0b8__generated,
        a_world_painter_get_sun_azimuth
    );

    #[test]
    fn world_painter_get_sun_azimuth_boundary() {
        fakes::boundary(old_sun_azimuth, new_sun_azimuth, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e0b8, WP_FIELD_SUN, 0xe0);
        });
    }

    // --- WorldPainter_GetSunRed. ---------------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_sun_red,
        new_sun_red,
        ssx3_ee::s09::f_002ee100__generated,
        a_world_painter_get_sun_red
    );

    #[test]
    fn world_painter_get_sun_red_boundary() {
        fakes::boundary(old_sun_red, new_sun_red, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e100, WP_FIELD_SUN, 0xe8);
        });
    }

    // --- WorldPainter_GetSunGreen. -------------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_sun_green,
        new_sun_green,
        ssx3_ee::s09::f_002ee148__generated,
        a_world_painter_get_sun_green
    );

    #[test]
    fn world_painter_get_sun_green_boundary() {
        fakes::boundary(old_sun_green, new_sun_green, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e148, WP_FIELD_SUN, 0xf0);
        });
    }

    // --- WorldPainter_GetSunBlue. --------------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_sun_blue,
        new_sun_blue,
        ssx3_ee::s09::f_002ee190__generated,
        a_world_painter_get_sun_blue
    );

    #[test]
    fn world_painter_get_sun_blue_boundary() {
        fakes::boundary(old_sun_blue, new_sun_blue, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e190, WP_FIELD_SUN, 0xf8);
        });
    }

    // --- WorldPainter_GetSunIntensity. ---------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_sun_intensity,
        new_sun_intensity,
        ssx3_ee::s09::f_002ee1d8__generated,
        a_world_painter_get_sun_intensity
    );

    #[test]
    fn world_painter_get_sun_intensity_boundary() {
        fakes::boundary(old_sun_intensity, new_sun_intensity, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e1d8, WP_FIELD_SUN, 0x100);
        });
    }

    // --- WorldPainter_GetSunSize. --------------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_sun_size,
        new_sun_size,
        ssx3_ee::s09::f_002ee2b0__generated,
        a_world_painter_get_sun_size
    );

    #[test]
    fn world_painter_get_sun_size_boundary() {
        fakes::boundary(old_sun_size, new_sun_size, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e2b0, WP_FIELD_SUN, 0x118);
        });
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
    // Branches: resolved key 0x123400 (stored index, no resolve call); unresolved with first
    // byte zero (default index from gp + 0x12d4, with nonzero later name bytes); unresolved with
    // nonzero first byte (1, 0x80, 0xff, random) calling Resolve with whole 64-bit a0 (journaled)
    // and re-reading the index it wrote. Index/default/new-index words cover 0, +-1, sign-bit
    // words and random values; the whole v0 marker from Irradiance_GetEntry is returned.

    pair_u64!(
        old_get_entry,
        new_get_entry,
        ssx3_ee::s09::f_002ee010__generated,
        a_irradiance_ref_get_entry
    );

    #[test]
    fn irradiance_ref_get_entry_boundary() {
        fakes::boundary(old_get_entry, new_get_entry, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_e010);
            let index = edge_word(seed, &mut r);
            let default = index ^ 0x5a5a_0001;
            let new_index = index ^ 0x00ff_ff00;
            put32(c, GAME_GP.wrapping_add(GP_DEFAULT_IRRADIANCE), default);
            put32(c, CFG + CFG_NEW_INDEX, new_index);
            put32(c, CFG + CFG_NEW_KEY, RESOLVED_KEY);
            put64(c, CFG + CFG_ENTRY_RET, full64(&mut r));
            fill(c, &mut r, REF, 0x10 / 4);
            match seed % 3 {
                0 => {
                    put32(c, REF + REF_KEY, RESOLVED_KEY);
                    put32(c, REF + REF_INDEX, index);
                }
                1 => {
                    put32(c, REF + REF_KEY, RESOLVED_KEY ^ 1);
                    put32(c, REF + REF_INDEX, index);
                    put8(c, REF, 0);
                    put8(c, REF + 1, 0x7f);
                }
                _ => {
                    put32(c, REF + REF_KEY, RESOLVED_KEY ^ 0x8000_0000);
                    put32(c, REF + REF_INDEX, index);
                    let first = [1u8, 0x80, 0xff, 0x42][((seed / 3) % 4) as usize];
                    put8(c, REF, first);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | REF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- WorldPainter_GetWeather08. ------------------------------------------------------------
    // Branches: gp+0xa70 nonzero (1, 0xffffffff) returns 0 with no call; zero calls weather slot
    // 0x158 and returns *pointer * (1 - fade), with the fake mutating the slot fade during the
    // call so the fade must be read afterwards.

    pair_f0!(
        old_weather08,
        new_weather08,
        ssx3_ee::s09::f_002ee448__generated,
        a_world_painter_get_weather08
    );

    #[test]
    fn world_painter_get_weather08_boundary() {
        fakes::boundary(old_weather08, new_weather08, 64, &|c, seed| {
            let mut r = setup_getter(c, seed, 0x002e_e448, WP_FIELD_WEATHER, 0x158);
            let slot = PAINTERS.wrapping_add(((seed % 8) as u32).wrapping_mul(PAINTER_STRIDE));
            let disabled = seed % 4 == 0;
            if !disabled {
                put32(c, CFG + CFG_MUT_ADDR, slot + WP_FADE);
                put32(c, CFG + CFG_MUT_VAL, r.edge_f32());
            }
            let value = match seed % 8 {
                0 => 1,
                4 => 0xffff_ffff,
                _ => 0,
            };
            put32(c, GAME_GP.wrapping_add(GP_WEATHER_DISABLED), value);
        });
    }

    // --- WorldPainter_GetWeather10. ------------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_weather10,
        new_weather10,
        ssx3_ee::s09::f_002ee4c0__generated,
        a_world_painter_get_weather10
    );

    #[test]
    fn world_painter_get_weather10_boundary() {
        fakes::boundary(old_weather10, new_weather10, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e4c0, WP_FIELD_WEATHER, 0x160);
        });
    }

    // --- WorldPainter_GetWeather18. ------------------------------------------------------------
    // Branches: none; calls weather slot 0x168 and returns *pointer * (1 - fade), with the fake
    // mutating the slot fade during the call so the fade must be read afterwards.

    pair_f0!(
        old_weather18,
        new_weather18,
        ssx3_ee::s09::f_002ee508__generated,
        a_world_painter_get_weather18
    );

    #[test]
    fn world_painter_get_weather18_boundary() {
        fakes::boundary(old_weather18, new_weather18, 64, &|c, seed| {
            let mut r = setup_getter(c, seed, 0x002e_e508, WP_FIELD_WEATHER, 0x168);
            let slot = PAINTERS.wrapping_add(((seed % 8) as u32).wrapping_mul(PAINTER_STRIDE));
            put32(c, CFG + CFG_MUT_ADDR, slot + WP_FADE);
            put32(c, CFG + CFG_MUT_VAL, r.edge_f32());
        });
    }

    // --- WorldPainter_GetWeather38. ------------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_weather38,
        new_weather38,
        ssx3_ee::s09::f_002ee5b8__generated,
        a_world_painter_get_weather38
    );

    #[test]
    fn world_painter_get_weather38_boundary() {
        fakes::boundary(old_weather38, new_weather38, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e5b8, WP_FIELD_WEATHER, 0x188);
        });
    }

    // --- WorldPainter_GetWeather48. ------------------------------------------------------------
    // Branches: gp+0xa70 nonzero (1, 0xffffffff) returns 0 with no call; zero calls weather slot
    // 0x198 and returns the pointed float.

    pair_f0!(
        old_weather48,
        new_weather48,
        ssx3_ee::s09::f_002ee600__generated,
        a_world_painter_get_weather48
    );

    #[test]
    fn world_painter_get_weather48_boundary() {
        fakes::boundary(old_weather48, new_weather48, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e600, WP_FIELD_WEATHER, 0x198);
            let value = match seed % 8 {
                0 => 1,
                4 => 0xffff_ffff,
                _ => 0,
            };
            put32(c, GAME_GP.wrapping_add(GP_WEATHER_DISABLED), value);
        });
    }

    // --- WorldPainter_GetWeather50. ------------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_weather50,
        new_weather50,
        ssx3_ee::s09::f_002ee660__generated,
        a_world_painter_get_weather50
    );

    #[test]
    fn world_painter_get_weather50_boundary() {
        fakes::boundary(old_weather50, new_weather50, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e660, WP_FIELD_WEATHER, 0x1a0);
        });
    }

    // --- WorldPainter_GetWeather40. ------------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_weather40,
        new_weather40,
        ssx3_ee::s09::f_002ee6a8__generated,
        a_world_painter_get_weather40
    );

    #[test]
    fn world_painter_get_weather40_boundary() {
        fakes::boundary(old_weather40, new_weather40, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e6a8, WP_FIELD_WEATHER, 0x190);
        });
    }

    // --- WorldPainter_GetWeather58. ------------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_weather58,
        new_weather58,
        ssx3_ee::s09::f_002ee738__generated,
        a_world_painter_get_weather58
    );

    #[test]
    fn world_painter_get_weather58_boundary() {
        fakes::boundary(old_weather58, new_weather58, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e738, WP_FIELD_WEATHER, 0x1a8);
        });
    }

    // --- WorldPainter_GetWeather60. ------------------------------------------------------------
    // Branches: none; views 0..7, signed slot deltas, value pointers, edge float bits.

    pair_f0!(
        old_weather60,
        new_weather60,
        ssx3_ee::s09::f_002ee780__generated,
        a_world_painter_get_weather60
    );

    #[test]
    fn world_painter_get_weather60_boundary() {
        fakes::boundary(old_weather60, new_weather60, 64, &|c, seed| {
            setup_getter(c, seed, 0x002e_e780, WP_FIELD_WEATHER, 0x1b0);
        });
    }
}
