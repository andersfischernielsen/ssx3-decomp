//! `worldlightman_2` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-2`): the world-light contribution/distance evaluators, the
//! rider cheat-code hooks, a spark-emitter constructor, the handle-null predicate and the
//! visual-effects deleting destructors from `src/visualfx/worldlightman.cpp`.
//!
//! Guest light records, points, v-tables and objects stay in guest RAM at their original
//! layouts, reached through named offsets. `WorldLightMan_LightContribution` calls the light
//! distance evaluator natively through the shared [`light_distance_core`] (a Rust result, no
//! guest stack scratch); its boundary test drops only the old body's internal `0x2f6168` call
//! record with a mapped boundary, like the other composed internal callees. Calls into code
//! that is still register-level (the replay-stream v-table Read slot, `operator delete`,
//! `TransitionEffect_FreeData`) stay whole 64-bit `call_full` calls by address, so the call logs
//! match the generated twins'.
//!
//! Floats: every scalar FPU operation in the light math runs on [`FpuF32`] in the old operation
//! order (the `(dx*dx + dy*dy) + dz*dz` association, attenuation `1 - (d - start) * slope`,
//! `(100 / d) < 1`, `(falloff * intensity) * attenuation`, the squared `^exp` loops and the
//! penumbra ramp). No plain `f32` arithmetic reaches memory or a comparison.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers; the
//! dispatcher resume entries of the two `^exp` loops (native code charges no cycles and its
//! byte-sized exponents finish in at most eight iterations, so it never unwinds at a back edge);
//! FPU/GPR scratch leftovers; stale argument lanes for callees that ignore them (the stream
//! Read slot gets its three arguments plus the forwarded whole stream lane the old body leaves
//! in `a3`, and destructor callees get `this` and the masked delete flag). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::ParticleEmitter;
use ssx3_game_base::fog::with_fog_man;
use ssx3_game_base::race::rider_handler::{read_cheat_fx, with_cheat_fx};
use ssx3_game_base::vfx_man::{with_ai_vfx_man, with_vfx_man};

type R<T> = Result<T, Unwound>;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `sLight` fields read by the contribution and distance evaluators.
const LIGHT_TYPE: u32 = 0x10;
const LIGHT_INTENSITY: u32 = 0x14;
const LIGHT_SCALE: u32 = 0x18;
/// The light's radius (`sLight` +0x1c); the attenuation code also reads it as the range.
const LIGHT_RADIUS: u32 = 0x1c;
const LIGHT_DIR: u32 = 0x2c;
const LIGHT_POS: u32 = 0x38;
const LIGHT_COS_INNER: u32 = 0x5c;
const LIGHT_COS_OUTER: u32 = 0x60;
const LIGHT_FALLOFF: u32 = 0x64;
const LIGHT_EXPONENT: u32 = 0x65;

/// `gp`-relative attenuation thresholds (read as `gp - offset`): cone lights use the first
/// triple, coneless (type 2) lights the second.
const GP_CONE_RANGE_MIN: u32 = 0x38b0;
const GP_CONE_ATTEN_START: u32 = 0x38ac;
const GP_CONE_ATTEN_SLOPE: u32 = 0x38a8;
const GP_PLAIN_RANGE_MIN: u32 = 0x38a4;
const GP_PLAIN_ATTEN_START: u32 = 0x38a0;
const GP_PLAIN_ATTEN_SLOPE: u32 = 0x389c;

/// `100.0f` (the inverse-distance scale before the attenuation test).
const F_100: FpuF32 = FpuF32(0x42c8_0000);

/// Replay-stream v-table slot 2 (`{ i16 delta; u16; u32 fn }` at `vt+0x10`/`0x14`).
const STREAM_SLOT_READ: u32 = 0x10;
/// `RiderBase_LoadCheatCode` writes the code into `self + 4`, four bytes.
const CHEAT_OFFSET: u32 = 0x04;
const CHEAT_LEN: u64 = 4;

/// V-tables republished by the deleting destructors.
const VFX_VTABLE: u32 = 0x0048_8680;
const FOG_PARTICLE_VTABLE: u32 = 0x0048_8308;
const TRANSITION_EFFECT_VTABLE: u32 = 0x0048_80e0;
const VISUAL_EFFECTS_MAN_VTABLE: u32 = 0x0048_7da0;
const AI_VISUAL_EFFECTS_MAN_VTABLE: u32 = 0x0048_7d78;

/// The still-register-level callees.
/// `void __builtin_delete(void* ptr)` (0x0031_7e50).
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `void TransitionEffect_FreeData(TransitionEffect* self)` (0x002e_4d30).
const TRANSITION_EFFECT_FREE_DATA: u32 = 0x002e_4d30;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn read_f32(c: &mut Cpu, addr: u32) -> FpuF32 {
    FpuF32(c.bus.read32(addr))
}

