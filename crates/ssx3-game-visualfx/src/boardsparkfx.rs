//! `boardsparkfx` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardsparkfx-1`): the board-spark active update.
//!
//! The rider is read through the typed `Rider`. The effect, the app/game/surface chain, the rider's bone matrices, the
//! dynamic emitter and its restart vtable, the global random seed, the frame clock, the
//! board-colour table at `0x004fa398` and the gp-relative float literals stay in guest RAM at
//! their original addresses and layouts, reached through the named offsets below. Calls into
//! code that is still register-level stay whole-64-bit `call_full` calls by address, so the
//! call logs match the generated body's. The old frame's `0x130`-byte stack scratch is kept as
//! a `with_frame` buffer because the spark position, velocity and colour quads are handed to
//! `cDynamicColourEmitter_update` and `tParticleEmitter_setColour`/`setVelocity1`/`setPlane`.
//!
//! Floats: scalar FPU arithmetic (`dt` conversion/division, the random range scales, the grind
//! size, the PS2 order comparisons of speed/threshold, size/preset and the hot roll) uses
//! [`FpuF32`] in the old operation order; the VU0 vector work (speed length through the old
//! `madd` chain, the scales/adds/subtracts, the 2x ground colour and the burst points) uses
//! [`VuF32`]/[`Vec4`] in the old VU0 FMAC order. The random seed arithmetic is exact 32-bit
//! integer arithmetic.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, volatile
//! FPU/VU0 register leftovers (`f0`..`f7`, VF/ACC/Q, LO/HI), the incoming/stale `a3` lanes the
//! old body never sets, the stale `a1..` of `Rider_GetMainState` and `a2` of the virtual
//! `getAIIndex` call, `setPlane`'s stale `t0`, and the incidental final `v0`. Kernel services:
//! none.

use crate::abi::{arg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL_SCALED, skel_matrix};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::race::rider_handler::{read_board_spark_fx, with_board_spark_fx};
use ssx3_game_base::race::{read_rider, read_surf_prop};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const T_PARTICLE_EMITTER_STEP_CONTINOUS: u32 = 0x0036_d428;
const DYNAMIC_COLOUR_EMITTER_UPDATE: u32 = 0x0037_17c0;
const T_PARTICLE_EMITTER_SET_COLOUR: u32 = 0x0036_d318;
const T_PARTICLE_EMITTER_SET_VELOCITY1: u32 = 0x0036_d1f0;
const T_PARTICLE_EMITTER_SET_PLANE: u32 = 0x0036_cef8;
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `sSparkFx` fields (`boardsparkfx.cpp`: `sSparkFx_ABC8`): the rider pointer (the part's
/// virtual-base pointer) and the burst arrays stay raw, the rest is typed through `BoardSparkFx`.
const FX_RIDER: u32 = 0x00;
const FX_BURST_POINTS: u32 = 0x30;
const FX_BURST_SCALES: u32 = 0x60;

/// The rider's sub-object at `+0x6c0` (vtable at its start); not a named field.
const RIDER_VTABLE: u32 = 0x6c0;

/// `Rider` primary vtable slots used for `being->getAIIndex()`.
const RIDER_AI_DELTA: u32 = 0x38;
const RIDER_AI_FN: u32 = 0x3c;

// `RiderModel::SkelMatricesScaled` and the `0x40`-byte matrix stride.

/// `cDynamicColourEmitter` fields: vtable pointer, rate and the restart method slot (`+0x18`).
const EMITTER_RATE: u32 = 0x58;
const EMITTER_VTABLE: u32 = 0x1f8;
const EMITTER_RESTART_DELTA: u32 = 0x18;
const EMITTER_RESTART_FN: u32 = 0x1c;

/// `cAppMan`/`App`/`Game`/`SurfPropCache` chain (`gp-0x848 -> +0x84 -> +0x44`) and record stride.
const GP_APP: u32 = 0x848;
const APP_GAME: u32 = 0x84;
const SURF_DATA_STRIDE: u32 = 0xb0;

/// `gp + 0x2a74` frame clock; `+0x10` is the timer rate (`TimerHz`).
const GP_FRAME_CLOCK: u32 = 0x2a74;
const CLOCK_TIMER_HZ: u32 = 0x10;

/// `gp + 0xa0c`: the shared effects random seed.
const GP_RAND_SEED: u32 = 0xa0c;

/// `cPowerUpFXToggles`: first/second toggles of the C++ `uberState` test (order in the twin).
const GP_SUPER_UBER_STATE_TEST: u32 = 0x163c;
const GP_UBER_STATE_TEST: u32 = 0x1638;

/// `gp -` float literals used by the update (subtracted from `gp` as the old body did).
const GP_SPEED_THRESHOLD: u32 = 0x3c94;
const GP_SOURCE_VELOCITY_SCALE: u32 = 0x3c90;
const GP_SPARK_SIZE_MAX: u32 = 0x3c8c;
const GP_PRESET_COLOUR_R: u32 = 0x3c88;
const GP_PRESET_COLOUR_G: u32 = 0x3c84;
const GP_PRESET_COLOUR_B: u32 = 0x3c80;
const GP_PRESET_SIZE_MAX: u32 = 0x3c7c;
const GP_GRIND_VELOCITY_SCALE: u32 = 0x3c78;
const GP_GRIND_SIZE_DIV: u32 = 0x3c74;
const GP_GRIND_SIZE_NUM: u32 = 0x3c70;
const GP_UPDATE_DT_GRIND: u32 = 0x3c6c;
const GP_UPDATE_DT_IDLE: u32 = 0x3c68;
const GP_SET_COLOUR_HOT: u32 = 0x3c64;
const GP_SET_COLOUR_PLAIN: u32 = 0x3c60;
const GP_BURST_THRESHOLD: u32 = 0x3c5c;

/// Board colour table: `0xf0` bytes per board (`0x500000 - 0x5c68`).
const BOARD_COLOURS: u32 = 0x004f_a398;
const BOARD_COLOURS_STRIDE: i32 = 0xf0;

/// Random seed LCG: `((seed * 0x18fcd + 0xe9507c) & 0x7fffff) | 0x3f800000`.
const RAND_MUL: u32 = 0x0001_8fcd;
const RAND_ADD: u32 = 0x00e9_507c;
const RAND_MASK: u32 = 0x007f_ffff;

/// Float bit patterns used as raw VU/FPU constants.
const ONE_BITS: u32 = 0x3f80_0000;
const DOUBLE_BITS: u32 = 0x4000_0000;
const QUARTER_BITS: u32 = 0x3e80_0000;
const EIGHT_BITS: u32 = 0x4100_0000;
const TEN_BITS: u32 = 0x4120_0000;
const FIFTEEN_BITS: u32 = 0x4170_0000;
const TWENTY_BITS: u32 = 0x41a0_0000;
const NINETY_BITS: u32 = 0x42b4_0000;
const MINUS_FOUR_BITS: u32 = 0xc080_0000;
const FOUR_HUNDRED_BITS: u32 = 0x43c8_0000;
const SIX_HUNDRED_BITS: u32 = 0x4416_0000;

/// Burst loop back-edge head (an event delivered there re-enters the loop).
const BURST_LOOP_HEAD: u32 = 0x002d_b360;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

/// Row at word `at` of a bone matrix as a vector.
fn row(m: &[u32; 16], at: usize) -> Vec4 {
    Vec4 {
        x: VuF32(m[at]),
        y: VuF32(m[at + 1]),
        z: VuF32(m[at + 2]),
        w: VuF32(m[at + 3]),
    }
}

#[inline]
fn wr_vec(c: &mut Cpu, a: u32, v: Vec4) {
    c.bus.write128(a, v.to_bits());
}

#[inline]
fn rand_next(seed: u32) -> u32 {
    (seed.wrapping_mul(RAND_MUL).wrapping_add(RAND_ADD) & RAND_MASK) | ONE_BITS
}

/// `vf = v * scalar` as a VU multiply (all four lanes).
fn vscale(v: Vec4, s: VuF32) -> Vec4 {
    Vec4 {
        x: v.x * s,
        y: v.y * s,
        z: v.z * s,
        w: v.w * s,
    }
}

/// `a + b` as a VU add (all four lanes, in operand order).
fn vadd(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
        w: a.w + b.w,
    }
}

