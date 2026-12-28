//! `boardwakefx_13` (visual effects): the board-spray emitter-1 update from
//! `src/visualfx/boardwakefx.cpp` (cluster n27, list `list-n27-visualfx-boardwakefx-13`; typed in
//! cluster n43).
//!
//! `cDynamicSprayFX_UpdateEmitter1` (0x002e02b8) is typed, awaiting installation (test-only
//! `CANDIDATES`). The scatter offset the carve loop adds to the spray position is no longer a
//! guest out-value: [`crate::boardwakefx_2::scatter_emit_position_value`] returns it as an owned
//! vector. Every vector the old body built in its guest frame (the burst position and velocity,
//! the carve position, direction and velocity, the trail/point/edge velocity helpers at
//! 0x2e0a10/0x2e0af4/0x2e0c88) is a Rust value; the position and the velocity are lent, in a
//! one-call `with_stack` frame, to each `DynamicEmitter_SpawnAt` (0x003717c0, still reached by
//! address). The rider is read through the typed `Rider` and the part's `_vb$6cRider` word
//! (`+0`) through `vbase`; the trail point the getter answers is the typed `Rider::velocity` when
//! it is `&rider.velocity` (a window otherwise). The race objects (spray, config, curve table, trail record) stay in guest RAM
//! at their real layouts, read through the named offsets below, and the old reload points are
//! kept (everything is re-read after a virtual call the old body re-read after).
//!
//! Floats: scalar chains use [`FpuF32`] and vector lanes use [`VuF32`] in the old operation order;
//! the three random draws per spawn are the old multiply/add/mask chain on the GP random-state
//! word (`gp + 0xa0c`), stored once with the final value (the old body also stored the
//! intermediate draws, which nothing reads back).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! VU0/FPU register leftovers (including the dot product's `vf6.x`), event back-edge delivery
//! timing inside the three loops (native code charges no cycles), and stale argument registers
//! for callees that ignore them. Kernel services: none.

