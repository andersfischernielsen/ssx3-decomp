//! `boardwakefx_3` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardwakefx-3`): the two board-spray emitter updates (emitter 4, the
//! weather-driven wake emitter, and emitter 5, the main trail/off spray), the lens flare size
//! lookup, the lens-FX base destructor and the render-state push/pop helpers.
//!
//! The `cDynamicSprayFX` part goes through the typed `rider_handler` accessors, its
//! `_vb$6cRider` word (`+0`) through `vbase`, and the lens manager's vtable word (`+0x649c`)
//! through `ssx3_game_base::lens::set_lens_vptr`. The rider's `cBeing` vtable word at `+0x6c0`,
//! the spray configuration, the gp-relative float literals and the random-state word stay in guest
//! RAM at their real addresses and layouts, reached through the named offsets below. The vectors
//! the rider's virtual getters return (trail point, velocity) are read through `peek_at` windows,
//! and the spray part's own position fields handed by pointer to `DynamicEmitter_SpawnAt` and
//! `SplashManager_AddAllViews` (register-level callees) stay inside `peek_at` windows. Calls into code that is still register-level stay
//! whole-64-bit `call_full` calls by address (same-unit calls included), so the call logs match
//! the generated bodies'. `cDynamicSprayFX_UpdateEmitter4` and
//! `cDynamicSprayFX_UpdateEmitter5` fill their spawn quads in a `with_stack` buffer the size of
//! the old frames and lend them to `DynamicEmitter_SpawnAt`; `LensFXBase_PushRenderState` copies
//! the two 20-byte render-state records with the old unaligned `ldl`/`ldr`/`sdl`/`sdr` pairs.
//! Floats use [`FpuF32`] in the old operation order where they reach guest memory or a compare;
//! the per-tick rise/step/alpha-lag follow the old rate adaptation (exact at 60 Hz). The VU0
//! matrix/vector work runs on the machine's VU0 in the old instruction order; only the stale
//! non-x lanes of VF3 left by the old `qmtc2` scratch moves (`mfc1` of a scale) are not
//! reproduced.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), stale argument registers for callees that ignore them, the stale non-x
//! VF3 lanes above, and incidental FPU leftovers. Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, Vec4};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::{Src, W, X, Y, Z};
use ssx3_game_animation::animmodel::{MODEL_SKEL, skel_matrix};
use ssx3_game_base::lens::set_lens_vptr;
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{read_dynamic_spray_fx, with_dynamic_spray_fx};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GET_LAYER_ANIM_ENTRY: u32 = 0x0031_1ae8;
const WORLD_PAINTER_GET_WEATHER: u32 = 0x002e_e6f0;
const DYNAMIC_EMITTER_SPAWN_AT: u32 = 0x0037_17c0;
const SPLASH_MANAGER_ADD_ALL_VIEWS: u32 = 0x002f_4118;
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `cDynamicSprayFX` fields used by the spray emitters.
#[cfg(test)]
const FX_OWNER: u32 = 0x00;
const FX_POS: u32 = 0xa0;
/// A surface row of the cache (`tSurfData`).
const SURF_ROW: u32 = 0xb0;
const FX_FRAME_POS: u32 = 0xf0;

/// Rider fields reached from the spray objects.
const RIDER_TABLE_6C0: u32 = 0x6c0;

/// Spray configuration fields.
const SPRAY_CFG_ENABLED: u32 = 0x60;
const SPRAY_CFG_FLAG: u32 = 0x64;
const SPRAY_CFG_DECAY: u32 = 0x68;

/// Random-state word (`gp + 0xa0c`).
const RANDOM_GP: u32 = 0xa0c;

/// Emitter slot offsets and stride.
const EMITTER4_BASE_840: u32 = 0x840;
const EMITTER5_OFF_SLOT_1: u32 = 0xc60;
const EMITTER5_OFF_SLOT_2: u32 = 0xa50;
const EMITTER_SLOT_STRIDE: u32 = 0x210;

/// Default spawn quad copied into the emitter-4 spawn matrix (`0x500000 - 0xed0`).
const SPAWN_DEFAULT_QUAD: u32 = 0x004f_f130;
/// Default render-state block (`0x500000 + 0x1420`).
const DEFAULT_RENDER_STATE: u32 = 0x0050_1420;

/// Context/global offsets.
const GP_EFFECT_CONTEXT: u32 = 0x2a90;
const GP_LENS_DRAW_SUN: u32 = 0xa28;
const GP_RENDERER: u32 = 0x854;
const CONTEXT_VTABLE: u32 = 0x10d8;
const CONTEXT_STATE_TOP: u32 = 0xe84;
const VSLOT_REMOVE_DRAW: u32 = 0x3a8;
/// `cLensFxMan`'s vtable (`LensViews::vptr`, the word at `+0x649c`).
const LENS_VTABLE: u32 = 0x0048_86b0;
const RENDER_STATE_SIZE: u32 = 0x14;

/// `gp -` float literals used by emitter 4.
const GP_E4_MAX_DISTANCE: u32 = 0x3ae8;
const GP_E4_BLEND_STEP: u32 = 0x3ae4;
const GP_E4_WOBBLE_INC: u32 = 0x3ae0;
const GP_E4_WOBBLE_PERIOD: u32 = 0x3adc;
const GP_E4_WOBBLE_A: u32 = 0x3ad8;
const GP_E4_WOBBLE_B: u32 = 0x3ad4;
const GP_E4_SCALE: u32 = 0x3ad0;
const GP_E4_SCALE_GATE: u32 = 0x3acc;
const GP_E4_DT_FULL: u32 = 0x3ac8;
const GP_E4_DT_MID: u32 = 0x3ac4;
const GP_E4_DT_LATE: u32 = 0x3ac0;

/// `gp -` float literals used by emitter 5.
const GP_E5_SPEED_THRESHOLD: u32 = 0x3abc;
const GP_E5_LONG_RANGE: u32 = 0x3ab8;
const GP_E5_DENOM: u32 = 0x3ab4;
const GP_E5_DOT_FACTOR: u32 = 0x3ab0;
const GP_E5_VEL_SCALE_MISSING: u32 = 0x3aac;
const GP_E5_ALPHA_KEEP: u32 = 0x3aa8;
const GP_E5_ALPHA_WEIGHT: u32 = 0x3aa4;
const GP_E5_DT_ACTIVE: u32 = 0x3aa0;
const GP_E5_SPEED_CUT: u32 = 0x3a9c;
const GP_E5_DECAY_MISSING: u32 = 0x3a98;
const GP_E5_DT_OFF: u32 = 0x3a94;

/// Old frame sizes for the one-call stack bridges.
const EMITTER4_FRAME: u32 = 0x130;
const EMITTER5_FRAME: u32 = 0xc0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

#[inline]
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wr_f32(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

/// `gp + off` (a 32-bit guest address).
#[inline]
fn gp_plus(gp: u32, off: u32) -> u32 {
    gp.wrapping_add(off)
}

/// `gp - off` (a 32-bit guest address).
#[inline]
fn gp_minus(gp: u32, off: u32) -> u32 {
    gp.wrapping_sub(off)
}

/// A 64-bit unaligned load (`ldl`/`ldr` pair semantics).
#[inline]
fn load_u64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// A 64-bit unaligned store (`sdl`/`sdr` pair semantics).
#[inline]
fn store_u64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// Copy a 16-byte quadword (`lq`/`sq` or two old unaligned pairs).
#[inline]
fn copy_quad(c: &mut Cpu, src: u32, dst: u32) {
    let q = c.bus.read128(src);
    c.bus.write128(dst, q);
}

/// Copy a 20-byte render-state record with the old unaligned 8 + 8 + 4 grouping.
#[inline]
fn copy_render_state20(c: &mut Cpu, src: u32, dst: u32) {
    let lo = load_u64_unaligned(c, src);
    let hi = load_u64_unaligned(c, src.wrapping_add(8));
    let word = rd32(c, src.wrapping_add(0x10));
    store_u64_unaligned(c, dst, lo);
    store_u64_unaligned(c, dst.wrapping_add(8), hi);
    wr32(c, dst.wrapping_add(0x10), word);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
#[inline]
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// A one-call stack buffer bridge: `bytes` below `sp` (16-byte aligned), restored afterwards.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

/// `lqc2 vf<reg>, rider.ground_normal`: the rider's up vector into a VU0 register.
fn load_rider_up(c: &mut Cpu, reg: usize, rider: u32) {
    let up = read_rider(c, rider, |r| r.ground_normal);
    c.vu0().set_vf(reg, up.map(f32::to_bits));
}

/// Set VF3 from a scalar `mfc1`/`qmtc2` move: X is the value and Y is its sign extension; the
/// stale Z/W lanes of the old GPR pair are not reproduced (only X is read by the old `Bc(3, X)`).
#[inline]
fn set_vf3_scalar(c: &mut Cpu, bits: u32) {
    let sign_ext = if bits & 0x8000_0000 != 0 {
        0xffff_ffff
    } else {
        0
    };
    c.vu0().set_vf(3, [bits, sign_ext, 0, 0]);
}

/// A per-tick step as it becomes at the current rate: `x * 60/rate` (exact at 60 Hz).
fn per_tick_step(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = ssx3_game_base::tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0 / hz as f32)
    }
}

