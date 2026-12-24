//! `boardwakefx` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardwakefx-1`): the script-object unregister and the board-wake trail
//! update.
//!
//! The script engine, its object-list v-table and the wake object, race data, model,
//! matrices, strip slots, row rings and the gp `.lit4` constants stay in guest RAM at their real
//! layouts, reached through the named offsets below. Calls into code that is still register-level
//! go through `call_full` by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies'. The wake update's four internal scratch vectors (`up`, `chosen cross`,
//! `quad` and `pos`) are Rust values; the old frame-sized `with_stack` buffer holds the vectors
//! that the `AdvanceRing`/`BuildTrail` calls receive (the old `0x170` frame, same offsets).
//!
//! Floats: the update's trail maths uses [`FpuF32`] and [`VuF32`] in the old operation order
//! (the VU `mul`/`add`/`sub`, four-lane dot, `sqrt`, `rsqrt`, `opmula`/`opmsub` cross product
//! and scalar `abs`/`neg`/`min`/`max` chains); every value reaching guest memory or steering a
//! branch is bit-exact. The per-tick blends keep the old body's rate conversion: at 60 Hz the
//! loaded 0.8/0.2 and 0.7/0.3 constants are unchanged, and above 60 Hz the keep factors become
//! `k^(60/rate)` with `1 - keep` weights.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, VU0/FPU
//! register leftovers (no listed callee reads them without setting them first), event back-edge
//! delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an
//! event due), and stale argument registers for callees that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::cpu::{Cpu, reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL, MODEL_SKEL_SCALED, skel_matrix};
use ssx3_game_base::race::rider_handler::{read_board_wake_fx, with_board_wake_fx};
use ssx3_game_base::race::{GameModule, read_rider, read_surf_prop};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const SCRIPT_ENGINE_GET_INSTANCE: u32 = 0x0027_d2e8;
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
const ADVANCE_RING: u32 = 0x002d_e058;
const BUILD_TRAIL: u32 = 0x002d_dd30;

// --- GP globals and `.lit4` constants. ---------------------------------------------------------

const GP_WORLD: i32 = -0x848;
const GP_DT: i32 = -0x3c34;
const GP_AGE_FADE: i32 = -0x3c30;
const GP_SPEED_LOW: i32 = -0x3c2c;
const GP_SPEED_HIGH: i32 = -0x3c28;
const GP_DOT_FACTOR: i32 = -0x3c24;
const GP_SPEED_GATE: i32 = -0x3c20;
const GP_FADE_SLOPE: i32 = -0x3c1c;
const GP_FADE_CLAMP: i32 = -0x3c18;
const GP_EXTRA_SPEED_GATE: i32 = -0x3c14;
const GP_EXTRA_BASE: i32 = -0x3c10;
const GP_AIRBORNE_LIMIT: i32 = -0x3c0c;
const GP_WIDTH_LIMIT: i32 = -0x3c08;
const GP_DISTANCE_LIMIT: i32 = -0x3c04;
const GP_KEEP_08: i32 = -0x3c00;
const GP_NEW_02: i32 = -0x3bfc;
const GP_KEEP_07: i32 = -0x3bf8;
const GP_NEW_03: i32 = -0x3bf4;
const GP_INTENSITY_MIN: i32 = -0x3bf0;
const GP_SPEED_MIN: i32 = -0x3bec;

/// `ScriptEngine` object-list field (`engine + 0x2a8`).
const ENGINE_TABLE: u32 = 0x2a8;
/// gcc 2.9x v-table slot layout: `{ i16 delta; i16; u32 fn }`; slot 3 at `+0x18`.
const ENGINE_SLOT_3: u32 = 0x18;
const VSLOT_FN: u32 = 4;
const SCRIPT_OBJ_ID: u32 = 0x04;
const SCRIPT_OBJ_DEAD_ID: u64 = 0xffff_ffff;

// --- Board-wake, rider, model and race layout. -------------------------------------------------

const STRIP_STRIDE: u32 = 0x70;
const STRIP_POINTS: u32 = 0x10;
const STRIP_DIR: u32 = 0x50;
const STRIP_WIDTH: u32 = 0x60;
const STRIP_AGE: u32 = 0x64;
const POINT_STRIDE: u32 = 0x10;
const ROW_STRIDE: u32 = 0x30;
const ROW_VEC: u32 = 0x20;

const MATS_QUAD_0: u32 = 0x00;
const MATS_QUAD_1: u32 = 0x20;
const MATS_QUAD_2: u32 = 0x30;

const WORLD_GAME: u32 = 0x84;
#[cfg(all(test, feature = "ee-reference"))]
const GAME_RACE: u32 = 0x44;
const VIEW_DATA_STRIDE: u32 = 0xb0;
#[cfg(all(test, feature = "ee-reference"))]
const RACE_DISTANCE: u32 = 0x48;
#[cfg(all(test, feature = "ee-reference"))]
const RACE_SCALE: u32 = 0x4c;
#[cfg(all(test, feature = "ee-reference"))]
const RACE_HAS_GRIND: u32 = 0x84;

const FRAME_UP: u32 = 0x00;
const FRAME_CHOSEN: u32 = 0x10;
const FRAME_QUAD: u32 = 0x20;
const FRAME_POS: u32 = 0x50;
const FRAME_SIZE: u32 = 0x170;

const K_ONE: u32 = 0x3f80_0000;
const K_NEG_ONE: u32 = 0xbf80_0000;
const K_TWENTY: u32 = 0x41a0_0000;
const K_118: u32 = 0x42ec_0000;
const K_NEG_40: u32 = 0xc220_0000;
const K_15: u32 = 0x4170_0000;
const K_HALF: u32 = 0x3f00_0000;
const K_QUARTER: u32 = 0x3e80_0000;
const K_35: u32 = 0x420c_0000;
const K_4_5: u32 = 0x4090_0000;
const K_50: u32 = 0x4248_0000;