/// `a - b` as a VU subtract (all four lanes, in operand order).
fn vsub(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
        w: a.w - b.w,
    }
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

/// Open the old `0x130`-byte stack scratch frame; restored only when the body returns normally.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let result = f(c, base);
    if result.is_ok() {
        c.g[SP][0] = old;
    }
    result
}

// --- cBoardSparkFX_Update (0x002dabc8). --------------------------------------------------------

/// `void cBoardSparkFX_Update(cBoardSparkFX* fx)` (0x002dabc8): advance the descriptor by the
/// frame time, restart the emitter when asked; from the rider's speed, main state and the
/// surface record's carve/particle switches decide spraying, bursting and grinding; spawn one
/// spark at the board (grinding: with a velocity from the rider's direction and speed and the
/// board's colour, else an idle spark); while spraying set the descriptor's colour, velocity
/// curve and plane from the rider's bone axes (magenta in the uber states, else blue/red); when
/// bursting, roll three random burst points around the source.
pub fn c_board_spark_fx_update(c: &mut Cpu, fx: u32) -> R<()> {
    with_frame(c, 0x130, |c, base| {
        let gp = c.g[GP][0] as u32;

        // Frame rate -> dt; the surface record pointer is fixed before the first callee.
        let clock = rd32(c, gp.wrapping_add(GP_FRAME_CLOCK));
        let hz = rd32(c, clock.wrapping_add(CLOCK_TIMER_HZ));
        let dt = FpuF32::ONE.div(FpuF32::from_i32(hz as i32));
        let rider0 = rd32(c, fx.wrapping_add(FX_RIDER));
        let surface = read_rider(c, rider0, |r| r.surface_type) as u32;
        let app = rd32(c, gp.wrapping_sub(GP_APP));
        let game = rd32(c, app.wrapping_add(APP_GAME));
        let surf_cache = c.read_object::<GameModule, _>(game, |g| g.surf_prop_cache);
        let surf_row = surface as usize;
        let desc = read_board_spark_fx(c, fx, |b| b.spark_emitter);
        c.f[12] = dt.0;
        call_full(
            c,
            T_PARTICLE_EMITTER_STEP_CONTINOUS,
            [sx(desc), sx(game), SURF_DATA_STRIDE as u64, 0, 0, 0, 0, 0],
        )?;

        if read_board_spark_fx(c, fx, |b| b.setup_emitters) != 0 {
            let (em, restart) = read_board_spark_fx(c, fx, |b| (b.emitter, b.emitter_data));
            let restart_arg = sx(restart);
            let vt = rd32(c, em.wrapping_add(EMITTER_VTABLE));
            c.f[12] = rd32(c, em.wrapping_add(EMITTER_RATE));
            let delta = c.lh(vt.wrapping_add(EMITTER_RESTART_DELTA)) as u32;
            let target = rd32(c, vt.wrapping_add(EMITTER_RESTART_FN));
            let this = sx(em.wrapping_add(delta));
            call_full(c, target, [this, restart_arg, sx(target), 0, 0, 0, 0, 0])?;
            with_board_spark_fx(c, fx, |b| {
                b.setup_emitters = 1;
                b.render_sparks = 0;
            });
        } else {
            with_board_spark_fx(c, fx, |b| b.render_sparks = 0);
        }

        with_board_spark_fx(c, fx, |b| {
            b.render_spark_flash = 0;
            b.render_chunks = 0;
        });

        // Fast enough? (|velocity| > gp-0x3c94), then main state 4 (S7 landed).
        let rider = rd32(c, fx.wrapping_add(FX_RIDER));
        let velocity = Vec4::from_f32s(read_rider(c, rider, |r| r.velocity));
        let speed_bits = {
            let sq = Vec4 {
                x: velocity.x * velocity.x,
                y: velocity.y * velocity.y,
                z: velocity.z * velocity.z,
                w: velocity.w * velocity.w,
            };
            let acc = sq.x + sq.y;
            let acc = VuF32::madd(acc, VuF32::ONE, sq.z);
            let len_sq = VuF32::madd(acc, VuF32::ONE, sq.w);
            VuF32::sqrt(len_sq).0
        };
        let threshold = FpuF32(rd32(c, gp.wrapping_sub(GP_SPEED_THRESHOLD)));
        let fast = threshold.lt(FpuF32(speed_bits));
        let state = call_full(c, RIDER_GET_MAIN_STATE, [sx(rider), 0, 0, 0, 0, 0, 0, 0])?;
        let landed = (state ^ 4) == 0;

        if fast {
            if read_surf_prop(c, surf_cache, |x| x.surf_data[surf_row].grinding_sparks) != 0 {
                with_board_spark_fx(c, fx, |b| b.render_sparks = 1);
                if landed {
                    with_board_spark_fx(c, fx, |b| b.render_spark_flash = 1);
                }
            }
            let grind = if landed {
                if read_surf_prop(c, surf_cache, |x| x.surf_data[surf_row].grinding_particles) != 0
                {
                    true
                } else {
                    let rider_now = rd32(c, fx.wrapping_add(FX_RIDER));
                    read_rider(c, rider_now, |r| r.surface_type) == 9
                }
            } else {
                let rider_now = rd32(c, fx.wrapping_add(FX_RIDER));
                read_rider(c, rider_now, |r| r.surface_type) == 9
            };
            if grind {
                with_board_spark_fx(c, fx, |b| b.render_chunks = 1);
            }
        }
        let rider = rd32(c, fx.wrapping_add(FX_RIDER));

        // The source: the rider's ground point + velocity * gp-0x3c90.
        let vel_scale = VuF32(rd32(c, gp.wrapping_sub(GP_SOURCE_VELOCITY_SCALE)));
        let velocity = Vec4::from_f32s(read_rider(c, rider, |r| r.velocity));
        let scaled_velocity = vscale(velocity, vel_scale);
        let rider_reload = rd32(c, fx.wrapping_add(FX_RIDER));
        let ground = Vec4::from_f32s(read_rider(c, rider_reload, |r| r.ground_contact_point));
        let source = vadd(ground, scaled_velocity);
        let grind = read_board_spark_fx(c, fx, |b| b.render_chunks);
        with_board_spark_fx(c, fx, |b| b.flash_base_position = source.to_f32s());
        wr_vec(c, base, source);

        if grind != 0 {
            // Grinding spark: colour, velocity, hot roll, then spawn.
            let rider_g = c.lw(fx.wrapping_add(FX_RIDER));
            let rider_g32 = rider_g as u32;
            let character = read_rider(c, rider_g32, |r| r.surface_type);
            let mut max_size_bits = rd32(c, gp.wrapping_sub(GP_SPARK_SIZE_MAX));
            if character != 9 {
                let vt = rd32(c, rider_g32.wrapping_add(RIDER_VTABLE));
                let being_base = rider_g32.wrapping_add(RIDER_VTABLE);
                let delta = c.lh(vt.wrapping_add(RIDER_AI_DELTA)) as u32;
                let target = rd32(c, vt.wrapping_add(RIDER_AI_FN));
                let this = sx(being_base.wrapping_add(delta));
                let ai_index = call_full(c, target, [this, sx(being_base), 0, 0, 0, 0, 0, 0])?;
                let offset = (ai_index as u32 as i32).wrapping_mul(BOARD_COLOURS_STRIDE) as u32;
                let colour_ptr = offset.wrapping_add(BOARD_COLOURS);
                let lo = c.bus.read64(colour_ptr);
                let hi = c.bus.read64(colour_ptr.wrapping_add(8));
                let colour = Vec4 {
                    x: VuF32((lo >> 32) as u32),
                    y: VuF32(hi as u32),
                    z: VuF32((hi >> 32) as u32),
                    w: VuF32(lo as u32),
                };
                let scaled = vscale(colour, VuF32(DOUBLE_BITS));
                let ground_colour = Vec4 {
                    x: scaled.x,
                    y: scaled.y,
                    z: scaled.z,
                    w: VuF32(ONE_BITS),
                };
                wr_vec(c, base.wrapping_add(0x10), ground_colour);
            } else {
                let ground_colour = Vec4 {
                    x: VuF32(rd32(c, gp.wrapping_sub(GP_PRESET_COLOUR_R))),
                    y: VuF32(rd32(c, gp.wrapping_sub(GP_PRESET_COLOUR_G))),
                    z: VuF32(rd32(c, gp.wrapping_sub(GP_PRESET_COLOUR_B))),
                    w: VuF32(ONE_BITS),
                };
                wr_vec(c, base.wrapping_add(0x10), ground_colour);
                max_size_bits = rd32(c, gp.wrapping_sub(GP_PRESET_SIZE_MAX));
            }

            // The velocity: direction * speed * 0.25 plus velocity * scale, minus a random
            // sideways part; the spark size from gp-0x3c74/0x3c70 capped by max_size_bits.
            let rider_a = rd32(c, fx.wrapping_add(FX_RIDER));
            let direction = Vec4::from_f32s(read_rider(c, rider_a, |r| r.matrix[0]));
            let dir_speed = vscale(direction, VuF32(speed_bits));
            let sideways = vscale(dir_speed, VuF32(QUARTER_BITS));
            let vel_scalar = VuF32(rd32(c, gp.wrapping_sub(GP_GRIND_VELOCITY_SCALE)));
            let rider_b = rd32(c, fx.wrapping_add(FX_RIDER));
            let rider_velocity = Vec4::from_f32s(read_rider(c, rider_b, |r| r.velocity));
            let vel_scaled = vscale(rider_velocity, vel_scalar);
            let size = FpuF32(speed_bits).div(FpuF32(rd32(c, gp.wrapping_sub(GP_GRIND_SIZE_DIV))));
            let size = size * FpuF32(rd32(c, gp.wrapping_sub(GP_GRIND_SIZE_NUM)));
            let sum = vadd(vel_scaled, sideways);
            let seed = rd32(c, gp.wrapping_add(GP_RAND_SEED));
            let next = rand_next(seed);
            wr32(c, gp.wrapping_add(GP_RAND_SEED), next);
            let mut twice = FpuF32(next) - FpuF32::ONE;
            twice = twice + twice;
            let sideways_scaled = vscale(sideways, VuF32(twice.0));
            let particle_velocity = vsub(sum, sideways_scaled);
            let spark_size = if size.lt(FpuF32(max_size_bits)) {
                size
            } else {
                FpuF32(max_size_bits)
            };
            wr_vec(c, base.wrapping_add(0x30), particle_velocity);
            let seed2 = rand_next(next);
            wr32(c, gp.wrapping_add(GP_RAND_SEED), seed2);
            let roll = FpuF32(seed2) - FpuF32::ONE;
            let hot = roll.lt(spark_size);
            let emitter = read_board_spark_fx(c, fx, |b| b.emitter);
            c.f[12] = rd32(c, gp.wrapping_sub(GP_UPDATE_DT_GRIND));
            call_full(
                c,
                DYNAMIC_COLOUR_EMITTER_UPDATE,
                [
                    sx(emitter),
                    sx(base),
                    sx(base.wrapping_add(0x30)),
                    sx(base.wrapping_add(0x10)),
                    hot as u64,
                    0,
                    0,
                    0,
                ],
            )?;
        } else {
            let emitter = read_board_spark_fx(c, fx, |b| b.emitter);
            c.f[12] = rd32(c, gp.wrapping_sub(GP_UPDATE_DT_IDLE));
            call_full(
                c,
                DYNAMIC_COLOUR_EMITTER_UPDATE,
                [sx(emitter), sx(base), 0, 0, 0, 0, 0, 0],
            )?;
        }

        let spray = read_board_spark_fx(c, fx, |b| b.render_sparks);
        if spray != 0 {
            let rider_sp = rd32(c, fx.wrapping_add(FX_RIDER));
            let (skel, bone_index) =
                read_rider(c, rider_sp, |r| (r.anim_model, r.bone_board_child as u32));
            let (side, front) = match skel_matrix(c, skel, MODEL_SKEL_SCALED, bone_index) {
                Some(m) => (row(&m, 8), row(&m, 0)),
                None => {
                    (c.hooks.fatal)(
                        c,
                        0x002d_abc8,
                        "cBoardSparkFX_Update: skeleton array missing or bone past its block",
                    );
                    (Vec4::default(), Vec4::default())
                }
            };

            let boost_toggle = rd32(c, gp.wrapping_add(GP_SUPER_UBER_STATE_TEST));
            let hot_uber = if boost_toggle != 0 {
                true
            } else {
                let uber_toggle = rd32(c, gp.wrapping_add(GP_UBER_STATE_TEST));
                if uber_toggle != 0 {
                    true
                } else {
                    FpuF32::ZERO.lt(FpuF32::from_f32(read_rider(c, rider_sp, |r| r.uber_timer)))
                }
            };

            let desc = read_board_spark_fx(c, fx, |b| b.spark_emitter);
            if hot_uber {
                let a = Vec4 {
                    x: VuF32(0x437f_0000),
                    y: VuF32::ZERO,
                    z: VuF32(0x437f_0000),
                    w: VuF32(0x4319_0000),
                };
                let b = Vec4 {
                    x: VuF32(0x437f_0000),
                    y: VuF32::ZERO,
                    z: VuF32(0x437f_0000),
                    w: VuF32(0x42cc_0000),
                };
                wr_vec(c, base.wrapping_add(0x30), a);
                wr_vec(c, base.wrapping_add(0x40), b);
                wr_vec(c, base.wrapping_add(0x50), Vec4::default());
                wr_vec(c, base.wrapping_add(0x60), Vec4::default());
                c.f[12] = rd32(c, gp.wrapping_sub(GP_SET_COLOUR_HOT));
            } else {
                let a = Vec4 {
                    x: VuF32(0x429a_0000),
                    y: VuF32(0x429a_0000),
                    z: VuF32(0x437f_0000),
                    w: VuF32(0x4319_0000),
                };
                let b = Vec4 {
                    x: VuF32(0x437f_0000),
                    y: VuF32(0x424c_0000),
                    z: VuF32(0x424c_0000),
                    w: VuF32(0x42cc_0000),
                };
                wr_vec(c, base.wrapping_add(0x30), a);
                wr_vec(c, base.wrapping_add(0x40), b);
                wr_vec(c, base.wrapping_add(0x50), Vec4::default());
                wr_vec(c, base.wrapping_add(0x60), Vec4::default());
                c.f[12] = rd32(c, gp.wrapping_sub(GP_SET_COLOUR_PLAIN));
            }
            call_full(
                c,
                T_PARTICLE_EMITTER_SET_COLOUR,
                [
                    sx(desc),
                    sx(base.wrapping_add(0x30)),
                    sx(base.wrapping_add(0x40)),
                    sx(base.wrapping_add(0x50)),
                    sx(base.wrapping_add(0x60)),
                    0,
                    0,
                    0,
                ],
            )?;

            let desc = read_board_spark_fx(c, fx, |b| b.spark_emitter);
            let vel_a = Vec4 {
                x: VuF32::ZERO,
                y: VuF32::ZERO,
                z: VuF32(FOUR_HUNDRED_BITS),
                w: VuF32::ZERO,
            };
            let vel_b = Vec4 {
                x: VuF32(SIX_HUNDRED_BITS),
                y: VuF32::ZERO,
                z: VuF32::ZERO,
                w: VuF32::ZERO,
            };
            let vel_c = Vec4 {
                x: VuF32::ZERO,
                y: VuF32(SIX_HUNDRED_BITS),
                z: VuF32::ZERO,
                w: VuF32::ZERO,
            };
            let vel_d = Vec4 {
                x: VuF32::ZERO,
                y: VuF32::ZERO,
                z: VuF32(SIX_HUNDRED_BITS),
                w: VuF32::ZERO,
            };
            wr_vec(c, base.wrapping_add(0x30), vel_a);
            wr_vec(c, base.wrapping_add(0x40), vel_b);
            wr_vec(c, base.wrapping_add(0x50), vel_c);
            wr_vec(c, base.wrapping_add(0x60), vel_d);
            call_full(
                c,
                T_PARTICLE_EMITTER_SET_VELOCITY1,
                [
                    sx(desc),
                    sx(base.wrapping_add(0x30)),
                    sx(base.wrapping_add(0x40)),
                    sx(base.wrapping_add(0x50)),
                    sx(base.wrapping_add(0x60)),
                    0,
                    0,
                    0,
                ],
            )?;

            let (side_scale, front_scale) = if landed {
                (TEN_BITS, TEN_BITS)
            } else {
                (FIFTEEN_BITS, NINETY_BITS)
            };
            let side_scaled = vscale(side, VuF32(side_scale));
            let front_scaled = vscale(front, VuF32(front_scale));
            wr_vec(c, base.wrapping_add(0x30), side_scaled);
            wr_vec(c, base.wrapping_add(0x40), front_scaled);
            let desc = read_board_spark_fx(c, fx, |b| b.spark_emitter);
            call_full(
                c,
                T_PARTICLE_EMITTER_SET_PLANE,
                [
                    sx(desc),
                    sx(base),
                    sx(base.wrapping_add(0x30)),
                    sx(base.wrapping_add(0x40)),
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
        }

        if read_board_spark_fx(c, fx, |b| b.render_spark_flash) != 0 {
            let seed_at = gp.wrapping_add(GP_RAND_SEED);
            let seed = rd32(c, seed_at);
            let next = rand_next(seed);
            wr32(c, seed_at, next);
            let roll = FpuF32(next) - FpuF32::ONE;
            let threshold = FpuF32(rd32(c, gp.wrapping_sub(GP_BURST_THRESHOLD)));
            if threshold.lt(roll) {
                for i in 0..3u32 {
                    let s0 = rd32(c, seed_at);
                    let s1 = rand_next(s0);
                    wr32(c, seed_at, s1);
                    let r1 = FpuF32(s1) - FpuF32::ONE;
                    let scale = (r1 * FpuF32(TEN_BITS)) + FpuF32(TWENTY_BITS);
                    let s2 = rand_next(s1);
                    wr32(c, seed_at, s2);
                    let r2 = FpuF32(s2) - FpuF32::ONE;
                    let s3 = rand_next(s2);
                    wr32(c, seed_at, s3);
                    let r3 = FpuF32(s3) - FpuF32::ONE;
                    let s4 = rand_next(s3);
                    wr32(c, seed_at, s4);
                    let r4 = FpuF32(s4) - FpuF32::ONE;
                    let x = (r2 * FpuF32(EIGHT_BITS)) + FpuF32(MINUS_FOUR_BITS);
                    let y = (r3 * FpuF32(EIGHT_BITS)) + FpuF32(MINUS_FOUR_BITS);
                    let z = (r4 * FpuF32(EIGHT_BITS)) + FpuF32(MINUS_FOUR_BITS);
                    wr32(
                        c,
                        fx.wrapping_add(FX_BURST_SCALES).wrapping_add(4 * i),
                        scale.0,
                    );
                    let offset = Vec4 {
                        x: VuF32(x.0),
                        y: VuF32(y.0),
                        z: VuF32(z.0),
                        w: VuF32::ZERO,
                    };
                    let source =
                        Vec4::from_f32s(read_board_spark_fx(c, fx, |b| b.flash_base_position));
                    let point = vadd(source, offset);
                    wr_vec(
                        c,
                        fx.wrapping_add(FX_BURST_POINTS).wrapping_add(0x10 * i),
                        point,
                    );
                    if i < 2 && event_due(c) {
                        deliver_event_here(c, BURST_LOOP_HEAD);
                    }
                }
            } else {
                with_board_spark_fx(c, fx, |b| b.render_spark_flash = 0);
            }
        } else {
            with_board_spark_fx(c, fx, |b| b.render_spark_flash = 0);
        }
        Ok(())
    })
}

// --- Adapters (thin register layer). -----------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_c_board_spark_fx_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_board_spark_fx_update(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002d_abc8,
    a_c_board_spark_fx_update,
    "cBoardSparkFX_Update",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use std::ptr::addr_of_mut;

    // `BoardSparkFx` fields the fixtures write raw.
    const FX_EMITTER: u32 = 0x20;
    const FX_RESTART_ARG: u32 = 0x24;
    const FX_DESC: u32 = 0x28;
    const FX_ACTIVE: u32 = 0x6c;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `boardsparkfx`).
    const GATE: u32 = DATA + 0x3d10;
    const MAGIC: u32 = 0x5e27_0009;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const CFG: u32 = FIX + 0x100;
    const JOURNAL: u32 = FIX + 0x1000;
    const FX: u32 = FIX + 0x2000;
    const RIDER: u32 = FIX + 0x3000;
    const APP: u32 = FIX + 0x5000;
    const GAME: u32 = FIX + 0x5100;
    const SURF: u32 = FIX + 0x6000;
    const MODEL: u32 = FIX + 0x8000;
    const BONES: u32 = FIX + 0x9000;
    const EMITTER: u32 = FIX + 0xa000;
    const EMITTER_VT: u32 = FIX + 0xb000;
    const BEING_VT: u32 = FIX + 0xc000;
    const CLOCK: u32 = FIX + 0xd000;
    const DESC: u32 = FIX + 0xe000;

    const ENTRY: u32 = 0x002d_abc8;
    const GET_WORD: u32 = 0x0027_43c0;

    // CFG words.
    const CFG_STATE: u32 = 0x00;
    const CFG_UNWIND: u32 = 0x08;
    const CFG_JOURNAL: u32 = 0x0c;
    const CFG_RESTART_ACTIVE: u32 = 0x10;
    const CFG_GW_COUNT: u32 = 0x14;

    // gp-relative globals/literals written by the fixture.
    const GP_CLOCK: u32 = 0x2a74;
    const GP_RAND: u32 = 0x0a0c;
    const GP_SUPER_UBER: u32 = 0x163c;
    const GP_UBER: u32 = 0x1638;
    const GP_THRESHOLD: u32 = 0x3c94;
    const GP_SOURCE_SCALE: u32 = 0x3c90;
    const GP_SIZE_MAX: u32 = 0x3c8c;
    const GP_PRESET_R: u32 = 0x3c88;
    const GP_PRESET_G: u32 = 0x3c84;
    const GP_PRESET_B: u32 = 0x3c80;
    const GP_PRESET_SIZE_MAX: u32 = 0x3c7c;
    const GP_VEL_SCALE: u32 = 0x3c78;
    const GP_SIZE_DIV: u32 = 0x3c74;
    const GP_SIZE_NUM: u32 = 0x3c70;
    const GP_DT_GRIND: u32 = 0x3c6c;
    const GP_DT_IDLE: u32 = 0x3c68;
    const GP_DT_HOT: u32 = 0x3c64;
    const GP_DT_PLAIN: u32 = 0x3c60;
    const GP_BURST_THRESHOLD: u32 = 0x3c5c;

    const NORMAL: u32 = 256;
    const UNWIND: u32 = 16;
    const SEEDS: u32 = NORMAL + UNWIND;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn putf(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn return_or_unwind(c: &mut Cpu, bit: u32) {
        if c.bus.read32(CFG + CFG_UNWIND) & bit != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn journal_quad(c: &mut Cpu, at: u32, ptr: u32) {
        if ptr == 0 {
            for j in 0..4u32 {
                put32(c, at + 4 * j, 0);
            }
            return;
        }
        let q = c.bus.read128(ptr);
        for j in 0..4u32 {
            put32(c, at + 4 * j, (q >> (32 * j)) as u32);
        }
    }

    fn journal_entry(c: &mut Cpu, target: u32, with_t0: bool, t0_is_ptr: bool) -> u32 {
        let n = c.bus.read32(CFG + CFG_JOURNAL);
        put32(c, CFG + CFG_JOURNAL, n.wrapping_add(1));
        let at = JOURNAL + n * 0x80;
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        let t0 = if with_t0 { c.g[T0][0] } else { 0 };
        let f12 = c.f[12];
        put32(c, at, target);
        put64(c, at + 0x08, a0);
        put64(c, at + 0x10, a1);
        put64(c, at + 0x18, a2);
        put64(c, at + 0x20, a3);
        put64(c, at + 0x28, t0);
        put32(c, at + 0x30, f12);
        journal_quad(c, at + 0x38, a1 as u32);
        journal_quad(c, at + 0x48, a2 as u32);
        journal_quad(c, at + 0x58, a3 as u32);
        if t0_is_ptr {
            journal_quad(c, at + 0x68, t0 as u32);
        } else {
            for j in 0..4u32 {
                put32(c, at + 0x68 + 4 * j, 0);
            }
        }
        at
    }

    fn fake_step_continous(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_step_continous),
                ssx3_ee::s12::f_0036d428__generated,
            );
        }
        c.g[V0][0] = 0;
        return_or_unwind(c, 1 << 0);
    }

    fn fake_rider_main_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_main_state),
                ssx3_ee::s00::f_0011fe98__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_STATE);
        return_or_unwind(c, 1 << 1);
    }

    fn fake_get_word(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_word),
                ssx3_ee::s07::f_002743c0__generated,
            );
        }
        let count = c.bus.read32(CFG + CFG_GW_COUNT);
        put32(c, CFG + CFG_GW_COUNT, count.wrapping_add(1));
        let restart = count == 0 && c.bus.read32(CFG + CFG_RESTART_ACTIVE) != 0;
        let bit = if restart { 1 << 2 } else { 1 << 3 };
        if c.bus.read32(CFG + CFG_UNWIND) & bit != 0 {
            c.pc = 0xdead_0000;
            return;
        }
        let ptr = c.g[A0][0] as u32;
        c.g[V0][0] = c.lw(ptr);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_dynamic_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dynamic_update),
                ssx3_ee::s12::f_003717c0__generated,
            );
        }
        journal_entry(c, 0x0037_17c0, true, false);
        c.g[V0][0] = 0;
        return_or_unwind(c, 1 << 4);
    }

    fn fake_set_colour(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_colour),
                ssx3_ee::s12::f_0036d318__generated,
            );
        }
        journal_entry(c, 0x0036_d318, true, true);
        c.g[V0][0] = 0;
        return_or_unwind(c, 1 << 5);
    }

    fn fake_set_velocity1(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_velocity1),
                ssx3_ee::s12::f_0036d1f0__generated,
            );
        }
        journal_entry(c, 0x0036_d1f0, true, true);
        c.g[V0][0] = 0;
        return_or_unwind(c, 1 << 6);
    }

    fn fake_set_plane(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_plane),
                ssx3_ee::s12::f_0036cef8__generated,
            );
        }
        journal_entry(c, 0x0036_cef8, false, false);
        c.g[V0][0] = 0;
        return_or_unwind(c, 1 << 7);
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036D428),
                fake_step_continous,
                prev_cell(fake_step_continous),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011FE98),
                fake_rider_main_state,
                prev_cell(fake_rider_main_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002743C0),
                fake_get_word,
                prev_cell(fake_get_word),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003717C0),
                fake_dynamic_update,
                prev_cell(fake_dynamic_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036D318),
                fake_set_colour,
                prev_cell(fake_set_colour),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036D1F0),
                fake_set_velocity1,
                prev_cell(fake_set_velocity1),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036CEF8),
                fake_set_plane,
                prev_cell(fake_set_plane),
            );
        });
    }

    fn put_gp(c: &mut Cpu, off: u32, v: u32) {
        put32(c, GAME_GP.wrapping_add(off), v);
    }

    fn put_gp_minus(c: &mut Cpu, off: u32, v: u32) {
        put32(c, GAME_GP.wrapping_sub(off), v);
    }

    fn fill_colour_rows(c: &mut Cpu) {
        let rows: [(u32, [u32; 4]); 3] = [
            (
                (-1i32) as u32,
                [0x3e80_0001, 0xbf00_0003, 0x3f80_0005, 0x4000_0007],
            ),
            (15, [0x7f7f_ffff, 0x0000_0001, 0xc000_0000, 0x3f40_0001]),
            (16, [0x3dcc_cccd, 0x3e4c_cccd, 0x3f00_0001, 0x4049_0fdb]),
        ];
        for (row, vals) in rows {
            let addr = BOARD_COLOURS.wrapping_add(row.wrapping_mul(0xf0));
            for (i, v) in vals.into_iter().enumerate() {
                put32(c, addr + 4 * i as u32, v);
            }
        }
    }

    fn setup_case(c: &mut Cpu, seed: u32, mut combo: u32, variant: u32, unwind: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        arm();
        c.pc = ENTRY;
        put32(c, GATE, MAGIC);
        for i in 0..0x40u32 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x800u32 / 4 {
            put32(c, JOURNAL + 4 * i, 0);
        }

        let fast = combo & 1 != 0;
        let landed = combo & 2 != 0;
        let carving = combo & 4 != 0;
        let particles = combo & 8 != 0;
        let char9 = combo & 16 != 0;
        let restart = combo & 32 != 0;
        combo &= 63;

        let surface = if char9 {
            9
        } else {
            [0u32, 1, 2, 3][(variant % 4) as usize]
        };
        let state = match (landed, variant) {
            (true, _) => 4u64,
            (false, 0) => 0,
            (false, 1) => 5,
            (false, 2) => 0xffff_ffff_ffff_ffff,
            (false, _) => 0x0000_0001_0000_0004,
        };

        // Guest objects (deterministic for the seed; fields the function reads are set below).
        fill(c, &mut r, FX, 0x100 / 4);
        fill(c, &mut r, RIDER, 0x1000 / 4);
        fill(c, &mut r, APP, 0x100 / 4);
        fill(c, &mut r, GAME, 0x100 / 4);
        fill(c, &mut r, SURF, 19 * 0xb0 / 4);
        fill(c, &mut r, MODEL, 0x100 / 4);
        fill(c, &mut r, BONES, 0x400 / 4);
        fill(c, &mut r, EMITTER - 0x10, 0x400 / 4);
        fill(c, &mut r, EMITTER_VT, 0x40 / 4);
        fill(c, &mut r, BEING_VT, 0x50 / 4);
        fill(c, &mut r, CLOCK, 0x40 / 4);
        fill(c, &mut r, DESC, 0x100 / 4);

        for row in 0..19u32 {
            let at = SURF + row * 0xb0;
            put32(c, at + 0x88, particles as u32);
            put32(c, at + 0x8c, carving as u32);
        }
        put32(c, APP + 0x84, GAME);
        put32(c, GAME + 0x44, SURF);
        put32(c, MODEL + 0x34, BONES);
        c.note_block(BONES, 0x400);

        // FX fields.
        put32(c, FX + FX_RIDER, RIDER);
        put32(c, FX + FX_EMITTER, EMITTER);
        put32(
            c,
            FX + FX_RESTART_ARG,
            [0x1234_5678, 0x8000_1234, 0, 0xffff_ffff][variant as usize],
        );
        put32(c, FX + FX_DESC, DESC);
        put32(c, FX + FX_ACTIVE, restart as u32);
        put32(c, CFG + CFG_RESTART_ACTIVE, restart as u32);

        // Emitter and its restart vtable (`+0x18` delta, `+0x1c` target).
        put32(c, EMITTER + 0x1f8, EMITTER_VT);
        put32(
            c,
            EMITTER + 0x58,
            [0x3c23_d70a, 0x3d4c_cccd, 0x3e4c_cccd, 0xbf80_0000][variant as usize],
        );
        let restart_delta: i16 = [0i16, 8, -4, 4][variant as usize];
        put16(c, EMITTER_VT + 0x18, restart_delta as u16);
        put32(c, EMITTER_VT + 0x1c, GET_WORD);

        // Rider fields.
        let speed = if fast { 400.0f32 } else { 100.0f32 };
        putf(c, RIDER + 0x1e0, speed);
        putf(c, RIDER + 0x1e4, 0.0);
        putf(c, RIDER + 0x1e8, 0.0);
        putf(c, RIDER + 0x1ec, 0.0);
        put32(c, RIDER + 0x438, surface);
        let timer = match variant {
            0 | 1 => 0u32,
            2 => 0x3f00_0000,
            _ => [0u32, 0x8000_0000, 0x0000_0001, 0xbf80_0000][((combo >> 3) & 3) as usize],
        };
        put32(c, RIDER + 0x2f0, timer);
        put32(c, RIDER + 0x780, MODEL);
        put32(c, RIDER + 0x8a4, [0u32, 1, 2, 1][variant as usize]);
        put32(c, RIDER + RIDER_VTABLE, BEING_VT);
        let being_delta: i16 = if variant % 2 == 0 { 0x20 } else { -0x10 };
        put16(c, BEING_VT + 0x38, being_delta as u16);
        put32(c, BEING_VT + 0x3c, GET_WORD);
        let ai_index = [15u32, 16, 0xffff_ffff, 16][variant as usize];
        let being_slot = (RIDER + RIDER_VTABLE).wrapping_add(being_delta as i32 as u32);
        put32(c, being_slot, ai_index);

        // Clock/timer rate (`cvt_s_w` sign-extends the word as an int).
        let hz = [60i32, 30, 0, -60][variant as usize];
        put32(c, CLOCK + 0x10, hz as u32);

        // gp-relative state.
        put_gp(c, GP_CLOCK, CLOCK);
        put_gp(c, GP_RAND, r.next_u32());
        let (super_toggle, uber_toggle) = match variant {
            0 => (1u32, 0u32),
            1 => (0, 1),
            _ => (0, 0),
        };
        put_gp(c, GP_SUPER_UBER, super_toggle);
        put_gp(c, GP_UBER, uber_toggle);
        put32(c, GAME_GP.wrapping_sub(0x848), APP);
        put_gp_minus(c, GP_THRESHOLD, 0x4348_0000); // 200.0
        put_gp_minus(c, GP_SOURCE_SCALE, 0x3c23_d70a); // 0.01
        let (size_num, size_max) = match variant {
            0 => (2.0f32, 0.0f32),
            1 => (2.0, 3.0),
            2 => (2.0, 2.0),
            _ => (0.0, 3.0),
        };
        put_gp_minus(c, GP_SIZE_MAX, size_max.to_bits());
        put_gp_minus(c, GP_PRESET_R, r.edge_f32());
        put_gp_minus(c, GP_PRESET_G, r.edge_f32());
        put_gp_minus(c, GP_PRESET_B, r.edge_f32());
        put_gp_minus(c, GP_PRESET_SIZE_MAX, size_max.to_bits());
        put_gp_minus(
            c,
            GP_VEL_SCALE,
            [0x3f00_0000, 0xbf00_0000, 0x0000_0001, 0x7f7f_ffff][variant as usize],
        );
        put_gp_minus(c, GP_SIZE_DIV, speed.to_bits());
        put_gp_minus(c, GP_SIZE_NUM, size_num.to_bits());
        put_gp_minus(c, GP_DT_GRIND, 0x3c23_d70a);
        put_gp_minus(c, GP_DT_IDLE, 0x3c88_8889);
        put_gp_minus(c, GP_DT_HOT, 0x3d4c_cccd);
        put_gp_minus(c, GP_DT_PLAIN, 0x3e4c_cccd);
        put_gp_minus(
            c,
            GP_BURST_THRESHOLD,
            [0x4000_0000, 0xbf80_0000, 0x0000_0001, 0x3fc0_0000][variant as usize],
        );

        fill_colour_rows(c);
        put64(c, CFG + CFG_STATE, state);
        put32(c, CFG + CFG_UNWIND, unwind);
        put32(c, CFG + CFG_GW_COUNT, 0);

        c.g[A0][0] = FX as u64;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
    }

    fn prepare(c: &mut Cpu, seed: u32) {
        if seed < NORMAL {
            setup_case(c, seed, seed % 64, (seed / 64) % 4, 0);
        } else {
            let u = seed - NORMAL;
            let site = u / 2;
            let variant = u % 2;
            let combo = match site {
                0 | 1 => 0u32,
                2 => 1 << 5,
                3 => 1 | 2 | 8,
                4 => 0,
                _ => 1 | 4,
            };
            setup_case(c, seed, combo, variant, 1 << site);
        }
    }

    fn old_update(c: &mut Cpu) {
        ssx3_ee::s09::f_002dabc8__generated(c);
    }

    fn new_update(c: &mut Cpu) {
        a_c_board_spark_fx_update(c);
    }

    // --- cBoardSparkFX_Update (0x002dabc8). ----------------------------------------------------
    // Branches: restart active/inactive (with restart virt delta 0/8/-4/4); fast threshold
    // true/false; main state 4 vs 0/5/-1/0x1_0000_0004 (whole 64-bit xor); carving sparks flag
    // set/clear; landed burst flag; landed grit flag particles set/clear and wood (surface 9)
    // check on both landed branches; spray/burst/grind writes; grind colour character 9 presets
    // vs non-9 virtual getAIIndex (being delta 0x20/-0x10, indices 15/16/-1, colours scaled 2x
    // with alpha 1); grind size f1 vs max (all four lt/eq/gt and zero cases) and hot roll true/
    // false; grind and idle update calls with their gp dt/colour/velocity/active args; spray
    // skipped or run, uber colour via first toggle/second toggle/positive timer/zero, negative,
    // -0.0 and denormal timer; hot/plain setColour records and carried f12 at setVelocity1/
    // setPlane; bone rows by bone index 0/1/2; plane scale 10/10 on landed vs 15/90 otherwise;
    // burst roll threshold pass/fail (including denormal threshold) and the three-point loop;
    // f12 carried from restart/dt to state/getAIIndex; unwind at each of the eight call sites.
    // Not reached: an unwind at one of the two virtual methods while the other one would also
    // run (the first unwind returns before the second call).
    #[test]
    fn c_board_spark_fx_update_boundary() {
        fakes::boundary(old_update, new_update, SEEDS, &|c, seed| {
            prepare(c, seed);
        });
    }
}