/// A per-tick factor as it becomes at the current rate: `x^(60/rate)` (exact at 60 Hz).
fn per_tick_factor(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = ssx3_game_base::tick::rate(c);
    if hz == 60 {
        x
    } else {
        FpuF32::from_f32(x.to_f32().powf(60.0 / hz as f32))
    }
}

// --- cDynamicSprayFX_UpdateEmitter4 (0x2e1120). -----------------------------------------------

fn emitter4_spawn_mid(c: &mut Cpu, emitter_at: u64, frame: u32, gp: u32) -> R<u64> {
    let f12 = rd_f32(c, gp_minus(gp, GP_E4_DT_MID));
    c.f[12] = f12.0;
    call_full(
        c,
        DYNAMIC_EMITTER_SPAWN_AT,
        [emitter_at, sx(frame.wrapping_add(0x40)), 0, 0, 0, 0, 0, 0],
    )
}

fn emitter4_spawn_late(c: &mut Cpu, fx: u32, emitter_at: u64, frame: u32, gp: u32) -> R<u64> {
    with_dynamic_spray_fx(c, fx, |s| s.head_puff_accum = 0.0);
    let f12 = rd_f32(c, gp_minus(gp, GP_E4_DT_LATE));
    c.f[12] = f12.0;
    call_full(
        c,
        DYNAMIC_EMITTER_SPAWN_AT,
        [emitter_at, sx(frame.wrapping_add(0x40)), 0, 0, 0, 0, 0, 0],
    )
}

/// `void cDynamicSprayFX_UpdateEmitter4(cDynamicSprayFX* fx)` (0x2e1120): copy the rider's
/// placement matrix, advance the animation/wobble timers, query the weather-driven scale, and
/// either spawn with the derived volume/scale or with the default spawn descriptor.
pub fn dynamic_spray_update_emitter4(c: &mut Cpu, fx: u32) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    with_stack(c, EMITTER4_FRAME, |c, frame| -> R<u64> {
        let owner = vbase(c, fx);
        let emitter_field = read_dynamic_spray_fx(c, fx, |s| s.emitters);
        let emitter_at = sx(emitter_field.wrapping_add(EMITTER4_BASE_840));
        let (ctrl, view_index) = read_rider(c, owner, |r| (r.anim_model, r.bone_head as u32));
        let m = skel_matrix(c, ctrl, MODEL_SKEL, view_index).unwrap_or_else(|| {
            (c.hooks.fatal)(
                c,
                0x002e_1120,
                "DynamicSprayFX_UpdateEmitter4: skeleton array missing or bone past its block",
            );
            [0; 16]
        });
        for row in 0..4usize {
            let w = &m[4 * row..4 * row + 4];
            c.vu0().set_vf(row + 1, [w[0], w[1], w[2], w[3]]);
        }
        c.sqc2(1, frame);
        c.sqc2(2, frame.wrapping_add(0x10));
        c.sqc2(3, frame.wrapping_add(0x20));
        c.sqc2(4, frame.wrapping_add(0x30));

        // Placement transform vector (-3, 0, 4, 1).
        wr_f32(c, frame.wrapping_add(0x50), FpuF32(0xc040_0000));
        wr_f32(c, frame.wrapping_add(0x54), FpuF32::ZERO);
        wr_f32(c, frame.wrapping_add(0x58), FpuF32(0x4080_0000));
        wr_f32(c, frame.wrapping_add(0x5c), FpuF32::ONE);
        c.lqc2(8, frame.wrapping_add(0x50));
        c.lqc2(4, frame);
        c.lqc2(5, frame.wrapping_add(0x10));
        c.lqc2(6, frame.wrapping_add(0x20));
        c.lqc2(7, frame.wrapping_add(0x30));
        c.vu0().mula(0b1111, 4, Src::Bc(8, X));
        c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
        c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
        c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
        c.sqc2(12, frame.wrapping_add(0x60));

        let threshold = rd_f32(c, gp_minus(gp, GP_E4_MAX_DISTANCE));
        let speed = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.abs_speed));
        let transformed = c.bus.read128(frame.wrapping_add(0x60));
        let too_far = threshold.lt(speed);
        c.bus.write128(frame.wrapping_add(0x40), transformed);
        if too_far {
            with_dynamic_spray_fx(c, fx, |s| s.head_puff_accum = 0.0);
            return emitter4_spawn_mid(c, emitter_at, frame, gp);
        }

        // Layer-2 animation state: 0x1e keeps the scale at 1.0.
        let owner_now = vbase(c, fx);
        let anim_model = sx(read_rider(c, owner_now, |r| r.rider_anim));
        let anim_ret = call_full(c, GET_LAYER_ANIM_ENTRY, [anim_model, 2, 0, 0, 0, 0, 0, 0])?;
        let anim_target = if anim_ret == 0x1e {
            FpuF32::ONE
        } else {
            FpuF32::ZERO
        };
        let anim_cur = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.head_puff_glow));
        if anim_target.lt(anim_cur) {
            let raw_step = rd_f32(c, gp_minus(gp, GP_E4_BLEND_STEP));
            let step = per_tick_step(c, raw_step);
            with_dynamic_spray_fx(c, fx, |s| s.head_puff_glow = (anim_cur - step).to_f32());
        } else {
            with_dynamic_spray_fx(c, fx, |s| s.head_puff_glow = anim_target.to_f32());
        }

        // Wobble timer.
        let timer = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.head_puff_timer));
        let inc = rd_f32(c, gp_minus(gp, GP_E4_WOBBLE_INC));
        let period = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.head_puff_period));
        let new_timer = timer + inc;
        let expired = period.le(new_timer);
        with_dynamic_spray_fx(c, fx, |s| s.head_puff_timer = new_timer.to_f32());
        let mut wobble = false;
        if expired {
            let dir = read_dynamic_spray_fx(c, fx, |s| s.head_puff_blink as u32);
            with_dynamic_spray_fx(c, fx, |s| s.head_puff_timer = 0.0);
            let new_dir = dir ^ 1;
            with_dynamic_spray_fx(c, fx, |s| s.head_puff_blink = new_dir as i32);
            if new_dir == 0 {
                wobble = true;
            } else {
                let hold = rd_f32(c, gp_minus(gp, GP_E4_WOBBLE_PERIOD));
                with_dynamic_spray_fx(c, fx, |s| s.head_puff_period = hold.to_f32());
            }
        }
        if wobble {
            let anim = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.head_puff_glow));
            let a = rd_f32(c, gp_minus(gp, GP_E4_WOBBLE_A));
            let b = rd_f32(c, gp_minus(gp, GP_E4_WOBBLE_B));
            let v = ((FpuF32::ONE - anim) * a) + b;
            with_dynamic_spray_fx(c, fx, |s| s.head_puff_period = v.to_f32());
        }

        // Weather-driven scale.
        let owner_w = vbase(c, fx);
        let table_base = owner_w.wrapping_add(RIDER_TABLE_6C0);
        let table = rd32(c, table_base);
        let delta = c.bus.read16(table.wrapping_add(0x38)) as i16 as i32 as u32;
        let fnptr = rd32(c, table.wrapping_add(0x3c));
        let sel = call_full(
            c,
            fnptr,
            [sx(table_base.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let _ = call_full(c, WORLD_PAINTER_GET_WEATHER, [sel, 0, 0, 0, 0, 0, 0, 0])?;
        let weather = FpuF32(c.f[0]);
        let five = FpuF32(0x40a0_0000);
        let curve = rd_f32(c, gp_minus(gp, GP_E4_SCALE));
        let anim_now = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.head_puff_glow));
        let half = FpuF32(0x3f00_0000);
        let two = FpuF32(0x4000_0000);
        let w = (weather + five) * curve;
        let a = anim_now + half;
        let b = FpuF32::ONE - w;
        let weight = a * b;
        let scale = if FpuF32::ZERO.le(weight) {
            weight.min(two)
        } else {
            FpuF32::ZERO
        };

        // Spawn rate gate.
        let scale_ptr = frame.wrapping_add(0x50);
        wr_f32(c, frame.wrapping_add(0x50), FpuF32::ONE);
        wr_f32(c, frame.wrapping_add(0x54), FpuF32::ONE);
        wr_f32(c, frame.wrapping_add(0x58), FpuF32::ONE);
        let dir_now = read_dynamic_spray_fx(c, fx, |s| s.head_puff_blink as u32);
        wr_f32(c, frame.wrapping_add(0x5c), scale);
        if dir_now == 0 {
            return emitter4_spawn_late(c, fx, emitter_at, frame, gp);
        }
        let gate = rd_f32(c, gp_minus(gp, GP_E4_SCALE_GATE));
        let random_state = rd32(c, gp_plus(gp, RANDOM_GP));
        if !gate.lt(scale) {
            return emitter4_spawn_late(c, fx, emitter_at, frame, gp);
        }

        // Spawn with the derived volume and scale.
        let interval_in = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.head_puff_accum));
        let prod = random_state.wrapping_mul(0x0001_8fcd);
        let seed = (prod.wrapping_add(0x00e9_507c) & 0x007f_ffff) | 0x3f80_0000;
        let f2 = FpuF32(0x40c0_0000);
        let f3 = FpuF32(0x4190_0000);
        let dt_full = rd_f32(c, gp_minus(gp, GP_E4_DT_FULL));
        wr32(c, gp_plus(gp, RANDOM_GP), seed);
        let r0 = rd_f32(c, gp_plus(gp, RANDOM_GP)) - FpuF32::ONE;
        let interval = interval_in + ((r0 * f2 + f3) * dt_full);
        let small = interval.le(FpuF32::ONE);
        with_dynamic_spray_fx(c, fx, |s| s.head_puff_accum = interval.to_f32());
        if small {
            return emitter4_spawn_mid(c, emitter_at, frame, gp);
        }

        let leftover = interval - FpuF32::ONE;
        let owner2 = vbase(c, fx);
        with_dynamic_spray_fx(c, fx, |s| s.head_puff_accum = leftover.to_f32());
        copy_quad(c, SPAWN_DEFAULT_QUAD, frame.wrapping_add(0x30));
        let base2 = owner2.wrapping_add(RIDER_TABLE_6C0);
        let table2 = rd32(c, base2);
        let delta2 = c.bus.read16(table2.wrapping_add(0x10)) as i16 as i32 as u32;
        let fn2 = rd32(c, table2.wrapping_add(0x14));
        let matrix_ret = call_full(
            c,
            fn2,
            [sx(base2.wrapping_add(delta2)), 0, 0, 0, 0, 0, 0, 0],
        )?;

        let curves = read_dynamic_spray_fx(c, fx, |s| s.spray_data);
        let f1_150 = FpuF32(0x4316_0000);
        c.f[12] = dt_full.0;
        let curve_scale = rd_f32(c, curves.wrapping_add(0x478));
        set_vf3_scalar(c, curve_scale.0);
        c.peek_at(&[matrix_ret as u32], |c| c.lqc2(4, matrix_ret as u32));
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        c.sqc2(5, frame.wrapping_add(0x90));
        copy_quad(c, frame.wrapping_add(0x90), frame.wrapping_add(0x80));
        let curves2 = read_dynamic_spray_fx(c, fx, |s| s.spray_data);
        let curve_scale2 = rd_f32(c, curves2.wrapping_add(0x47c));
        let owner3 = vbase(c, fx);
        set_vf3_scalar(c, curve_scale2.0);
        load_rider_up(c, 4, owner3);
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        c.sqc2(5, frame.wrapping_add(0xa0));
        copy_quad(c, frame.wrapping_add(0xa0), frame.wrapping_add(0x90));
        c.lqc2(3, frame.wrapping_add(0x80));
        c.lqc2(4, frame.wrapping_add(0x90));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, frame.wrapping_add(0xa0));
        copy_quad(c, frame.wrapping_add(0xa0), frame.wrapping_add(0x70));
        let curves3 = read_dynamic_spray_fx(c, fx, |s| s.spray_data);
        let curve_scale3 = rd_f32(c, curves3.wrapping_add(0x480));
        let owner4 = vbase(c, fx);
        set_vf3_scalar(c, curve_scale3.0);
        load_rider_up(c, 4, owner4);
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        c.sqc2(5, frame.wrapping_add(0xc0));
        let q_c0 = c.bus.read128(frame.wrapping_add(0xc0));
        let speed_scale = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.abs_speed));
        c.bus.write128(frame.wrapping_add(0xb0), q_c0);
        set_vf3_scalar(c, speed_scale.0);
        c.lqc2(4, frame.wrapping_add(0xb0));
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        c.sqc2(5, frame.wrapping_add(0xc0));
        copy_quad(c, frame.wrapping_add(0xc0), frame.wrapping_add(0xa0));
        c.lqc2(3, frame.wrapping_add(0x70));
        c.lqc2(4, frame.wrapping_add(0xa0));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, frame.wrapping_add(0xc0));
        let q_c0b = c.bus.read128(frame.wrapping_add(0xc0));
        wr_f32(c, frame.wrapping_add(0x84), FpuF32::ZERO);
        c.bus.write128(frame.wrapping_add(0x60), q_c0b);
        wr_f32(c, frame.wrapping_add(0x88), f1_150);
        wr_f32(c, frame.wrapping_add(0x8c), FpuF32::ONE);
        wr_f32(c, frame.wrapping_add(0x80), FpuF32::ZERO);
        c.lqc2(8, frame.wrapping_add(0x80));
        c.lqc2(4, frame);
        c.lqc2(5, frame.wrapping_add(0x10));
        c.lqc2(6, frame.wrapping_add(0x20));
        c.lqc2(7, frame.wrapping_add(0x30));
        c.vu0().mula(0b1111, 4, Src::Bc(8, X));
        c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
        c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
        c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
        c.sqc2(12, frame.wrapping_add(0x90));
        copy_quad(c, frame.wrapping_add(0x90), frame.wrapping_add(0x70));
        c.lqc2(3, frame.wrapping_add(0x60));
        c.lqc2(4, frame.wrapping_add(0x70));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, frame.wrapping_add(0x60));
        c.f[12] = dt_full.0;
        call_full(
            c,
            DYNAMIC_EMITTER_SPAWN_AT,
            [
                emitter_at,
                sx(frame.wrapping_add(0x40)),
                sx(frame.wrapping_add(0x60)),
                sx(scale_ptr),
                1,
                0,
                0,
                0,
            ],
        )
    })
}