const LOOP_INNER_HEAD: u32 = 0x002d_d220;
const LOOP_AGE_HEAD: u32 = 0x002d_d140;
const LOOP_EXPIRED_HEAD: u32 = 0x002d_d2a4;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_at(gp: u32, off: i32) -> u32 {
    gp.wrapping_add(off as u32)
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

/// A quadword load (`lq`/`lqc2`: the low four address bits are ignored).
#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sq`/`sqc2`: the low four address bits are ignored).
#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

/// The old `mul/adda/madda/madd` four-lane dot product; the result sits in lane x.
#[inline]
fn vu_dot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The old `add/mul/adda/madda/madd/sqrt` length: `Q = sqrt(dot(v, v))`.
#[inline]
fn vu_length(v: V4) -> VuF32 {
    VuF32::sqrt(vu_dot(v, v))
}

/// `vrsqrt Q, vf0w, dot` then `vmulq`: the vector times `1 / sqrt(dot(v, v))`.
#[inline]
fn vu_normalize(v: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vu_dot(v, v));
    vscale(v, q)
}

/// `opmula`/`opmsub`: `a x b`, with the w lane cleared by `sub w, w, w`.
#[inline]
fn vu_cross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
#[inline]
/// One row (byte offset `row`) of bone `bone`'s matrix in the model's array at `field`; a pointer
/// in no live block or a bone past the block halts.
fn mat_row(c: &mut Cpu, model: u32, field: u32, bone: u32, row: u32) -> V4 {
    match skel_matrix(c, model, field, bone) {
        Some(m) => {
            let at = (row / 4) as usize;
            [
                VuF32(m[at]),
                VuF32(m[at + 1]),
                VuF32(m[at + 2]),
                VuF32(m[at + 3]),
            ]
        }
        None => {
            (c.hooks.fatal)(
                c,
                0x002d_d0b8,
                "cBoardWakeFX_Update: skeleton array missing or bone past its block",
            );
            [VuF32(0); 4]
        }
    }
}

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// A scratch frame the size of the old one (`0x170`); restored only on success so an unwound
/// callee leaves the frame open as the register-level body did.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0] as u32;
    let base = old.wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let result = f(c, base);
    if result.is_ok() {
        c.g[SP][0] = sx(base.wrapping_add(bytes));
    }
    result
}

/// The old per-tick keep factor `k^(60/rate)` (unchanged at 60 Hz).
fn per_tick_factor(f: FpuF32, rate: u32) -> FpuF32 {
    if rate == 60 {
        f
    } else {
        FpuF32(f32::from_bits(f.0).powf(60.0 / rate as f32).to_bits())
    }
}

// --- ScriptObj_Unregister (0x002832d8). ---------------------------------------------------------

