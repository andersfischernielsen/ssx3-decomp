//! `renderstateman` (visual effects), native (`docs/plans/single-loop.md`, cluster n27,
//! list `list-n27-visualfx-renderstateman-1`): the world-painter render-state getters,
//! the irradiance-name getters and override setters, the script surface-mode setter and
//! the air-streamer wake ribbon reset/update.
//!
//! The render-state table (`0x004f_a370`, `0xf0`-byte entries), the gp-relative globals
//! and the air-streamer/rider/model/ring layouts stay in guest RAM at their real
//! addresses and layouts, reached through the named offsets below. Calls into code that
//! is still register-level go through [`call_full`] by address with whole 64-bit result
//! capture (the virtual getters load their slot from the object's vtable and call it by
//! address). The getters, scripts and streamer use no kernel services.
//!
//! Floats: the air-streamer update runs the original VU0 macro operations for the
//! ribbon points and the velocity length and the scalar start wrap through [`FpuF32`]
//! in the original FPU operation order; the scalar vector-scale/scroll constants are read
//! from their real gp-relative memory words (and the scroll constant keeps the 60 Hz tick
//! conversion above 60 Hz). The getters only move raw float bits (the virtual callee
//! answers a pointer and `lwc1` reads the word).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, volatile FPU register leftovers, and
//! event back-edges (none of these functions loop on guest state). The air-streamer update
//! keeps the 60 Hz frame-counter gate, the post-landing fade frame clock (`frame60_due`) and
//! the scroll-length conversion at other tick rates (all no-ops at 60 Hz), and keeps the
//! original store order of the ribbon points and the ring-copy reads/writes.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::{Src, W, X, Y, Z};
use ssx3_ee_rt::Cpu;
use ssx3_game_animation::animmodel::{skel_matrix, MODEL_SKEL, MODEL_SKEL_SCALED};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `strcpy` (0x4166f4), reached through the function table.
const STRLEN_AND_STRCPY: u32 = 0x0041_66f4;
/// `Rider_GetMainState` (0x11fe98), reached through the function table.
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
/// `AI_GetFrameCounter` (0x1298c8), reached through the function table.
const AI_GET_FRAME_COUNTER: u32 = 0x0012_98c8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// World-painter view table (`D_004FA370`): `sRSMEntry[?]`, `0xf0` bytes each.
const WORLD_PAINTER_TABLE: u32 = 0x004f_a370;
const WP_ENTRY_SIZE: u32 = 0xf0;
/// `sRSMEntry` query holder offsets (`m_query[1]`, `[3]`, `[7]`).
const WP_HOLDER_FOG: u32 = 0x04;
const WP_HOLDER_SCREEN: u32 = 0x0c;
const WP_HOLDER_IRRADIANCE: u32 = 0x1c;
/// `sRSMObj` vtable pointer (`obj + 4`) and gcc 2.9x slot function word (`slot + 4`).
const RSM_OBJ_VTABLE: u32 = 0x04;
const SLOT_FN: u32 = 0x04;

/// GP-relative globals (`gp + offset`).
const GP_SCREEN_OVERRIDES: u32 = 0xa70;
const GP_CUSTOM_IRRADIANCE_ACTIVE: u32 = 0xa74;
const GP_CUSTOM_IRRADIANCE_TEXT: u32 = 0x24c0;
const GP_IN_NIS: u32 = 0xa6c;
const GP_PLANTS_ENABLE: u32 = 0x1354;
/// GP-relative `.lit4` constants (`gp - offset`): the vector scale (0.7f) and the
/// air-streamer scroll factor (1/6000).
const GP_VECTOR_SCALE: u32 = 0x3940;
const GP_SCROLL_SCALE: u32 = 0x393c;

/// `cAirStreamerFX` fields.
#[cfg(all(test, feature = "ee-reference"))]
const STREAMER_RIDER: u32 = 0x00;
const STREAMER_RING: u32 = 0x04;
const STREAMER_HEAD: u32 = 0x08;
const STREAMER_COUNT: u32 = 0x0c;
const STREAMER_START: u32 = 0x10;
const STREAMER_LEN: u32 = 0x14;

/// `cAirStreamerFX_Reset` ring length written to `+0x14`.
const STREAMER_LEN_CPU: u32 = 0x12;
const STREAMER_LEN_PLAYER: u32 = 0x19;
/// Ring head wrap count.
const STREAMER_HEAD_MODULO: i32 = 25;
/// 90.0f, the ribbon half-width scale.
const AIR_NINETY_BITS: u32 = 0x42b4_0000;

/// Rider fields read by the air-streamer update/reset.
const RIDER_VIEW_INDEX: u32 = 0x870;
const RIDER_MODEL: u32 = 0x780;
const RIDER_BONE_HIPS: u32 = 0x89c;
const RIDER_BONE_BOARD_CHILD: u32 = 0x8a4;
const RIDER_VELOCITY: u32 = 0x1e0;