// --- cDynamicSprayFX_UpdateEmitter5 (0x2e1598). -----------------------------------------------

fn emitter5_off(c: &mut Cpu, fx: u32, gp: u32) -> R<u64> {
    let em = read_dynamic_spray_fx(c, fx, |s| s.emitters);
    let pos_at = fx.wrapping_add(FX_POS);
    let pos_addr = sx(pos_at);
    let dt = rd_f32(c, gp_minus(gp, GP_E5_DT_OFF));
    c.f[12] = dt.0;
    // The spawn reads the board position through the pointer.
    let _ = c.peek_at(&[pos_at], |c| {
        call_full(
            c,
            DYNAMIC_EMITTER_SPAWN_AT,
            [
                sx(em.wrapping_add(EMITTER5_OFF_SLOT_1)),
                pos_addr,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )
    })?;
    let em2 = read_dynamic_spray_fx(c, fx, |s| s.emitters);
    c.f[12] = dt.0;
    let spawn2 = c.peek_at(&[pos_at], |c| {
        call_full(
            c,
            DYNAMIC_EMITTER_SPAWN_AT,
            [
                sx(em2.wrapping_add(EMITTER5_OFF_SLOT_2)),
                pos_addr,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )
    })?;
    with_dynamic_spray_fx(c, fx, |s| s.burst_strength = 0.0);
    Ok(spawn2)
}

/// `void cDynamicSprayFX_UpdateEmitter5(SprayFX* fx)` (0x2e1598): the main board spray. At speed
/// it spawns a particle stream from one of two emitter slots (switching slot above 277 units/s),
/// with random jitter, the rider's up-vector and trail point, a smoothed alpha and the colour;
/// otherwise it keeps two emitter slots alive at the spray position.
pub fn dynamic_spray_fx_update_emitter5(c: &mut Cpu, fx: u32) -> R<u64> {
    // The emitter reads the rider's surface row it keeps (`fx + 0xd0`), inside the typed
    // surface cache.
    let cfg = read_dynamic_spray_fx(c, fx, |s| s.mp_surf_data);
    c.peek_span(cfg, SURF_ROW, |c| update_emitter5(c, fx))
}

fn update_emitter5(c: &mut Cpu, fx: u32) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    with_stack(c, EMITTER5_FRAME, |c, frame| -> R<u64> {
        let speed_in = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.burst_strength));
        let slow = !rd_f32(c, gp_minus(gp, GP_E5_SPEED_THRESHOLD)).lt(speed_in);
        let cfg = read_dynamic_spray_fx(c, fx, |s| s.mp_surf_data);
        let mut active = false;
        let mut slot_a = 6u32;
        let mut slot_b = 5u32;
        if !slow {
            let enabled = rd32(c, cfg.wrapping_add(SPRAY_CFG_ENABLED));
            if enabled != 0 {
                active = true;
                let flag = rd32(c, cfg.wrapping_add(SPRAY_CFG_FLAG));
                if flag != 0 {
                    let under = !rd_f32(c, gp_minus(gp, GP_E5_LONG_RANGE)).lt(speed_in);
                    if !under {
                        slot_a = 5;
                        slot_b = 6;
                    }
                }
            }
        }
        if !active {
            return emitter5_off(c, fx, gp);
        }

        // v = fx->frame_pos; if slot a == 5, splash it first.
        let frame_pos_addr = sx(fx.wrapping_add(FX_FRAME_POS));
        let frame_pos_u32 = fx.wrapping_add(FX_FRAME_POS);
        if slot_a == 5 {
            let owner = vbase(c, fx);
            let carve = read_rider(c, owner, |r| r.is_in_nis) as u32;
            if carve == 0 {
                let speed_bits =
                    FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.burst_strength)).0;
                c.f[12] = speed_bits;
                // The splash manager reads the burst position through the pointer.
                let _ = c.peek_at(&[frame_pos_u32], |c| {
                    call_full(
                        c,
                        SPLASH_MANAGER_ADD_ALL_VIEWS,
                        [frame_pos_addr, 0, 0, 0, 0, 0, 0, 0],
                    )
                })?;
            }
        }
        let v_quad = Vec4::from_f32s(read_dynamic_spray_fx(c, fx, |s| s.burst_pos)).to_bits();
        c.bus.write128(frame, v_quad);

        // The old body's `not_long` branch (slot a != 6) takes throw * 45 with k = 1; slot a == 6
        // takes throw * 20 with k = 0.5.
        let k;
        if slot_a != 6 {
            let forty_five = FpuF32(0x4234_0000);
            set_vf3_scalar(c, forty_five.0);
            let throw = read_dynamic_spray_fx(c, fx, |s| s.burst_dir);
            c.vu0().set_vf(4, throw.map(f32::to_bits));
            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
            c.sqc2(5, frame.wrapping_add(0x20));
            k = FpuF32::ONE;
            let q = c.bus.read128(frame.wrapping_add(0x20));
            c.bus.write128(frame.wrapping_add(0x10), q);
        } else {
            let twenty = FpuF32(0x41a0_0000);
            set_vf3_scalar(c, twenty.0);
            let throw = read_dynamic_spray_fx(c, fx, |s| s.burst_dir);
            c.vu0().set_vf(4, throw.map(f32::to_bits));
            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
            c.sqc2(5, frame.wrapping_add(0x20));
            k = FpuF32(0x3f00_0000);
            let q = c.bus.read128(frame.wrapping_add(0x20));
            c.bus.write128(frame.wrapping_add(0x10), q);
        }

        c.lqc2(3, frame);
        c.lqc2(4, frame.wrapping_add(0x10));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, frame);

        let denom = rd_f32(c, gp_minus(gp, GP_E5_DENOM));
        let speed_now = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.burst_strength));
        let ratio = speed_now.div(denom);
        let r_clamp = if FpuF32::ZERO.le(ratio) {
            ratio.min(FpuF32::ONE)
        } else {
            FpuF32::ZERO
        };

        let level = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.shed_amount));
        let enter_update = level.lt(FpuF32::ONE) || slot_a == 5;
        if enter_update {
            let id4 = read_dynamic_spray_fx(c, fx, |s| s.motion_state as u32);
            if id4 == 2 {
                let two = FpuF32(0x4000_0000);
                if level.lt(two) {
                    let rise = per_tick_step(c, (r_clamp + r_clamp) * k);
                    let candidate = level + rise;
                    let next = if candidate.le(two) { candidate } else { two };
                    with_dynamic_spray_fx(c, fx, |s| s.shed_amount = next.to_f32());
                }
            } else {
                let i114 = read_dynamic_spray_fx(c, fx, |s| s.mb_burst_is_slowdown as u32);
                let threshold = if i114 != 0 {
                    FpuF32::ONE
                } else {
                    FpuF32(0x3fc0_0000)
                };
                if level.lt(threshold) {
                    let rise = if i114 != 0 {
                        per_tick_step(c, r_clamp * k)
                    } else {
                        let one_five = FpuF32(0x3fc0_0000);
                        per_tick_step(c, r_clamp * (k * one_five))
                    };
                    let two = FpuF32(0x4000_0000);
                    let candidate = level + rise;
                    with_dynamic_spray_fx(c, fx, |s| s.shed_amount = candidate.min(two).to_f32());
                }
            }
        }
        let flag_word = rd32(c, cfg.wrapping_add(SPRAY_CFG_FLAG));

        // Jitter amplitude: 60 in long-range mode with i124 set, else 25.
        let jitter = if flag_word != 0 && read_dynamic_spray_fx(c, fx, |s| s.is_player as u32) != 0
        {
            FpuF32(0x4270_0000)
        } else {
            FpuF32(0x41c8_0000)
        };
        let random_state = rd32(c, gp_plus(gp, RANDOM_GP));
        let v0 = (random_state
            .wrapping_mul(0x0001_8fcd)
            .wrapping_add(0x00e9_507c)
            & 0x007f_ffff)
            | 0x3f80_0000;
        let a3 = v0.wrapping_mul(0x0001_8fcd);
        let v1 = (a3.wrapping_add(0x00e9_507c) & 0x007f_ffff) | 0x3f80_0000;
        wr32(c, frame.wrapping_add(0x18), 0);
        wr32(c, frame.wrapping_add(0x1c), 0);
        let neg_j = -jitter;
        let two_j = jitter - neg_j;
        let one = FpuF32::ONE;
        wr32(c, gp_plus(gp, RANDOM_GP), v0);
        let r0 = rd_f32(c, gp_plus(gp, RANDOM_GP)) - one;
        let f1a = two_j * r0;
        wr32(c, gp_plus(gp, RANDOM_GP), v1);
        let f1b = neg_j + f1a;
        let r1 = rd_f32(c, gp_plus(gp, RANDOM_GP)) - one;
        let f2b = two_j * r1;
        let f3b = neg_j + f2b;
        wr_f32(c, frame.wrapping_add(0x10), f1b);
        wr_f32(c, frame.wrapping_add(0x14), f3b);
        c.lqc2(3, frame);
        c.lqc2(4, frame.wrapping_add(0x10));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, frame);

        // The trail point twice through the rider's vtable table at rider+0x6c0.
        let owner1 = vbase(c, fx);
        let base1 = owner1.wrapping_add(RIDER_TABLE_6C0);
        let table1 = rd32(c, base1);
        let d1 = c.bus.read16(table1.wrapping_add(0x10)) as i16 as i32 as u32;
        let f1 = rd32(c, table1.wrapping_add(0x14));
        let trail1 = call_full(c, f1, [sx(base1.wrapping_add(d1)), 0, 0, 0, 0, 0, 0, 0])?;
        let owner2 = vbase(c, fx);
        let base2 = owner2.wrapping_add(RIDER_TABLE_6C0);
        let table2 = rd32(c, base2);
        let d2 = c.bus.read16(table2.wrapping_add(0x10)) as i16 as i32 as u32;
        let f2 = rd32(c, table2.wrapping_add(0x14));
        let trail2 = call_full(c, f2, [sx(base2.wrapping_add(d2)), 0, 0, 0, 0, 0, 0, 0])?;

        let owner3 = vbase(c, fx);
        let f1_075 = FpuF32(0x3f40_0000);
        c.peek_at(&[trail2 as u32], |c| c.lqc2(3, trail2 as u32));
        load_rider_up(c, 5, owner3);
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        let vf4 = c.vu0().vf(4);
        let dot = FpuF32(vf4[0]);
        let mut f2_val = rd_f32(c, gp_minus(gp, GP_E5_DOT_FACTOR));
        let scale_bits = (dot * f1_075).0;
        set_vf3_scalar(c, scale_bits);
        load_rider_up(c, 4, owner3);
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        c.sqc2(5, frame.wrapping_add(0x30));
        copy_quad(c, frame.wrapping_add(0x30), frame.wrapping_add(0x20));
        c.peek_at(&[trail1 as u32], |c| c.lqc2(3, trail1 as u32));
        c.lqc2(4, frame.wrapping_add(0x20));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, frame.wrapping_add(0x30));
        let q2 = c.bus.read128(frame.wrapping_add(0x30));
        let has114_b = read_dynamic_spray_fx(c, fx, |s| s.mb_burst_is_slowdown as u32) != 0;
        c.bus.write128(frame.wrapping_add(0x10), q2);
        if !has114_b {
            f2_val = rd_f32(c, gp_minus(gp, GP_E5_VEL_SCALE_MISSING));
        }
        set_vf3_scalar(c, f2_val.0);
        c.lqc2(4, frame.wrapping_add(0x10));
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        c.sqc2(5, frame.wrapping_add(0x30));
        let mut f3_val = FpuF32(0x3f00_0000);
        let q3 = c.bus.read128(frame.wrapping_add(0x30));
        let has114_c = read_dynamic_spray_fx(c, fx, |s| s.mb_burst_is_slowdown as u32) != 0;
        c.bus.write128(frame.wrapping_add(0x20), q3);
        if !has114_c {
            f3_val = one;
        }

        // Alpha: snap up, else blend with the 0.8/0.2 (rate-adjusted) lag.
        let alpha_cur = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.burst_alpha));
        if alpha_cur.lt(f3_val) {
            with_dynamic_spray_fx(c, fx, |s| s.burst_alpha = f3_val.to_f32());
        } else {
            let hz = ssx3_game_base::tick::rate(c);
            let (keep, weight) = if hz != 60 {
                let keep = 0.8f32.powf(60.0 / hz as f32);
                (FpuF32::from_f32(keep), FpuF32::from_f32(1.0 - keep))
            } else {
                (
                    rd_f32(c, gp_minus(gp, GP_E5_ALPHA_KEEP)),
                    rd_f32(c, gp_minus(gp, GP_E5_ALPHA_WEIGHT)),
                )
            };
            let a = alpha_cur * keep;
            let b = f3_val * weight;
            with_dynamic_spray_fx(c, fx, |s| s.burst_alpha = (a + b).to_f32());
        }

        // Spawn in slot a with the jittered velocity, then in slot b at frame_pos.
        let color_q = Vec4::from_f32s(read_dynamic_spray_fx(c, fx, |s| s.colour)).to_bits();
        let slot_a_off = slot_a.wrapping_mul(EMITTER_SLOT_STRIDE);
        let alpha_store = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.burst_alpha));
        let em = read_dynamic_spray_fx(c, fx, |s| s.emitters);
        let dt_active = rd_f32(c, gp_minus(gp, GP_E5_DT_ACTIVE));
        c.bus.write128(frame.wrapping_add(0x30), color_q);
        wr_f32(c, frame.wrapping_add(0x3c), alpha_store);
        c.f[12] = dt_active.0;
        let _spawn1 = call_full(
            c,
            DYNAMIC_EMITTER_SPAWN_AT,
            [
                sx(em.wrapping_add(slot_a_off)),
                sx(frame),
                sx(frame.wrapping_add(0x20)),
                sx(frame.wrapping_add(0x30)),
                1,
                0,
                0,
                0,
            ],
        )?;
        let slot_b_off = slot_b.wrapping_mul(EMITTER_SLOT_STRIDE);
        let em2 = read_dynamic_spray_fx(c, fx, |s| s.emitters);
        c.f[12] = dt_active.0;
        let spawn2 = c.peek_at(&[frame_pos_u32], |c| {
            call_full(
                c,
                DYNAMIC_EMITTER_SPAWN_AT,
                [
                    sx(em2.wrapping_add(slot_b_off)),
                    frame_pos_addr,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )
        })?;

        // Decay the strength.
        let speed_cur = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.burst_strength));
        let speed_cut = rd_f32(c, gp_minus(gp, GP_E5_SPEED_CUT));
        if speed_cur.lt(speed_cut) {
            with_dynamic_spray_fx(c, fx, |s| s.burst_strength = 0.0);
            return Ok(spawn2);
        }
        let i124_ret = sx(read_dynamic_spray_fx(c, fx, |s| s.is_player) as u32);
        let has124 = i124_ret != 0;
        let decay = rd_f32(c, cfg.wrapping_add(SPRAY_CFG_DECAY));
        let factor = if !has124 {
            decay * rd_f32(c, gp_minus(gp, GP_E5_DECAY_MISSING))
        } else {
            decay
        };
        let factor = per_tick_factor(c, factor);
        let new_speed = speed_cur * factor;
        with_dynamic_spray_fx(c, fx, |s| s.burst_strength = new_speed.to_f32());
        Ok(i124_ret)
    })
}