/// `void ScriptObj_Unregister(ScriptObj* obj)` (0x002832d8): fetch the script engine singleton,
/// call slot 3 (`this = engine + delta`, `id = obj+4`) of the table at `engine+0x2a8`, then mark
/// the object dead by storing `-1` at `obj+4`. Unwinds propagate before the dead-id store.
pub fn script_obj_unregister(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let _ = call_full(
        c,
        SCRIPT_ENGINE_GET_INSTANCE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let engine = c.g[V0][0] as u32;
    let table = c.lw(engine.wrapping_add(ENGINE_TABLE)) as u32;
    let id = c.lw(this.wrapping_add(SCRIPT_OBJ_ID));
    let delta = c.lh(table.wrapping_add(ENGINE_SLOT_3)) as u32;
    let method_full = c.lw(table.wrapping_add(ENGINE_SLOT_3 + VSLOT_FN));
    let method = method_full as u32;
    let target = sx(engine.wrapping_add(delta));
    call_full(c, method, [target, id, method_full, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(SCRIPT_OBJ_ID), SCRIPT_OBJ_DEAD_ID);
    Ok(())
}

// --- cBoardWakeFX_Update (0x002dd0b8). ----------------------------------------------------------

/// `sizeof(cBoardWakeFX)`: the part lent to its register-level callees.
const WAKE_FX_SIZE: u32 = 0xc0;

/// `mWasSpraying` as the old `lw` left it in a register.
fn built_flag_of(c: &mut Cpu, wake: u32) -> u64 {
    read_board_wake_fx(c, wake, |w| w.was_spraying) as i64 as u64
}

/// Stop the wake: clear alpha and `mWasSpraying`; returns the alpha bits (0) for the width.
fn clear_wake(c: &mut Cpu, wake: u32) -> u32 {
    with_board_wake_fx(c, wake, |w| {
        w.wake_params.alpha = 0.0;
        w.was_spraying = 0;
        w.wake_params.alpha.to_bits()
    })
}

/// `void cBoardWakeFX_Update(cBoardWakeFX* self)` (0x002dd0b8): age the live wake sections and
/// advance their first point's element ring, update the rider-derived trail vectors and speed,
/// blend the trail's position/direction/back vectors, intensity and width, and either start the
/// trail (two ring advances and two strip builds) or advance/build it when it moved more than 50
/// units. Returns nothing; its calls go through the generated function path by address.
pub fn c_board_wake_fx_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let self_ptr = this_full as u32;
    with_stack(c, FRAME_SIZE, |c, frame| -> R<()> {
        let gp = c.g[GP][0] as u32;
        let world = c.bus.read32(gp_at(gp, GP_WORLD));
        let rider_word = c.lw(self_ptr);
        let game = c.bus.read32(world.wrapping_add(WORLD_GAME));
        let view_idx = read_rider(c, rider_word as u32, |x| x.surface_type) as u32;
        let race_base = c.read_object::<GameModule, _>(game, |g| g.surf_prop_cache);
        let s3 = race_base.wrapping_add(view_idx.wrapping_mul(VIEW_DATA_STRIDE));
        let surf_row = view_idx as usize;
        let live = read_board_wake_fx(c, self_ptr, |w| w.num_wake_lines) as i64;

        // --- Age loop: advance every live section, fading its first point and element ring. ---
        if live > 0 {
            let dt = rdf(c, gp_at(gp, GP_DT));
            let age_fade = rdf(c, gp_at(gp, GP_AGE_FADE));
            let one = FpuF32(K_ONE);
            let twenty = FpuF32(K_TWENTY);
            let zero = FpuF32::ZERO;
            let mut index: u32 = 0;
            let mut cursor = read_board_wake_fx(c, self_ptr, |w| w.current_wake_line) as u32;
            loop {
                let max = read_board_wake_fx(c, self_ptr, |w| w.wake_max_num_lines) as u32;
                let n = cursor.wrapping_add(index);
                let (_, slot) = crate::abi::div(c, n, max);
                let strips = read_board_wake_fx(c, self_ptr, |w| w.wake_lines);
                let slot_off = slot.wrapping_mul(ROW_STRIDE);
                let strip = strips.wrapping_add(slot.wrapping_mul(STRIP_STRIDE));
                let age = rdf(c, strip.wrapping_add(STRIP_AGE)) + dt;
                wrf(c, strip.wrapping_add(STRIP_AGE), age);
                let life = FpuF32::from_f32(read_board_wake_fx(c, self_ptr, |w| w.wake_life));
                if life.lt(age) {
                    with_board_wake_fx(c, self_ptr, |w| w.num_wake_lines = index as i32);
                    if event_due(c) {
                        deliver_event_here(c, LOOP_EXPIRED_HEAD);
                    }
                    break;
                }

                let strip_width = rdf(c, strip.wrapping_add(STRIP_WIDTH));
                let age_dt = age * age_fade;
                let age_20 = age * twenty;
                index = index.wrapping_add(1);
                let fade = (one - age_dt).max(zero);
                let width_factor = one - age_20.min(one);
                let dir = rdq(c, strip.wrapping_add(STRIP_DIR));
                let scaled_dir = vscale(dir, VuF32(fade.0));
                let width1 = width_factor * strip_width;
                let delta = vscale(scaled_dir, VuF32(dt.0));
                let width2 = width1 + one;
                let point_scale = width2 * dt;
                let rows0 = read_board_wake_fx(c, self_ptr, |w| w.wake_verts[0]);
                let row0 = rows0.wrapping_add(slot_off);
                let rv = rdq(c, row0.wrapping_add(ROW_VEC));
                wrq(c, row0.wrapping_add(ROW_VEC), vadd(rv, delta));

                let span = read_board_wake_fx(c, self_ptr, |w| w.wake_line_segs) as i64;
                let mut t0: u32 = 1;
                let mut a0 = strip.wrapping_add(STRIP_POINTS);
                // `a1` walks the gravity multipliers from entry 1; the row pointers sit 0x14 before it.
                let mut a1 = self_ptr.wrapping_add(0x28);
                let slot_off2 = slot.wrapping_mul(ROW_STRIDE);
                if (sx(t0) as i64) < span {
                    loop {
                        let idx = t0 as usize;
                        let point = rdq(c, a0);
                        let scaled = vscale(point, VuF32(point_scale.0));
                        t0 = t0.wrapping_add(1);
                        let add_vec = vadd(scaled, delta);
                        let (row_base, weight) = if idx < 5 {
                            let (v, m) = read_board_wake_fx(c, self_ptr, |w| {
                                (w.wake_verts[idx], w.pre_calculated_gravity_multiplier[idx])
                            });
                            (v, FpuF32::from_f32(m))
                        } else {
                            (c.bus.read32(a1.wrapping_sub(0x14)), rdf(c, a1))
                        };
                        let row = row_base.wrapping_add(slot_off2);
                        let old = rdq(c, row.wrapping_add(ROW_VEC));
                        wrq(c, row.wrapping_add(ROW_VEC), vadd(old, add_vec));
                        let f0 = rdf(c, a0.wrapping_add(8));
                        a1 = a1.wrapping_add(4);
                        wrf(c, a0.wrapping_add(8), f0 + weight);
                        let span_now = read_board_wake_fx(c, self_ptr, |w| w.wake_line_segs) as i64;
                        let more = (sx(t0) as i64) < span_now;
                        a0 = a0.wrapping_add(POINT_STRIDE);
                        if more {
                            if event_due(c) {
                                deliver_event_here(c, LOOP_INNER_HEAD);
                            }
                        } else {
                            break;
                        }
                    }
                }
                let live_now = read_board_wake_fx(c, self_ptr, |w| w.num_wake_lines) as i64;
                if (sx(index) as i64) < live_now {
                    cursor = read_board_wake_fx(c, self_ptr, |w| w.current_wake_line) as u32;
                    if event_due(c) {
                        deliver_event_here(c, LOOP_AGE_HEAD);
                    }
                } else {
                    break;
                }
            }
        }

        // --- Per-frame rider transform, trail vectors and speed. ---
        let rider_word = c.lw(self_ptr);
        let rider = rider_word as u32;
        let (up_lanes, f_a, f_b) = read_rider(c, rider, |x| {
            (
                x.ground_normal,
                FpuF32::from_f32(x.slewed[0].cur),
                FpuF32::from_f32(x.slewed[3].cur),
            )
        });
        let up_vec = lanes(up_lanes);
        wrq(c, frame.wrapping_add(FRAME_UP), up_vec);
        let one = FpuF32(K_ONE);
        let f2_1 = one - f_b.abs();
        let (model, bone_idx) = read_rider(c, rider, |x| (x.anim_model, x.bone_board_child as u32));
        let f21 = -f_a;
        let f1_a = f21.abs();
        let mut quad_vec = mat_row(c, model, MODEL_SKEL_SCALED, bone_idx, MATS_QUAD_0);
        wrq(c, frame.wrapping_add(FRAME_QUAD), quad_vec);
        let grind = read_rider(c, rider, |x| x.is_riding_fakie);
        let f22 = f1_a * f2_1;
        if grind != 0 {
            quad_vec = vscale(quad_vec, VuF32(K_NEG_ONE));
            wrq(c, frame.wrapping_add(FRAME_QUAD), quad_vec);
        }
        let cross = vu_cross(quad_vec, up_vec);
        let chosen = if !f21.lt(FpuF32::ZERO) {
            cross
        } else {
            vscale(cross, VuF32(K_NEG_ONE))
        };
        wrq(c, frame.wrapping_add(FRAME_CHOSEN), chosen);

        // Velocity magnitude clamped into [0, high threshold].
        let low = rdf(c, gp_at(gp, GP_SPEED_LOW));
        let vel = lanes(read_rider(c, rider, |x| x.velocity));
        let len = FpuF32(vu_length(vel).0);

        let f6: FpuF32 = if low.lt(len) {
            let high = rdf(c, gp_at(gp, GP_SPEED_HIGH));
            let vel2 = lanes(read_rider(c, rider, |x| x.velocity));
            let len2 = FpuF32(vu_length(vel2).0);
            if high.lt(len2) { high } else { len2 }
        } else if !FpuF32::ZERO.le(len) {
            FpuF32::ZERO
        } else {
            let high = rdf(c, gp_at(gp, GP_SPEED_HIGH));
            let vel2 = lanes(read_rider(c, rider, |x| x.velocity));
            let len2 = FpuF32(vu_length(vel2).0);
            if high.lt(len2) { high } else { len2 }
        };

        // Distance and the board's two matrix rows.
        let distance = FpuF32::from_f32(read_surf_prop(c, race_base, |x| {
            x.surf_data[surf_row].wake_alpha
        }));
        let mut f4 = FpuF32(K_ONE);
        let (grind_now, model, bone_idx, slew_208) = read_rider(c, rider, |x| {
            (
                x.is_riding_fakie,
                x.anim_model,
                x.bone_board_child as u32,
                FpuF32::from_f32(x.slewed[2].cur),
            )
        });
        if grind_now != 0 {
            f4 = FpuF32(K_NEG_ONE);
        }
        let quad1 = mat_row(c, model, MODEL_SKEL, bone_idx, MATS_QUAD_2);
        let f0_val = slew_208.abs() * FpuF32(K_118) + FpuF32(K_NEG_40);
        let f1_15 = FpuF32(K_15);
        let (model2, bone_idx2) = (model, bone_idx);
        let quad0 = mat_row(c, model2, MODEL_SKEL, bone_idx2, MATS_QUAD_0);
        let f21_lt_f5 = f21.lt(FpuF32::ZERO);
        let q0_scaled = vscale(quad0, VuF32(f0_val.0));
        let q0_signed = vscale(q0_scaled, VuF32(f4.0));
        let res60 = vadd(quad1, q0_signed);
        let quad2 = mat_row(c, model2, MODEL_SKEL, bone_idx2, MATS_QUAD_1);
        let q2_15 = vscale(quad2, VuF32(f1_15.0));
        let f2 = if f21_lt_f5 {
            FpuF32(K_NEG_ONE)
        } else {
            FpuF32(K_ONE)
        };

        // Combine the two matrix rows, the velocity direction and the board vector.
        let f3_const = rdf(c, gp_at(gp, GP_DOT_FACTOR));
        let f7_base = FpuF32::ZERO;
        let f1_mix = f22 * FpuF32(K_HALF);
        let q2_s = vscale(q2_15, VuF32(f2.0));
        let q2_s2 = vscale(q2_s, VuF32(f4.0));
        let f2_one = FpuF32(K_ONE);
        let pos_vec = vadd(res60, q2_s2);
        let f4_quarter = FpuF32(K_QUARTER);
        wrq(c, frame.wrapping_add(FRAME_POS), pos_vec);

        let (vel3, r3_lanes) = read_rider(c, rider, |x| (x.velocity, x.ground_side));
        let vel3 = lanes(vel3);
        let norm_vel = vu_normalize(vel3);
        let r3 = lanes(r3_lanes);
        let dot = vu_dot(r3, norm_vel);
        let f0d = FpuF32(dot.0).abs() * f3_const;
        let f3 = (f0d + f1_mix).min(f2_one);
        let f0dd = f3 + f3;
        let f7 = if FpuF32::ZERO.le(f0dd) {
            f0dd.min(f4_quarter)
        } else {
            f7_base
        };

        // Fade the speed/intensity candidate.
        let mut f5 = FpuF32::ZERO;
        let race_84 = if rdf(c, gp_at(gp, GP_SPEED_GATE)).lt(f6) {
            let f1c = (f3 - f4_quarter) * rdf(c, gp_at(gp, GP_FADE_SLOPE));
            let f2c = rdf(c, gp_at(gp, GP_FADE_CLAMP));
            if f5.le(f1c) {
                f5 = f1c.min(f2c);
            }
            read_surf_prop(c, race_base, |x| {
                x.surf_data[surf_row].has_very_tight_turn_wake
            }) as i64
        } else {
            read_surf_prop(c, race_base, |x| {
                x.surf_data[surf_row].has_very_tight_turn_wake
            }) as i64
        };

        let mut f20 = FpuF32::ZERO;
        let f0_after;
        if race_84 == 0 {
            f0_after = f7 + f5;
        } else if !rdf(c, gp_at(gp, GP_EXTRA_SPEED_GATE)).lt(f6) {
            f0_after = f7 + f5;
        } else {
            let extra = (f3 - rdf(c, gp_at(gp, GP_EXTRA_BASE))) * FpuF32(K_35);
            let extra_max = FpuF32(K_4_5);
            let clamped = if f20.le(extra) {
                extra.min(extra_max)
            } else {
                f20
            };
            f20 = clamped;
            f0_after = f7 + f5;
        }

        // Width/intensity candidate, then the alive gates.
        let mut width = (f6 * f0_after)
            * FpuF32::from_f32(read_surf_prop(c, race_base, |x| {
                x.surf_data[surf_row].wake_speed
            }));
        let mut alive = true;
        let reg_a0 = c.lw(self_ptr);
        let ans0 = call_full(c, RIDER_GET_MAIN_STATE, [reg_a0, 0, 0, 0, 0, 0, 0, 0])?;
        let built_flag;
        if ans0 != 0 {
            width = FpuF32::ZERO;
            alive = false;
            built_flag = built_flag_of(c, self_ptr);
        } else {
            let rider_now = c.lw(self_ptr) as u32;
            let airborne_limit = rdf(c, gp_at(gp, GP_AIRBORNE_LIMIT));
            if airborne_limit
                .lt(FpuF32::from_f32(read_rider(c, rider_now, |x| x.slewed[11].cur)).abs())
            {
                width = FpuF32::ZERO;
                alive = false;
                built_flag = built_flag_of(c, self_ptr);
            } else if width.lt(rdf(c, gp_at(gp, GP_WIDTH_LIMIT))) {
                width = FpuF32::ZERO;
                alive = false;
                built_flag = built_flag_of(c, self_ptr);
            } else if f22.lt(airborne_limit) {
                width = FpuF32::ZERO;
                alive = false;
                built_flag = built_flag_of(c, self_ptr);
            } else if distance.lt(rdf(c, gp_at(gp, GP_DISTANCE_LIMIT))) {
                width = FpuF32::ZERO;
                alive = false;
                built_flag = built_flag_of(c, self_ptr);
            } else {
                built_flag = built_flag_of(c, self_ptr);
            }
        }

        let build_trail = |c: &mut Cpu, width_bits: u32| -> R<()> {
            wrq(c, frame.wrapping_add(FRAME_QUAD), quad_vec);
            wrq(c, frame.wrapping_add(FRAME_POS), pos_vec);
            c.f[12] = width_bits;
            c.lend_span(self_ptr, WAKE_FX_SIZE, |c| {
                call_full(
                    c,
                    BUILD_TRAIL,
                    [
                        this_full,
                        sx(frame.wrapping_add(FRAME_POS)),
                        sx(frame.wrapping_add(FRAME_QUAD)),
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )
            })?;
            Ok(())
        };
        let advance_ring = |c: &mut Cpu| -> R<()> {
            c.lend_span(self_ptr, WAKE_FX_SIZE, |c| {
                call_full(
                    c,
                    ADVANCE_RING,
                    [
                        this_full,
                        sx(s3),
                        sx(frame.wrapping_add(FRAME_POS)),
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )
            })?;
            Ok(())
        };

        if built_flag == 0 {
            if !alive {
                return Ok(());
            }
            // Nothing built yet: seed the stored vectors and advance/build twice.
            let f20_low = FpuF32::ZERO;
            let wide = f20_low.lt(f21);
            let has_prev = if wide { 1 } else { 0 };
            with_board_wake_fx(c, self_ptr, |w| {
                w.wake_params.speed = 0.0;
                w.wake_params.forward = floats(quad_vec);
                w.wake_params.side = floats(chosen);
                w.wake_params.up = floats(up_vec);
                w.last_wake_pos = floats(pos_vec);
                w.wake_length = 0;
                w.lean_positive = has_prev;
                w.wake_params.alpha = f20_low.to_f32();
            });
            advance_ring(c)?;
            build_trail(c, f20_low.0)?;
            with_board_wake_fx(c, self_ptr, |w| w.wake_params.alpha = distance.to_f32());
            advance_ring(c)?;
            build_trail(c, f20_low.0)?;
            with_board_wake_fx(c, self_ptr, |w| w.was_spraying = 1);
            return Ok(());
        }

        // Already built: apply the has-prev gates, re-check the rider state, then blend.
        let has_prev = read_board_wake_fx(c, self_ptr, |w| w.lean_positive);
        if has_prev != 0 {
            if f21.lt(FpuF32::ZERO) {
                width = FpuF32::ZERO;
                with_board_wake_fx(c, self_ptr, |w| w.wake_params.speed = 0.0);
            }
        } else if FpuF32::ZERO.lt(f21) {
            width = FpuF32::ZERO;
            with_board_wake_fx(c, self_ptr, |w| w.wake_params.speed = 0.0);
        }
        let reg_a0 = c.lw(self_ptr);
        let ans1 = call_full(c, RIDER_GET_MAIN_STATE, [reg_a0, 0, 0, 0, 0, 0, 0, 0])?;
        if ans1 != 0 {
            let width_bits = clear_wake(c, self_ptr);
            build_trail(c, width_bits)?;
            return Ok(());
        }

        // Blend the three vectors, smoothed speed and intensity.
        let rate = ssx3_game_base::tick::rate(c);
        let one = FpuF32(K_ONE);
        let keep_08 = per_tick_factor(rdf(c, gp_at(gp, GP_KEEP_08)), rate);
        let new_02 = if rate != 60 {
            one - keep_08
        } else {
            rdf(c, gp_at(gp, GP_NEW_02))
        };
        let keep_07 = per_tick_factor(rdf(c, gp_at(gp, GP_KEEP_07)), rate);
        let new_03 = if rate != 60 {
            one - keep_07
        } else {
            rdf(c, gp_at(gp, GP_NEW_03))
        };
        let intensity_min = rdf(c, gp_at(gp, GP_INTENSITY_MIN));

        let (old60, old70, old80, old_intensity, old_speed) =
            read_board_wake_fx(c, self_ptr, |w| {
                (
                    lanes(w.wake_params.up),
                    lanes(w.wake_params.side),
                    lanes(w.wake_params.forward),
                    FpuF32::from_f32(w.wake_params.alpha),
                    FpuF32::from_f32(w.wake_params.speed),
                )
            });
        let new60 = vadd(
            vscale(old60, VuF32(keep_08.0)),
            vscale(up_vec, VuF32(new_02.0)),
        );
        let new70 = vadd(
            vscale(old70, VuF32(keep_08.0)),
            vscale(chosen, VuF32(new_02.0)),
        );
        let new80 = vadd(
            vscale(old80, VuF32(keep_08.0)),
            vscale(quad_vec, VuF32(new_02.0)),
        );

        let new_intensity = (old_intensity * keep_07) + (distance * new_03);
        let new_speed = (old_speed * keep_08) + (width * new_02);
        let small = !intensity_min.lt(new_intensity);
        with_board_wake_fx(c, self_ptr, |w| {
            w.wake_params.up = floats(new60);
            w.wake_params.side = floats(new70);
            w.wake_params.forward = floats(new80);
            w.wake_params.alpha = new_intensity.to_f32();
            w.wake_params.speed = new_speed.to_f32();
        });

        if small {
            let width_bits = clear_wake(c, self_ptr);
            build_trail(c, width_bits)?;
            return Ok(());
        }
        if !rdf(c, gp_at(gp, GP_SPEED_MIN)).lt(new_speed) {
            let width_bits = clear_wake(c, self_ptr);
            build_trail(c, width_bits)?;
            return Ok(());
        }

        // The new segment moved far enough: advance the ring and build.
        let stored_pos = lanes(read_board_wake_fx(c, self_ptr, |w| w.last_wake_pos));
        let delta_pos = vsub(pos_vec, stored_pos);
        let seg_len = FpuF32(vu_length(delta_pos).0);
        let short = !FpuF32(K_50).lt(seg_len);
        if short {
            build_trail(c, f20.0)?;
            return Ok(());
        }
        advance_ring(c)?;
        with_board_wake_fx(c, self_ptr, |w| w.last_wake_pos = floats(pos_vec));
        build_trail(c, f20.0)?;
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_script_obj_unregister(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_obj_unregister(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_board_wake_fx_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_board_wake_fx_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_32d8, a_script_obj_unregister, "ScriptObj_Unregister"),
    (0x002d_d0b8, a_c_board_wake_fx_update, "cBoardWakeFX_Update"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    const WAKE_RIDER: u32 = 0x00;
    const WAKE_LIVE: u32 = 0x04;
    const WAKE_CURSOR: u32 = 0x08;
    const WAKE_STRIPS: u32 = 0x0c;
    const WAKE_ROWS: u32 = 0x10;
    const WAKE_BUILT: u32 = 0x3c;
    const WAKE_POS: u32 = 0x50;
    const WAKE_SPEED: u32 = 0x90;
    const WAKE_INTENSITY: u32 = 0x94;
    const WAKE_HAS_PREV: u32 = 0xb0;
    const WAKE_SPAN: u32 = 0xb4;
    const WAKE_MAX: u32 = 0xb8;
    const WAKE_LIFE: u32 = 0xbc;

    const RIDER_VIEW: u32 = 0x438;
    const RIDER_VEL: u32 = 0x1e0;
    const RIDER_UP: u32 = 0x370;
    const RIDER_A: u32 = 0x1f0;
    const RIDER_B: u32 = 0x214;
    const RIDER_208: u32 = 0x208;
    const RIDER_274: u32 = 0x274;
    const RIDER_GRIND: u32 = 0x320;
    const RIDER_R3: u32 = 0x3b0;
    const RIDER_MODEL: u32 = 0x780;
    const RIDER_BONE: u32 = 0x8a4;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
    use ssx3_ee_rt::cpu::sx as sx_test;
    use ssx3_game_animation::animmodel::{MODEL_SKEL, MODEL_SKEL_SCALED};

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `boardwakefx`).
    const GATE: u32 = DATA + 0x3d90;
    const MAGIC: u32 = 0x5e27_0011;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const CFG: u32 = F;
    const CFG_ANS0: u32 = CFG;
    const CFG_ANS1: u32 = CFG + 0x08;
    const CFG_RIDER_N: u32 = CFG + 0x10;
    const CFG_ADV_N: u32 = CFG + 0x14;
    const CFG_BUILD_N: u32 = CFG + 0x18;

    const SELF: u32 = F + 0x1000;
    const RIDER: u32 = F + 0x2000;
    const WORLD: u32 = F + 0x3000;
    const GAME: u32 = F + 0x3100;
    const S3B: u32 = F + 0x4000;
    const MODEL: u32 = F + 0x5000;
    const MATS_A: u32 = F + 0x6000;
    const MATS_B: u32 = F + 0x7000;
    const MATS_LEN: u32 = 0x400;
    const STRIPS: u32 = F + 0x8000;
    const ROWS: u32 = F + 0x9000;
    const ROW_STRIDE_MEM: u32 = 0x1000;
    /// The script engine singleton slot (`gp + 0x3ec`).
    const GP_SCRIPT_ENGINE: u32 = 0x3ec;

    /// The game's real gp `.lit4` constants (`gp-0x3c34` .. `gp-0x3bd4`).
    const GP_CONSTS: [u32; 25] = [
        0x3c888889, 0x40555555, 0x44d05556, 0x44d05556, 0x3f4ccccd, 0x440ae38e, 0x402ccccd,
        0x3eb33333, 0x448ae38e, 0x3f0a3d71, 0x3e19999a, 0x43d05556, 0x3d4ccccd, 0x3f4ccccd,
        0x3e4ccccc, 0x3f333333, 0x3e99999a, 0x3d4ccccd, 0x425e38e4, 0x3f4ccccd, 0x3f59999a,
        0x3f666666, 0x3d088889, 0x3f19999a, 0x3ecccccd,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn write_floats(c: &mut Cpu, r: &mut Rng, a: u32, words: u32, range: f32) {
        for i in 0..words {
            c.bus.write32(a + 4 * i, r.f32(range));
        }
    }

    // --- Gated fake callees. --------------------------------------------------------------------

    fn fake_script_engine_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_script_engine_get_instance),
                ssx3_ee::s07::f_0027d2e8__generated,
            );
        }
        c.g[V0][0] = c.lw(GAME_GP.wrapping_add(GP_SCRIPT_ENGINE));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_rider_main_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_main_state),
                ssx3_ee::s00::f_0011fe98__generated,
            );
        }
        let n = c.bus.read32(CFG_RIDER_N);
        c.bus.write32(CFG_RIDER_N, n.wrapping_add(1));
        let ans = if n == 0 {
            c.bus.read64(CFG_ANS0)
        } else {
            c.bus.read64(CFG_ANS1)
        };
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_advance_ring(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_advance_ring),
                ssx3_ee::s09::f_002de058__generated,
            );
        }
        let n = c.bus.read32(CFG_ADV_N);
        c.bus.write32(CFG_ADV_N, n.wrapping_add(1));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_build_trail(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_build_trail),
                ssx3_ee::s09::f_002ddd30__generated,
            );
        }
        let n = c.bus.read32(CFG_BUILD_N);
        c.bus.write32(CFG_BUILD_N, n.wrapping_add(1));
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s07::OVERRIDE_0027D2E8),
            fake_script_engine_get_instance,
            prev_cell(fake_script_engine_get_instance),
        );
        hook(
            addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011FE98),
            fake_rider_main_state,
            prev_cell(fake_rider_main_state),
        );
        hook(
            addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DE058),
            fake_advance_ring,
            prev_cell(fake_advance_ring),
        );
        hook(
            addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DDD30),
            fake_build_trail,
            prev_cell(fake_build_trail),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- ScriptObj_Unregister. ------------------------------------------------------------------
    // Branches: two v-table delta signs; both wrapper calls returning (no unwinding branch in the
    // fixture); object id words including high halves; the dead-id store at obj+4. The fixture
    // points slot 3 at `ScriptEngine_GetInstance` itself so both calls are real generated wrapper
    // entries (profiled) and the method ignores its arguments.

    fn old_unregister(c: &mut Cpu) {
        ssx3_ee::s07::f_002832d8__generated(c);
    }

    fn new_unregister(c: &mut Cpu) {
        a_script_obj_unregister(c);
    }

    #[test]
    fn script_obj_unregister_boundary() {
        fakes::boundary(old_unregister, new_unregister, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0028_32d8, 0);
            c.g[RA][0] = sx_test(0x0040_0000u32.wrapping_add(8 * seed));
            arm(c);
            for i in 0..0x20u32 {
                put32(c, CFG + 4 * i, 0);
            }
            let obj = F + 0x1000;
            let engine = F + 0x2000;
            let table = F + 0x3000 + ((seed % 4) as u32) * 0x20;
            put32(c, GAME_GP.wrapping_add(GP_SCRIPT_ENGINE), engine);
            put32(c, engine.wrapping_add(ENGINE_TABLE), table);
            let delta = match seed % 4 {
                0 => 0i16,
                1 => -4i16,
                2 => 16i16,
                _ => -0x100i16,
            };
            c.bus
                .write16(table.wrapping_add(ENGINE_SLOT_3), delta as u16);
            put32(
                c,
                table.wrapping_add(ENGINE_SLOT_3 + VSLOT_FN),
                SCRIPT_ENGINE_GET_INSTANCE,
            );
            let id = if seed % 3 == 0 {
                0x8000_0000u32 | r.next_u32()
            } else {
                r.next_u32()
            };
            put32(c, obj.wrapping_add(SCRIPT_OBJ_ID), id);
            let high = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000,
                2 => 0xffff_ffff_0000_0000,
                _ => (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = high | obj as u64;
        });
    }

    // --- cBoardWakeFX_Update. -------------------------------------------------------------------
    // Branches: live<=0 (skip age loop) and live>0; section expired first / after one live section
    // and all-live; span<=1 (skip inner loop), span 2..4 (inner loop); one/multiple live sections
    // and cursor modulo; grind off/on (quad negation and f4 sign); f21<0/>=0 (cross negation);
    // speed below/above both thresholds (d3c8/d3dc clamp branches); rider gate failures at d6fc,
    // d71c, d734 and d744; race+0x84 zero/nonzero; speed gate d640 true/false; d654 fade clamp;
    // d68c gate true/false; d6a0 extra-width clamp both ways; f21<f5 and >=f5 (f2 sign); d54c
    // f5<=f0d min and no-min; d7b0 second state nonzero and zero; built=0 alive=0 early return and
    // alive=1 init path (has-prev wide true/false); built=1 has-prev 0/1 gates (f21 sign) and the
    // no-write arms; d7c0 blend small (d9ac/d9b0) and large; d90c speed gate fail/pass; d920
    // short (d990) and long (d97c AdvanceRing + pos copy) deltas; d9c4 second-state nonzero arm;
    // d9d4/d9b0/d9c4 BuildTrail calls and da24's two AdvanceRing/BuildTrail pairs. Unreached: the
    // d3c8 `slow` arm (sqrt is never negative), event delivery at the three back edges (no fixture
    // makes an event due), and call unwind arms (the fakes always return).

    fn old_update(c: &mut Cpu) {
        ssx3_ee::s09::f_002dd0b8__generated(c);
    }

    fn new_update(c: &mut Cpu) {
        a_c_board_wake_fx_update(c);
    }

    #[test]
    fn board_wake_fx_update_boundary() {
        fakes::boundary(old_update, new_update, 96, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_d0b8, 0);
            c.pc = 0x002d_d0b8;
            c.g[RA][0] = sx_test(0x0040_0000u32.wrapping_add(8 * seed));
            arm(c);
            for i in 0..0x20u32 {
                put32(c, CFG + 4 * i, 0);
            }
            put_words(c, GAME_GP.wrapping_sub(0x3c34), &GP_CONSTS);
            put32(c, GAME_GP.wrapping_sub(0x848), WORLD);

            fill(c, &mut r, SELF, 0x200 / 4);
            fill(c, &mut r, RIDER, 0xC00 / 4);
            fill(c, &mut r, WORLD, 0x100 / 4);
            fill(c, &mut r, GAME, 0x100 / 4);
            fill(c, &mut r, S3B, 0x400 / 4);
            fill(c, &mut r, MODEL, 0x100 / 4);
            write_floats(c, &mut r, MATS_A, 0x400 / 4, 1.0);
            write_floats(c, &mut r, MATS_B, 0x400 / 4, 1.0);
            write_floats(c, &mut r, STRIPS, 0x400 / 4, 2.0);
            for i in 0..5u32 {
                write_floats(c, &mut r, ROWS + ROW_STRIDE_MEM * i, 0x400 / 4, 2.0);
            }
            write_floats(c, &mut r, SELF + 0x24, 6, 1.0);
            write_floats(c, &mut r, SELF + 0x50, 0x50 / 4, 1.0);

            let case = seed % 24;
            let mut live = 1u32;
            let mut cursor = 0u32;
            let mut max = 1u32;
            let mut span = 2u32;
            let mut life_bits = 0x447a_0000u32; // 1000.0
            let mut age_default = 0u32;
            let mut age_slot1 = None;
            let mut built = 0u32;
            let mut has_prev = 0u32;
            let mut ans0 = 0u64;
            let mut ans1 = 0u64;
            let mut a_bits = 0x3f80_0000u32;
            let mut b_bits = 0u32;
            let mut rider208_bits = 0x3f80_0000u32;
            let mut rider274_bits = 0u32;
            let mut dist_bits = 0x42c8_0000u32; // 100.0
            let mut scale_bits = 0x3f80_0000u32;
            let mut vel_bits = 0x44fa_0000u32; // 2000.0
            let mut r3_bits = 0x4120_0000u32; // 10.0
            let mut grind = 0u32;
            let mut race84 = 0u32;
            let mut old_speed_bits = 0x4120_0000u32;
            let mut old_int_bits = 0u32;
            let mut mats_zero = false;
            let mut self50_far = false;
            let mut view_idx = 0u32;
            match case {
                0 => {
                    live = 0;
                    ans0 = 1;
                }
                1 => {
                    rider274_bits = 0x3f80_0000;
                }
                2 => {
                    vel_bits = 0x3f80_0000;
                    rider208_bits = 0;
                    scale_bits = 0x3f80_0000;
                }
                3 => {
                    b_bits = 0x3f73_3333; // 0.95
                }
                4 => {
                    dist_bits = 0;
                }
                5 => {
                    live = 2;
                    life_bits = 0;
                    age_default = 0x4120_0000;
                    ans0 = 1;
                }
                6 => {
                    live = 2;
                    span = 1;
                }
                7 => {
                    live = 2;
                    cursor = 1;
                    max = 3;
                    span = 3;
                    view_idx = 1;
                }
                8 => {
                    built = 1;
                    has_prev = 1;
                    dist_bits = 0x3d4c_cccd; // 0.05
                    old_int_bits = 0;
                }
                9 => {
                    built = 1;
                    has_prev = 0;
                    a_bits = 0xbf80_0000;
                    dist_bits = 0x3d4c_cccd;
                    old_int_bits = 0;
                }
                10 => {
                    built = 1;
                    has_prev = 0;
                    old_speed_bits = 0x4120_0000;
                    self50_far = true;
                }
                11 => {
                    built = 1;
                    has_prev = 1;
                    a_bits = 0xbf80_0000;
                    old_int_bits = 0x3f80_0000;
                    mats_zero = true;
                }
                12 => {
                    built = 1;
                    has_prev = 1;
                    ans1 = 1;
                    old_int_bits = 0x3f80_0000;
                }
                13 => {
                    built = 1;
                    has_prev = 1;
                    ans0 = 1;
                    old_int_bits = 0;
                    old_speed_bits = 0x4120_0000;
                }
                14 => {
                    span = 4;
                    race84 = 1;
                    vel_bits = 0x44fa_0000;
                    r3_bits = 0x4120_0000;
                }
                15 => {
                    race84 = 1;
                    vel_bits = 0x44fa_0000;
                    rider208_bits = 0;
                    r3_bits = 0;
                }
                16 => {
                    vel_bits = 0x3f80_0000;
                    scale_bits = 0x4120_0000;
                    race84 = 0;
                }
                17 => {
                    a_bits = 0xc2c8_0000; // -100.0
                }
                18 => {
                    grind = 1;
                }
                19 => {
                    built = 1;
                    grind = 1;
                    a_bits = 0xc2c8_0000;
                    old_int_bits = 0x3f80_0000;
                    old_speed_bits = 0x4120_0000;
                    self50_far = true;
                }
                20 => {
                    live = 3;
                    cursor = 2;
                    max = 2;
                }
                21 => {
                    live = 3;
                    cursor = 0;
                    max = 4;
                    life_bits = 0x3f80_0000; // 1.0
                    age_slot1 = Some(0x4120_0000); // 10.0
                    ans0 = 1;
                }
                22 => {
                    vel_bits = 0x447a_0000; // 1000.0
                    race84 = 1;
                }
                _ => {
                    a_bits = 0xbf80_0000;
                    b_bits = 0x3fc0_0000; // 1.5
                    grind = 1;
                }
            }

            put64(c, CFG_ANS0, ans0);
            put64(c, CFG_ANS1, ans1);

            if mats_zero {
                for i in 0..0x400 / 4 {
                    put32(c, MATS_A + 4 * i, 0);
                }
            }

            put32(c, SELF + WAKE_RIDER, RIDER);
            put32(c, SELF + WAKE_LIVE, live);
            put32(c, SELF + WAKE_CURSOR, cursor);
            put32(c, SELF + WAKE_STRIPS, STRIPS);
            for i in 0..5u32 {
                put32(c, SELF + WAKE_ROWS + 4 * i, ROWS + ROW_STRIDE_MEM * i);
            }
            put32(c, SELF + WAKE_BUILT, built);
            if mats_zero {
                crate::difftest::put_vec(c, SELF + WAKE_POS, [0; 4]);
            } else if self50_far {
                crate::difftest::put_vec(
                    c,
                    SELF + WAKE_POS,
                    [0x47c3_5000, 0x47c3_5000, 0x47c3_5000, 0],
                );
            } else {
                crate::difftest::put_vec(c, SELF + WAKE_POS, [0; 4]);
            }
            put32(c, SELF + WAKE_SPEED, old_speed_bits);
            put32(c, SELF + WAKE_INTENSITY, old_int_bits);
            put32(c, SELF + WAKE_HAS_PREV, has_prev);
            put32(c, SELF + WAKE_SPAN, span);
            put32(c, SELF + WAKE_MAX, max);
            put32(c, SELF + WAKE_LIFE, life_bits);

            for slot in 0..5u32 {
                let strip = STRIPS + STRIP_STRIDE * slot;
                put32(c, strip + STRIP_WIDTH, 0x3f80_0000);
                let age = if slot == 1 {
                    age_slot1.unwrap_or(age_default)
                } else {
                    age_default
                };
                put32(c, strip + STRIP_AGE, age);
            }

            put32(c, WORLD + WORLD_GAME, GAME);
            put32(c, GAME + GAME_RACE, S3B);
            let s3 = S3B + view_idx * VIEW_DATA_STRIDE;
            put32(c, s3 + RACE_DISTANCE, dist_bits);
            put32(c, s3 + RACE_SCALE, scale_bits);
            put32(c, s3 + RACE_HAS_GRIND, race84);

            put32(c, MODEL + MODEL_SKEL, MATS_A);
            c.note_block(MATS_A, MATS_LEN);
            put32(c, MODEL + MODEL_SKEL_SCALED, MATS_B);
            c.note_block(MATS_B, MATS_LEN);

            put32(c, RIDER + RIDER_MODEL, MODEL);
            put32(c, RIDER + RIDER_BONE, seed % 3);
            put32(c, RIDER + RIDER_VIEW, view_idx);
            put32(c, RIDER + RIDER_A, a_bits);
            put32(c, RIDER + RIDER_B, b_bits);
            put32(c, RIDER + RIDER_208, rider208_bits);
            put32(c, RIDER + RIDER_274, rider274_bits);
            put32(c, RIDER + RIDER_GRIND, grind);
            crate::difftest::put_vec(c, RIDER + RIDER_VEL, [vel_bits, 0, 0, 0]);
            crate::difftest::put_vec(c, RIDER + RIDER_UP, [0, 0, 0x3f80_0000, 0]);
            crate::difftest::put_vec(c, RIDER + RIDER_R3, [r3_bits, 0, 0, 0]);

            let high = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000,
                2 => 0xffff_ffff_0000_0000,
                _ => (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = high | SELF as u64;
        });
    }
}