use crate::abi::arg;
use crate::boardwakefx_2::scatter_emit_position_value;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::fx_buffers::{WAKE_LINES, read_wake_lines};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{
    BOARD_WAKE_FX, DynamicSprayFx, read_board_wake_fx, read_dynamic_spray_fx,
};
use ssx3_game_base::race::{Rider, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

/// `DynamicEmitter_SpawnAt(emitter, pos, vel, colour, flag, dt)` (0x003717c0), `dt` in `f12`.
const DYNAMIC_EMITTER_SPAWN_AT: u32 = 0x0037_17c0;
/// `D_004A3B10`: the two emitter indices (the old body copies the pair to its frame).
const EMITTER_INDICES: u32 = 0x004a_3b10;
/// `D_004FF120`: the zero vector the idle spawns pass as their velocity.
const ZERO_VEC: u32 = 0x004f_f120;

/// `cDynamicSprayFX` fields: the part's `_vb$6cRider` word (`vbase`).
const FX_OBJ: u32 = 0x00;
const FX_COLOUR: u32 = 0x90;
const FX_POS: u32 = 0xa0;
/// A surface row of the cache (`tSurfData`).
const SURF_ROW: u32 = 0xb0;

/// The rider's sub-object at `+0x6c0` (vtable at its start); not a named field.
const RIDER_VTABLE: u32 = 0x6c0;
/// Slot `+0x10` of the `rider+0x6c0` sub-object: the trail point getter (`{i16 delta; u32 fn}`).
const VT_TRAIL_POINT: u32 = 0x10;
/// `cRider::mVelocity` (`Rider::velocity`): what the trail-point getter answers in the game.
const RIDER_VELOCITY: u32 = 0x1e0;

/// Spray configuration fields.
const CFG_FULL: u32 = 0x64;
const CFG_CHANCE_A: u32 = 0x70;
const CFG_CHANCE_B: u32 = 0x74;
const CFG_TRAIL: u32 = 0x78;
const CFG_LEN_LO: u32 = 0x7c;
const CFG_LEN_HI: u32 = 0x80;

/// Curve-table record (`curves + emitter * 0xe8`) velocity scales.
const CURVE_STRIDE: u32 = 0xe8;
const CURVE_D8: u32 = 0xd8;
const CURVE_DC: u32 = 0xdc;
const CURVE_E0: u32 = 0xe0;
const CURVE_E4: u32 = 0xe4;

/// Emitter record stride in the emitter block.
const EMITTER_STRIDE: u32 = 0x210;

/// `gp + 0xa0c`: the spray random-state word.
const GP_RANDOM_STATE: u32 = 0xa0c;

/// The old frame: the position/velocity buffers live in its first 0x100 bytes.
const FRAME_BYTES: u32 = 0x230;
const BURST_POS_AT: u32 = 0x30;
const BURST_VEL_AT: u32 = 0x40;
const CARVE_VEL_AT: u32 = 0x20;
const CARVE_POS_AT: u32 = 0x40;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally
/// so an unwound callee leaves the frame open as the old body did.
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

/// A word field of the spray part.
fn fx_u(c: &mut Cpu, fx: u32, field: fn(&DynamicSprayFx) -> u32) -> u32 {
    read_dynamic_spray_fx(c, fx, field)
}

/// A signed word field of the spray part.
fn fx_i(c: &mut Cpu, fx: u32, field: fn(&DynamicSprayFx) -> i32) -> i32 {
    read_dynamic_spray_fx(c, fx, field)
}

/// A float field of the spray part.
fn fx_f(c: &mut Cpu, fx: u32, field: fn(&DynamicSprayFx) -> f32) -> FpuF32 {
    FpuF32::from_f32(read_dynamic_spray_fx(c, fx, field))
}

/// A vector field of the spray part as VU lanes.
fn fx_q(c: &mut Cpu, fx: u32, field: fn(&DynamicSprayFx) -> [f32; 4]) -> V4 {
    lanes(read_dynamic_spray_fx(c, fx, field))
}

/// A vector field of the rider as VU lanes.
fn rider_vec(c: &mut Cpu, rider: u32, field: fn(&Rider) -> [f32; 4]) -> V4 {
    lanes(read_rider(c, rider, field))
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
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
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

#[inline]
fn vscale_f(v: V4, s: FpuF32) -> V4 {
    vscale(v, VuF32(s.0))
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn lw32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

/// VU0 four-lane dot product: componentwise products, then the x-lane FMAC
/// `((p.x + p.y) + p.z) + p.w` in the old operation order.
fn vu_dot(a: V4, b: V4) -> FpuF32 {
    let mut p = [VuF32::ZERO; 4];
    for l in 0..4 {
        p[l] = a[l] * b[l];
    }
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    let acc = VuF32::madd(acc, VuF32::ONE, p[3]);
    FpuF32(acc.0)
}

/// The old `vopmula`/`vopmsub` cross product with the w lane cleared: `a x b`, `w = 0`.
fn vu_cross(a: V4, b: V4) -> V4 {
    let x = VuF32::msub(a[1] * b[2], b[1], a[2]);
    let y = VuF32::msub(a[2] * b[0], b[2], a[0]);
    let z = VuF32::msub(a[0] * b[1], b[0], a[1]);
    [x, y, z, VuF32::ZERO]
}

/// One step of the GP random state: a float in [1, 2) as bits.
#[inline]
fn lcg(s: u32) -> u32 {
    (s.wrapping_mul(0x0001_8fcd).wrapping_add(0x00e9_507c) & 0x007f_ffff) | 0x3f80_0000
}

/// The rider's trail-point getter (virtual slot `+0x10` of `rider+0x6c0`), read once after the
/// call: the rider's typed velocity when the getter answers `&rider.velocity` (the game's
/// `Rider_GetVelocity`), else the vector at the answer through a window. The rider and slot are
/// re-read every call.
fn rider_trail_point(c: &mut Cpu, fx: u32) -> R<V4> {
    let rider = vbase(c, fx.wrapping_add(FX_OBJ));
    let base = rider.wrapping_add(RIDER_VTABLE);
    let vt = lw32(c, base);
    let delta = c.bus.read16(vt.wrapping_add(VT_TRAIL_POINT)) as i16 as i32 as u32;
    let func = lw32(c, vt.wrapping_add(VT_TRAIL_POINT + 4));
    let vptr = call_full(c, func, [sx(base.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0])? as u32;
    Ok(if vptr == rider.wrapping_add(RIDER_VELOCITY) {
        rider_vec(c, rider, |r| r.velocity)
    } else {
        c.peek_at(&[vptr], |c| rdq(c, vptr))
    })
}

// --- cDynamicSprayFX_UpdateEmitter1 (0x002e02b8). ----------------------------------------------

/// `void cDynamicSprayFX_UpdateEmitter1(cDynamicSprayFX* fx)` (0x2e02b8): the board's side
/// spray. On a hard landing (`impact` above 55.6, no `NO_BURST`) both emitters get a burst
/// particle: the burst position (jittered in mode 2) and the burst direction plus a random
/// spread, scaled by the squared speed and impact ratios, plus the owner's `+0x1e0` velocity.
/// Otherwise, when the spray is enabled and the configuration's `+0x70`/`+0x74` exceed 0.01, each
/// emitter gets a carve particle ([`carve`]); without spray both emitters idle at the spray
/// position. The two emitter indices come from `D_004A3B10`.
pub fn dynamic_spray_fx_update_emitter1(c: &mut Cpu, fx: u32) -> R<()> {
    // The emitter's settings are the rider's surface row it keeps (`fx + 0xd0`), inside the
    // typed surface cache: it only reads them.
    let cfg = fx_u(c, fx, |d| d.mp_surf_data);
    c.peek_span(cfg, SURF_ROW, |c| update_emitter1(c, fx))
}

fn update_emitter1(c: &mut Cpu, fx: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let threshold = rdf(c, gp.wrapping_sub(0x3b60));
    let cfg = fx_u(c, fx, |d| d.mp_surf_data);
    let indices = [
        lw32(c, EMITTER_INDICES),
        lw32(c, EMITTER_INDICES.wrapping_add(4)),
    ];
    let chances = [
        lw32(c, cfg.wrapping_add(CFG_CHANCE_A)),
        lw32(c, cfg.wrapping_add(CFG_CHANCE_B)),
    ];
    let impact = fx_f(c, fx, |d| d.burst_strength);
    if threshold.lt(impact) && fx_i(c, fx, |d| d.mb_burst_is_slowdown) == 0 {
        return with_stack(c, FRAME_BYTES, |c, base| burst(c, gp, fx, base, indices));
    }

    // Carving: `0.01 < cfg+0x70` or `0.01 < cfg+0x74`.
    let cfg = fx_u(c, fx, |d| d.mp_surf_data);
    let carve_min = rdf(c, gp.wrapping_sub(0x3b4c));
    let a = rdf(c, cfg.wrapping_add(CFG_CHANCE_A));
    let carving = carve_min.lt(a) || {
        let b = rdf(c, cfg.wrapping_add(CFG_CHANCE_B));
        carve_min.lt(b)
    };
    let enabled = fx_i(c, fx, |d| d.mb_spray_on) != 0;
    if enabled && carving {
        return with_stack(c, FRAME_BYTES, |c, base| {
            carve(c, gp, fx, base, indices, chances)
        });
    }
    idle(c, gp, fx, indices)
}

/// Both emitters spawn nothing at the spray position.
fn idle(c: &mut Cpu, gp: u32, fx: u32, indices: [u32; 2]) -> R<()> {
    for index in indices {
        let emitters = fx_u(c, fx, |d| d.emitters);
        c.f[12] = c.bus.read32(gp.wrapping_sub(0x3b00));
        // The spray position is read through the pointer: lend the part's bytes.
        c.peek_span(fx.wrapping_add(FX_POS), 0x10, |c| {
            call_full(
                c,
                DYNAMIC_EMITTER_SPAWN_AT,
                [
                    sx(emitters.wrapping_add(index.wrapping_mul(EMITTER_STRIDE))),
                    sx(fx.wrapping_add(FX_POS)),
                    ZERO_VEC as u64,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )
        })?;
    }
    Ok(())
}

/// The landing burst: one particle per emitter. `base` is the scratch frame the position and
/// velocity are lent in.
fn burst(c: &mut Cpu, gp: u32, fx: u32, base: u32, indices: [u32; 2]) -> R<()> {
    let one = FpuF32::ONE;
    let state_at = gp.wrapping_add(GP_RANDOM_STATE);
    for index in indices {
        let mut pos = fx_q(c, fx, |d| d.burst_pos);
        if fx_i(c, fx, |d| d.motion_state) == 2 {
            // pos.xy += rand * 110 - 55.
            let r1 = lcg(lw32(c, state_at));
            let r2 = lcg(r1);
            c.bus.write32(state_at, r2);
            let x = (FpuF32(r1) - one) * FpuF32(0x42dc_0000) + FpuF32(0xc25c_0000);
            let y = (FpuF32(r2) - one) * FpuF32(0x42dc_0000) + FpuF32(0xc25c_0000);
            pos = vadd(pos, [VuF32(x.0), VuF32(y.0), VuF32::ZERO, VuF32::ZERO]);
        }

        // f3 = min(speed / 2.52, 1)^2 (* gp-0x3b54 without cfg+0x64); f1 = min(impact / 833.3, 1).
        let speed = fx_f(c, fx, |d| d.speed);
        let ratio = speed.div(rdf(c, gp.wrapping_sub(0x3b5c)));
        let mut f3 = if ratio.le(one) { ratio } else { one };
        let cfg = fx_u(c, fx, |d| d.mp_surf_data);
        let full = lw32(c, cfg.wrapping_add(CFG_FULL)) != 0;
        f3 = f3 * f3;
        if !full {
            f3 = f3 * rdf(c, gp.wrapping_sub(0x3b54));
        }
        let ratio = fx_f(c, fx, |d| d.burst_strength).div(rdf(c, gp.wrapping_sub(0x3b58)));
        let f1 = if ratio.le(one) { ratio } else { one };
        f3 = f3 * f1;

        // vel = (dir * 1200 + spread) * f3 + owner[0x1e0] * 0.75; the spread is three more draws.
        let dir = vscale(fx_q(c, fx, |d| d.burst_dir), VuF32(0x4496_0000));
        let ra = lcg(lw32(c, state_at));
        let rb = lcg(ra);
        let rc = lcg(rb);
        c.bus.write32(state_at, rc);
        let k1000 = FpuF32(0x447a_0000);
        let km500 = FpuF32(0xc3fa_0000);
        let spread = [
            VuF32(((FpuF32(ra) - one) * k1000 + km500).0),
            VuF32(((FpuF32(rb) - one) * k1000 + km500).0),
            VuF32(((FpuF32(rc) - one) * FpuF32(0x43fa_0000)).0),
            VuF32::ONE,
        ];
        let scaled = vscale_f(vadd(dir, spread), f3);
        let owner = vbase(c, fx.wrapping_add(FX_OBJ));
        let owner_vel = vscale(rider_vec(c, owner, |r| r.velocity), VuF32(0x3f40_0000));
        let vel = vadd(scaled, owner_vel);

        wrq(c, base.wrapping_add(BURST_POS_AT), pos);
        wrq(c, base.wrapping_add(BURST_VEL_AT), vel);
        let emitters = fx_u(c, fx, |d| d.emitters);
        c.f[12] = c.bus.read32(gp.wrapping_sub(0x3b50));
        c.peek_span(fx.wrapping_add(FX_COLOUR), 0x10, |c| {
            call_full(
                c,
                DYNAMIC_EMITTER_SPAWN_AT,
                [
                    sx(emitters.wrapping_add(index.wrapping_mul(EMITTER_STRIDE))),
                    sx(base.wrapping_add(BURST_POS_AT)),
                    sx(base.wrapping_add(BURST_VEL_AT)),
                    sx(fx.wrapping_add(FX_COLOUR)),
                    1,
                    0,
                    0,
                    0,
                ],
            )
        })?;
    }
    Ok(())
}

/// The carving spray (old `spray_emitter1_carve`, from 0x2e0690): the turn strength (heading .
/// forward and the lean), the edge strength (the owner's `+0x214`/`+0x274`), a spawn chance from
/// whichever wins and the speed, then per emitter: the scattered position, a spawn roll against
/// `chance * cfg.0x70/0x74`, and a velocity from the board trail (turn wins and the trail has
/// points), from the trail point object (turn wins, no trail) or a random spread along the up
/// vector (edge wins).
fn carve(c: &mut Cpu, gp: u32, fx: u32, base: u32, indices: [u32; 2], chances: [u32; 2]) -> R<()> {
    let one = FpuF32::ONE;
    let zero = FpuF32::ZERO;
    let state_at = gp.wrapping_add(GP_RANDOM_STATE);

    // f5 = min(|axis . forward| * 1.5, 1).
    let rider = vbase(c, fx.wrapping_add(FX_OBJ));
    let axis = rider_vec(c, rider, |r| r.ground_side);
    let forward = fx_q(c, fx, |d| d.velocity_dir);
    let aligned = vu_dot(axis, forward).abs() * FpuF32(0x3fc0_0000);
    let f5 = if aligned.lt(one) { aligned } else { one };

    // The turn strength: clamp((|lean| - a) * b + f5, 0, 1).
    let l_a = rdf(c, gp.wrapping_sub(0x3b48));
    let l_b = rdf(c, gp.wrapping_sub(0x3b44));
    let raw = (fx_f(c, fx, |d| d.edge_lean).abs() - l_a) * l_b + f5;
    let turn_strength = if zero.le(raw) { raw.min(one) } else { zero };

    // The edge strength: max((|owner[0x214]| - c) * 3, |owner[0x274]| - d).
    let l_c = rdf(c, gp.wrapping_sub(0x3b40));
    let e_a = (FpuF32::from_f32(read_rider(c, rider, |r| r.slewed[3].cur)).abs() - l_c)
        * FpuF32(0x4040_0000);
    let l_d = rdf(c, gp.wrapping_sub(0x3b3c));
    let e_b = FpuF32::from_f32(read_rider(c, rider, |r| r.slewed[11].cur)).abs() - l_d;
    let edge = if e_a.le(e_b) { e_b } else { e_a };

    // The spawn chance: strength * clamp((speed - lo) / span, 0, top).
    let turn = edge.lt(turn_strength);
    let speed = fx_f(c, fx, |d| d.speed);
    let (lo, span, top) = if turn {
        (0x3b38, 0x3b34, 0x3b30)
    } else {
        (0x3b2c, 0x3b28, 0x3b24)
    };
    let lo = rdf(c, gp.wrapping_sub(lo));
    let span = rdf(c, gp.wrapping_sub(span));
    let ramp_raw = (speed - lo).div(span);
    let top = rdf(c, gp.wrapping_sub(top));
    let ramp = if zero.le(ramp_raw) {
        ramp_raw.min(top)
    } else {
        zero
    };
    let spawn_chance = if turn {
        turn_strength * ramp
    } else {
        edge * ramp
    };

    // The spray direction: side x up, flipped for a negative lean.
    let side = fx_q(c, fx, |d| d.board_forward);
    let up = rider_vec(c, rider, |r| r.ground_normal);
    let cross = vu_cross(side, up);
    let dirv = if fx_f(c, fx, |d| d.edge_lean).lt(zero) {
        vscale(cross, VuF32(0xbf80_0000))
    } else {
        cross
    };

    for (k, index) in indices.into_iter().enumerate() {
        // pos = spray position + the scatter offset; roll the spawn flag.
        let start = fx_q(c, fx, |d| d.board_pos);
        let pos = scatter_emit_position_value(c, fx, start).pos;
        let r1 = lcg(lw32(c, state_at));
        c.bus.write32(state_at, r1);
        let chance = spawn_chance * FpuF32(chances[k]);
        let flag = (FpuF32(r1) - one).lt(chance) as u64;

        let vel = if turn {
            let cfg = fx_u(c, fx, |d| d.mp_surf_data);
            let has_trail = lw32(c, cfg.wrapping_add(CFG_TRAIL)) != 0;
            let rider = vbase(c, fx.wrapping_add(FX_OBJ));
            let mut trail = None;
            if has_trail {
                let owner = read_rider(c, rider, |r| r.rider_handler);
                let rec = owner.wrapping_add(BOARD_WAKE_FX);
                let count = read_board_wake_fx(c, rec, |w| w.num_wake_lines);
                if count > 0 {
                    trail = Some(rec);
                }
            }
            match trail {
                Some(rec) => trail_velocity(c, gp, fx, dirv, r1, cfg, rec),
                None => point_velocity(c, fx, dirv, index)?,
            }
        } else {
            edge_velocity(c, gp, fx, r1)?
        };

        wrq(c, base.wrapping_add(CARVE_POS_AT), pos);
        wrq(c, base.wrapping_add(CARVE_VEL_AT), vel);
        let emitters = fx_u(c, fx, |d| d.emitters);
        c.f[12] = c.bus.read32(gp.wrapping_sub(0x3b04));
        c.peek_span(fx.wrapping_add(FX_COLOUR), 0x10, |c| {
            call_full(
                c,
                DYNAMIC_EMITTER_SPAWN_AT,
                [
                    sx(emitters.wrapping_add(index.wrapping_mul(EMITTER_STRIDE))),
                    sx(base.wrapping_add(CARVE_POS_AT)),
                    sx(base.wrapping_add(CARVE_VEL_AT)),
                    sx(fx.wrapping_add(FX_COLOUR)),
                    flag,
                    0,
                    0,
                    0,
                ],
            )
        })?;
    }
    Ok(())
}

/// The trail velocity (0x2e0a10): the newest board-trail point scaled to a random length between
/// `cfg+0x7c` and `cfg+0x80`, plus the spray direction scaled by the point's length, that length
/// and a random factor, plus the side vector scaled by a random factor and the point's length,
/// plus the up vector scaled by the point's length. `r1` is the spawn roll's draw (the GP random
/// state on entry); this takes the next three.
fn trail_velocity(c: &mut Cpu, gp: u32, fx: u32, dirv: V4, r1: u32, cfg: u32, rec: u32) -> V4 {
    let one = FpuF32::ONE;
    let state_at = gp.wrapping_add(GP_RANDOM_STATE);
    let f5 = rdf(c, gp.wrapping_sub(0x3b10));
    let f6 = rdf(c, gp.wrapping_sub(0x3b0c));
    let f24 = rdf(c, gp.wrapping_sub(0x3b1c));
    let f29 = rdf(c, gp.wrapping_sub(0x3b18));
    let f30 = rdf(c, gp.wrapping_sub(0x3b20));
    let (base_index, base_ptr, head) = read_board_wake_fx(c, rec, |w| {
        (
            w.current_wake_line as u32,
            w.wake_lines,
            w.wake_line_segs as u32,
        )
    });
    let r2 = lcg(r1);
    let r3 = lcg(r2);

    // The newest point and its length (the old VU0 dot/sqrt sequence): `lines[cur].vel[segs - 1]`.
    let (row, seg) = (base_index as usize, (head as usize).wrapping_sub(1));
    let point = read_wake_lines(c, base_ptr, |w| {
        let line = w
            .lines
            .get(row)
            .unwrap_or_else(|| panic!("trail_velocity: wake line {row} of {WAKE_LINES}"));
        let q = line
            .vel
            .get(seg)
            .unwrap_or_else(|| panic!("trail_velocity: wake segment {seg} of 5"));
        q.map(|v| VuF32(v.to_bits()))
    });
    let dot = vu_dot(point, point);
    let len = FpuF32(VuF32::sqrt(VuF32(dot.0)).0);

    let lo = rdf(c, cfg.wrapping_add(CFG_LEN_LO));
    let hi = rdf(c, cfg.wrapping_add(CFG_LEN_HI));
    let target = lo + (hi - lo) * (FpuF32(r2) - one);
    let f1 = (FpuF32(r3) - one) * f24 + f30;
    let along = vscale_f(point, target);
    let thrown = vscale_f(vscale_f(vscale_f(dirv, len), target), f1);
    let vel0 = vadd(along, thrown);

    let r4 = lcg(r3);
    c.bus.write32(state_at, r4);
    let side_scale = ((FpuF32(r4) - one) * f5 + f29) * len;
    let side = vscale_f(fx_q(c, fx, |d| d.board_forward), side_scale);
    let rider = vbase(c, fx.wrapping_add(FX_OBJ));
    let up = vscale_f(rider_vec(c, rider, |r| r.ground_normal), len * f6);
    vadd(vel0, vadd(side, up))
}

/// The trail-point velocity (0x2e0af4): the rider's trail point (virtual call on
/// `rider + 0x6c0`) and up vector scaled by the emitter's curve record
/// (`curves + index * 0xe8`: `+0xd8`, `+0xdc`, `+0xe0` (also by `fx+0xbc`)), plus the spray
/// direction scaled by `|lean|`, the record's `+0xe4` and `fx+0xbc`.
fn point_velocity(c: &mut Cpu, fx: u32, dirv: V4, index: u32) -> R<V4> {
    let point = rider_trail_point(c, fx)?;
    let curves = fx_u(c, fx, |d| d.spray_data);
    let rec = curves.wrapping_add(index.wrapping_mul(CURVE_STRIDE));
    let d8 = VuF32(lw32(c, rec.wrapping_add(CURVE_D8)));
    let trail = vscale(point, d8);
    let rider = vbase(c, fx.wrapping_add(FX_OBJ));
    let up = rider_vec(c, rider, |r| r.ground_normal);
    let dc = VuF32(lw32(c, rec.wrapping_add(CURVE_DC)));
    let sum1 = vadd(trail, vscale(up, dc));
    let e0 = VuF32(lw32(c, rec.wrapping_add(CURVE_E0)));
    let scale = VuF32(fx_f(c, fx, |d| d.abs_speed).0);
    let up_fast = vscale(vscale(up, e0), scale);
    let sum2 = vadd(sum1, up_fast);
    let lean = fx_f(c, fx, |d| d.edge_lean).abs();
    let dir_lean = vscale_f(dirv, lean);
    let e4 = VuF32(lw32(c, rec.wrapping_add(CURVE_E4)));
    let scale = VuF32(fx_f(c, fx, |d| d.abs_speed).0);
    let dir_part = vscale(vscale(dir_lean, e4), scale);
    Ok(vadd(sum2, dir_part))
}

/// The edge velocity (0x2e0c88): a random spread `(rand*400 - 200, rand*400 - 200, rand*200, 1)`,
/// the trail point scaled by `gp-0x3b1c` plus the up vector scaled by `gp-0x3b14` and by
/// `min(speed / gp-0x3b08, 1)`, plus the spread times that ramp. `r1` is the spawn roll's draw
/// (the GP random state on entry); this takes the next three.
fn edge_velocity(c: &mut Cpu, gp: u32, fx: u32, r1: u32) -> R<V4> {
    let one = FpuF32::ONE;
    let state_at = gp.wrapping_add(GP_RANDOM_STATE);
    let f24 = rdf(c, gp.wrapping_sub(0x3b1c));
    let f25 = rdf(c, gp.wrapping_sub(0x3b14));
    let speed = fx_f(c, fx, |d| d.speed);
    let limit = rdf(c, gp.wrapping_sub(0x3b08));
    let ratio = speed.div(limit);
    let r2 = lcg(r1);
    let r3 = lcg(r2);
    let r4 = lcg(r3);
    c.bus.write32(state_at, r4);
    let k400 = FpuF32(0x43c8_0000);
    let km200 = FpuF32(0xc348_0000);
    let spread = [
        VuF32(((FpuF32(r2) - one) * k400 + km200).0),
        VuF32(((FpuF32(r3) - one) * k400 + km200).0),
        VuF32(((FpuF32(r4) - one) * FpuF32(0x4348_0000)).0),
        VuF32::ONE,
    ];
    let ramp = if ratio.le(one) { ratio } else { one };

    let point = rider_trail_point(c, fx)?;
    let trail = vscale_f(point, f24);
    let rider = vbase(c, fx.wrapping_add(FX_OBJ));
    let up = vscale_f(
        vscale_f(rider_vec(c, rider, |r| r.ground_normal), f25),
        ramp,
    );
    Ok(vadd(vadd(trail, up), vscale_f(spread, ramp)))
}

// --- Adapters. ---------------------------------------------------------------------------------

pub fn a_dynamic_spray_fx_update_emitter1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_spray_fx_update_emitter1(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Authored adapters, installed by tests only (address, adapter, name); the orchestrator moves
/// them to `TYPED` after the boundary test passes.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002e_02b8,
    a_dynamic_spray_fx_update_emitter1,
    "cDynamicSprayFX_UpdateEmitter1",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const FX_EMITTERS: u32 = 0x28;
    const FX_CURVES: u32 = 0x2c;
    const FX_SIDE: u32 = 0x50;
    const FX_ENABLED: u32 = 0xb0;
    const FX_LEAN: u32 = 0xb4;
    const FX_SPEED: u32 = 0xb8;
    const FX_VEL_SCALE: u32 = 0xbc;
    const FX_FORWARD: u32 = 0xc0;
    const FX_CFG: u32 = 0xd0;
    const FX_MODE: u32 = 0xd4;
    const FX_IMPACT: u32 = 0xe0;
    const FX_BURST_POS: u32 = 0xf0;
    const FX_BURST_DIR: u32 = 0x100;
    const FX_NO_BURST: u32 = 0x114;
    /// The board trail record (`owner+0x77c -> +0x3b0`, count at `+0x3b4`).
    const TRAIL_REC: u32 = 0x3b0;
    const TRAIL_BASE_INDEX: u32 = 0x8;
    const TRAIL_BASE: u32 = 0xc;
    const TRAIL_HEAD: u32 = 0xb4;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, put_vec, store32};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_game_base::vbase::VbPtr;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `boardwakefx_13`).
    const GATE: u32 = DATA + 0x3e50;
    const MAGIC: u32 = 0x5e27_001d;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const FX: u32 = F + 0x2_0000;
    // `cRider` offsets the fixtures write raw.
    const RIDER_VEL: u32 = 0x1e0;
    const RIDER_EDGE_A: u32 = 0x214;
    const RIDER_EDGE_B: u32 = 0x274;
    const RIDER_UP: u32 = 0x370;
    const RIDER_AXIS: u32 = 0x3b0;
    const RIDER_TRAIL_OWNER: u32 = 0x77c;

    const OBJ: u32 = F + 0x2_1000;
    const NEW_OBJ: u32 = F + 0x2_2000;
    const CFG: u32 = F + 0x2_3000;
    const CURVE: u32 = F + 0x2_4000;
    const NEW_CURVE: u32 = F + 0x2_5000;
    const EM: u32 = F + 0x2_6000;
    const VT: u32 = F + 0x2_7000;
    const OWNER: u32 = F + 0x2_8000;
    const TRAILBUF: u32 = F + 0x2_9000;
    const TRAILV: u32 = F + 0x2_a000;
    const CTL: u32 = F + 0x2_b000;
    const LOG: u32 = F + 0x2_b100;
    const CTL_RET: u32 = 0x00;
    const CTL_SPAWN_UNWIND_AT: u32 = 0x08;
    const CTL_VEL_UNWIND_AT: u32 = 0x0c;
    const CTL_SPAWNS: u32 = 0x10;
    const CTL_VELS: u32 = 0x14;
    /// Nonzero: the trail getter answers the calling rider's own velocity (`rider + 0x1e0`, the
    /// typed field) instead of `TRAILV`.
    const CTL_OWN_VEL: u32 = 0x18;
    const GET_VELOCITY: u32 = 0x0014_0910;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn uf(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        let u = r.next_u32() as f32 / u32::MAX as f32;
        (lo + (hi - lo) * u).to_bits()
    }

    fn put_uvec(c: &mut Cpu, r: &mut Rng, a: u32, lo: f32, hi: f32) {
        let v = [uf(r, lo, hi), uf(r, lo, hi), uf(r, lo, hi), uf(r, lo, hi)];
        put_vec(c, a, v);
    }

    /// `DynamicEmitter_SpawnAt`: journals the lanes and the three vectors it is lent per call
    /// (call `n` at `LOG + 0x80 * n`), answers `CTL_RET`, or unwinds at call `CTL_SPAWN_UNWIND_AT`.
    fn fake_spawn_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spawn_at),
                ssx3_ee::s12::f_003717c0__generated,
            );
        }
        let n = c.bus.read32(CTL + CTL_SPAWNS);
        put32(c, CTL + CTL_SPAWNS, n + 1);
        let at = LOG + 0x80 * n.min(3);
        c.bus.write64(at, c.g[A0][0]);
        c.bus.write64(at + 0x08, c.g[T0][0]);
        c.bus.write32(at + 0x10, c.f[12]);
        for (r, off) in [(A1, 0x20u32), (A2, 0x30), (A3, 0x40)] {
            let ptr = c.g[r][0] as u32;
            for w in 0..4u32 {
                let v = if ptr == 0 {
                    0
                } else {
                    c.bus.read32(ptr.wrapping_add(4 * w))
                };
                c.bus.write32(at + off + 4 * w, v);
            }
        }
        c.g[V0][0] = c.bus.read64(CTL + CTL_RET);
        if c.bus.read32(CTL + CTL_SPAWN_UNWIND_AT) == n + 1 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// The rider's trail getter: answers `TRAILV` (or, with `CTL_OWN_VEL`, the calling rider's
    /// velocity) and rewrites the curve pointer, the rider and the velocity scale, which the typed
    /// body must re-read after the call.
    fn fake_get_velocity(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_velocity),
                ssx3_ee::s01::f_00140910__generated,
            );
        }
        let n = c.bus.read32(CTL + CTL_VELS);
        put32(c, CTL + CTL_VELS, n + 1);
        c.bus.write64(LOG + 0x200 + 8 * n.min(7), c.g[A0][0]);
        put32(
            c,
            FX + FX_CURVES,
            if n % 2 == 0 { NEW_CURVE } else { CURVE },
        );
        // The `_vb$6cRider` word may be adopted.
        store32(c, FX + FX_OBJ, if n % 2 == 0 { NEW_OBJ } else { OBJ });
        put32(c, FX + FX_VEL_SCALE, (0x3f00_0000u32 + 0x1_0000 * n) ^ 4);
        // The calling rider, from `this = rider + 0x6c0 + delta`.
        let delta = c.bus.read16(VT + VT_TRAIL_POINT) as i16 as i32 as u32;
        let rider = (c.g[A0][0] as u32)
            .wrapping_sub(delta)
            .wrapping_sub(RIDER_VTABLE);
        c.g[V0][0] = sx(if c.bus.read32(CTL + CTL_OWN_VEL) != 0 {
            rider + RIDER_VEL
        } else {
            TRAILV
        });
        if c.bus.read32(CTL + CTL_VEL_UNWIND_AT) == n + 1 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// The real scatter, folded: its calls and its subtree stay out of the old side's trace.
    fn fake_scatter_fold(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_scatter_fold),
                ssx3_ee::s09::f_002de398__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s09::f_002de398__generated)
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003717C0),
            fake_spawn_at,
            prev_cell(fake_spawn_at),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00140910),
            fake_get_velocity,
            prev_cell(fake_get_velocity),
        );
        hook(
            addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DE398),
            fake_scatter_fold,
            prev_cell(fake_scatter_fold),
        );
        put32(c, GATE, MAGIC);
    }

    fn old_emitter1(c: &mut Cpu) {
        ssx3_ee::s09::f_002e02b8__generated(c);
    }

    fn new_emitter1(c: &mut Cpu) {
        a_dynamic_spray_fx_update_emitter1(c);
    }

    // cDynamicSprayFX_UpdateEmitter1. Branches (by seed): the landing burst (impact above 55.6,
    // `NO_BURST` clear) in mode 2 (jittered position) and not, with `cfg+0x64` set and clear,
    // speed ratios above and below one; a burst blocked by `NO_BURST`; spray disabled and no
    // carve configuration (both idle paths); the carve spray with the turn strength winning
    // (the trail velocity when the owner's trail has points and `cfg+0x78` is set, the trail
    // point velocity otherwise) and with the edge strength winning (the edge velocity), the speed
    // ramp below zero / in range / above its top, both lean signs (direction flip), both emitters'
    // spawn rolls, positive and negative v-table deltas, a getter that unwinds, a spawn that
    // unwinds (first and second call), post-getter mutation of the curve table, the rider and the
    // velocity scale; the two emitter indices are distinct and equal, high words in `fx`.
    #[test]
    fn dynamic_spray_fx_update_emitter1_boundary() {
        fakes::boundary(old_emitter1, new_emitter1, 384, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002e_02b8, 0);
            c.pc = 0x002e_02b8;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            let gp = GAME_GP;
            for a in 0..0x80u32 {
                put32(c, CTL + 4 * a, 0);
                put32(c, LOG + 4 * a, 0);
            }
            put64(c, CTL + CTL_RET, full64(&mut r));
            put32(
                c,
                CTL + CTL_SPAWN_UNWIND_AT,
                if seed % 19 == 0 {
                    1 + (seed / 19) % 2
                } else {
                    0
                },
            );
            put32(
                c,
                CTL + CTL_VEL_UNWIND_AT,
                if seed % 23 == 0 {
                    1 + (seed / 23) % 2
                } else {
                    0
                },
            );
            // A third of the seeds: the getter answers the rider's own (typed) velocity.
            put32(c, CTL + CTL_OWN_VEL, ((seed / 3) % 3 == 1) as u32);
            fill(c, &mut r, FX, 0x200 / 4);
            fill(c, &mut r, OBJ, 0x900 / 4);
            fill(c, &mut r, NEW_OBJ, 0x900 / 4);
            fill(c, &mut r, CFG, 0x100 / 4);
            fill(c, &mut r, CURVE, 0x1000 / 4);
            fill(c, &mut r, NEW_CURVE, 0x1000 / 4);
            fill(c, &mut r, EM, 0x1000 / 4);
            fill(c, &mut r, OWNER, 0x500 / 4);
            fill(c, &mut r, TRAILBUF, 0x1000 / 4);
            put_uvec(c, &mut r, TRAILV, -50.0, 50.0);

            let kind = seed % 12;
            // The emitter indices (a distinct pair, or the same emitter twice).
            let i0 = r.next_u32() % 5;
            let i1 = if seed % 9 == 0 {
                i0
            } else {
                5 + r.next_u32() % 4
            };
            put32(c, 0x004a_3b10, i0);
            put32(c, 0x004a_3b14, i1);

            // Curve records.
            for base in [CURVE, NEW_CURVE] {
                for i in 0..10u32 {
                    for off in [CURVE_D8, CURVE_DC, CURVE_E0, CURVE_E4] {
                        put32(c, base + i * CURVE_STRIDE + off, uf(&mut r, -3.0, 3.0));
                    }
                }
            }
            // The rider(s).
            for base in [OBJ, NEW_OBJ] {
                put_uvec(c, &mut r, base + RIDER_UP, -2.0, 2.0);
                put_uvec(c, &mut r, base + RIDER_AXIS, -1.0, 1.0);
                put_uvec(c, &mut r, base + RIDER_VEL, -20.0, 20.0);
                // The edge strength: small (turn wins) or large (edge wins).
                let big = matches!(kind, 6 | 7 | 8 | 9);
                put32(
                    c,
                    base + RIDER_EDGE_A,
                    uf(
                        &mut r,
                        if big { 1.0 } else { -0.1 },
                        if big { 3.0 } else { 0.3 },
                    ),
                );
                put32(c, base + RIDER_EDGE_B, uf(&mut r, -1.0, 1.0));
                put32(c, base + RIDER_VTABLE, VT);
                put32(c, base + RIDER_TRAIL_OWNER, OWNER);
            }
            let delta: i16 = if seed % 5 == 0 { -0x700 } else { -0x6c0 };
            c.bus.write16(VT + VT_TRAIL_POINT, delta as u16);
            put32(c, VT + VT_TRAIL_POINT + 4, GET_VELOCITY);
            // The owner's trail record: points present (count > 0) or not.
            let count: i32 = if seed % 4 == 0 {
                0
            } else {
                1 + (r.next_u32() % 6) as i32
            };
            put32(c, OWNER + TRAIL_REC + 4, count as u32);
            put32(c, OWNER + TRAIL_REC + TRAIL_BASE_INDEX, r.next_u32() % 4);
            put32(c, OWNER + TRAIL_REC + TRAIL_BASE, TRAILBUF);
            // A real wake has at most five segments per line (`vel` is five rows).
            put32(c, OWNER + TRAIL_REC + TRAIL_HEAD, 1 + r.next_u32() % 5);

            // The spray object.
            put32(c, FX + FX_OBJ, OBJ);
            put32(c, FX + FX_EMITTERS, EM);
            put32(c, FX + FX_CURVES, CURVE);
            put32(c, FX + FX_CFG, CFG);
            put32(c, FX + FX_ENABLED, (kind != 2) as u32 * 3);
            put32(
                c,
                FX + FX_MODE,
                if seed % 2 == 0 { 2 } else { r.next_u32() % 4 },
            );
            put32(c, FX + FX_NO_BURST, (kind == 1) as u32 * 5);
            let impact = if kind <= 1 { 100.0f32 } else { 10.0 };
            put32(c, FX + FX_IMPACT, impact.to_bits());
            put32(c, FX + FX_SPEED, uf(&mut r, 0.0, 2500.0));
            put32(c, FX + FX_VEL_SCALE, uf(&mut r, 0.0, 2.0));
            put32(c, FX + FX_LEAN, uf(&mut r, -2.0, 2.0));
            for off in [
                FX_SIDE,
                FX_POS,
                FX_COLOUR,
                FX_FORWARD,
                FX_BURST_POS,
                FX_BURST_DIR,
            ] {
                put_uvec(c, &mut r, FX + off, -2.0, 2.0);
            }
            put_uvec(c, &mut r, FX + 0x40, -2.0, 2.0);
            put32(c, FX + 0x12c, uf(&mut r, -1.0, 1.0));
            // The config: carve chances (zero for the no-carve kind), trail, full flag, lengths.
            let chance = |r: &mut Rng| {
                if kind == 3 {
                    0.0f32.to_bits()
                } else {
                    uf(r, 0.02, 1.0)
                }
            };
            put32(c, CFG + CFG_CHANCE_A, chance(&mut r));
            put32(c, CFG + CFG_CHANCE_B, chance(&mut r));
            put32(c, CFG + CFG_FULL, (seed % 3 == 0) as u32);
            put32(c, CFG + CFG_TRAIL, (seed % 7 != 0) as u32 * 9);
            put32(c, CFG + CFG_LEN_LO, uf(&mut r, 0.5, 1.5));
            put32(c, CFG + CFG_LEN_HI, uf(&mut r, 1.5, 3.0));

            put32(c, gp.wrapping_add(GP_RANDOM_STATE), r.next_u32());
            for (off, v) in [
                (0x3b60u32, 55.6f32),
                (0x3b5c, 2.52),
                (0x3b58, 833.3),
                (0x3b54, 0.4),
                (0x3b50, 1.0 / 60.0),
                (0x3b4c, 0.01),
                (0x3b48, 0.2),
                (0x3b44, 0.8),
                (0x3b40, 0.2),
                (0x3b3c, 0.4),
                (0x3b38, 555.6),
                (0x3b34, 1944.4),
                (0x3b30, 1.2),
                (0x3b2c, 416.7),
                (0x3b28, 833.3),
                (0x3b24, 1.2),
                (0x3b20, 2.0),
                (0x3b1c, 1100.0),
                (0x3b18, 1.0),
                (0x3b14, 300.0),
                (0x3b10, 3.0),
                (0x3b0c, 0.5),
                (0x3b08, 1250.0),
                (0x3b04, 1.0 / 50.0),
                (0x3b00, 1.0 / 40.0),
            ] {
                put32(c, gp.wrapping_sub(off), v.to_bits());
            }
            // The turn-strength inputs: a forward vector aligned with the rider axis on some seeds.
            if seed % 3 == 1 {
                put_vec(c, FX + FX_FORWARD, [1.0f32.to_bits(), 0, 0, 0]);
                put_vec(c, OBJ + RIDER_AXIS, [0.9f32.to_bits(), 0, 0, 0]);
                put_vec(c, NEW_OBJ + RIDER_AXIS, [0.9f32.to_bits(), 0, 0, 0]);
            }
            c.g[A0][0] = (full64(&mut r) & 0xffff_ffff_0000_0000) | FX as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            arm(c);
            // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
            if (seed / 2) % 2 == 1 {
                adopt_stale::<VbPtr>(c, FX + FX_OBJ);
            }
        });
    }
}