/// The point a pointer adapter reads once: three words at `pos`. The read goes through a peek,
/// so a point inside a typed object (an adopted entry's position) is seen as its current bytes.
fn read_point(c: &mut Cpu, pos: u32) -> [FpuF32; 3] {
    c.peek_span(pos, 12, |c| {
        [
            read_f32(c, pos),
            read_f32(c, pos.wrapping_add(4)),
            read_f32(c, pos.wrapping_add(8)),
        ]
    })
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- WorldLightMan light math. -----------------------------------------------------------------

/// The light-distance result: distance, inverse distance and (when requested) the facing
/// cosine `-dot(light.dir, light.pos - point) / dist`.
#[derive(Clone, Copy)]
struct LightSample {
    dist: FpuF32,
    inv_dist: FpuF32,
    facing: Option<FpuF32>,
}

/// The shared evaluator of `WorldLightMan_LightDistance` (0x002f6168): `None` when the point is
/// outside the light's radius; otherwise the distance (1 at the centre), its inverse and the
/// optional facing cosine. The point comes by value (the light math never takes a pointer to
/// it). Only reads `light.dir` when `facing` is requested, as the old body skips it for coneless
/// lights.
fn light_distance_core(
    c: &mut Cpu,
    point: [FpuF32; 3],
    light: u32,
    facing: bool,
) -> Option<LightSample> {
    let [px, py, pz] = point;
    let lx = read_f32(c, light.wrapping_add(LIGHT_POS));
    let ly = read_f32(c, light.wrapping_add(LIGHT_POS + 4));
    let dx = lx - px;
    let lz = read_f32(c, light.wrapping_add(LIGHT_POS + 8));
    let dy = ly - py;
    let dx2 = dx * dx;
    let radius = read_f32(c, light.wrapping_add(LIGHT_RADIUS));
    let dz = lz - pz;
    let dy2 = dy * dy;
    let r2 = radius * radius;
    let dz2 = dz * dz;
    let d2 = (dx2 + dy2) + dz2;
    if r2.lt(d2) {
        return None;
    }
    let (dist, inv_dist) = if d2.eq_s(FpuF32::ZERO) {
        (FpuF32::ONE, FpuF32::ONE)
    } else {
        let dist = d2.sqrt();
        let inv_dist = FpuF32::ONE.div(dist);
        (dist, inv_dist)
    };
    let facing = if facing {
        let ux = read_f32(c, light.wrapping_add(LIGHT_DIR));
        let uy = read_f32(c, light.wrapping_add(LIGHT_DIR + 4));
        let uz = read_f32(c, light.wrapping_add(LIGHT_DIR + 8));
        let fx = dx * ux;
        let fy = dy * uy;
        let fz = dz * uz;
        let dot = (fx + fy) + fz;
        Some((-dot) * inv_dist)
    } else {
        None
    };
    Some(LightSample {
        dist,
        inv_dist,
        facing,
    })
}

/// Distance attenuation and the `(100 / d) < 1` near test. Returns `(attenuation, near, x)`.
fn attenuation(
    c: &mut Cpu,
    light: u32,
    dist: FpuF32,
    inv_dist: FpuF32,
    thresholds: [u32; 3],
) -> (FpuF32, bool, FpuF32) {
    let gp = c.g[GP][0] as u32;
    let range = read_f32(c, light.wrapping_add(LIGHT_RADIUS));
    let small = read_f32(c, gp.wrapping_sub(thresholds[0]));
    let attenuation = if range.lt(small) {
        FpuF32::ONE
    } else {
        let start = read_f32(c, gp.wrapping_sub(thresholds[1]));
        if dist.le(start) {
            FpuF32::ONE
        } else {
            let over = dist - start;
            let slope = read_f32(c, gp.wrapping_sub(thresholds[2]));
            FpuF32::ONE - over * slope
        }
    };
    let x = inv_dist * F_100;
    let near = x.lt(FpuF32::ONE);
    (attenuation, near, x)
}

/// The near-distance falloff power: `(100/d)^mode` (squared when not near, 1 for other modes).
fn falloff_weight(mode: i64, near: bool, x: FpuF32) -> FpuF32 {
    if !near {
        return FpuF32::ONE;
    }
    match mode {
        1 => x,
        2 => x * x,
        3 => {
            let x2 = x * x;
            x2 * x
        }
        _ => FpuF32::ONE,
    }
}

/// `base^exponent` by squaring, with the old switch table for exponents 0..4 and inverse-base
/// powi for negative byte exponents. A zero base with an exponent outside 0..4 gives zero.
fn cone_factor(base: FpuF32, exponent: i8) -> FpuF32 {
    match exponent {
        0 => FpuF32::ONE,
        1 => base,
        2 => base * base,
        3 => {
            let base2 = base * base;
            base2 * base
        }
        4 => {
            let base2 = base * base;
            let base3 = base2 * base;
            base3 * base
        }
        _ => {
            if base.eq_s(FpuF32::ZERO) {
                FpuF32::ZERO
            } else {
                let (base, count) = if exponent < 0 {
                    (FpuF32::ONE.div(base), (-(exponent as i32)) as u32)
                } else {
                    (base, exponent as u32)
                };
                powi(base, count)
            }
        }
    }
}

fn powi(mut base: FpuF32, mut n: u32) -> FpuF32 {
    let mut acc = FpuF32::ONE;
    while n != 0 {
        if n & 1 != 0 {
            acc = acc * base;
        }
        base = base * base;
        n >>= 1;
    }
    acc
}

/// Type 1: a cone light (false/zero when outside the radius or the outer cone).
fn cone_light(c: &mut Cpu, point: [FpuF32; 3], light: u32) -> FpuF32 {
    let Some(sample) = light_distance_core(c, point, light, true) else {
        return FpuF32::ZERO;
    };
    let cos = sample.facing.unwrap();
    let outer = read_f32(c, light.wrapping_add(LIGHT_COS_OUTER));
    if !outer.le(cos) {
        return FpuF32::ZERO;
    }
    let (attenuation, near, x) = attenuation(
        c,
        light,
        sample.dist,
        sample.inv_dist,
        [GP_CONE_RANGE_MIN, GP_CONE_ATTEN_START, GP_CONE_ATTEN_SLOPE],
    );
    let mode = c.bus.read8(light.wrapping_add(LIGHT_FALLOFF)) as i8 as i64;
    let falloff = falloff_weight(mode, near, x);
    let intensity = read_f32(c, light.wrapping_add(LIGHT_INTENSITY));
    let scale = read_f32(c, light.wrapping_add(LIGHT_SCALE));
    let attenuated = (falloff * intensity) * attenuation;
    let inner = read_f32(c, light.wrapping_add(LIGHT_COS_INNER));
    let exponent = c.bus.read8(light.wrapping_add(LIGHT_EXPONENT)) as i8;
    if inner.le(cos) {
        let cone = cone_factor(cos, exponent);
        scale * (attenuated * cone)
    } else {
        let inner_pow = cone_factor(inner, exponent);
        let ramp = (cos - outer).div(inner - outer);
        scale * ((attenuated * inner_pow) * ramp)
    }
}

/// Type 2: a light without a cone.
fn plain_light(c: &mut Cpu, point: [FpuF32; 3], light: u32) -> FpuF32 {
    let Some(sample) = light_distance_core(c, point, light, false) else {
        return FpuF32::ZERO;
    };
    let (attenuation, near, x) = attenuation(
        c,
        light,
        sample.dist,
        sample.inv_dist,
        [
            GP_PLAIN_RANGE_MIN,
            GP_PLAIN_ATTEN_START,
            GP_PLAIN_ATTEN_SLOPE,
        ],
    );
    let mode = c.bus.read8(light.wrapping_add(LIGHT_FALLOFF)) as i8 as i64;
    let falloff = falloff_weight(mode, near, x);
    let intensity = read_f32(c, light.wrapping_add(LIGHT_INTENSITY));
    let scale = read_f32(c, light.wrapping_add(LIGHT_SCALE));
    let attenuated = (falloff * intensity) * attenuation;
    scale * attenuated
}

// --- WorldLightMan_LightContribution (0x002f5d30). ---------------------------------------------

/// `float WorldLightMan_LightContribution(WorldLightMan* m, Vec3* point, Light* light)`
/// (0x002f5d30): the light's intensity at a point. Ambient lights (type 0) give their scale
/// (+0x18); a cone light (type 1) gives `scale * intensity * falloff * attenuation * cone`
/// inside the outer cone with the cone factor `cos^exp` inside the inner cone and the penumbra
/// ramp otherwise; type 2 gives `scale * intensity * falloff * attenuation`; other types give
/// 0. `m` is unused by the old body.
pub fn world_light_man_light_contribution(c: &mut Cpu, point: u32, light: u32) -> FpuF32 {
    let point = read_point(c, point);
    light_contribution_at(c, point, light)
}

/// The value core of [`world_light_man_light_contribution`]: the light's intensity at `point`,
/// given by value.
pub fn light_contribution_at(c: &mut Cpu, point: [FpuF32; 3], light: u32) -> FpuF32 {
    let kind = c.lw(light.wrapping_add(LIGHT_TYPE)) as i64;
    match kind {
        0 => read_f32(c, light.wrapping_add(LIGHT_SCALE)),
        1 => cone_light(c, point, light),
        2 => plain_light(c, point, light),
        _ => FpuF32::ZERO,
    }
}

// --- WorldLightMan_LightDistance (0x002f6168). -------------------------------------------------

/// `bool WorldLightMan_LightDistance(this, const Vec3* pos, const Light* light,
/// float* out_dist, float* out_inv /*t0*/, float* facing /*t1*/)` (0x002f6168): false when
/// `pos` is outside the light's radius. Otherwise stores the distance (1 at the centre), its
/// inverse and, when `facing` is non-null (whole 64-bit lane), the facing cosine. Store order
/// matches the old body (facing, distance, inverse).
pub fn world_light_man_light_distance(
    c: &mut Cpu,
    pos: u32,
    light: u32,
    out_dist: u32,
    out_inv: u32,
    facing: u64,
) -> u32 {
    let want_facing = facing != 0;
    let point = read_point(c, pos);
    let Some(sample) = light_distance_core(c, point, light, want_facing) else {
        return 0;
    };
    if let Some(cos) = sample.facing {
        c.bus.write32(facing as u32, cos.0);
    }
    c.bus.write32(out_dist, sample.dist.0);
    c.bus.write32(out_inv, sample.inv_dist.0);
    1
}

// --- RiderBase cheat-code hooks. ---------------------------------------------------------------

/// `void RiderBase_RenderCheatCode(RiderBase* r)` (0x002f6908): render hook with no cheat
/// code to draw. Leaves `v0` untouched.
pub fn rider_base_render_cheat_code() {}

/// `void RiderBase_LoadCheatCode(RiderBase* self, const sCheatCode* code)` (0x002f6a90): call
/// the replay stream's Read slot (slot 2 at `vt+0x10`/`0x14`) with
/// `(code + delta, self + 4, 4)`, forwarding the whole code lane in `a3` as the old body does.
pub fn rider_base_load_cheat_code(c: &mut Cpu, this: u32, stream_full: u64) -> R<()> {
    let stream = stream_full as u32;
    let vt = c.lw(stream) as u32;
    let delta = c.lh(vt.wrapping_add(STREAM_SLOT_READ)) as u32;
    let target = c.lw(vt.wrapping_add(STREAM_SLOT_READ + 4)) as u32;
    let stream_this = sx(stream.wrapping_add(delta));
    let dst_lo = this.wrapping_add(CHEAT_OFFSET);
    let dst = sx(dst_lo);
    // The stream's reader writes the four cheat-state bytes at `dst`.
    c.lend_at(&[dst_lo], |c| {
        call_full(
            c,
            target,
            [stream_this, dst, CHEAT_LEN, stream_full, 0, 0, 0, 0],
        )
    })?;
    Ok(())
}

/// `void RiderBase_ClearCheatCodeEvents(Rider* rider)` (0x002f6b28): clear the low
/// cheat-event bits of the byte at `+7`, leaving the masked value in `v0`.
pub fn rider_base_clear_cheat_code_events(c: &mut Cpu, this: u32) -> u32 {
    let byte = read_cheat_fx(c, this, |x| x.m_cheat_state.m_misc) as u32;
    let masked = byte & 0x8f;
    with_cheat_fx(c, this, |x| x.m_cheat_state.m_misc = masked as u8);
    masked
}

/// `int RiderBase_GetCheatCodeEvents(Rider* rider)` (0x002f6b38): the high cheat-event bits of
/// the byte at `+7`.
pub fn rider_base_get_cheat_code_events(c: &mut Cpu, this: u32) -> u32 {
    let byte = read_cheat_fx(c, this, |x| x.m_cheat_state.m_misc) as u32;
    byte & 0x70
}

// --- Small leaves. -----------------------------------------------------------------------------

/// `void* BoardSparkEmitter_ctor(BoardSparkEmitter* e)` (0x002f7a68): the constructor adopts the
/// `tParticleEmitter` at `e` (its base, at offset 0) and returns its whole argument.
pub fn board_spark_emitter_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    c.object::<ParticleEmitter>(this_full as u32);
    this_full
}