// --- LensFX_GetFlareSizeForRes (0x2e27e8). -----------------------------------------------------

/// `float LensFX_GetFlareSizeForRes(int res)` (0x2e27e8): the lens flare size for a render
/// resolution type (100/350/180, 0 for unknown), comparing the whole 64-bit argument.
pub fn lens_fx_get_flare_size_for_res(_c: &mut Cpu, arg_full: u64) -> FpuF32 {
    if arg_full == 0x20 {
        return FpuF32(0x42c8_0000);
    }
    if (arg_full as i64) < 33 {
        if arg_full == 0x10 {
            return FpuF32(0x4334_0000);
        }
        return FpuF32::ZERO;
    }
    if arg_full == 0x40 {
        return FpuF32(0x43af_0000);
    }
    FpuF32::ZERO
}

// --- LensFXBase_dtor (0x2e3060). ---------------------------------------------------------------

/// `void LensFXBase_dtor(LensFXBase* self, int flags)` (0x2e3060): unhook the lens FX from the
/// global render list, clear the pending-effect word and optionally free the object.
pub fn lens_fx_base_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let ctx = c.lw(gp_plus(gp, GP_EFFECT_CONTEXT));
    let ctx_lo = ctx as u32;
    set_lens_vptr(c, this, LENS_VTABLE);
    let table = c.lw(ctx_lo.wrapping_add(CONTEXT_VTABLE));
    let table_lo = table as u32;
    let delta = c.bus.read16(table_lo.wrapping_add(VSLOT_REMOVE_DRAW)) as i16 as i32 as u32;
    let target = rd32(c, table_lo.wrapping_add(VSLOT_REMOVE_DRAW + 4));
    let first = call_full(
        c,
        target,
        [sx(ctx_lo.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let keep = (flags_full & 1) == 0;
    wr32(c, gp_plus(gp, GP_LENS_DRAW_SUN), 0);
    if !keep {
        return call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0]);
    }
    Ok(first)
}