/// `cAnimModel` (rider model) bone-matrix array pointers.
/// Bone-matrix stride used by the ribbon read (`index << 6`).
const UPDATE_ENTRY: u32 = 0x002e_f6d0;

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

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_f0(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The row `row` (0..4) of bone `bone`'s matrix in the array the model keeps at `field`, as raw
/// words.
fn bone_row(c: &mut Cpu, model: u32, field: u32, bone: u32, row: usize) -> [u32; 4] {
    match skel_matrix(c, model, field, bone) {
        Some(m) => [m[4 * row], m[4 * row + 1], m[4 * row + 2], m[4 * row + 3]],
        None => {
            (c.hooks.fatal)(
                c,
                UPDATE_ENTRY,
                "cAirStreamerFX_Update: skeleton array missing or bone past its block",
            );
            [0; 4]
        }
    }
}

fn quad_from_bits(v: [u32; 4]) -> u128 {
    v[0] as u128 | (v[1] as u128) << 32 | (v[2] as u128) << 64 | (v[3] as u128) << 96
}

fn vu_set(c: &mut Cpu, reg: usize, v: [u32; 4]) {
    c.vu0().set_vf(reg, v);
}

fn vu_get(c: &mut Cpu, reg: usize) -> [u32; 4] {
    c.vu0().vf(reg)
}

/// The old `rate_step_60`: a per-60-Hz-tick amount as the per-tick amount at the game rate.
fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = ssx3_game_base::tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

// --- World-painter virtual getters. ------------------------------------------------------------

/// `entry = WORLD_PAINTER_TABLE[index]`, `holder = entry[table_off]`, `obj = *holder`,
/// `vt = obj->vt`, then call `vt[slot](obj + delta)` and return the whole `v0`.
fn world_painter_vtable_call(c: &mut Cpu, index: u32, table_off: u32, slot: u32) -> R<u64> {
    let entry = WORLD_PAINTER_TABLE.wrapping_add(index.wrapping_mul(WP_ENTRY_SIZE));
    let holder = c.lw(entry.wrapping_add(table_off)) as u32;
    let obj = c.lw(holder) as u32;
    let vt = c.lw(obj.wrapping_add(RSM_OBJ_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let target = c.lw(vt.wrapping_add(slot).wrapping_add(SLOT_FN)) as u32;
    let this = sx(obj.wrapping_add(delta));
    call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// A `WorldPainter` float getter: call the virtual slot and load the word its answer points at.
fn world_painter_float_getter(c: &mut Cpu, index: u32, table_off: u32, slot: u32) -> R<FpuF32> {
    let value = world_painter_vtable_call(c, index, table_off, slot)?;
    Ok(FpuF32(c.bus.read32(value as u32)))
}

/// The tint/fill (guarded) getter: return `overridden` when `gp+0xa70` is nonzero, else call
/// the virtual slot.
fn world_painter_guarded_getter(
    c: &mut Cpu,
    index: u32,
    slot: u32,
    overridden: FpuF32,
) -> R<FpuF32> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_SCREEN_OVERRIDES)) != 0 {
        return Ok(overridden);
    }
    world_painter_float_getter(c, index, WP_HOLDER_SCREEN, slot)
}

/// `float WorldPainter_GetFog18(int index)` (0x2eea50): vt slot `+0x48`.
pub fn world_painter_get_fog18(c: &mut Cpu, index: u32) -> R<FpuF32> {
    world_painter_float_getter(c, index, WP_HOLDER_FOG, 0x48)
}

/// `float WorldPainter_GetFog20(int index)` (0x2eea98): vt slot `+0x50`.
pub fn world_painter_get_fog20(c: &mut Cpu, index: u32) -> R<FpuF32> {
    world_painter_float_getter(c, index, WP_HOLDER_FOG, 0x50)
}

/// `float WorldPainter_GetFog28(int index)` (0x2eeae0): vt slot `+0x58`.
pub fn world_painter_get_fog28(c: &mut Cpu, index: u32) -> R<FpuF32> {
    world_painter_float_getter(c, index, WP_HOLDER_FOG, 0x58)
}

/// `float WorldPainter_GetFog30(int index)` (0x2eeb28): vt slot `+0x60`.
pub fn world_painter_get_fog30(c: &mut Cpu, index: u32) -> R<FpuF32> {
    world_painter_float_getter(c, index, WP_HOLDER_FOG, 0x60)
}

/// `float WorldPainter_GetScreenTintRed(int index)` (0x2eeb70): vt slot `+0xa0`; 1.0f when
/// the screen overrides are on.
pub fn world_painter_get_screen_tint_red(c: &mut Cpu, index: u32) -> R<FpuF32> {
    world_painter_guarded_getter(c, index, 0xa0, FpuF32::ONE)
}

/// `float WorldPainter_GetScreenTintGreen(int index)` (0x2eebd0): vt slot `+0xa8`; 1.0f
/// when the screen overrides are on.
pub fn world_painter_get_screen_tint_green(c: &mut Cpu, index: u32) -> R<FpuF32> {
    world_painter_guarded_getter(c, index, 0xa8, FpuF32::ONE)
}

/// `float WorldPainter_GetScreenTintBlue(int index)` (0x2eec30): vt slot `+0xb0`; 1.0f
/// when the screen overrides are on.
pub fn world_painter_get_screen_tint_blue(c: &mut Cpu, index: u32) -> R<FpuF32> {
    world_painter_guarded_getter(c, index, 0xb0, FpuF32::ONE)
}

/// `float WorldPainter_GetScreenFillRed(int index)` (0x2eec90): vt slot `+0xb8`; 0.0f when
/// the screen overrides are on.
pub fn world_painter_get_screen_fill_red(c: &mut Cpu, index: u32) -> R<FpuF32> {
    world_painter_guarded_getter(c, index, 0xb8, FpuF32::ZERO)
}

/// `float WorldPainter_GetScreenFillGreen(int index)` (0x2eecf0): vt slot `+0xc0`; 0.0f
/// when the screen overrides are on.
pub fn world_painter_get_screen_fill_green(c: &mut Cpu, index: u32) -> R<FpuF32> {
    world_painter_guarded_getter(c, index, 0xc0, FpuF32::ZERO)
}

/// `float WorldPainter_GetScreenFillBlue(int index)` (0x2eed50): vt slot `+0xc8`; 0.0f
/// when the screen overrides are on.
pub fn world_painter_get_screen_fill_blue(c: &mut Cpu, index: u32) -> R<FpuF32> {
    world_painter_guarded_getter(c, index, 0xc8, FpuF32::ZERO)
}

/// `float WorldPainter_GetLighting28(int index)` (0x2eeff0): vt slot `+0x148`.
pub fn world_painter_get_lighting28(c: &mut Cpu, index: u32) -> R<FpuF32> {
    world_painter_float_getter(c, index, WP_HOLDER_IRRADIANCE, 0x148)
}

// --- World-painter irradiance names. -----------------------------------------------------------

/// The shared body of the three irradiance-name getters: the built-in custom name when
/// `gp+0xa74` is nonzero, else the selected virtual slot's returned pointer.
fn world_painter_irradiance_name(c: &mut Cpu, index: u32, slot: u32) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_CUSTOM_IRRADIANCE_ACTIVE)) != 0 {
        return Ok(sx(gp.wrapping_add(GP_CUSTOM_IRRADIANCE_TEXT)));
    }
    world_painter_vtable_call(c, index, WP_HOLDER_IRRADIANCE, slot)
}

/// `const char* func_002EF0E8(void)` (0x2ef0e8): irradiance slot 0 (`+0x128`).
pub fn world_painter_get_irradiance_name0(c: &mut Cpu, index: u32) -> R<u64> {
    world_painter_irradiance_name(c, index, 0x128)
}

/// `const char* func_002EF140(void)` (0x2ef140): irradiance slot 1 (`+0x130`).
pub fn world_painter_get_irradiance_name1(c: &mut Cpu, index: u32) -> R<u64> {
    world_painter_irradiance_name(c, index, 0x130)
}

/// `const char* WorldPainter_GetIrradianceName2(void)` (0x2ef198): irradiance slot 2
/// (`+0x138`).
pub fn world_painter_get_irradiance_name2(c: &mut Cpu, index: u32) -> R<u64> {
    world_painter_irradiance_name(c, index, 0x138)
}

// --- World-painter mode/override setters. ------------------------------------------------------