/// `bool PS2VisualEffectsMan_IsHandleNull(Handle* h)` (0x002f7be0): true when the handle's
/// first word is 0.
pub fn ps2_visual_effects_man_is_handle_null(c: &mut Cpu, handle: u32) -> u32 {
    let word = c.lw(handle);
    (word < 1) as u32
}

// --- Deleting destructors. ---------------------------------------------------------------------

/// Republish `vtable` at `this + off`, then delete the object with `operator delete` when bit 0
/// of the flags is set. Returns the old body's live `v0`: the v-table word on the non-delete
/// path, the callee's whole `v0` on the delete path.
fn deleting_dtor(c: &mut Cpu, this_full: u64, flags_full: u64, off: u32, vtable: u32) -> R<u64> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(off), vtable as u64);
    delete_tail(c, this_full, flags_full, vtable)
}

/// The deleting destructors of the managers with a typed v-table field: `set_vptr` republishes
/// `vtable` through the typed manager, then the shared tail runs.
fn typed_deleting_dtor(
    c: &mut Cpu,
    this_full: u64,
    flags_full: u64,
    vtable: u32,
    set_vptr: impl FnOnce(&mut Cpu, u32),
) -> R<u64> {
    set_vptr(c, this_full as u32);
    delete_tail(c, this_full, flags_full, vtable)
}

/// The tail of a deleting destructor: `operator delete` when bit 0 of the flags is set; else the
/// live `v0` is the v-table word.
fn delete_tail(c: &mut Cpu, this_full: u64, flags_full: u64, vtable: u32) -> R<u64> {
    let tail = flags_full & 1;
    if tail != 0 {
        return call_full(c, OPERATOR_DELETE, [this_full, tail, 0, 0, 0, 0, 0, 0]);
    }
    Ok(vtable as u64)
}

/// The `TransitionEffect` family's destructor: republish the v-table at `this + 0` and call
/// `TransitionEffect_FreeData(this)` when bit 0 of the flags is set. Returns the live `v0`.
fn free_effect_data_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this, TRANSITION_EFFECT_VTABLE as u64);
    let tail = flags_full & 1;
    if tail != 0 {
        return call_full(
            c,
            TRANSITION_EFFECT_FREE_DATA,
            [this_full, tail, 0, 0, 0, 0, 0, 0],
        );
    }
    Ok(TRANSITION_EFFECT_VTABLE as u64)
}

/// The fog manager's destructors: the typed v-table field, then the shared tail.
fn fog_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    typed_deleting_dtor(c, this_full, flags_full, FOG_PARTICLE_VTABLE, |c, this| {
        with_fog_man(c, this, |m| m.vptr = FOG_PARTICLE_VTABLE)
    })
}

/// `VfxComponent_dtor` (0x2f7bf0): v-table at `+0`.
pub fn vfx_component_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, 0, VFX_VTABLE)
}

/// `VfxPowerUpFXToggles_dtor` (0x2f7f00): v-table at `+0`.
pub fn vfx_power_up_fx_toggles_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, 0, VFX_VTABLE)
}

/// `cPS2FogParticleMan_BaseDtor` (0x2f7f30): v-table at `+4`.
pub fn c_ps2_fog_particle_man_base_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    fog_man_dtor(c, this_full, flags_full)
}

/// `cPS2FogParticleMan_dtor` (0x2f7f60): v-table at `+4`.
pub fn c_ps2_fog_particle_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    fog_man_dtor(c, this_full, flags_full)
}

/// `VfxSplashToggles_dtor` (0x2f7f90): v-table at `+0`.
pub fn vfx_splash_toggles_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, 0, VFX_VTABLE)
}

/// `TransitionEffect_dtor` (0x2f8000): v-table at `+0`, frees the effect data.
pub fn transition_effect_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    free_effect_data_dtor(c, this_full, flags_full)
}

/// `TransitionEffect_FadeDtor` (0x2f8030): v-table at `+0`, frees the effect data.
pub fn transition_effect_fade_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    free_effect_data_dtor(c, this_full, flags_full)
}

/// `TransitionWipe_dtor` (0x2f80d8): v-table at `+0`, frees the effect data.
pub fn transition_wipe_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    free_effect_data_dtor(c, this_full, flags_full)
}

/// `TransitionEffect_RandomDtor` (0x2f8108): v-table at `+0`, frees the effect data.
pub fn transition_effect_random_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    free_effect_data_dtor(c, this_full, flags_full)
}

/// `VfxSnowfallToggles_dtor` (0x2f8138): v-table at `+0`.
pub fn vfx_snow_fall_toggles_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, 0, VFX_VTABLE)
}

/// `VfxBoardTrail_dtor` (0x2f8188): v-table at `+0`.
pub fn vfx_board_trail_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, 0, VFX_VTABLE)
}

/// `VfxLightGlow_dtor` (0x2f81f0): v-table at `+0`.
pub fn vfx_light_glow_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, 0, VFX_VTABLE)
}

/// `VfxDepthFog_dtor` (0x2f8220): v-table at `+0`.
pub fn vfx_depth_fog_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, 0, VFX_VTABLE)
}

/// `VfxHeightFog_dtor` (0x2f8250): v-table at `+0`.
pub fn vfx_height_fog_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, 0, VFX_VTABLE)
}

/// `VfxShadow_dtor` (0x2f8280): v-table at `+0`.
pub fn vfx_shadow_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, 0, VFX_VTABLE)
}

/// `VfxSnowSurface_dtor` (0x2f82b0): v-table at `+0`.
pub fn vfx_snow_surface_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, 0, VFX_VTABLE)
}

/// `VfxFlags_dtor` (0x2f82e0): v-table at `+0`.
pub fn vfx_flags_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    deleting_dtor(c, this_full, flags_full, 0, VFX_VTABLE)
}