// --- LensFXBase_PushRenderState (0x2e3578). ----------------------------------------------------

/// `void LensFXBase_PushRenderState(LensFXBase* self)` (0x2e3578): push a 0x14-byte copy of the
/// render state onto the same stack, copy the default block from `0x500000+0x1420`, then set the
/// render-control bits. Returns the sign-extended word the old body leaves in `v0`.
pub fn lens_fx_base_push_render_state(c: &mut Cpu) -> u64 {
    let gp = c.g[GP][0] as u32;
    let ctx = rd32(c, gp_plus(gp, GP_EFFECT_CONTEXT));
    let top = rd32(c, ctx.wrapping_add(CONTEXT_STATE_TOP));
    copy_render_state20(c, top, top.wrapping_add(RENDER_STATE_SIZE));
    let old_top = rd32(c, ctx.wrapping_add(CONTEXT_STATE_TOP));
    let new_top = old_top.wrapping_add(RENDER_STATE_SIZE);
    wr32(c, ctx.wrapping_add(CONTEXT_STATE_TOP), new_top);
    copy_render_state20(
        c,
        DEFAULT_RENDER_STATE,
        old_top.wrapping_add(RENDER_STATE_SIZE),
    );

    let a1 = rd32(c, ctx.wrapping_add(CONTEXT_STATE_TOP));
    let v = rd32(c, a1.wrapping_add(4));
    let v = (v & 0xffbf_ffff) | 0x0040_0000;
    wr32(c, a1.wrapping_add(4), v);

    let a2 = rd32(c, ctx.wrapping_add(CONTEXT_STATE_TOP));
    let v = rd32(c, a2.wrapping_add(4));
    let v = (v & 0xffff_fffc) | 0x2;
    wr32(c, a2.wrapping_add(4), v);

    let v1 = rd32(c, ctx.wrapping_add(CONTEXT_STATE_TOP));
    let v = rd32(c, v1.wrapping_add(8)) & 0xe000_03ff;
    wr32(c, v1.wrapping_add(8), v);

    let a1 = rd32(c, ctx.wrapping_add(CONTEXT_STATE_TOP));
    let v = rd32(c, a1.wrapping_add(4));
    let v = (v & 0xffff_ff83) | 0x1c;
    wr32(c, a1.wrapping_add(4), v);

    let v1 = rd32(c, ctx.wrapping_add(CONTEXT_STATE_TOP));
    let v = rd32(c, v1.wrapping_add(8));
    let v = (v & 0xffff_fc1f) | 0xe0;
    wr32(c, v1.wrapping_add(8), v);
    sx(v)
}