/// `void WorldPainter_SetScriptSurfaceMode(WorldPainter* p)` (0x2ef368): remember the
/// painter (`gp+0xa6c`) and whether it is non-null (`gp+0x1354`, as 0/1 in `v0`). The
/// nonzero test is unsigned on the whole 64-bit register.
pub fn world_painter_set_script_surface_mode(c: &mut Cpu, painter_full: u64) -> bool {
    let gp = c.g[GP][0] as u32;
    let enabled = 0u64 < painter_full;
    c.sw(gp.wrapping_add(GP_IN_NIS), painter_full);
    c.sw(gp.wrapping_add(GP_PLANTS_ENABLE), enabled as u64);
    enabled
}

/// `void WorldPainter_SetIrradianceOverride(const char* name)` (0x2ef378): copy `name`
/// into the world-painter override string (`gp+0x24c0`) and set the flag (`gp+0xa74`); a
/// null name clears the flag. The null test and the copied pointer are the whole 64-bit
/// incoming `a0`.
pub fn world_painter_set_irradiance_override(c: &mut Cpu, name_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let flag = gp.wrapping_add(GP_CUSTOM_IRRADIANCE_ACTIVE);
    if name_full == 0 {
        c.sw(flag, 0);
    } else {
        let buffer = sx(gp.wrapping_add(GP_CUSTOM_IRRADIANCE_TEXT));
        call_full(c, STRLEN_AND_STRCPY, [buffer, name_full, 0, 0, 0, 0, 0, 0])?;
        c.sw(flag, 1);
    }
    Ok(())
}

// --- cAirStreamerFX. ---------------------------------------------------------------------------

/// `void cAirStreamerFX_Reset(cAirStreamerFX* this)` (0x2ef6a0): reset the streamer's
/// start/head/count and set its ring length from the owning rider's view index
/// (`+0x870`: negative means the 0x12 CPU length, otherwise 0x19). Returns whether the
/// view index was negative (the old body's `v0` compare result).
pub fn c_air_streamer_fx_reset(c: &mut Cpu, this: u32) -> bool {
    let rider = c.lw(this) as u32;
    let view = c.lw(rider.wrapping_add(RIDER_VIEW_INDEX)) as i64;
    let negative = view < 0;
    let len = if negative {
        STREAMER_LEN_CPU
    } else {
        STREAMER_LEN_PLAYER
    };
    c.sw(this.wrapping_add(STREAMER_START), 0);
    c.sw(this.wrapping_add(STREAMER_HEAD), 0);
    c.sw(this.wrapping_add(STREAMER_COUNT), 0);
    c.sw(this.wrapping_add(STREAMER_LEN), len as u64);
    negative
}

/// Above 60 Hz: whether the air streamer records a point this tick. The original records
/// on even AI frames (30 per second at 60 Hz); above 60 Hz the AI frame `n` is 60 Hz frame
/// `n * 60 / rate`, recording on the tick that frame starts when it is even.
fn air_ring_due(c: &mut Cpu, ai_frame: u32) -> bool {
    let r = ssx3_game_base::tick::rate(c) as u64;
    let frame60 = |n: u32| n as u64 * 60 / r;
    let now = frame60(ai_frame);
    now != frame60(ai_frame.wrapping_sub(1)) && now % 2 == 0
}

/// The length/start-scroll tail of `cAirStreamerFX_Update` (`0x2ef8bc`): dot-product length
/// of the rider's velocity vector on VU0, scale by the gp-relative scroll factor (and the
/// tick-rate conversion), subtract from the texture start and wrap to [0, 1].
fn air_streamer_length(c: &mut Cpu, this: u32, rider_lw: u64) {
    let gp = c.g[GP][0] as u32;
    let scroll_word = c.bus.read32(gp.wrapping_sub(GP_SCROLL_SCALE));
    let scroll = rate_step_60(c, FpuF32(scroll_word));
    c.lqc2(3, (rider_lw as u32).wrapping_add(RIDER_VELOCITY));
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
    let length = FpuF32(c.vu0().read_ctrl(22));
    let start = FpuF32(c.bus.read32(this.wrapping_add(STREAMER_START)));
    let product = length * scroll;
    let mut value = start - product;
    if value.lt(FpuF32::ZERO) {
        value = value + FpuF32::ONE;
    }
    if FpuF32::ONE.lt(value) {
        value = value - FpuF32::ONE;
    }
    c.bus.write32(this.wrapping_add(STREAMER_START), value.0);
}