/// `VisualEffectsMan_dtor` (0x2f8310): v-table at `+0x44`.
pub fn visual_effects_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    typed_deleting_dtor(
        c,
        this_full,
        flags_full,
        VISUAL_EFFECTS_MAN_VTABLE,
        |c, this| with_vfx_man(c, this, |m| m.vptr = VISUAL_EFFECTS_MAN_VTABLE),
    )
}

/// `AIVisualEffectsMan_dtor` (0x2f8340): v-table at `+4`.
pub fn aivisual_effects_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    typed_deleting_dtor(
        c,
        this_full,
        flags_full,
        AI_VISUAL_EFFECTS_MAN_VTABLE,
        |c, this| with_ai_vfx_man(c, this, |m| m.vptr = AI_VISUAL_EFFECTS_MAN_VTABLE),
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    c.g[V0][0] = sx(v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_world_light_man_light_contribution(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = world_light_man_light_contribution(c, arg(c, 1), arg(c, 2));
    c.f[0] = result.0;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_world_light_man_light_distance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v =
        world_light_man_light_distance(c, arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4), arg64(c, 5));
    done_u32(c, ra, v);
}

fn a_rider_base_render_cheat_code(c: &mut Cpu) {
    let ra = c.g[RA][0];
    rider_base_render_cheat_code();
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_rider_base_load_cheat_code(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_load_cheat_code(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_rider_base_clear_cheat_code_events(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = rider_base_clear_cheat_code_events(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_rider_base_get_cheat_code_events(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = rider_base_get_cheat_code_events(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_board_spark_emitter_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = board_spark_emitter_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ps2_visual_effects_man_is_handle_null(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_visual_effects_man_is_handle_null(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_vfx_component_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_component_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_power_up_fx_toggles_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_power_up_fx_toggles_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_ps2_fog_particle_man_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_fog_particle_man_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_ps2_fog_particle_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_fog_particle_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_splash_toggles_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_splash_toggles_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_transition_effect_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = transition_effect_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_transition_effect_fade_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = transition_effect_fade_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_transition_wipe_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = transition_wipe_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_transition_effect_random_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = transition_effect_random_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_snow_fall_toggles_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_snow_fall_toggles_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_board_trail_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_board_trail_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_light_glow_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_light_glow_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_depth_fog_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_depth_fog_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_height_fog_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_height_fog_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_shadow_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_shadow_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_snow_surface_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_snow_surface_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_vfx_flags_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_flags_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_visual_effects_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = visual_effects_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_aivisual_effects_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = aivisual_effects_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_5d30,
        a_world_light_man_light_contribution,
        "WorldLightMan_LightContribution",
    ),
    (
        0x002f_6168,
        a_world_light_man_light_distance,
        "WorldLightMan_LightDistance",
    ),
    (
        0x002f_6908,
        a_rider_base_render_cheat_code,
        "RiderBase_RenderCheatCode",
    ),
    (
        0x002f_6a90,
        a_rider_base_load_cheat_code,
        "RiderBase_LoadCheatCode",
    ),
    (
        0x002f_6b28,
        a_rider_base_clear_cheat_code_events,
        "RiderBase_ClearCheatCodeEvents",
    ),
    (
        0x002f_6b38,
        a_rider_base_get_cheat_code_events,
        "RiderBase_GetCheatCodeEvents",
    ),
    (
        0x002f_7a68,
        a_board_spark_emitter_ctor,
        "BoardSparkEmitter_ctor",
    ),
    (
        0x002f_7be0,
        a_ps2_visual_effects_man_is_handle_null,
        "PS2VisualEffectsMan_IsHandleNull",
    ),
    (0x002f_7bf0, a_vfx_component_dtor, "VfxComponent_dtor"),
    (
        0x002f_7f00,
        a_vfx_power_up_fx_toggles_dtor,
        "VfxPowerUpFXToggles_dtor",
    ),
    (
        0x002f_7f30,
        a_c_ps2_fog_particle_man_base_dtor,
        "cPS2FogParticleMan_BaseDtor",
    ),
    (
        0x002f_7f60,
        a_c_ps2_fog_particle_man_dtor,
        "cPS2FogParticleMan_dtor",
    ),
    (
        0x002f_7f90,
        a_vfx_splash_toggles_dtor,
        "VfxSplashToggles_dtor",
    ),
    (
        0x002f_8000,
        a_transition_effect_dtor,
        "TransitionEffect_dtor",
    ),
    (
        0x002f_8030,
        a_transition_effect_fade_dtor,
        "TransitionEffect_FadeDtor",
    ),
    (0x002f_80d8, a_transition_wipe_dtor, "TransitionWipe_dtor"),
    (
        0x002f_8108,
        a_transition_effect_random_dtor,
        "TransitionEffect_RandomDtor",
    ),
    (
        0x002f_8138,
        a_vfx_snow_fall_toggles_dtor,
        "VfxSnowfallToggles_dtor",
    ),
    (0x002f_8188, a_vfx_board_trail_dtor, "VfxBoardTrail_dtor"),
    (0x002f_81f0, a_vfx_light_glow_dtor, "VfxLightGlow_dtor"),
    (0x002f_8220, a_vfx_depth_fog_dtor, "VfxDepthFog_dtor"),
    (0x002f_8250, a_vfx_height_fog_dtor, "VfxHeightFog_dtor"),
    (0x002f_8280, a_vfx_shadow_dtor, "VfxShadow_dtor"),
    (0x002f_82b0, a_vfx_snow_surface_dtor, "VfxSnowSurface_dtor"),
    (0x002f_82e0, a_vfx_flags_dtor, "VfxFlags_dtor"),
    (
        0x002f_8310,
        a_visual_effects_man_dtor,
        "VisualEffectsMan_dtor",
    ),
    (
        0x002f_8340,
        a_aivisual_effects_man_dtor,
        "AIVisualEffectsMan_dtor",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `worldlightman_2`).
    const GATE: u32 = DATA + 0x3f40;
    const MAGIC: u32 = 0x5e27_002c;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE + 0x3_ff00;
    const POINT: u32 = BASE + 0x1000;
    const LIGHT: u32 = BASE + 0x1100;
    const LD_POS: u32 = BASE + 0x4000;
    const LD_LIGHT: u32 = BASE + 0x4100;
    const LD_OUT: u32 = BASE + 0x4200;
    const LOAD_SELF: u32 = BASE + 0x5000;
    const LOAD_STREAM: u32 = BASE + 0x5100;
    const LOAD_VT: u32 = BASE + 0x5200;
    const CHEAT: u32 = BASE + 0x6000;
    const HANDLE: u32 = BASE + 0x6100;
    const DTOR_THIS: u32 = BASE + 0x1_0000;
    /// The emitter the spark constructor adopts: 0x150 bytes of its own, nothing else.
    const EMITTER_THIS: u32 = BASE + 0x2_0000;

    const ENTRY_CONTRIBUTION: u32 = 0x002f_5d30;
    const ENTRY_DISTANCE: u32 = 0x002f_6168;
    const ENTRY_RENDER_CHEAT: u32 = 0x002f_6908;
    const ENTRY_LOAD_CHEAT: u32 = 0x002f_6a90;
    const ENTRY_CLEAR_EVENTS: u32 = 0x002f_6b28;
    const ENTRY_GET_EVENTS: u32 = 0x002f_6b38;
    const ENTRY_EMITTER_CTOR: u32 = 0x002f_7a68;
    const ENTRY_IS_HANDLE_NULL: u32 = 0x002f_7be0;

    /// The exponent-switch jump tables (`D_00487CF0`, `D_00487D10`) the old body reads.
    const INNER_TABLE_AT: u32 = 0x0048_7cf0;
    const PENUMBRA_TABLE_AT: u32 = 0x0048_7d10;
    const INNER_TABLE: [u32; 5] = [
        0x002f_5eb8,
        0x002f_5ec8,
        0x002f_5ed4,
        0x002f_5ee0,
        0x002f_5ef0,
    ];
    const PENUMBRA_TABLE: [u32; 5] = [
        0x002f_5f90,
        0x002f_5fa4,
        0x002f_5fa0,
        0x002f_5fac,
        0x002f_5fbc,
    ];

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
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_DELETE, ra);
    }

    fn fake_free_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_free_data),
                ssx3_ee::s09::f_002e4d30__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, TRANSITION_EFFECT_FREE_DATA, ra);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4D30),
                fake_free_data,
                prev_cell(fake_free_data),
            );
        });
    }

    macro_rules! pair_v0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    macro_rules! pair_f0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write32(RESULT, c.f[0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write32(RESULT, c.f[0]);
            }
        };
    }

    // --- WorldLightMan_LightContribution (0x2f5d30). -------------------------------------------
    // The typed body evaluates LightDistance through the shared native core; the mapped
    // boundary drops only the old body's internal 0x2f6168 call record.
    //
    // Branches reached over the 512 seeds (case = seed % 64, 8 seeds each):
    // - type 0 ambient (cases 0,1); types 3, 4, -1 and 0x80000000 (2..5)
    // - cone outside radius (6,7); inside radius but cos < cos_outer (8,9)
    // - penumbra exponent table 0..4 and powi 5, 7, 12, -1, -3, -128 (10..19); penumbra
    //   inner == 0 with exponent 5 (20); negative-exponent inverse base (18,19,30)
    // - inner-cone exponent table 0..4 and powi 5, 7, -1, -3, 127 (22..30,32); inner cos == 0
    //   with exponent 5 (31); cos == cos_inner boundary equality (62)
    // - near falloff modes 0, 1, 2, 3, 4, -1, 100 (33..39, 43,44,52..58,59)
    // - attenuation arms: range < min (40,49), dist <= start (41,45,50), over (most cases),
    //   dist == start boundary (45), radius == dist boundary (46,60), d2 == 0 (47,61)
    // - penumbra cos == cos_outer equality (63); plain outside radius (48) and all near/far
    //   falloff modes
    // - coneless type 2 paths with distance > 100 (near) and <= 100 (far).
    // Not reachable/not present: the old twin's loop-head resume entries (native code charges
    // no cycles and never unwinds there), covered separately by the old unit's tests.

    pair_f0!(
        old_light_contribution,
        new_light_contribution,
        ssx3_ee::s09::f_002f5d30__generated,
        a_world_light_man_light_contribution
    );

    fn contribution_map(_c: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
        if rec[0] as u32 == ENTRY_DISTANCE {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    fn place_light(
        c: &mut Cpu,
        kind: u32,
        dist: f32,
        radius: f32,
        cos: f32,
        inner: f32,
        outer: f32,
        mode: u8,
        exponent: u8,
        scale: u32,
        intensity: u32,
    ) {
        c.bus.write32(POINT, 0);
        c.bus.write32(POINT + 4, 0);
        c.bus.write32(POINT + 8, dist.to_bits());
        for k in 0..3u32 {
            c.bus.write32(LIGHT + LIGHT_POS + 4 * k, 0);
            c.bus.write32(LIGHT + LIGHT_DIR + 4 * k, 0);
        }
        c.bus.write32(LIGHT + LIGHT_DIR + 8, cos.to_bits());
        c.bus.write32(LIGHT + LIGHT_TYPE, kind);
        c.bus.write32(LIGHT + LIGHT_INTENSITY, intensity);
        c.bus.write32(LIGHT + LIGHT_SCALE, scale);
        c.bus.write32(LIGHT + LIGHT_RADIUS, radius.to_bits());
        c.bus.write32(LIGHT + LIGHT_COS_INNER, inner.to_bits());
        c.bus.write32(LIGHT + LIGHT_COS_OUTER, outer.to_bits());
        c.bus.write8(LIGHT + LIGHT_FALLOFF, mode);
        c.bus.write8(LIGHT + LIGHT_EXPONENT, exponent);
    }

    fn contribution_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_CONTRIBUTION);
        c.g[GP][0] = GAME_GP as u64;
        for (i, w) in INNER_TABLE.iter().enumerate() {
            c.bus.write32(INNER_TABLE_AT + 4 * i as u32, *w);
        }
        for (i, w) in PENUMBRA_TABLE.iter().enumerate() {
            c.bus.write32(PENUMBRA_TABLE_AT + 4 * i as u32, *w);
        }
        for (at, v) in [
            (0x38b0u32, 1.0f32),
            (0x38acu32, 2.0f32),
            (0x38a8u32, 0.1f32),
            (0x38a4u32, 1.0f32),
            (0x38a0u32, 2.0f32),
            (0x389cu32, 0.1f32),
        ] {
            c.bus.write32(GAME_GP.wrapping_sub(at), v.to_bits());
        }
        fill(c, &mut r, LIGHT, 0x70 / 4);
        fill(c, &mut r, POINT, 0x10 / 4);
        let (kind, dist, radius, cos, inner, outer, mode, exponent) = match seed % 64 {
            0 | 1 => (0u32, 4.0f32, 512.0f32, 0.0f32, 0.5f32, 0.0f32, 2u8, 2u8),
            2 => (3, 4.0, 512.0, 0.0, 0.5, 0.0, 2, 2),
            3 => (4, 4.0, 512.0, 0.0, 0.5, 0.0, 2, 2),
            4 => (0xffff_ffff, 4.0, 512.0, 0.0, 0.5, 0.0, 2, 2),
            5 => (0x8000_0000, 4.0, 512.0, 0.0, 0.5, 0.0, 2, 2),
            6 | 7 => (1, 4.0, 1.0, 0.5, 0.25, 0.0, 2, 2),
            8 | 9 => (1, 4.0, 512.0, 0.25, 0.5, 0.5, 2, 2),
            10 => (1, 4.0, 512.0, 0.25, 0.5, -1.0, 2, 0),
            11 => (1, 4.0, 512.0, 0.25, 0.5, -1.0, 2, 1),
            12 => (1, 4.0, 512.0, 0.25, 0.5, -1.0, 2, 2),
            13 => (1, 4.0, 512.0, 0.25, 0.5, -1.0, 2, 3),
            14 => (1, 4.0, 512.0, 0.25, 0.5, -1.0, 2, 4),
            15 => (1, 4.0, 512.0, 0.25, 0.5, -1.0, 2, 5),
            16 => (1, 4.0, 512.0, 0.25, 0.5, -1.0, 2, 7),
            17 => (1, 4.0, 512.0, 0.25, 0.5, -1.0, 2, 12),
            18 => (1, 4.0, 512.0, 0.25, 0.5, -1.0, 2, 0xff),
            19 => (1, 4.0, 512.0, 0.25, 0.5, -1.0, 2, 0xfd),
            20 => (1, 4.0, 512.0, -0.5, 0.0, -1.0, 2, 5),
            21 => (1, 4.0, 512.0, 0.25, 0.5, -1.0, 2, 0x80),
            22 => (1, 4.0, 512.0, 0.5, 0.25, 0.0, 2, 0),
            23 => (1, 4.0, 512.0, 0.5, 0.25, 0.0, 2, 1),
            24 => (1, 4.0, 512.0, 0.5, 0.25, 0.0, 2, 2),
            25 => (1, 4.0, 512.0, 0.5, 0.25, 0.0, 2, 3),
            26 => (1, 4.0, 512.0, 0.5, 0.25, 0.0, 2, 4),
            27 => (1, 4.0, 512.0, 0.5, 0.25, 0.0, 2, 5),
            28 => (1, 4.0, 512.0, 0.5, 0.25, 0.0, 2, 7),
            29 => (1, 4.0, 512.0, 0.5, 0.25, 0.0, 2, 0xff),
            30 => (1, 4.0, 512.0, 0.5, 0.25, 0.0, 2, 0xfd),
            31 => (1, 4.0, 512.0, 0.0, -0.5, -1.0, 2, 5),
            32 => (1, 4.0, 512.0, 0.5, 0.25, 0.0, 2, 0x7f),
            33 => (1, 128.0, 512.0, 0.5, 0.25, 0.0, 0, 2),
            34 => (1, 128.0, 512.0, 0.5, 0.25, 0.0, 1, 2),
            35 => (1, 128.0, 512.0, 0.5, 0.25, 0.0, 2, 2),
            36 => (1, 128.0, 512.0, 0.5, 0.25, 0.0, 3, 2),
            37 => (1, 128.0, 512.0, 0.5, 0.25, 0.0, 4, 2),
            38 => (1, 128.0, 512.0, 0.5, 0.25, 0.0, 0xff, 2),
            39 => (1, 128.0, 512.0, 0.5, 0.25, 0.0, 100, 2),
            40 => (1, 0.25, 0.5, 0.5, 0.25, 0.0, 2, 2),
            41 => (1, 1.0, 5.0, 0.5, 0.25, 0.0, 2, 2),
            42 => (1, 4.0, 64.0, 0.5, 0.25, 0.0, 2, 2),
            43 => (1, 128.0, 512.0, 0.5, 0.25, 0.0, 2, 4),
            44 => (1, 256.0, 512.0, 0.5, 0.25, 0.0, 3, 1),
            45 => (1, 2.0, 5.0, 0.5, 0.25, 0.0, 3, 2),
            46 => (1, 4.0, 4.0, 0.5, 0.25, 0.0, 2, 2),
            47 => (1, 0.0, 0.0, 0.0, 0.5, -1.0, 2, 2),
            48 => (2, 4.0, 1.0, 0.0, 0.5, 0.0, 2, 2),
            49 => (2, 0.25, 0.5, 0.0, 0.5, 0.0, 2, 2),
            50 => (2, 1.0, 5.0, 0.0, 0.5, 0.0, 1, 2),
            51 => (2, 4.0, 64.0, 0.0, 0.5, 0.0, 1, 2),
            52 => (2, 128.0, 512.0, 0.0, 0.5, 0.0, 0, 2),
            53 => (2, 128.0, 512.0, 0.0, 0.5, 0.0, 1, 2),
            54 => (2, 128.0, 512.0, 0.0, 0.5, 0.0, 2, 2),
            55 => (2, 128.0, 512.0, 0.0, 0.5, 0.0, 3, 2),
            56 => (2, 128.0, 512.0, 0.0, 0.5, 0.0, 4, 2),
            57 => (2, 128.0, 512.0, 0.0, 0.5, 0.0, 0xff, 2),
            58 => (2, 256.0, 512.0, 0.0, 0.5, 0.0, 100, 2),
            59 => (2, 256.0, 1024.0, 0.0, 0.5, 0.0, 3, 2),
            60 => (2, 4.0, 4.0, 0.0, 0.5, 0.0, 2, 2),
            61 => (2, 0.0, 0.0, 0.0, 0.5, 0.0, 2, 2),
            62 => (1, 4.0, 512.0, 0.5, 0.5, 0.0, 2, 2),
            63 => (1, 4.0, 512.0, 0.5, 0.8, 0.5, 2, 2),
            _ => unreachable!(),
        };
        let scale = r.edge_f32();
        let intensity = r.edge_f32();
        place_light(
            c, kind, dist, radius, cos, inner, outer, mode, exponent, scale, intensity,
        );
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = ptr_hi(POINT, high_bits(&mut r, seed));
        c.g[A2][0] = ptr_hi(LIGHT, high_bits(&mut r, seed / 2));
        c.g[A3][0] = full64(&mut r);
    }

    #[test]
    fn world_light_man_light_contribution_boundary() {
        fakes::boundary_mapped(
            old_light_contribution,
            new_light_contribution,
            512,
            &contribution_fixture,
            contribution_map,
            &[],
        );
    }

    // --- WorldLightMan_LightDistance (0x2f6168). -----------------------------------------------
    // Leaf: no guest calls. Branches reached over the 256 seeds (case = seed % 16):
    // outside radius (0), d2 == 0 with null/non-null facing (1,2), normal with null/non-null
    // facing (3,4), radius == distance equality (5), negative/large coordinates (6), zero
    // direction (7), aliased out_dist/out_inv (8), aliased facing/out_dist (9), whole-lane
    // high bits on a live facing pointer (10), non-canonical facing pointer with low word 0
    // (11, full 64-bit non-null test), edge-float coordinates/radius/direction (12), negative
    // radius (13), denormal point component (14), finite random geometry (15). Store order is
    // compared through the aliases; output stores use low 32-bit addresses with high bits
    // ignored on a1/a2/a3/t0.

    pair_v0!(
        old_light_distance,
        new_light_distance,
        ssx3_ee::s09::f_002f6168__generated,
        a_world_light_man_light_distance
    );

    fn light_distance_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_DISTANCE);
        fill(c, &mut r, LD_POS, 0x20 / 4);
        fill(c, &mut r, LD_LIGHT, 0x70 / 4);
        fill(c, &mut r, LD_OUT, 0x40 / 4);
        let case = seed % 16;
        let (lpos, point, radius, dir) = match case {
            0 => (
                [0.0f32, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                2.0f32,
                [0.0, 0.0, 1.0],
            ),
            1 | 2 => ([3.0, 4.0, 5.0], [3.0, 4.0, 5.0], 2.0, [0.0, 0.0, 1.0]),
            3 | 4 => ([0.0, 0.0, 0.0], [3.0, 4.0, 0.0], 10.0, [0.6, 0.8, 0.0]),
            5 => ([0.0, 0.0, 0.0], [3.0, 4.0, 0.0], 5.0, [0.0, 0.0, 1.0]),
            6 => (
                [-1.5, 2.25, 3.75],
                [4.5, -3.25, 0.5],
                1000.0,
                [0.5, -0.5, 0.25],
            ),
            7 => ([1.0, 2.0, 3.0], [-4.0, 0.5, 6.0], 100.0, [0.0, 0.0, 0.0]),
            8 | 9 | 10 | 11 => ([0.0, 0.0, 0.0], [3.0, 4.0, 0.0], 10.0, [0.5, -0.5, 0.5]),
            12 => {
                let bits = |r: &mut Rng| f32::from_bits(r.edge_f32());
                (
                    [bits(&mut r), bits(&mut r), bits(&mut r)],
                    [bits(&mut r), bits(&mut r), bits(&mut r)],
                    bits(&mut r),
                    [bits(&mut r), bits(&mut r), bits(&mut r)],
                )
            }
            13 => ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], -4.0, [1.0, 0.0, 0.0]),
            14 => (
                [0.0, 0.0, 0.0],
                [0.0, 0.0, f32::from_bits(0x007f_ffff)],
                1000.0,
                [0.5, 0.5, 0.5],
            ),
            _ => (
                [
                    f32::from_bits(r.f32(10.0)),
                    f32::from_bits(r.f32(10.0)),
                    f32::from_bits(r.f32(10.0)),
                ],
                [
                    f32::from_bits(r.f32(5.0)),
                    f32::from_bits(r.f32(5.0)),
                    f32::from_bits(r.f32(5.0)),
                ],
                1.0 + (r.next_u32() % 100) as f32,
                [
                    f32::from_bits(r.f32(1.0)),
                    f32::from_bits(r.f32(1.0)),
                    f32::from_bits(r.f32(1.0)),
                ],
            ),
        };
        for k in 0..3u32 {
            c.bus.write32(LD_POS + 4 * k, point[k as usize].to_bits());
            c.bus
                .write32(LD_LIGHT + LIGHT_POS + 4 * k, lpos[k as usize].to_bits());
            c.bus
                .write32(LD_LIGHT + LIGHT_DIR + 4 * k, dir[k as usize].to_bits());
        }
        c.bus.write32(LD_LIGHT + LIGHT_RADIUS, radius.to_bits());
        let (out_dist, out_inv) = match case {
            8 => (LD_OUT, LD_OUT),
            _ => (LD_OUT, LD_OUT + 4),
        };
        let facing = match case {
            0 | 1 | 3 | 8 => 0u64,
            9 => LD_OUT as u64,
            11 => 0xdead_beef_0000_0000u64,
            _ => ptr_hi(LD_OUT + 8, high_bits(&mut r, seed)),
        };
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = ptr_hi(LD_POS, high_bits(&mut r, seed));
        c.g[A2][0] = ptr_hi(LD_LIGHT, high_bits(&mut r, seed / 2));
        c.g[A3][0] = ptr_hi(out_dist, high_bits(&mut r, seed));
        c.g[T0][0] = ptr_hi(out_inv, high_bits(&mut r, seed / 3));
        c.g[T1][0] = facing;
    }

    #[test]
    fn world_light_man_light_distance_boundary() {
        fakes::boundary_mapped(
            old_light_distance,
            new_light_distance,
            256,
            &light_distance_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_RenderCheatCode (0x2f6908). ------------------------------------------------
    // Leaf: returns without touching state; the fixture varies the incoming v0 (stored in
    // RESULT after both bodies) and all argument registers.

    pair_v0!(
        old_render_cheat,
        new_render_cheat,
        ssx3_ee::s09::f_002f6908__generated,
        a_rider_base_render_cheat_code
    );

    #[test]
    fn rider_base_render_cheat_code_boundary() {
        fakes::boundary_mapped(
            old_render_cheat,
            new_render_cheat,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_RENDER_CHEAT);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_LoadCheatCode (0x2f6a90). ---------------------------------------------------
    // Calls the replay-stream Read slot through its v-table. Branches/inputs reached over the
    // 96 seeds: signed deltas 0, +4, -4, 0x7ffc, i16::MIN and random aligned; targets FAKE
    // and FAKE+0x10; whole 64-bit stream pointer in a3/a1 with high words varied; self high
    // bits varied. Read is called with (stream + delta, self + 4, 4).

    pair_v0!(
        old_load_cheat,
        new_load_cheat,
        ssx3_ee::s09::f_002f6a90__generated,
        a_rider_base_load_cheat_code
    );

    #[test]
    fn rider_base_load_cheat_code_boundary() {
        fakes::boundary(old_load_cheat, new_load_cheat, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_LOAD_CHEAT);
            fill(c, &mut r, LOAD_SELF, 0x20 / 4);
            fill(c, &mut r, LOAD_STREAM, 0x20 / 4);
            fill(c, &mut r, LOAD_VT, 0x40 / 4);
            c.bus.write32(LOAD_STREAM, LOAD_VT);
            let delta: i16 = match seed % 6 {
                0 => 0,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                4 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            c.bus.write16(LOAD_VT + STREAM_SLOT_READ, delta as u16);
            let target = if seed % 3 == 0 {
                fakes::FAKE
            } else {
                fakes::FAKE + 0x10
            };
            c.bus.write32(LOAD_VT + STREAM_SLOT_READ + 4, target);
            c.g[A0][0] = ptr_hi(LOAD_SELF, high_bits(&mut r, seed));
            c.g[A1][0] = ptr_hi(LOAD_STREAM, high_bits(&mut r, seed / 2));
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RiderBase_ClearCheatCodeEvents (0x2f6b28). --------------------------------------------
    // Leaf branches: bytes 0x00, 0xff, 0x70, 0x8f, 0x10 and random; the byte at +7 is masked
    // with 0x8f and the live v0 holds the masked value.

    pair_v0!(
        old_clear_events,
        new_clear_events,
        ssx3_ee::s09::f_002f6b28__generated,
        a_rider_base_clear_cheat_code_events
    );

    #[test]
    fn rider_base_clear_cheat_code_events_boundary() {
        fakes::boundary_mapped(
            old_clear_events,
            new_clear_events,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CLEAR_EVENTS);
                fill(c, &mut r, CHEAT, 0x10 / 4);
                let byte = match seed % 6 {
                    0 => 0u8,
                    1 => 0xff,
                    2 => 0x70,
                    3 => 0x8f,
                    4 => 0x10,
                    _ => r.next_u32() as u8,
                };
                c.bus.write8(CHEAT + 7, byte);
                c.g[A0][0] = ptr_hi(CHEAT, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_GetCheatCodeEvents (0x2f6b38). ----------------------------------------------
    // Leaf branches: bytes 0x00, 0xff, 0x70, 0x8f, 0x10 and random; returns byte & 0x70 in v0.

    pair_v0!(
        old_get_events,
        new_get_events,
        ssx3_ee::s09::f_002f6b38__generated,
        a_rider_base_get_cheat_code_events
    );

    #[test]
    fn rider_base_get_cheat_code_events_boundary() {
        fakes::boundary_mapped(
            old_get_events,
            new_get_events,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_EVENTS);
                fill(c, &mut r, CHEAT, 0x10 / 4);
                let byte = match seed % 6 {
                    0 => 0u8,
                    1 => 0xff,
                    2 => 0x70,
                    3 => 0x8f,
                    4 => 0x10,
                    _ => r.next_u32() as u8,
                };
                c.bus.write8(CHEAT + 7, byte);
                c.g[A0][0] = ptr_hi(CHEAT, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BoardSparkEmitter_ctor (0x2f7a68). ----------------------------------------------------
    // Leaf, one path: returns the whole 64-bit incoming this lane in v0 with high words varied.

    pair_v0!(
        old_emitter_ctor,
        new_emitter_ctor,
        ssx3_ee::s09::f_002f7a68__generated,
        a_board_spark_emitter_ctor
    );

    #[test]
    fn board_spark_emitter_ctor_boundary() {
        fakes::boundary_mapped(
            old_emitter_ctor,
            new_emitter_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_EMITTER_CTOR);
                fill(c, &mut r, EMITTER_THIS, 0x150 / 4);
                c.g[A0][0] = ptr_hi(EMITTER_THIS, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2VisualEffectsMan_IsHandleNull (0x2f7be0). -----------------------------------------
    // Leaf branches: handle word 0 (true), 1, -1, 0x80000000, 0/1 and random (all nonzero false).

    pair_v0!(
        old_is_handle_null,
        new_is_handle_null,
        ssx3_ee::s09::f_002f7be0__generated,
        a_ps2_visual_effects_man_is_handle_null
    );

    #[test]
    fn ps2_visual_effects_man_is_handle_null_boundary() {
        fakes::boundary_mapped(
            old_is_handle_null,
            new_is_handle_null,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_IS_HANDLE_NULL);
                fill(c, &mut r, HANDLE, 0x10 / 4);
                let word = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    4 => r.next_u32() % 2,
                    _ => r.next_u32(),
                };
                c.bus.write32(HANDLE, word);
                c.g[A0][0] = ptr_hi(HANDLE, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Visual-effects destructors. -----------------------------------------------------------
    // Each shares one fixture: this with high words varied, the delete flag (bit 0 clear and
    // set, including all-ones/negative and random whole 64-bit flags), a2/a3 zero, and a filled
    // object around the v-table slot (offset 0, 4 or 0x44). Branches reached over 72 seeds:
    // bit 0 clear (v-table store only, v0 = v-table) and set (v-table store then operator delete
    // or TransitionEffect_FreeData with the whole this lane and the masked flag in a1).

    fn dtor_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let this = DTOR_THIS + (seed % 0x20) * 8;
        fill(c, &mut r, DTOR_THIS, 0x400 / 4);
        c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
        c.g[A1][0] = match seed % 6 {
            0 => 0u64,
            1 => 1,
            2 => 2,
            3 => 0xffff_ffff_ffff_fffe,
            4 => full64(&mut r) | 1,
            _ => full64(&mut r) & !1,
        };
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        // The managers with a typed v-table word run the typed path on about half the seeds
        // (adopted stale after the raw writes): the fog manager's two destructors, the visual
        // effects manager's and the AI manager's.
        match entry {
            0x002f_7f30 | 0x002f_7f60 => {
                crate::difftest::maybe_stale::<ssx3_game_base::fog::FogParticleMan>(c, &mut r, this)
            }
            0x002f_8310 => {
                crate::difftest::maybe_stale::<ssx3_game_base::vfx_man::VfxMan>(c, &mut r, this)
            }
            0x002f_8340 => {
                crate::difftest::maybe_stale::<ssx3_game_base::vfx_man::AiVfxMan>(c, &mut r, this)
            }
            _ => {}
        }
    }

    fn check_dtor(entry: u32, old: fn(&mut Cpu), new: fn(&mut Cpu)) {
        install_fakes();
        fakes::boundary(old, new, 72, &|c, seed| dtor_fixture(c, seed, entry));
    }

    pair_v0!(
        old_vfx_component_dtor,
        new_vfx_component_dtor,
        ssx3_ee::s09::f_002f7bf0__generated,
        a_vfx_component_dtor
    );
    #[test]
    fn vfx_component_dtor_boundary() {
        check_dtor(0x002f_7bf0, old_vfx_component_dtor, new_vfx_component_dtor);
    }

    pair_v0!(
        old_power_up_toggles_dtor,
        new_power_up_toggles_dtor,
        ssx3_ee::s09::f_002f7f00__generated,
        a_vfx_power_up_fx_toggles_dtor
    );
    #[test]
    fn vfx_power_up_fx_toggles_dtor_boundary() {
        check_dtor(
            0x002f_7f00,
            old_power_up_toggles_dtor,
            new_power_up_toggles_dtor,
        );
    }

    pair_v0!(
        old_fog_particle_base_dtor,
        new_fog_particle_base_dtor,
        ssx3_ee::s09::f_002f7f30__generated,
        a_c_ps2_fog_particle_man_base_dtor
    );
    #[test]
    fn c_ps2_fog_particle_man_base_dtor_boundary() {
        check_dtor(
            0x002f_7f30,
            old_fog_particle_base_dtor,
            new_fog_particle_base_dtor,
        );
    }

    pair_v0!(
        old_fog_particle_dtor,
        new_fog_particle_dtor,
        ssx3_ee::s09::f_002f7f60__generated,
        a_c_ps2_fog_particle_man_dtor
    );
    #[test]
    fn c_ps2_fog_particle_man_dtor_boundary() {
        check_dtor(0x002f_7f60, old_fog_particle_dtor, new_fog_particle_dtor);
    }

    pair_v0!(
        old_splash_toggles_dtor,
        new_splash_toggles_dtor,
        ssx3_ee::s09::f_002f7f90__generated,
        a_vfx_splash_toggles_dtor
    );
    #[test]
    fn vfx_splash_toggles_dtor_boundary() {
        check_dtor(
            0x002f_7f90,
            old_splash_toggles_dtor,
            new_splash_toggles_dtor,
        );
    }

    pair_v0!(
        old_transition_effect_dtor,
        new_transition_effect_dtor,
        ssx3_ee::s09::f_002f8000__generated,
        a_transition_effect_dtor
    );
    #[test]
    fn transition_effect_dtor_boundary() {
        check_dtor(
            0x002f_8000,
            old_transition_effect_dtor,
            new_transition_effect_dtor,
        );
    }

    pair_v0!(
        old_transition_fade_dtor,
        new_transition_fade_dtor,
        ssx3_ee::s09::f_002f8030__generated,
        a_transition_effect_fade_dtor
    );
    #[test]
    fn transition_effect_fade_dtor_boundary() {
        check_dtor(
            0x002f_8030,
            old_transition_fade_dtor,
            new_transition_fade_dtor,
        );
    }

    pair_v0!(
        old_transition_wipe_dtor,
        new_transition_wipe_dtor,
        ssx3_ee::s09::f_002f80d8__generated,
        a_transition_wipe_dtor
    );
    #[test]
    fn transition_wipe_dtor_boundary() {
        check_dtor(
            0x002f_80d8,
            old_transition_wipe_dtor,
            new_transition_wipe_dtor,
        );
    }

    pair_v0!(
        old_transition_random_dtor,
        new_transition_random_dtor,
        ssx3_ee::s09::f_002f8108__generated,
        a_transition_effect_random_dtor
    );
    #[test]
    fn transition_effect_random_dtor_boundary() {
        check_dtor(
            0x002f_8108,
            old_transition_random_dtor,
            new_transition_random_dtor,
        );
    }

    pair_v0!(
        old_snow_fall_toggles_dtor,
        new_snow_fall_toggles_dtor,
        ssx3_ee::s09::f_002f8138__generated,
        a_vfx_snow_fall_toggles_dtor
    );
    #[test]
    fn vfx_snow_fall_toggles_dtor_boundary() {
        check_dtor(
            0x002f_8138,
            old_snow_fall_toggles_dtor,
            new_snow_fall_toggles_dtor,
        );
    }

    pair_v0!(
        old_board_trail_dtor,
        new_board_trail_dtor,
        ssx3_ee::s09::f_002f8188__generated,
        a_vfx_board_trail_dtor
    );
    #[test]
    fn vfx_board_trail_dtor_boundary() {
        check_dtor(0x002f_8188, old_board_trail_dtor, new_board_trail_dtor);
    }

    pair_v0!(
        old_light_glow_dtor,
        new_light_glow_dtor,
        ssx3_ee::s09::f_002f81f0__generated,
        a_vfx_light_glow_dtor
    );
    #[test]
    fn vfx_light_glow_dtor_boundary() {
        check_dtor(0x002f_81f0, old_light_glow_dtor, new_light_glow_dtor);
    }

    pair_v0!(
        old_depth_fog_dtor,
        new_depth_fog_dtor,
        ssx3_ee::s09::f_002f8220__generated,
        a_vfx_depth_fog_dtor
    );
    #[test]
    fn vfx_depth_fog_dtor_boundary() {
        check_dtor(0x002f_8220, old_depth_fog_dtor, new_depth_fog_dtor);
    }

    pair_v0!(
        old_height_fog_dtor,
        new_height_fog_dtor,
        ssx3_ee::s09::f_002f8250__generated,
        a_vfx_height_fog_dtor
    );
    #[test]
    fn vfx_height_fog_dtor_boundary() {
        check_dtor(0x002f_8250, old_height_fog_dtor, new_height_fog_dtor);
    }

    pair_v0!(
        old_shadow_dtor,
        new_shadow_dtor,
        ssx3_ee::s09::f_002f8280__generated,
        a_vfx_shadow_dtor
    );
    #[test]
    fn vfx_shadow_dtor_boundary() {
        check_dtor(0x002f_8280, old_shadow_dtor, new_shadow_dtor);
    }

    pair_v0!(
        old_snow_surface_dtor,
        new_snow_surface_dtor,
        ssx3_ee::s09::f_002f82b0__generated,
        a_vfx_snow_surface_dtor
    );
    #[test]
    fn vfx_snow_surface_dtor_boundary() {
        check_dtor(0x002f_82b0, old_snow_surface_dtor, new_snow_surface_dtor);
    }

    pair_v0!(
        old_flags_dtor,
        new_flags_dtor,
        ssx3_ee::s09::f_002f82e0__generated,
        a_vfx_flags_dtor
    );
    #[test]
    fn vfx_flags_dtor_boundary() {
        check_dtor(0x002f_82e0, old_flags_dtor, new_flags_dtor);
    }

    pair_v0!(
        old_visual_effects_man_dtor,
        new_visual_effects_man_dtor,
        ssx3_ee::s09::f_002f8310__generated,
        a_visual_effects_man_dtor
    );
    #[test]
    fn visual_effects_man_dtor_boundary() {
        check_dtor(
            0x002f_8310,
            old_visual_effects_man_dtor,
            new_visual_effects_man_dtor,
        );
    }

    pair_v0!(
        old_aivisual_effects_man_dtor,
        new_aivisual_effects_man_dtor,
        ssx3_ee::s09::f_002f8340__generated,
        a_aivisual_effects_man_dtor
    );
    #[test]
    fn aivisual_effects_man_dtor_boundary() {
        check_dtor(
            0x002f_8340,
            old_aivisual_effects_man_dtor,
            new_aivisual_effects_man_dtor,
        );
    }
}