// --- LensFXBase_PopRenderState (0x2e3668). -----------------------------------------------------

/// `void LensFXBase_PopRenderState(LensFXBase* self)` (0x2e3668): pop the saved render-state
/// block (`gp-0x854 -> +0xe84`) by 0x14 bytes. Returns the sign-extended new top left in `v0`.
pub fn lens_fx_base_pop_render_state(c: &mut Cpu) -> u64 {
    let gp = c.g[GP][0] as u32;
    let obj = rd32(c, gp_minus(gp, GP_RENDERER));
    let old = rd32(c, obj.wrapping_add(CONTEXT_STATE_TOP));
    let new = old.wrapping_sub(RENDER_STATE_SIZE);
    wr32(c, obj.wrapping_add(CONTEXT_STATE_TOP), new);
    sx(new)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_fpu(c: &mut Cpu, ra: u64, v: FpuF32) {
    c.f[0] = v.0;
    c.g[RA][0] = ra;
    ret(c);
}

fn a_dynamic_spray_update_emitter4(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_spray_update_emitter4(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_dynamic_spray_fx_update_emitter5(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_spray_fx_update_emitter5(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_lens_fx_get_flare_size_for_res(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lens_fx_get_flare_size_for_res(c, arg64(c, 0));
    done_fpu(c, ra, v);
}

fn a_lens_fx_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lens_fx_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lens_fx_base_push_render_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lens_fx_base_push_render_state(c);
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    ret(c);
}

fn a_lens_fx_base_pop_render_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lens_fx_base_pop_render_state(c);
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_1120,
        a_dynamic_spray_update_emitter4,
        "cDynamicSprayFX_UpdateEmitter4",
    ),
    (
        0x002e_1598,
        a_dynamic_spray_fx_update_emitter5,
        "cDynamicSprayFX_UpdateEmitter5",
    ),
    (
        0x002e_27e8,
        a_lens_fx_get_flare_size_for_res,
        "LensFX_GetFlareSizeForRes",
    ),
    (0x002e_3060, a_lens_fx_base_dtor, "LensFXBase_dtor"),
    (
        0x002e_3578,
        a_lens_fx_base_push_render_state,
        "LensFXBase_PushRenderState",
    ),
    (
        0x002e_3668,
        a_lens_fx_base_pop_render_state,
        "LensFXBase_PopRenderState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const FX_EMITTERS: u32 = 0x28;
    const FX_LEVEL: u32 = 0x04;
    const FX_RATE: u32 = 0x14;
    const FX_WOBBLE_DIR: u32 = 0x18;
    const FX_ANIM_TIME: u32 = 0x1c;
    const FX_WOBBLE_TIMER: u32 = 0x20;
    const FX_WOBBLE_PERIOD: u32 = 0x24;
    const FX_CURVES: u32 = 0x2c;
    const FX_SPEED4: u32 = 0xbc;
    const FX_CFG: u32 = 0xd0;
    const FX_ID4: u32 = 0xd4;
    const FX_SPEED5: u32 = 0xe0;
    const FX_I114: u32 = 0x114;
    const FX_ALPHA: u32 = 0x120;
    const FX_I124: u32 = 0x124;

    // Rider offsets the fixtures write raw.
    const RIDER_MODEL: u32 = 0x780;
    const RIDER_ANIM_MODEL: u32 = 0x784;
    const RIDER_VIEW_INDEX: u32 = 0x8a8;
    const RIDER_CARVE: u32 = 0xac4;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::lens::LensViews;
    use ssx3_game_base::vbase::VbPtr;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardwakefx_3`).
    const GATE: u32 = DATA + 0x3db0;
    const MAGIC: u32 = 0x5e27_0013;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const JOURNAL: u32 = F + 0x400;

    const CFG_WEATHER: u32 = 0x00;
    const CFG_ANIM_RET: u32 = 0x08;
    const CFG_SPAWN_RET: u32 = 0x10;
    const CFG_CALLS: u32 = 0x18;
    const CFG_DELETE_RET: u32 = 0x20;

    const ENTRY_EMITTER4: u32 = 0x002e_1120;
    const ENTRY_EMITTER5: u32 = 0x002e_1598;
    const ENTRY_FLARE: u32 = 0x002e_27e8;
    const ENTRY_DTOR: u32 = 0x002e_3060;
    const ENTRY_PUSH: u32 = 0x002e_3578;
    const ENTRY_POP: u32 = 0x002e_3668;

    const E4_FX: u32 = F + 0x1000;
    const E4_OWNER: u32 = F + 0x2000;
    const E4_CTRL: u32 = F + 0x3000;
    const E4_ANIM: u32 = F + 0x3200;
    const E4_VT: u32 = F + 0x3500;
    const E4_CURVES: u32 = F + 0x4000;
    const E4_MATS: u32 = F + 0x5000;
    const E4_EMITTER: u32 = F + 0x6000;

    const E5_FX: u32 = F + 0x1000;
    const E5_OBJ: u32 = F + 0x2000;
    const E5_CFG: u32 = F + 0x3000;
    const E5_VT: u32 = F + 0x3100;
    const E5_EM: u32 = F + 0x4000;

    const DTOR_THIS: u32 = F + 0x1000;
    const DTOR_CTX: u32 = F + 0x2000;
    const DTOR_VT: u32 = F + 0x4000;

    const PUSH_CTX: u32 = F + 0x1000;
    const PUSH_TOP: u32 = F + 0x4000;
    const POP_OBJ: u32 = F + 0x1000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_f32(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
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

    fn zero_cfg(c: &mut Cpu) {
        for i in 0..0x40u32 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x80u32 {
            put32(c, JOURNAL + 4 * i, 0);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn journal_quad(c: &mut Cpu, dst: u32, ptr: u32) {
        for w in 0..4u32 {
            let v = if ptr == 0 {
                0
            } else {
                c.bus.read32(ptr.wrapping_add(4 * w))
            };
            c.bus.write32(dst.wrapping_add(4 * w), v);
        }
    }

    fn fake_spawn_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spawn_at),
                ssx3_ee::s12::f_003717c0__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_CALLS);
        c.bus.write32(CFG + CFG_CALLS, n.wrapping_add(1));
        let base = JOURNAL + (n % 4) * 0x80;
        let t0 = c.g[T0][0];
        let f12 = c.f[12];
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let a3 = c.g[A3][0] as u32;
        c.bus.write64(base, t0);
        c.bus.write32(base + 0x08, f12);
        journal_quad(c, base + 0x10, a1);
        journal_quad(c, base + 0x20, a2);
        journal_quad(c, base + 0x30, a3);
        let ret = c.bus.read64(CFG + CFG_SPAWN_RET);
        let ra = c.g[RA][0] as u32;
        c.g[V0][0] = ret;
        c.pc = ra;
    }

    fn fake_get_layer(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_layer),
                ssx3_ee::s10::f_00311ae8__generated,
            );
        }
        let v = c.bus.read64(CFG + CFG_ANIM_RET);
        let ra = c.g[RA][0] as u32;
        c.g[V0][0] = v;
        c.pc = ra;
    }

    fn fake_weather(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_weather),
                ssx3_ee::s09::f_002ee6f0__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_WEATHER);
        let ra = c.g[RA][0] as u32;
        c.f[0] = v;
        c.g[V0][0] = 0;
        c.pc = ra;
    }

    fn fake_splash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_splash),
                ssx3_ee::s09::f_002f4118__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        c.g[V0][0] = 0;
        c.pc = ra;
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let v = c.bus.read64(CFG + CFG_DELETE_RET);
        let ra = c.g[RA][0] as u32;
        c.g[V0][0] = v;
        c.pc = ra;
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003717C0),
                fake_spawn_at,
                prev_cell(fake_spawn_at),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00311AE8),
                fake_get_layer,
                prev_cell(fake_get_layer),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EE6F0),
                fake_weather,
                prev_cell(fake_weather),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F4118),
                fake_splash,
                prev_cell(fake_splash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
        });
    }

    macro_rules! pair_v0 {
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

    macro_rules! pair_fpu {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.f[0] as u64;
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.f[0] as u64;
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- cDynamicSprayFX_UpdateEmitter4. -------------------------------------------------------
    // Branches: too-far early spawn_mid; layer return 0x1e / whole-64 mismatch; anim time above
    // (subtract step) and at/below target (snap); wobble not expired, expired dir 0->1 (hold) and
    // dir 1->0 (wobble formula); weather scale negative / mid / clamped high; spawn_late by dir 0
    // and by scale gate; random interval <= 1 spawn_mid and > 1 full spawn (all VU stages and the
    // four-quad descriptor); signed table deltas; whole-64 spawn return. Callee unwinds not
    // exercised; the stale non-x VF3 lanes from `qmtc2` are not reproduced.

    pair_v0!(
        old_emitter4,
        new_emitter4,
        ssx3_ee::s09::f_002e1120__generated,
        a_dynamic_spray_update_emitter4
    );

    #[test]
    fn dynamic_spray_update_emitter4_boundary() {
        arm();
        fakes::boundary_mapped(
            old_emitter4,
            new_emitter4,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_EMITTER4);
                zero_cfg(c);
                let gp = GAME_GP;
                put_f32(c, gp.wrapping_sub(GP_E4_MAX_DISTANCE), 1000.0);
                put_f32(c, gp.wrapping_sub(GP_E4_BLEND_STEP), 1.0 / 600.0);
                put_f32(c, gp.wrapping_sub(GP_E4_WOBBLE_INC), 0.01);
                put_f32(c, gp.wrapping_sub(GP_E4_WOBBLE_PERIOD), 0.4);
                put_f32(c, gp.wrapping_sub(GP_E4_WOBBLE_A), 0.5);
                put_f32(c, gp.wrapping_sub(GP_E4_WOBBLE_B), 0.25);
                put_f32(c, gp.wrapping_sub(GP_E4_SCALE), 0.1);
                put_f32(c, gp.wrapping_sub(GP_E4_SCALE_GATE), 1.0);
                put_f32(c, gp.wrapping_sub(GP_E4_DT_FULL), 1.0 / 60.0);
                put_f32(c, gp.wrapping_sub(GP_E4_DT_MID), 1.0 / 61.0);
                put_f32(c, gp.wrapping_sub(GP_E4_DT_LATE), 1.0 / 62.0);
                put32(c, gp.wrapping_add(RANDOM_GP), r.next_u32() | 1);

                fill(c, &mut r, E4_FX, 0x100 / 4);
                fill(c, &mut r, E4_OWNER, 0x900 / 4);
                fill(c, &mut r, E4_CTRL, 0x40 / 4);
                fill(c, &mut r, E4_ANIM, 0x20 / 4);
                fill(c, &mut r, E4_VT, 0x50 / 4);
                fill(c, &mut r, E4_CURVES, 0x500 / 4);
                fill(c, &mut r, E4_MATS, 0x200 / 4);
                fill(c, &mut r, E4_EMITTER, 0x100 / 4);
                fill(c, &mut r, SPAWN_DEFAULT_QUAD, 4);

                put32(c, E4_FX + FX_OWNER, E4_OWNER);
                put32(c, E4_FX + FX_EMITTERS, E4_EMITTER);
                put32(c, E4_FX + FX_CURVES, E4_CURVES);
                put32(c, E4_OWNER + RIDER_MODEL, E4_CTRL);
                put32(c, E4_CTRL + MODEL_SKEL, E4_MATS);
                c.note_block(E4_MATS, 0x200);
                put32(c, E4_OWNER + RIDER_VIEW_INDEX, (seed / 6) % 4);
                put32(c, E4_OWNER + RIDER_ANIM_MODEL, E4_ANIM);
                put32(c, E4_OWNER + RIDER_TABLE_6C0, E4_VT);
                let d38: i16 = match (seed / 6) % 3 {
                    0 => 0,
                    1 => -8,
                    _ => 4,
                };
                put16(c, E4_VT + 0x38, d38 as u16);
                put32(c, E4_VT + 0x3c, FAKE);
                let d10: i16 = match (seed / 6) % 3 {
                    0 => 4,
                    1 => -12,
                    _ => 0,
                };
                put16(c, E4_VT + 0x10, d10 as u16);
                put32(c, E4_VT + 0x14, FAKE + 0x40);
                put_f32(c, E4_CURVES + 0x478, 0.75);
                put_f32(c, E4_CURVES + 0x47c, 1.25);
                put_f32(c, E4_CURVES + 0x480, 0.5);

                let mode = seed % 6;
                let (speed, anim_ret, anim_cur, timer, period, dir, rate, weather) = match mode {
                    0 => (
                        2000.0f32, 0u64, 0.2f32, 0.0f32, 0.4f32, 1u32, 0.5f32, 0.0f32,
                    ),
                    1 => (500.0, 0x1e, 0.2, 0.0, 0.4, 1, 0.5, -5.0),
                    2 => (500.0, 0x0000_0001_0000_001e, 0.5, 0.5, 0.4, 0, 0.5, 10.0),
                    3 => (500.0, 0x1e, 1.0, 0.5, 0.4, 1, 0.5, -20.0),
                    4 => (500.0, 0x1e, 0.2, 0.5, 0.4, 2, 1.0, -5.0),
                    _ => (500.0, 0, 0.0, 0.0, 0.4, 1, 1.5, -25.0),
                };
                put_f32(c, E4_FX + FX_SPEED4, speed);
                put_f32(c, E4_FX + FX_ANIM_TIME, anim_cur);
                put_f32(c, E4_FX + FX_WOBBLE_TIMER, timer);
                put_f32(c, E4_FX + FX_WOBBLE_PERIOD, period);
                put_f32(c, E4_FX + FX_RATE, rate);
                put32(c, E4_FX + FX_WOBBLE_DIR, dir);
                put64(c, CFG + CFG_ANIM_RET, anim_ret);
                put_f32(c, CFG + CFG_WEATHER, weather);
                put64(c, CFG + CFG_SPAWN_RET, full64(&mut r));

                c.g[A0][0] = high_bits(&mut r, seed) | E4_FX as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
                if (seed / 24) % 2 == 1 {
                    adopt_stale::<VbPtr>(c, E4_FX);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cDynamicSprayFX_UpdateEmitter5. -------------------------------------------------------
    // Branches: slow off path, disabled off path; short (flag 0 / speed under) and long-range
    // (flag 1, speed above 277.78) slots with splash call on/off; throw scale 20/45; ratio clamp
    // negative / in range / clamped high; level update paths for ID4 == 2, I114 == 0 and I114 != 0
    // (update and each skip threshold); jitter 25 (flag 0 or I124 0) and 60; alpha snap and blend
    // for both 0.5 and 1.0 targets; two spawns with T0 1 then 0, and off-path slots c60/a50; speed
    // decay early (< 83.33), missing-0.4 factor and I124 passthrough; whole-64 spawn return.
    // Callee unwinds not exercised; stale non-x VF3 lanes not reproduced.

    pair_v0!(
        old_emitter5,
        new_emitter5,
        ssx3_ee::s09::f_002e1598__generated,
        a_dynamic_spray_fx_update_emitter5
    );

    #[test]
    fn dynamic_spray_fx_update_emitter5_boundary() {
        arm();
        fakes::boundary_mapped(
            old_emitter5,
            new_emitter5,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_EMITTER5);
                zero_cfg(c);
                let gp = GAME_GP;
                let mode = seed % 16;
                put_f32(c, gp.wrapping_sub(GP_E5_SPEED_THRESHOLD), 27.777_778);
                put_f32(c, gp.wrapping_sub(GP_E5_LONG_RANGE), 277.777_77);
                let denom = if mode == 8 || mode == 9 {
                    -3333.3335f32
                } else {
                    3333.3335f32
                };
                put_f32(c, gp.wrapping_sub(GP_E5_DENOM), denom);
                put_f32(c, gp.wrapping_sub(GP_E5_DOT_FACTOR), 0.3);
                put_f32(c, gp.wrapping_sub(GP_E5_VEL_SCALE_MISSING), 0.4);
                put_f32(c, gp.wrapping_sub(GP_E5_ALPHA_KEEP), 0.8);
                put_f32(c, gp.wrapping_sub(GP_E5_ALPHA_WEIGHT), 0.2);
                put_f32(c, gp.wrapping_sub(GP_E5_DT_ACTIVE), 1.0 / 60.0);
                put_f32(c, gp.wrapping_sub(GP_E5_SPEED_CUT), 83.333_336);
                put_f32(c, gp.wrapping_sub(GP_E5_DECAY_MISSING), 0.4);
                put_f32(c, gp.wrapping_sub(GP_E5_DT_OFF), 1.0 / 63.0);
                put32(c, gp.wrapping_add(RANDOM_GP), r.next_u32() | 1);

                fill(c, &mut r, E5_FX, 0x140 / 4);
                fill(c, &mut r, E5_OBJ, 0xb00 / 4);
                fill(c, &mut r, E5_CFG, 0x100 / 4);
                fill(c, &mut r, E5_VT, 0x50 / 4);
                fill(c, &mut r, E5_EM, 0x1000 / 4);

                put32(c, E5_FX + FX_OWNER, E5_OBJ);
                put32(c, E5_FX + FX_EMITTERS, E5_EM);
                put32(c, E5_FX + FX_CFG, E5_CFG);
                put32(c, E5_OBJ + RIDER_TABLE_6C0, E5_VT);
                let delta: i16 = match (seed / 16) % 4 {
                    0 => 0,
                    1 => 4,
                    2 => -4,
                    _ => -8,
                };
                put16(c, E5_VT + 0x10, delta as u16);
                put32(c, E5_VT + 0x14, FAKE);

                let (speed, enabled, flag, carve, level, id4, i114, alpha, decay, i124) = match mode
                {
                    0 => (
                        10.0f32, 1u32, 1u32, 1u32, 0.5f32, 0u32, 0u32, 0.5f32, 0.9f32, 0u32,
                    ),
                    1 => (500.0, 0, 1, 1, 0.5, 0, 0, 0.5, 0.9, 0),
                    2 => (100.0, 1, 0, 1, 0.5, 2, 0, 0.2, 0.9, 0),
                    3 => (100.0, 1, 1, 1, 0.5, 2, 0, 1.2, 0.9, 0),
                    4 => (2000.0, 1, 1, 0, 1.2, 3, 1, 0.2, 0.9, 1),
                    5 => (5000.0, 1, 1, 1, 1.0, 3, 0, 1.5, 0.9, 0),
                    6 => (100.0, 1, 1, 1, 0.5, 3, 1, 0.4, 0.9, 1),
                    7 => (50.0, 1, 1, 1, 2.5, 2, 1, 1.5, 0.9, 1),
                    8 => (200.0, 1, 1, 1, 0.1, 2, 0, 0.0, 0.9, 0),
                    9 => (200.0, 1, 1, 1, 1.5, 2, 1, 0.2, 0.9, 1),
                    10 => (200.0, 1, 1, 1, 2.0, 3, 0, 0.5, 0.9, 0),
                    11 => (100.0, 1, 0, 1, 0.5, 0, 0, 1.5, 0.9, 1),
                    12 => (50.0, 1, 1, 0, 0.5, 2, 0, 1.5, 0.9, 0),
                    13 => (1000.0, 1, 1, 0, 1.6, 3, 0, 0.0, 0.9, 1),
                    14 => (1000.0, 1, 1, 1, 1.2, 3, 1, 0.2, 0.9, 1),
                    _ => (200.0, 1, 1, 0, 0.2, 3, 1, 0.4, 0.9, 0),
                };
                put_f32(c, E5_FX + FX_SPEED5, speed);
                put_f32(c, E5_FX + FX_LEVEL, level);
                put_f32(c, E5_FX + FX_ALPHA, alpha);
                put32(c, E5_FX + FX_ID4, id4);
                put32(c, E5_FX + FX_I114, i114);
                put32(c, E5_FX + FX_I124, i124);
                put32(c, E5_CFG + SPRAY_CFG_ENABLED, enabled);
                put32(c, E5_CFG + SPRAY_CFG_FLAG, flag);
                put_f32(c, E5_CFG + SPRAY_CFG_DECAY, decay);
                put32(c, E5_OBJ + RIDER_CARVE, carve);
                put64(c, CFG + CFG_SPAWN_RET, full64(&mut r));

                c.g[A0][0] = high_bits(&mut r, seed) | E5_FX as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
                if (seed / 48) % 2 == 1 {
                    adopt_stale::<VbPtr>(c, E5_FX);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFX_GetFlareSizeForRes. ------------------------------------------------------------
    // Leaf, no calls (boundary_mapped with kernel_map). Branches: whole-64 equal 0x20, 0x10, 0x40;
    // signed 64-bit < 33 arm; unknown values including high-word matches and negative values.

    pair_fpu!(
        old_flare,
        new_flare,
        ssx3_ee::s09::f_002e27e8__generated,
        a_lens_fx_get_flare_size_for_res
    );

    #[test]
    fn lens_fx_get_flare_size_for_res_boundary() {
        fakes::boundary_mapped(
            old_flare,
            new_flare,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FLARE);
                let arg = match seed % 16 {
                    0 => 0x20u64,
                    1 => 0x10,
                    2 => 0x40,
                    3 => 0x30,
                    4 => 33,
                    5 => 0,
                    6 => 0xffff_ffff_ffff_ffff,
                    7 => 0xffff_ffff_0000_0020,
                    8 => 0x0000_0001_0000_0020,
                    9 => 0xffff_ffff_0000_0010,
                    10 => 0x0000_0001_0000_0040,
                    11 => 0x8000_0000,
                    12 => 0xffff_ffff_0000_0040,
                    13 => 34,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = arg;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFXBase_dtor. ----------------------------------------------------------------------
    // Branches: virtual slot +0x3a8 with signed delta; flags bit 0 zero (return first call's v0)
    // and set (delete with the whole incoming self, return delete's v0) across low/high bits;
    // gp+0xa28 cleared. The first virtual call uses the synthetic fixture target (recorded in the
    // call log with a0 only; its stale a3 lane is not passed). Unwind not exercised.

    pair_v0!(
        old_dtor,
        new_dtor,
        ssx3_ee::s09::f_002e3060__generated,
        a_lens_fx_base_dtor
    );

    #[test]
    fn lens_fx_base_dtor_boundary() {
        arm();
        fakes::boundary_mapped(
            old_dtor,
            new_dtor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_DTOR);
                zero_cfg(c);
                fill(c, &mut r, DTOR_THIS, 0x20 / 4);
                // The manager's `LensViews` words (`+0x6490..+0x64a0`, the vtable word at
                // `+0x649c`).
                fill(c, &mut r, LensViews::at(DTOR_THIS), 0x10 / 4);
                fill(c, &mut r, DTOR_CTX, 0x40 / 4);
                fill(c, &mut r, DTOR_VT, 0x400 / 4);
                put32(c, GAME_GP.wrapping_add(GP_EFFECT_CONTEXT), DTOR_CTX);
                put32(c, DTOR_CTX.wrapping_add(CONTEXT_VTABLE), DTOR_VT);
                let delta: i16 = match seed % 4 {
                    0 => 0,
                    1 => 4,
                    2 => -8,
                    _ => r.next_u32() as i16,
                };
                put16(c, DTOR_VT.wrapping_add(VSLOT_REMOVE_DRAW), delta as u16);
                put32(c, DTOR_VT.wrapping_add(VSLOT_REMOVE_DRAW + 4), FAKE);
                put32(c, GAME_GP.wrapping_add(GP_LENS_DRAW_SUN), r.next_u32() | 1);
                put64(c, CFG + CFG_DELETE_RET, full64(&mut r));
                let flags = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 1u64 << 32,
                    6 => 0xdead_beef_0000_0000,
                    _ => full64(&mut r) | 1,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | DTOR_THIS as u64;
                c.g[A1][0] = flags;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                // Half the seeds adopt the manager's `LensViews` (typed vtable word), after the
                // last raw write.
                if (seed / 16) % 2 == 1 {
                    adopt_stale::<LensViews>(c, LensViews::at(DTOR_THIS));
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFXBase_PushRenderState. -----------------------------------------------------------
    // Leaf, no calls (boundary_mapped with kernel_map). Both 20-byte unaligned copies run (the
    // second overwrites the first pushed slot), all four mask words at the new top, and the
    // sign-extended final word is returned in v0. Top is 4-aligned at both mod-8 alignments.

    pair_v0!(
        old_push,
        new_push,
        ssx3_ee::s09::f_002e3578__generated,
        a_lens_fx_base_push_render_state
    );

    #[test]
    fn lens_fx_base_push_render_state_boundary() {
        fakes::boundary_mapped(
            old_push,
            new_push,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_PUSH);
                fill(c, &mut r, PUSH_CTX, 0xea0 / 4);
                fill(c, &mut r, PUSH_TOP, 0x200 / 4);
                fill(c, &mut r, DEFAULT_RENDER_STATE, 0x20 / 4);
                put32(c, GAME_GP.wrapping_add(GP_EFFECT_CONTEXT), PUSH_CTX);
                let top = PUSH_TOP + 4 * (seed % 4);
                put32(c, PUSH_CTX.wrapping_add(CONTEXT_STATE_TOP), top);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFXBase_PopRenderState. ------------------------------------------------------------
    // Leaf, no calls (boundary_mapped with kernel_map). Branches: none; the new top is stored
    // sign-extended and returned in v0.

    pair_v0!(
        old_pop,
        new_pop,
        ssx3_ee::s09::f_002e3668__generated,
        a_lens_fx_base_pop_render_state
    );

    #[test]
    fn lens_fx_base_pop_render_state_boundary() {
        fakes::boundary_mapped(
            old_pop,
            new_pop,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_POP);
                fill(c, &mut r, POP_OBJ, 0xea0 / 4);
                put32(c, GAME_GP.wrapping_sub(GP_RENDERER), POP_OBJ);
                put32(c, POP_OBJ.wrapping_add(CONTEXT_STATE_TOP), r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