/// `void cAirStreamerFX_Update(cAirStreamerFX* this)` (0x2ef6d0): append the rider's wake
/// ribbon points from the two board-bone transforms (scaling one by the gp-relative 0.7
/// vector constant and a 90-degree half-width), advance the ring head/count on the even
/// AI frames (or the rate-adjusted due ticks), or approach the count toward zero when the
/// rider is not in the wake state; then advance the texture start by the scaled velocity
/// length and wrap it to [0, 1].
pub fn c_air_streamer_fx_update(c: &mut Cpu, this: u32) -> R<u64> {
    let rider_arg = c.lw(this);
    let main_state = call_full(c, RIDER_GET_MAIN_STATE, [rider_arg, 0, 0, 0, 0, 0, 0, 0])?;
    if main_state == 1 {
        let rider = c.lw(this) as u32;
        let scale_bits = c
            .bus
            .read32((c.g[GP][0] as u32).wrapping_sub(GP_VECTOR_SCALE));

        let model_a = c.lw(rider.wrapping_add(RIDER_MODEL)) as u32;
        let bone_a = c.lw(rider.wrapping_add(RIDER_BONE_HIPS)) as u32;
        let a = bone_row(c, model_a, MODEL_SKEL, bone_a, 3);

        let model_b = c.lw(rider.wrapping_add(RIDER_MODEL)) as u32;
        let bone_b = c.lw(rider.wrapping_add(RIDER_BONE_BOARD_CHILD)) as u32;
        let b = bone_row(c, model_b, MODEL_SKEL, bone_b, 3);

        let model_c = c.lw(rider.wrapping_add(RIDER_MODEL)) as u32;
        let bone_c = c.lw(rider.wrapping_add(RIDER_BONE_BOARD_CHILD)) as u32;
        let cv = bone_row(c, model_c, MODEL_SKEL_SCALED, bone_c, 0);

        // d = b - a * scale
        vu_set(c, 4, a);
        vu_set(c, 3, [scale_bits, 0, 0, 0]);
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        let scaled_a = vu_get(c, 5);
        vu_set(c, 3, b);
        vu_set(c, 4, scaled_a);
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        let d = vu_get(c, 5);

        let head0 = c.lw(this.wrapping_add(STREAMER_HEAD)) as u32;
        let ring0 = c.lw(this.wrapping_add(STREAMER_RING)) as u32;
        // p0 = d + c * 90
        vu_set(c, 4, cv);
        vu_set(c, 3, [AIR_NINETY_BITS, 0, 0, 0]);
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        let c90 = vu_get(c, 5);
        vu_set(c, 3, d);
        vu_set(c, 4, c90);
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        let p0 = vu_get(c, 5);
        let slot0 = ring0.wrapping_add(head0.wrapping_shl(5));
        c.bus.write128(slot0, quad_from_bits(p0));

        let head1 = c.lw(this.wrapping_add(STREAMER_HEAD)) as u32;
        let ring1 = c.lw(this.wrapping_add(STREAMER_RING)) as u32;
        // p1 = d - c * 90
        vu_set(c, 4, cv);
        vu_set(c, 3, [AIR_NINETY_BITS, 0, 0, 0]);
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        let c90b = vu_get(c, 5);
        vu_set(c, 3, d);
        vu_set(c, 4, c90b);
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        let p1 = vu_get(c, 5);
        let slot1 = ring1.wrapping_add(head1.wrapping_shl(5));
        c.bus.write128(slot1.wrapping_add(0x10), quad_from_bits(p1));

        let frame = call_full(c, AI_GET_FRAME_COUNTER, [0; 8])?;
        let skip = if ssx3_game_base::tick::rate(c) == 60 {
            (frame & 1) != 0
        } else {
            !air_ring_due(c, frame as u32)
        };
        if !skip {
            let old_head_lw = c.lw(this.wrapping_add(STREAMER_HEAD));
            let next = sx((old_head_lw as u32).wrapping_add(1));
            c.sw(this.wrapping_add(STREAMER_HEAD), next);
            let count_lw = c.lw(this.wrapping_add(STREAMER_COUNT));
            let len_lw = c.lw(this.wrapping_add(STREAMER_LEN));
            let room = (count_lw as i64) < (len_lw as i64);
            let remainder = (next as u32 as i32) % STREAMER_HEAD_MODULO;
            c.sw(this.wrapping_add(STREAMER_HEAD), remainder as u32 as u64);
            if room {
                let next_count = sx((count_lw as u32).wrapping_add(1));
                c.sw(this.wrapping_add(STREAMER_COUNT), next_count);
            }
            let ring = c.lw(this.wrapping_add(STREAMER_RING)) as u32;
            let new_head = c.lw(this.wrapping_add(STREAMER_HEAD)) as u32;
            let old_head = old_head_lw as u32;
            let old_slot = ring.wrapping_add(old_head.wrapping_shl(5));
            let new_slot = ring.wrapping_add(new_head.wrapping_shl(5));
            let old_p0 = c.bus.read128(old_slot);
            c.bus.write128(new_slot, old_p0);
            let old_p1 = c.bus.read128(old_slot.wrapping_add(0x10));
            c.bus.write128(new_slot.wrapping_add(0x10), old_p1);
        }
    } else {
        let count_lw = c.lw(this.wrapping_add(STREAMER_COUNT));
        if !ssx3_game_base::tick::frame60_due(c, this, 0) {
            c.sw(this.wrapping_add(STREAMER_COUNT), count_lw);
        } else {
            let n = count_lw as i64;
            let next = if n > 2 {
                n.wrapping_sub(2)
            } else if n > -3 {
                0
            } else {
                n.wrapping_add(2)
            };
            c.sw(this.wrapping_add(STREAMER_COUNT), next as u32 as u64);
        }
    }
    let rider_lw = c.lw(this);
    air_streamer_length(c, this, rider_lw);
    Ok(rider_lw)
}

// --- Adapters (thin register layer). -----------------------------------------------------------

fn a_world_painter_get_fog18(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_fog18(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_fog20(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_fog20(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_fog28(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_fog28(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_fog30(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_fog30(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_screen_tint_red(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_screen_tint_red(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_screen_tint_green(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_screen_tint_green(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_screen_tint_blue(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_screen_tint_blue(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_screen_fill_red(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_screen_fill_red(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_screen_fill_green(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_screen_fill_green(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_screen_fill_blue(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_screen_fill_blue(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_lighting28(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_lighting28(c, arg(c, 0));
    done_f0(c, ra, r);
}

fn a_world_painter_get_irradiance_name0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_irradiance_name0(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_world_painter_get_irradiance_name1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_irradiance_name1(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_world_painter_get_irradiance_name2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_irradiance_name2(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_world_painter_set_script_surface_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let enabled = world_painter_set_script_surface_mode(c, arg64(c, 0));
    c.g[V0][0] = enabled as u64;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_world_painter_set_irradiance_override(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_set_irradiance_override(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_air_streamer_fx_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let negative = c_air_streamer_fx_reset(c, arg(c, 0));
    c.g[V0][0] = negative as u64;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_c_air_streamer_fx_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_air_streamer_fx_update(c, arg(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_ea50,
        a_world_painter_get_fog18,
        "WorldPainter_GetFog18",
    ),
    (
        0x002e_ea98,
        a_world_painter_get_fog20,
        "WorldPainter_GetFog20",
    ),
    (
        0x002e_eae0,
        a_world_painter_get_fog28,
        "WorldPainter_GetFog28",
    ),
    (
        0x002e_eb28,
        a_world_painter_get_fog30,
        "WorldPainter_GetFog30",
    ),
    (
        0x002e_eb70,
        a_world_painter_get_screen_tint_red,
        "WorldPainter_GetScreenTintRed",
    ),
    (
        0x002e_ebd0,
        a_world_painter_get_screen_tint_green,
        "WorldPainter_GetScreenTintGreen",
    ),
    (
        0x002e_ec30,
        a_world_painter_get_screen_tint_blue,
        "WorldPainter_GetScreenTintBlue",
    ),
    (
        0x002e_ec90,
        a_world_painter_get_screen_fill_red,
        "WorldPainter_GetScreenFillRed",
    ),
    (
        0x002e_ecf0,
        a_world_painter_get_screen_fill_green,
        "WorldPainter_GetScreenFillGreen",
    ),
    (
        0x002e_ed50,
        a_world_painter_get_screen_fill_blue,
        "WorldPainter_GetScreenFillBlue",
    ),
    (
        0x002e_eff0,
        a_world_painter_get_lighting28,
        "WorldPainter_GetLighting28",
    ),
    (
        0x002e_f0e8,
        a_world_painter_get_irradiance_name0,
        "func_002EF0E8",
    ),
    (
        0x002e_f140,
        a_world_painter_get_irradiance_name1,
        "func_002EF140",
    ),
    (
        0x002e_f198,
        a_world_painter_get_irradiance_name2,
        "WorldPainter_GetIrradianceName2",
    ),
    (
        0x002e_f368,
        a_world_painter_set_script_surface_mode,
        "WorldPainter_SetScriptSurfaceMode",
    ),
    (
        0x002e_f378,
        a_world_painter_set_irradiance_override,
        "WorldPainter_SetIrradianceOverride",
    ),
    (
        0x002e_f6a0,
        a_c_air_streamer_fx_reset,
        "cAirStreamerFX_Reset",
    ),
    (
        0x002e_f6d0,
        a_c_air_streamer_fx_update,
        "cAirStreamerFX_Update",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `renderstateman`).
    const GATE: u32 = DATA + 0x3ef0;
    const MAGIC: u32 = 0x5e27_0027;

    // This module's private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const CFG_STATE: u32 = CFG;
    const CFG_FRAME: u32 = CFG + 4;
    const SELF: u32 = BASE + 0x1000;
    const RIDER: u32 = BASE + 0x2000;
    const MODEL: u32 = BASE + 0x3000;
    const BONES_A: u32 = BASE + 0x4000;
    const BONES_B: u32 = BASE + 0x5000;
    const RING: u32 = BASE + 0x6000;
    const NAME: u32 = BASE + 0x7000;
    const HOLDER: u32 = BASE + 0x7100;
    const OBJ: u32 = BASE + 0x20000;
    const VT: u32 = BASE + 0x7300;
    const STATE: u32 = BASE + 0x30000;
    const ANSWER: u32 = BASE + 0x32000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write64(RESULT, 0);
        r
    }

    fn put_str(c: &mut Cpu, addr: u32, s: &str) {
        for (i, b) in s.bytes().enumerate() {
            c.bus.write8(addr + i as u32, b);
        }
        c.bus.write8(addr + s.len() as u32, 0);
    }

    /// Seed one `sRSMEntry` in the real table pointing at the private holder/object/vtable.
    /// The virtual method is the real `Rider_GetMainState` (`0x11fe98`), whose body reads the
    /// rider state pointer at `this + 0x77c` and the answer at `state + 0xde0`; the fixture
    /// builds that graph so the getter loads the private answer word and the call is logged
    /// through the real generated wrapper.
    fn install_view(c: &mut Cpu, seed: u32, r: &mut Rng, table_off: u32, slot: u32) -> u32 {
        let index = [0u32, 1, 2, 3, 0xffff_ffff][(seed % 5) as usize];
        let entry = WORLD_PAINTER_TABLE.wrapping_add(index.wrapping_mul(WP_ENTRY_SIZE));
        c.bus.write32(entry.wrapping_add(table_off), HOLDER);
        c.bus.write32(HOLDER, OBJ);
        c.bus.write32(OBJ.wrapping_add(RSM_OBJ_VTABLE), VT);
        let delta = match seed % 6 {
            0 => 0i16,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & 0x7c,
        };
        c.bus.write16(VT.wrapping_add(slot), delta as u16);
        c.bus.write32(
            VT.wrapping_add(slot).wrapping_add(SLOT_FN),
            RIDER_GET_MAIN_STATE,
        );
        let this = OBJ.wrapping_add(delta as u32);
        c.bus.write32(this.wrapping_add(0x77c), STATE);
        c.bus.write32(STATE.wrapping_add(0xde0), ANSWER);
        let word = match seed % 5 {
            0 => 0,
            1 => 0x3f80_0000,
            2 => 0xbf80_0000,
            3 => r.edge_f32(),
            _ => r.next_u32(),
        };
        c.bus.write32(ANSWER, word);
        index
    }

    fn install_guarded(c: &mut Cpu, seed: u32, r: &mut Rng, slot: u32) -> u32 {
        let index = install_view(c, seed, r, WP_HOLDER_SCREEN, slot);
        let overrides = match seed % 4 {
            0 => 0u32,
            1 => 0,
            2 => 1,
            _ => 0x8000_0000,
        };
        c.bus
            .write32(GAME_GP.wrapping_add(GP_SCREEN_OVERRIDES), overrides);
        index
    }

    fn install_name_view(c: &mut Cpu, seed: u32, r: &mut Rng, slot: u32) -> u32 {
        let index = [0u32, 1, 2, 3, 0xffff_ffff][(seed % 5) as usize];
        let entry = WORLD_PAINTER_TABLE.wrapping_add(index.wrapping_mul(WP_ENTRY_SIZE));
        c.bus
            .write32(entry.wrapping_add(WP_HOLDER_IRRADIANCE), HOLDER);
        c.bus.write32(HOLDER, OBJ);
        c.bus.write32(OBJ.wrapping_add(RSM_OBJ_VTABLE), VT);
        let delta = match seed % 5 {
            0 => 0i16,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            _ => (r.next_u32() as i16) & 0x7c,
        };
        c.bus.write16(VT.wrapping_add(slot), delta as u16);
        c.bus.write32(
            VT.wrapping_add(slot).wrapping_add(SLOT_FN),
            RIDER_GET_MAIN_STATE,
        );
        let this = OBJ.wrapping_add(delta as u32);
        c.bus.write32(this.wrapping_add(0x77c), STATE);
        c.bus.write32(STATE.wrapping_add(0xde0), ANSWER);
        c.bus.write32(ANSWER, r.next_u32());
        index
    }

    /// The custom-irradiance flag: nonzero on a third of the seeds (including the sign
    /// bit), zero (the table path) on the rest.
    fn set_custom_flag(c: &mut Cpu, seed: u32) -> bool {
        let custom = match seed % 6 {
            0 => 0x8000_0000u32,
            1 => 1,
            _ => 0,
        };
        c.bus
            .write32(GAME_GP.wrapping_add(GP_CUSTOM_IRRADIANCE_ACTIVE), custom);
        custom != 0
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident $(,)?) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    macro_rules! pair_f0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident $(,)?) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident $(,)?) => {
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

    // --- Fog getters (table holder +0x4, slots 0x48/0x50/0x58/0x60). ----------------------------
    // Branches: the table index (0..3 and -1), signed slot delta (0, +/-, extremes, random),
    // and the pointer-loaded float word (0, +-1, edge/random); every seed reaches the real
    // virtual callee wrapper. No unreached branches.

    pair_f0!(
        old_fog18,
        new_fog18,
        ssx3_ee::s09::f_002eea50__generated,
        a_world_painter_get_fog18
    );

    #[test]
    fn world_painter_get_fog18_boundary() {
        fakes::boundary(old_fog18, new_fog18, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_ea50);
            let index = install_view(c, seed, &mut r, WP_HOLDER_FOG, 0x48);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
        });
    }

    pair_f0!(
        old_fog20,
        new_fog20,
        ssx3_ee::s09::f_002eea98__generated,
        a_world_painter_get_fog20
    );

    #[test]
    fn world_painter_get_fog20_boundary() {
        fakes::boundary(old_fog20, new_fog20, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_ea98);
            let index = install_view(c, seed, &mut r, WP_HOLDER_FOG, 0x50);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
        });
    }

    pair_f0!(
        old_fog28,
        new_fog28,
        ssx3_ee::s09::f_002eeae0__generated,
        a_world_painter_get_fog28
    );

    #[test]
    fn world_painter_get_fog28_boundary() {
        fakes::boundary(old_fog28, new_fog28, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_eae0);
            let index = install_view(c, seed, &mut r, WP_HOLDER_FOG, 0x58);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
        });
    }

    pair_f0!(
        old_fog30,
        new_fog30,
        ssx3_ee::s09::f_002eeb28__generated,
        a_world_painter_get_fog30
    );

    #[test]
    fn world_painter_get_fog30_boundary() {
        fakes::boundary(old_fog30, new_fog30, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_eb28);
            let index = install_view(c, seed, &mut r, WP_HOLDER_FOG, 0x60);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
        });
    }

    // --- Tint scale getters (table holder +0xc, slots 0xa0/0xa8/0xb0). --------------------------
    // Branches: screen-override word zero (table path, fake call) and nonzero (1 and the sign
    // bit, constant 1.0f path); table index/delta/word as above. No unreached branches.

    pair_f0!(
        old_tint_red,
        new_tint_red,
        ssx3_ee::s09::f_002eeb70__generated,
        a_world_painter_get_screen_tint_red
    );

    #[test]
    fn world_painter_get_screen_tint_red_boundary() {
        fakes::boundary(old_tint_red, new_tint_red, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_eb70);
            let index = install_guarded(c, seed, &mut r, 0xa0);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
        });
    }

    pair_f0!(
        old_tint_green,
        new_tint_green,
        ssx3_ee::s09::f_002eebd0__generated,
        a_world_painter_get_screen_tint_green
    );

    #[test]
    fn world_painter_get_screen_tint_green_boundary() {
        fakes::boundary(old_tint_green, new_tint_green, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_ebd0);
            let index = install_guarded(c, seed, &mut r, 0xa8);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
        });
    }

    pair_f0!(
        old_tint_blue,
        new_tint_blue,
        ssx3_ee::s09::f_002eec30__generated,
        a_world_painter_get_screen_tint_blue
    );

    #[test]
    fn world_painter_get_screen_tint_blue_boundary() {
        fakes::boundary(old_tint_blue, new_tint_blue, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_ec30);
            let index = install_guarded(c, seed, &mut r, 0xb0);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
        });
    }

    // --- Fill offset getters (table holder +0xc, slots 0xb8/0xc0/0xc8). -------------------------
    // Branches: screen-override word zero (table path, fake call) and nonzero (1 and the sign
    // bit, constant 0.0f path); table index/delta/word as above. No unreached branches.

    pair_f0!(
        old_fill_red,
        new_fill_red,
        ssx3_ee::s09::f_002eec90__generated,
        a_world_painter_get_screen_fill_red
    );

    #[test]
    fn world_painter_get_screen_fill_red_boundary() {
        fakes::boundary(old_fill_red, new_fill_red, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_ec90);
            let index = install_guarded(c, seed, &mut r, 0xb8);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
        });
    }

    pair_f0!(
        old_fill_green,
        new_fill_green,
        ssx3_ee::s09::f_002eecf0__generated,
        a_world_painter_get_screen_fill_green
    );

    #[test]
    fn world_painter_get_screen_fill_green_boundary() {
        fakes::boundary(old_fill_green, new_fill_green, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_ecf0);
            let index = install_guarded(c, seed, &mut r, 0xc0);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
        });
    }

    pair_f0!(
        old_fill_blue,
        new_fill_blue,
        ssx3_ee::s09::f_002eed50__generated,
        a_world_painter_get_screen_fill_blue
    );

    #[test]
    fn world_painter_get_screen_fill_blue_boundary() {
        fakes::boundary(old_fill_blue, new_fill_blue, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_ed50);
            let index = install_guarded(c, seed, &mut r, 0xc8);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
        });
    }

    // --- Lighting getter (table holder +0x1c, slot 0x148). --------------------------------------
    // Branches: table index (0..3 and -1), signed slot delta, pointer-loaded float word; every
    // seed reaches the real virtual callee wrapper. No unreached branches.

    pair_f0!(
        old_lighting28,
        new_lighting28,
        ssx3_ee::s09::f_002eeff0__generated,
        a_world_painter_get_lighting28
    );

    #[test]
    fn world_painter_get_lighting28_boundary() {
        fakes::boundary(old_lighting28, new_lighting28, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_eff0);
            let index = install_view(c, seed, &mut r, WP_HOLDER_IRRADIANCE, 0x148);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
        });
    }

    // --- Irradiance-name getters (table holder +0x1c, slots 0x128/0x130/0x138). -----------------
    // Branches: custom-flag nonzero (1 and the sign bit, returns gp+0x24c0 with no call) and
    // zero (table path, returns the virtual callee's pointer); table index/delta as above. No
    // unreached branches.

    pair_u64!(
        old_name0,
        new_name0,
        ssx3_ee::s09::f_002ef0e8__generated,
        a_world_painter_get_irradiance_name0
    );

    #[test]
    fn world_painter_get_irradiance_name0_boundary() {
        fakes::boundary(old_name0, new_name0, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_f0e8);
            if !set_custom_flag(c, seed) {
                let index = install_name_view(c, seed, &mut r, 0x128);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
            } else {
                c.g[A0][0] = r.next_u32() as u64;
            }
        });
    }

    pair_u64!(
        old_name1,
        new_name1,
        ssx3_ee::s09::f_002ef140__generated,
        a_world_painter_get_irradiance_name1
    );

    #[test]
    fn world_painter_get_irradiance_name1_boundary() {
        fakes::boundary(old_name1, new_name1, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_f140);
            if !set_custom_flag(c, seed) {
                let index = install_name_view(c, seed, &mut r, 0x130);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
            } else {
                c.g[A0][0] = r.next_u32() as u64;
            }
        });
    }

    pair_u64!(
        old_name2,
        new_name2,
        ssx3_ee::s09::f_002ef198__generated,
        a_world_painter_get_irradiance_name2
    );

    #[test]
    fn world_painter_get_irradiance_name2_boundary() {
        fakes::boundary(old_name2, new_name2, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_f198);
            if !set_custom_flag(c, seed) {
                let index = install_name_view(c, seed, &mut r, 0x138);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | index as u64;
            } else {
                c.g[A0][0] = r.next_u32() as u64;
            }
        });
    }

    // --- WorldPainter_SetScriptSurfaceMode. -----------------------------------------------------
    // Leaf (no calls; boundary_mapped with kernel_map and no skipped ranges). Branches: the
    // whole 64-bit nonzero test (0, 1, low sign bit, high-only nonzero, high sign bit, random)
    // and both gp stores.

    pair_u64!(
        old_mode,
        new_mode,
        ssx3_ee::s09::f_002ef368__generated,
        a_world_painter_set_script_surface_mode
    );

    #[test]
    fn world_painter_set_script_surface_mode_boundary() {
        fakes::boundary_mapped(
            old_mode,
            new_mode,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_f368);
                let painter = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 1u64 << 32,
                    4 => 0x8000_0000_0000_0000,
                    _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
                };
                c.g[A0][0] = painter;
                c.bus.write32(GAME_GP.wrapping_add(GP_IN_NIS), r.next_u32());
                c.bus
                    .write32(GAME_GP.wrapping_add(GP_PLANTS_ENABLE), r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldPainter_SetIrradianceOverride. ----------------------------------------------------
    // Branches: null name (clear flag, no call); non-null name with aligned private string
    // (empty/long, low pointer plus nonzero high bits, and high-only nonzero passing pointer 0);
    // the real strcpy is composed on both sides. No unreached branches.

    pair_void!(
        old_irradiance,
        new_irradiance,
        ssx3_ee::s09::f_002ef378__generated,
        a_world_painter_set_irradiance_override
    );

    #[test]
    fn world_painter_set_irradiance_override_boundary() {
        fakes::boundary(old_irradiance, new_irradiance, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_f378);
            let dest = GAME_GP.wrapping_add(GP_CUSTOM_IRRADIANCE_TEXT);
            fill(c, &mut r, dest, 0x40 / 4);
            c.bus.write32(
                GAME_GP.wrapping_add(GP_CUSTOM_IRRADIANCE_ACTIVE),
                r.next_u32(),
            );
            match seed % 4 {
                0 => c.g[A0][0] = 0,
                1 => {
                    put_str(c, NAME, "sunset");
                    c.g[A0][0] = NAME as u64;
                }
                2 => {
                    put_str(c, NAME, "abcdefghijklmno");
                    let high = (r.next_u32() as u64) << 32;
                    c.g[A0][0] = high | NAME as u64;
                }
                _ => {
                    let high = (r.next_u32() as u64) | 1;
                    c.g[A0][0] = high << 32;
                }
            }
        });
    }

    // --- cAirStreamerFX_Reset. ------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with kernel_map and no skipped ranges). Branches: rider
    // view index negative (sign bit, -1) -> mode 0x12 and v0=1, and nonnegative (0, max,
    // random) -> mode 0x19 and v0=0; all four field stores (start/head/count/len). No
    // unreached branches.

    pair_u64!(
        old_reset,
        new_reset,
        ssx3_ee::s09::f_002ef6a0__generated,
        a_c_air_streamer_fx_reset
    );

    #[test]
    fn c_air_streamer_fx_reset_boundary() {
        fakes::boundary_mapped(
            old_reset,
            new_reset,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_f6a0);
                fill(c, &mut r, SELF, 0x20 / 4);
                c.bus.write32(SELF, RIDER);
                let view = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0x7fff_ffff,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                c.bus.write32(RIDER.wrapping_add(RIDER_VIEW_INDEX), view);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cAirStreamerFX_Update. -----------------------------------------------------------------
    // Gated fakes answer Rider_GetMainState and AI_GetFrameCounter from CFG words so the old
    // twin and typed side see identical calls/answers; the real generated wrappers still log
    // both calls. Branches: main state 1 (build: bone reads from two arrays, scaled/sub/added
    // ribbon p0/p1, ring head write before frame check) and other states (approach count >2,
    // in -2..2, <=-3); frame counter odd/fixed-skip and even/advance (head wrap mod 25 from
    // 0..49 incl. 24,25,49, count<len room true/false, old-slot copy to new slot); texture start
    // below 0 (add 1), in range, above 1 (subtract 1); rate-60 branch and the tick conversion
    // branch is typed-only below. No unreached branches.

    fn fake_rider_main_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_main_state),
                ssx3_ee::s00::f_0011fe98__generated,
            );
        }
        let v = c.bus.read32(CFG_STATE);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ai_frame_counter(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ai_frame_counter),
                ssx3_ee::s00::f_001298c8__generated,
            );
        }
        let v = c.bus.read32(CFG_FRAME);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011FE98),
            fake_rider_main_state,
            prev_cell(fake_rider_main_state),
        );
        hook(
            addr_of_mut!(ssx3_ee::s00::OVERRIDE_001298C8),
            fake_ai_frame_counter,
            prev_cell(fake_ai_frame_counter),
        );
    }

    pair_u64!(
        old_update,
        new_update,
        ssx3_ee::s09::f_002ef6d0__generated,
        a_c_air_streamer_fx_update
    );

    #[test]
    fn c_air_streamer_fx_update_boundary() {
        fakes::boundary(old_update, new_update, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_f6d0);
            arm();
            c.bus.write32(GATE, MAGIC);
            c.bus.write32(SELF.wrapping_add(STREAMER_RIDER), RIDER);
            c.bus.write32(SELF.wrapping_add(STREAMER_RING), RING);
            let head = [0u32, 1, 2, 23, 24, 25, 49][(seed % 7) as usize];
            c.bus.write32(SELF.wrapping_add(STREAMER_HEAD), head);
            let count = [
                0u32,
                1,
                2,
                3,
                4,
                7,
                0x7fff_ffff,
                0xffff_ffff,
                0xffff_fffe,
                0xffff_fffd,
                0xffff_fffc,
                0x8000_0000,
            ][((seed / 3) % 12) as usize];
            c.bus.write32(SELF.wrapping_add(STREAMER_COUNT), count);
            let start = match seed % 6 {
                0 => 0u32,
                1 => 0x3f00_0000,
                2 => 0x3f80_0000,
                3 => 0xbf80_0000,
                4 => 0x7f7f_ffff,
                _ => r.edge_f32(),
            };
            c.bus.write32(SELF.wrapping_add(STREAMER_START), start);
            let len = [0u32, 1, 3, 5, 25, 0xffff_ffff][((seed / 5) % 6) as usize];
            c.bus.write32(SELF.wrapping_add(STREAMER_LEN), len);

            c.bus.write32(RIDER.wrapping_add(RIDER_MODEL), MODEL);
            c.bus.write32(RIDER.wrapping_add(RIDER_BONE_HIPS), seed % 4);
            c.bus
                .write32(RIDER.wrapping_add(RIDER_BONE_BOARD_CHILD), (seed / 4) % 4);
            c.bus.write32(MODEL.wrapping_add(MODEL_SKEL), BONES_A);
            c.bus
                .write32(MODEL.wrapping_add(MODEL_SKEL_SCALED), BONES_B);
            fill(c, &mut r, BONES_A, 0x200 / 4);
            fill(c, &mut r, BONES_B, 0x200 / 4);
            c.note_block(BONES_A, 0x200);
            c.note_block(BONES_B, 0x200);
            let vel: [u32; 4] = match seed % 4 {
                0 => [
                    3.0f32.to_bits(),
                    4.0f32.to_bits(),
                    0.0f32.to_bits(),
                    0.0f32.to_bits(),
                ],
                1 => [
                    1.0f32.to_bits(),
                    2.0f32.to_bits(),
                    2.0f32.to_bits(),
                    4.0f32.to_bits(),
                ],
                2 => [0u32, 0, 0, 0],
                _ => [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
            };
            for (i, w) in vel.iter().enumerate() {
                c.bus
                    .write32(RIDER.wrapping_add(RIDER_VELOCITY) + 4 * i as u32, *w);
            }
            fill(c, &mut r, RING, 0x1000 / 4);

            let state = match seed % 4 {
                0 => 1u32,
                1 => 1,
                2 => 0,
                _ => {
                    if seed % 8 == 3 {
                        2
                    } else {
                        0xffff_ffff
                    }
                }
            };
            c.bus.write32(CFG_STATE, state);
            let frame = match seed % 8 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_fffe,
                5 => 0xffff_ffff,
                6 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(CFG_FRAME, frame);

            let scale = match seed % 4 {
                0 => 0.5f32.to_bits(),
                1 => r.edge_f32(),
                _ => 0x3f33_3333,
            };
            let scroll = match seed % 5 {
                1 => r.edge_f32(),
                _ => 0x392e_c33e,
            };
            c.bus.write32(GAME_GP.wrapping_sub(GP_VECTOR_SCALE), scale);
            c.bus.write32(GAME_GP.wrapping_sub(GP_SCROLL_SCALE), scroll);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | SELF as u64;
        });
    }

    /// The air streamer after `ticks` updates at `hz` (the typed body's rate handling; the
    /// boundary oracle is 60 Hz only): `(head, count, texture start)`. `fx` is a fresh address
    /// per run so the 60 Hz clock keyed by it starts clean.
    fn rate_after(hz: u32, ticks: u32, fx: u32, airborne: bool) -> (u32, u32, f32) {
        let mut machine = crate::difftest::fresh();
        let c = &mut *machine;
        let mut r = prepare(c, 1, 0x002e_f6d0);
        arm();
        c.bus.write32(GATE, MAGIC);
        ssx3_game_base::tick::set_for_test(c, hz);
        c.bus.write32(CFG_STATE, if airborne { 1 } else { 0 });
        c.bus.write32(fx.wrapping_add(STREAMER_RIDER), RIDER);
        c.bus.write32(fx.wrapping_add(STREAMER_RING), RING);
        c.bus.write32(fx.wrapping_add(STREAMER_HEAD), 0);
        c.bus.write32(
            fx.wrapping_add(STREAMER_COUNT),
            if airborne { 0 } else { 20 },
        );
        c.bus
            .write32(fx.wrapping_add(STREAMER_START), 0.5f32.to_bits());
        c.bus.write32(fx.wrapping_add(STREAMER_LEN), 25);
        c.bus.write32(RIDER.wrapping_add(RIDER_MODEL), MODEL);
        c.bus.write32(RIDER.wrapping_add(RIDER_BONE_HIPS), 0);
        c.bus.write32(RIDER.wrapping_add(RIDER_BONE_BOARD_CHILD), 1);
        c.bus.write32(MODEL.wrapping_add(MODEL_SKEL), BONES_A);
        c.bus
            .write32(MODEL.wrapping_add(MODEL_SKEL_SCALED), BONES_B);
        fill(c, &mut r, BONES_A, 0x200 / 4);
        fill(c, &mut r, BONES_B, 0x200 / 4);
        c.note_block(BONES_A, 0x200);
        c.note_block(BONES_B, 0x200);
        for (i, w) in [100.0f32.to_bits(), 0, 0, 0].iter().enumerate() {
            c.bus
                .write32(RIDER.wrapping_add(RIDER_VELOCITY) + 4 * i as u32, *w);
        }
        fill(c, &mut r, RING, 0x400 / 4);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_VECTOR_SCALE), 0x3f33_3333);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_SCROLL_SCALE), 0x392e_c33e);
        for t in 0..ticks {
            c.bus.write32(CFG_FRAME, t);
            c.g[A0][0] = sx(fx);
            a_c_air_streamer_fx_update(c);
        }
        (
            c.bus.read32(fx.wrapping_add(STREAMER_HEAD)),
            c.bus.read32(fx.wrapping_add(STREAMER_COUNT)),
            f32::from_bits(c.bus.read32(fx.wrapping_add(STREAMER_START))),
        )
    }

    /// The air streamer records 30 points per second, fades two points per 60 Hz frame after
    /// landing and scrolls at the same speed at 120 and 240 Hz as at 60 Hz.
    #[test]
    fn c_air_streamer_fx_update_follows_the_rate() {
        let mut fx = BASE + 0x10000;
        for airborne in [true, false] {
            for frames in [3u32, 8] {
                let at60 = rate_after(60, frames, fx, airborne);
                fx += 0x100;
                if airborne {
                    assert_eq!(
                        (at60.0, at60.1),
                        ((frames + 1) / 2, (frames + 1) / 2),
                        "{at60:?}"
                    );
                } else {
                    assert_eq!(at60.1, 20 - 2 * frames, "{at60:?}");
                }
                for hz in [120u32, 240] {
                    let at = rate_after(hz, frames * hz / 60, fx, airborne);
                    fx += 0x100;
                    assert_eq!(
                        (at.0, at.1),
                        (at60.0, at60.1),
                        "{hz} Hz {airborne} {frames}: {at:?} vs {at60:?}"
                    );
                    let d = (at.2 - at60.2).abs();
                    assert!(
                        d.min((1.0 - d).abs()) < 1e-4,
                        "{hz} Hz {airborne} {frames}: start {} vs {}",
                        at.2,
                        at60.2
                    );
                }
            }
        }
    }
}
