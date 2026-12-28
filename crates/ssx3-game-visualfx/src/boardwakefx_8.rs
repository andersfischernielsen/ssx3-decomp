//! `boardwakefx_8` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardwakefx-8`): the snow-box update and the carve-spray emitter-7 update
//! from `src/visualfx/boardwakefx.cpp`.
//!
//! The carve-spray effect is the typed `cDynamicSprayFX` part, its `_vb$6cRider` word (`+0`)
//! through `vbase`, the rider the typed rider; the velocity the getter answers is the typed
//! `Rider::velocity` when it is `&rider.velocity` (a window otherwise). The snow box, weather
//! record, the rider's `cBeing` vtable word (`+0x6c0`), configuration, curve table and globals stay
//! in guest RAM at their real addresses and layouts, reached through the named offsets below. Calls into code that is still register-level go through `call_full`
//! (`call_ptr`) by address with whole 64-bit argument lanes: the rider velocity getter is the
//! real `Rider_GetVelocity` v-table slot at `rider+0x6c0` slot `+0x10` (`{i16 delta; i16; u32 fn}`
//! at `vt+0x10..vt+0x17`, signed delta applied to `rider+0x6c0`), and the emitter update is
//! `DynamicEmitter_SpawnAt` (0x003717c0). In the spawn path the position at `frame+0` and the
//! final velocity at `frame+0x60` are typed-filled and lent to the single spawn call (the colour
//! pointer is `fx+0x90`); the old `0x150`-byte frame is kept as a `with_stack` bridge so the
//! lent pointers stay inside its lifetime. The idle path passes `fx+0xa0` and no frame buffer.
//!
//! Floats use [`FpuF32`] in the old operation order wherever a comparison or guest value is
//! produced, and VU operations use [`VuF32`] in the old operation order (dot product FMAC
//! sequence, `opmula`/`opmsub` cross product, lane-wise multiply/add/sub). The spawn path's final
//! VF3-VF6 and ACC lanes are restored into the machine's VU0 before the spawn call; the initial
//! dot leftovers on the idle/early paths and the intermediate VU state before the velocity getter
//! are not reproduced. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers (apart from the one-call frame buffers), FPU/VU scratch leftovers other than the
//! spawn-path final lanes above, and stale argument lanes for callees that ignore them. Kernel
//! services: none.

use crate::abi::{arg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, Vec4, VuF32, lanes, vu0_scratch};
use crate::snowstate::SnowBox;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{DynamicSprayFx, read_dynamic_spray_fx};
use ssx3_game_base::race::{Rider, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const DYNAMIC_EMITTER_SPAWN_AT: u32 = 0x0037_17c0;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `sWakeRec_5DA0`: `float f[8]; Vec4 c0, c1;`.
const REC_DENSITY0: u32 = 0x00;
const REC_SPEED0: u32 = 0x04;
const REC_DENSITY1: u32 = 0x08;
const REC_SPEED1: u32 = 0x0c;
const REC_F4: u32 = 0x10;
const REC_HEADING: u32 = 0x14;
const REC_RANDOMNESS: u32 = 0x18;
const REC_WIND: u32 = 0x1c;
const REC_C0: u32 = 0x20;
const REC_C1: u32 = 0x30;

/// Snow-box globals and literals: `gp+0x2a74` frame-rate object (`+0x10` rate),
/// `gp+0xa0c` the random seed word, `gp-0x3a18`/`gp-0x3a14` heading factors.
const SB_GP_RATE_OBJ: u32 = 0x2a74;
const SB_GP_SEED: u32 = 0xa0c;
const SB_RATE_OBJ_RATE: u32 = 0x10;
/// `D_004FF160`: the global wind vector.
const WIND: u32 = 0x004f_f160;
/// `D_00504FB8`: the 512-entry sine table (cos at +0x80 entries).
const SIN_TABLE: u32 = 0x0050_4fb8;
const LCG_MUL: u32 = 0x0001_8fcd;
const LCG_ADD: u32 = 0x00e9_507c;
const MANTISSA: u32 = 0x007f_ffff;
const ONE_BITS: u32 = 0x3f80_0000;
/// `gp - 0x3a18`/`gp - 0x3a14` heading factors.
const SB_HEADING_K1_OFF: u32 = 0x3a18;
const SB_HEADING_K2_OFF: u32 = 0x3a14;

/// `cDynamicSprayFX` fields used by emitter 7: the part's `_vb$6cRider` word (`vbase`).
const FX_OBJ: u32 = 0x00;
const FX_COLOR: u32 = 0x90;
const FX_POS: u32 = 0xa0;
/// A surface row of the cache (`tSurfData`).
const SURF_ROW: u32 = 0xb0;
/// Emitter slot 7 offset in the emitter block.
const EMITTER7_OFFSET: u32 = 0xe70;

/// Rider v-table reached from the carve spray.
const RIDER_VTABLE_6C0: u32 = 0x6c0;
/// Slot 2 (`GetVelocity`) of the rider v-table at `rider+0x6c0`.
const RIDER_VT_SLOT_VELOCITY: u32 = 0x10;
/// `cRider::mVelocity` (`Rider::velocity`): what the velocity getter answers in the game.
const RIDER_VELOCITY: u32 = 0x1e0;

/// Spray configuration fields.
const CFG_ENABLED: u32 = 0x50;
const CFG_THROW_SCALE: u32 = 0x54;

/// Curve table offsets: velocity, direction, speed-scaled direction weights.
const CURVE_730: u32 = 0x730;
const CURVE_734: u32 = 0x734;
const CURVE_738: u32 = 0x738;

/// gp-relative random seed and float literals used by emitter 7.
const SPRAY_GP_SEED: u32 = 0xa0c;
const GP_RAMP_LO: u32 = 0x3a90;
const GP_RAMP_RANGE: u32 = 0x3a8c;
const GP_LEAN_BIAS: u32 = 0x3a88;
const GP_RAND_SCALE: u32 = 0x3a84;
const GP_TURN_LIMIT: u32 = 0x3a80;
const GP_DT_POS: u32 = 0x3a7c;
const GP_W_SCALE: u32 = 0x3a78;
const GP_DT_SPAWN: u32 = 0x3a74;
const GP_DT_IDLE: u32 = 0x3a70;

/// Old emitter frame size (position at +0, final velocity at +0x60).
const EMITTER7_FRAME: u32 = 0x150;
const FRAME_POS: u32 = 0x00;
const FRAME_VEL: u32 = 0x60;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// A quadword (`lq`/`lqc2`; low four address bits ignored).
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

/// A word field of the spray part.
fn fx_u(c: &mut Cpu, fx: u32, field: fn(&DynamicSprayFx) -> u32) -> u32 {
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

/// A rider vector field as VU lanes.
#[inline]
fn rider_q(c: &mut Cpu, rider: u32, field: impl FnOnce(&Rider) -> [f32; 4]) -> V4 {
    lanes(read_rider(c, rider, field))
}

/// A quadword store (`sq`/`sqc2`; low four address bits ignored).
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

#[inline]
fn vscale_fpu(v: V4, s: FpuF32) -> V4 {
    vscale(v, VuF32(s.0))
}

#[inline]
fn vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

/// The old `vopmula`/`vopmsub` cross product with the w lane cleared (`sub` mask 1):
/// `a × b`, `w = 0`.
#[inline]
fn vu_cross(a: V4, b: V4) -> V4 {
    let x = VuF32::msub(a[1] * b[2], b[1], a[2]);
    let y = VuF32::msub(a[2] * b[0], b[2], a[0]);
    let z = VuF32::msub(a[0] * b[1], b[0], a[1]);
    [x, y, z, VuF32::ZERO]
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

/// A typed quad as lanes, and back.
fn q(words: [u32; 4]) -> V4 {
    [
        VuF32(words[0]),
        VuF32(words[1]),
        VuF32(words[2]),
        VuF32(words[3]),
    ]
}

fn qw(v: V4) -> [u32; 4] {
    [v[0].0, v[1].0, v[2].0, v[3].0]
}

/// One step of the snow/spray LCG seed: a float in [1, 2) as bits.
#[inline]
fn lcg_step(s: u32) -> u32 {
    (s.wrapping_mul(LCG_MUL).wrapping_add(LCG_ADD) & MANTISSA) | ONE_BITS
}

/// The FPU `fmodf`-style remainder: `q = v / s`, `(q - trunc(q)) * s`.
#[inline]
fn frac_times_fpu(v: FpuF32, s: FpuF32) -> FpuF32 {
    let q = v.div(s);
    let trunc = FpuF32::from_i32(q.to_i32());
    (q - trunc) * s
}

/// Wrap one coordinate into `(-size/2, size/2]`.
#[inline]
fn wrap_coord(v: FpuF32, half: FpuF32, size: FpuF32) -> FpuF32 {
    if half.lt(v) {
        frac_times_fpu(v, size) - size
    } else if v.lt(-half) {
        frac_times_fpu(v, size) + size
    } else {
        v
    }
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

// --- SnowBox_Update (0x002e4f50). --------------------------------------------------------------

/// `void SnowBox_Update(SnowBox* box, const sWakeRec_5DA0* rec)` (0x2e4f50): per-frame weather
/// flake-box update. Mode 0/1 copies the weather parameters (colour, density count, speed, and
/// mode 0's `f[4]`); the drift timer counts down by `1/rate` and when it expires picks a new
/// blended velocity (heading sine/cosine plus four LCG random draws) and period in [1,5), with
/// `SNAP` copying the new velocity to the previous one; the box offset then integrates the
/// blended velocity and the scaled wind, wraps each component into the box, and writes `w = 1`.
pub fn snow_box_update(c: &mut Cpu, this: u32, rec: u32) {
    // The weather record is a lent stack frame: read what both modes need once.
    let c0 = [
        rd_f32(c, rec.wrapping_add(REC_C0)),
        rd_f32(c, rec.wrapping_add(REC_C0 + 4)),
        rd_f32(c, rec.wrapping_add(REC_C0 + 8)),
        rd_f32(c, rec.wrapping_add(REC_C0 + 12)),
    ];
    let c1 = [
        rd_f32(c, rec.wrapping_add(REC_C1)),
        rd_f32(c, rec.wrapping_add(REC_C1 + 4)),
        rd_f32(c, rec.wrapping_add(REC_C1 + 8)),
        rd_f32(c, rec.wrapping_add(REC_C1 + 12)),
    ];
    let density0 = rd_f32(c, rec.wrapping_add(REC_DENSITY0));
    let speed0 = rd_f32(c, rec.wrapping_add(REC_SPEED0));
    let density1 = rd_f32(c, rec.wrapping_add(REC_DENSITY1));
    let speed1 = rd_f32(c, rec.wrapping_add(REC_SPEED1));
    let f4 = rd_f32(c, rec.wrapping_add(REC_F4));
    let rec_wind = rd_f32(c, rec.wrapping_add(REC_WIND));

    let gp = c.g[GP][0] as u32;
    let rate_obj = c.bus.read32(gp.wrapping_add(SB_GP_RATE_OBJ));
    let one = FpuF32::ONE;
    let rate_i = c.bus.read32(rate_obj.wrapping_add(SB_RATE_OBJ_RATE));
    let rate = FpuF32::from_i32(rate_i as i32);
    let dt = one.div(rate);

    // The mode's weather words and the drift timer, in one take of the box.
    let expired = {
        let b = c.object::<SnowBox>(this);
        if b.mode == 0 {
            let k = FpuF32(0x43fa_0000); // 500
            b.colour_x = c0[0].0;
            b.colour_yzw = [c0[1].0, c0[2].0, c0[3].0];
            b.flake_count = (density0 * k).to_i32();
            b.speed = (speed0 * k).0;
            b.param = f4.0;
        } else if b.mode == 1 {
            let k_count = FpuF32(0x40c0_0000); // 6
            let k_speed = FpuF32(0x437a_0000); // 250
            b.colour_x = c1[0].0;
            b.colour_yzw = [c1[1].0, c1[2].0, c1[3].0];
            b.flake_count = (density1 * k_count).to_i32();
            b.speed = (speed1 * k_speed).0;
        }
        let new_timer = FpuF32(b.timer) - dt;
        b.timer = new_timer.0;
        new_timer.lt(FpuF32::ZERO)
    };
    if expired {
        snow_box_new_drift(c, this, rec);
    }

    // The blend, wind and wrap over the values the drift left, taken once.
    let (period, timer, vel, prev, pos, box_wind, size) = {
        let b = c.object::<SnowBox>(this);
        (
            FpuF32(b.period),
            FpuF32(b.timer),
            q(b.vel),
            q(b.prev_vel),
            q(b.pos),
            FpuF32(b.wind_scale),
            FpuF32(b.size),
        )
    };
    let t = timer.div(period);
    let one_minus = FpuF32::ONE - t;
    let blend = vadd(vscale_fpu(vel, one_minus), vscale_fpu(prev, t));
    let delta = vscale_fpu(blend, dt);
    let pos1 = vadd(pos, delta);

    let wind = (box_wind * rec_wind) * dt;
    let wind_vec = rdq(c, WIND);
    let wind_scaled = vscale_fpu(wind_vec, wind);
    let pos2 = vadd(pos1, wind_scaled);

    let half = size * FpuF32(0x3f00_0000);
    let wx = wrap_coord(FpuF32(pos2[0].0), half, size);
    let wy = wrap_coord(FpuF32(pos2[1].0), half, size);
    let wz = wrap_coord(FpuF32(pos2[2].0), half, size);
    let out = [VuF32(wx.0), VuF32(wy.0), VuF32(wz.0), VuF32(FpuF32::ONE.0)];
    c.object::<SnowBox>(this).pos = qw(out);

    // The old VU sequence leaves VF3 = pos before the wind add, VF4 = scaled wind, VF5 = result.
    vu0_scratch::set_vf(c, 3, 0xf, vec4(pos1));
    vu0_scratch::set_vf(c, 4, 0xf, vec4(wind_scaled));
    vu0_scratch::set_vf(c, 5, 0xf, vec4(pos2));
}

/// The expired-timer block of [`snow_box_update`]: save the current velocity as the previous
/// one, draw a new velocity from the record heading and four LCG seeds blended with the random
/// range, pick a period in [1,5), and with `SNAP` copy the new velocity to the previous one.
fn snow_box_new_drift(c: &mut Cpu, this: u32, rec: u32) {
    let gp = c.g[GP][0] as u32;
    let seed_at = gp.wrapping_add(SB_GP_SEED);
    let seed0 = c.bus.read32(seed_at);
    // The box's drift words, taken once; the writes land at the end (no call
    // in between can see them).
    let (vel_words, speed, snap) = {
        let b = c.object::<SnowBox>(this);
        (b.vel, FpuF32(b.speed), b.armed)
    };
    let k1 = rd_f32(c, gp.wrapping_sub(SB_HEADING_K1_OFF));
    let r1 = lcg_step(seed0);
    let heading = rd_f32(c, rec.wrapping_add(REC_HEADING));
    c.bus.write32(seed_at, r1);
    let k2 = rd_f32(c, gp.wrapping_sub(SB_HEADING_K2_OFF));
    let randomness = rd_f32(c, rec.wrapping_add(REC_RANDOMNESS));
    let r1f = rd_f32(c, seed_at);
    let idx_f = (heading * k1) * k2;
    let idx = (idx_f.to_i32() as u32) & 0x1ff;
    let r2 = lcg_step(r1);
    c.bus.write32(seed_at, r2);
    let r2f = rd_f32(c, seed_at);
    let r3 = lcg_step(r2);
    c.bus.write32(seed_at, r3);
    let r3f = rd_f32(c, seed_at);
    let sin = rd_f32(c, SIN_TABLE.wrapping_add(idx * 4));
    let cos = rd_f32(c, SIN_TABLE.wrapping_add((idx + 0x80) * 4));

    let one = FpuF32::ONE;
    let neg_speed = -speed;
    let span = speed - neg_speed;
    let u1 = r1f - one;
    let u2 = r2f - one;
    let u3 = r3f - one;
    let x0 = neg_speed + span * u1;
    let y0 = neg_speed + span * u2;
    let span_z = span * u3;
    let z0 = neg_speed + span_z;
    let sin_s = speed * sin;
    let cos_s = speed * cos;
    let keep = one - randomness;
    let mix_x = randomness * x0;
    let mix_y = randomness * y0;
    let vx = (cos_s * keep) + mix_x;
    let vy = (sin_s * keep) + mix_y;
    let vz = randomness * z0;
    let new_vel = [VuF32(vx.0), VuF32(vy.0), VuF32(vz.0), VuF32::ZERO];
    let r4 = lcg_step(r3);
    c.bus.write32(seed_at, r4);
    let r4f = rd_f32(c, seed_at);
    let four = FpuF32(0x4080_0000);
    let period = ((r4f - one) * four) + one;
    {
        let b = c.object::<SnowBox>(this);
        b.prev_vel = vel_words;
        b.vel = qw(new_vel);
        b.timer = period.0;
        b.period = period.0;
        if snap != 0 {
            b.prev_vel = qw(new_vel);
            b.armed = 0;
        }
    }
}

// --- cDynamicSprayFX_UpdateEmitter7 (0x002e1a80). ----------------------------------------------

/// The idle path of [`dynamic_spray_fx_update_emitter7`]: keep emitter slot 7 alive at the
/// spray position with the idle time step.
fn emitter7_idle(c: &mut Cpu, gp: u32, em: u64, fx: u32) -> R<()> {
    let dt = rd_f32(c, gp.wrapping_sub(GP_DT_IDLE));
    c.f[12] = dt.0;
    // The spray position is read through the pointer.
    c.peek_span(fx.wrapping_add(FX_POS), 0x10, |c| {
        call_full(
            c,
            DYNAMIC_EMITTER_SPAWN_AT,
            [em, sx(fx.wrapping_add(FX_POS)), 0, 0, 0, 0, 0, 0],
        )
    })?;
    Ok(())
}

/// `void cDynamicSprayFX_UpdateEmitter7(cDynamicSprayFX* fx)` (0x2e1a80): the carve spray.
/// The spawn chance is `(|lean| + min(2|dir . side|, 1) - 0.1) * min((speed - lo)/range, 1)^2`;
/// a random draw in [0, 0.4) below it, while the spray is active, its config enabled and the
/// absolute turn rate below the limit, spawns one particle in slot 7: the trail-point velocity
/// from the rider's `GetVelocity` v-table slot, the edge normal/up/side offsets and the thrown
/// velocity are combined in the old VU operation order and passed to `DynamicEmitter_SpawnAt`
/// with `(emitter, &pos, &vel, &colour, 1, 1/60)`; otherwise slot 7 is kept alive at the spray
/// position with no frame vectors.
pub fn dynamic_spray_fx_update_emitter7(c: &mut Cpu, fx: u32) -> R<()> {
    // The emitter reads the rider's surface row it keeps (`fx + 0xd0`), inside the typed
    // surface cache.
    let cfg = fx_u(c, fx, |d| d.mp_surf_data);
    c.peek_span(cfg, SURF_ROW, |c| update_emitter7(c, fx))
}

fn update_emitter7(c: &mut Cpu, fx: u32) -> R<()> {
    with_stack(c, EMITTER7_FRAME, |c, base| -> R<()> {
        let gp = c.g[GP][0] as u32;
        let obj_entry = vbase(c, fx.wrapping_add(FX_OBJ));
        let side_axis = rider_q(c, obj_entry, |r| r.ground_side);
        let dir = fx_q(c, fx, |d| d.velocity_dir);
        let dot = vu_dot(side_axis, dir);
        let em_raw = fx_u(c, fx, |d| d.emitters);
        let em = sx(em_raw.wrapping_add(EMITTER7_OFFSET));
        let abs_dot = FpuF32(dot.0 & 0x7fff_ffff);
        let d = abs_dot + abs_dot;
        let k = if d.le(FpuF32::ONE) { d } else { FpuF32::ONE };

        let lo = rd_f32(c, gp.wrapping_sub(GP_RAMP_LO));
        let speed_ramp = fx_f(c, fx, |d| d.speed);
        let range = rd_f32(c, gp.wrapping_sub(GP_RAMP_RANGE));
        let s = (speed_ramp - lo).div(range);
        let lean = FpuF32::from_f32(read_rider(c, obj_entry, |r| r.slewed[0].cur));
        let ak = FpuF32(k.0 & 0x7fff_ffff);
        let bias = rd_f32(c, gp.wrapping_sub(GP_LEAN_BIAS));
        let t_lean = (FpuF32(lean.0 & 0x7fff_ffff) + ak) - bias;
        let m = if s.lt(FpuF32::ONE) { s } else { FpuF32::ONE };
        let m2 = m * m;
        let threshold = t_lean * m2;

        let seed_at = gp.wrapping_add(SPRAY_GP_SEED);
        let seed0 = c.bus.read32(seed_at);
        let active = fx_u(c, fx, |d| d.mb_spray_on as u32);
        let rand_scale = rd_f32(c, gp.wrapping_sub(GP_RAND_SCALE));
        let r1 = lcg_step(seed0);
        c.bus.write32(seed_at, r1);
        let r1f = rd_f32(c, seed_at);
        let rand0 = (r1f - FpuF32::ONE) * rand_scale;
        if active == 0 {
            return emitter7_idle(c, gp, em, fx);
        }
        if !rand0.le(threshold) {
            return emitter7_idle(c, gp, em, fx);
        }
        let cfg = fx_u(c, fx, |d| d.mp_surf_data);
        if c.bus.read32(cfg.wrapping_add(CFG_ENABLED)) == 0 {
            return emitter7_idle(c, gp, em, fx);
        }
        let turn = fx_f(c, fx, |d| d.lean_side);
        let turn_limit = rd_f32(c, gp.wrapping_sub(GP_TURN_LIMIT));
        let abs_turn = FpuF32(turn.0 & 0x7fff_ffff);
        if !abs_turn.lt(turn_limit) {
            return emitter7_idle(c, gp, em, fx);
        }

        // The spawn path: time step for the position offset, then the spawn time step.
        let dt_pos = rd_f32(c, gp.wrapping_sub(GP_DT_POS));
        let half = FpuF32(0x3f00_0000);
        let three = FpuF32(0x4040_0000);
        let zero = FpuF32::ZERO;
        let pos0 = fx_q(c, fx, |d| d.board_pos);
        wrq(c, base.wrapping_add(FRAME_POS), pos0);
        let throw_scale = rd_f32(c, cfg.wrapping_add(CFG_THROW_SCALE));
        let rnext = lcg_step(r1);
        c.bus.write32(seed_at, rnext);
        let rnext_f = rd_f32(c, seed_at);
        let u = (rnext_f - FpuF32::ONE) + half;
        let u_throw = u * throw_scale;
        let up_entry = rider_q(c, obj_entry, |r| r.ground_normal);
        let up_offset = vscale_fpu(up_entry, u_throw);
        let obj2 = vbase(c, fx.wrapping_add(FX_OBJ));
        let vel_obj = rider_q(c, obj2, |r| r.velocity);
        let vel_scaled = vscale_fpu(vscale_fpu(vscale_fpu(vel_obj, three), dt_pos), u);
        let delta_pos = vsub(up_offset, vel_scaled);
        let pos1 = vadd(pos0, delta_pos);
        wrq(c, base.wrapping_add(FRAME_POS), pos1);

        let obj3 = vbase(c, fx.wrapping_add(FX_OBJ));
        let normal = fx_q(c, fx, |d| d.board_forward);
        let up3 = rider_q(c, obj3, |r| r.ground_normal);
        let side0 = vu_cross(normal, up3);
        let side_flag = fx_f(c, fx, |d| d.edge_lean);
        let side = if side_flag.lt(zero) {
            vscale(side0, VuF32(0xbf80_0000))
        } else {
            side0
        };
        let obj4 = vbase(c, fx.wrapping_add(FX_OBJ));
        let flag320 = read_rider(c, obj4, |r| r.is_riding_fakie);
        let normal4 = fx_q(c, fx, |d| d.board_forward);
        let nvec = if flag320 == 0 {
            normal4
        } else {
            vscale(normal4, VuF32(0xbf80_0000))
        };

        let neg_n = vscale(nvec, VuF32(0xbf80_0000));
        let w_scale = rd_f32(c, gp.wrapping_sub(GP_W_SCALE));
        let speed_w = fx_f(c, fx, |d| d.speed);
        let neg_n_speed = vscale_fpu(neg_n, speed_w);
        let obj5 = vbase(c, fx.wrapping_add(FX_OBJ));
        let vel5 = rider_q(c, obj5, |r| r.velocity);
        let neg_vel = vscale(vel5, VuF32(0xbf80_0000));
        let diff = vsub(neg_n_speed, neg_vel);
        let w = vscale_fpu(diff, w_scale);

        let obj6 = vbase(c, fx.wrapping_add(FX_OBJ));
        let base6c0 = obj6.wrapping_add(RIDER_VTABLE_6C0);
        let vt = c.bus.read32(base6c0);
        let delta16 = c.lh(vt.wrapping_add(RIDER_VT_SLOT_VELOCITY));
        let func = c.bus.read32(vt.wrapping_add(RIDER_VT_SLOT_VELOCITY + 4));
        let this = sx(base6c0.wrapping_add(delta16 as u32));
        let vel_ptr = call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])? as u32;

        let curve1 = fx_u(c, fx, |d| d.spray_data);
        let c0 = rd_f32(c, curve1.wrapping_add(CURVE_730));
        // The game's getter answers `&rider.velocity`: the typed field. Any other answer is
        // read through a window.
        let vel_vec = if vel_ptr == obj6.wrapping_add(RIDER_VELOCITY) {
            rider_q(c, obj6, |r| r.velocity)
        } else {
            c.peek_at(&[vel_ptr], |c| rdq(c, vel_ptr))
        };
        let trail = vscale_fpu(vel_vec, c0);
        let dt_spawn = rd_f32(c, gp.wrapping_sub(GP_DT_SPAWN));
        c.f[12] = dt_spawn.0;
        let speed_post = fx_f(c, fx, |d| d.speed);
        let side_term = vscale_fpu(vscale_fpu(side, speed_post), zero);
        let partial0 = vadd(trail, side_term);

        let curve2 = fx_u(c, fx, |d| d.spray_data);
        let c1 = rd_f32(c, curve2.wrapping_add(CURVE_734));
        let obj7 = vbase(c, fx.wrapping_add(FX_OBJ));
        let up7 = rider_q(c, obj7, |r| r.ground_normal);
        let up1 = vscale_fpu(up7, c1);
        let partial1 = vadd(partial0, up1);

        let curve3 = fx_u(c, fx, |d| d.spray_data);
        let c2 = rd_f32(c, curve3.wrapping_add(CURVE_738));
        let obj8 = vbase(c, fx.wrapping_add(FX_OBJ));
        let up8 = rider_q(c, obj8, |r| r.ground_normal);
        let up2_raw = vscale_fpu(up8, c2);
        let up_scale = fx_f(c, fx, |d| d.abs_speed);
        let up2 = vscale_fpu(up2_raw, up_scale);
        let partial2 = vadd(partial1, up2);
        let final_vel = vadd(partial2, w);
        wrq(c, base.wrapping_add(FRAME_VEL), final_vel);

        // The last VU ops of the old spawn block: VF3 = partial2, VF4 = w, VF5 = final vel,
        // VF6 = the unflipped cross product, ACC.xyz = the opmula half-product.
        let acc = [
            normal[1] * up3[2],
            normal[2] * up3[0],
            normal[0] * up3[1],
            VuF32::ZERO,
        ];
        vu0_scratch::set_vf(c, 3, 0xf, vec4(partial2));
        vu0_scratch::set_vf(c, 4, 0xf, vec4(w));
        vu0_scratch::set_vf(c, 5, 0xf, vec4(final_vel));
        vu0_scratch::set_vf(c, 6, 0xf, vec4(side0));
        vu0_scratch::set_acc(c, 0b1110, vec4(acc));

        c.peek_span(fx.wrapping_add(FX_COLOR), 0x10, |c| {
            call_full(
                c,
                DYNAMIC_EMITTER_SPAWN_AT,
                [
                    em,
                    sx(base.wrapping_add(FRAME_POS)),
                    sx(base.wrapping_add(FRAME_VEL)),
                    sx(fx.wrapping_add(FX_COLOR)),
                    1,
                    0,
                    0,
                    0,
                ],
            )
        })?;
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_snow_box_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    snow_box_update(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, Ok(()));
}

fn a_dynamic_spray_fx_update_emitter7(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_spray_fx_update_emitter7(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002e_4f50, a_snow_box_update, "SnowBox_Update"),
    (
        0x002e_1a80,
        a_dynamic_spray_fx_update_emitter7,
        "cDynamicSprayFX_UpdateEmitter7",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const FX_EMITTERS: u32 = 0x28;
    const FX_CURVE: u32 = 0x2c;
    const FX_NORMAL: u32 = 0x50;
    const FX_ACTIVE: u32 = 0xb0;
    const FX_SIDE: u32 = 0xb4;
    const FX_SPEED: u32 = 0xb8;
    const FX_UP_SCALE: u32 = 0xbc;
    const FX_DIR: u32 = 0xc0;
    const FX_CFG: u32 = 0xd0;
    const FX_TURN: u32 = 0x12c;

    const RIDER_VEL: u32 = 0x1e0;
    const RIDER_LEAN: u32 = 0x1f0;
    const RIDER_FLAG_320: u32 = 0x320;
    const RIDER_UP: u32 = 0x370;
    const RIDER_SIDE_AXIS: u32 = 0x3b0;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, put_vec, store32};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardwakefx_8`).
    const GATE: u32 = DATA + 0x3e00;
    const MAGIC: u32 = 0x5e27_0018;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    const RESULT: u32 = F + 0x000;
    const CFG: u32 = F + 0x100;
    const JOURNAL: u32 = F + 0x300;

    // SnowBox_Update fixture.
    const BOX: u32 = F + 0x1000;
    const REC: u32 = F + 0x1200;
    const RATE_OBJ: u32 = F + 0x1400;

    // Emitter 7 fixture.
    const FX: u32 = F + 0x3000;
    const OBJ: u32 = F + 0x3800;
    const SPRAY_CFG: u32 = F + 0x5000;
    const CURVE: u32 = F + 0x5200;
    const EM: u32 = F + 0x10000;
    const VT: u32 = F + 0x7000;
    const NEW_OBJ: u32 = F + 0x8000;
    const NEW_CURVE: u32 = F + 0x9000;
    const NEW_DATA: u32 = F + 0xa000;

    // `SnowBox` fields.
    const SB_MODE: u32 = 0x04;
    const SB_SIZE: u32 = 0x0c;
    const SB_SPEED: u32 = 0x10;
    const SB_WIND_SCALE: u32 = 0x1c;
    const SB_POS: u32 = 0x20;
    const SB_VEL: u32 = 0x30;
    const SB_PREV_VEL: u32 = 0x40;
    const SB_TIMER: u32 = 0x90;
    const SB_PERIOD: u32 = 0x94;
    const SB_SNAP: u32 = 0xb0;

    // CFG words.
    const CFG_SPAWN_RET: u32 = 0x00;
    const CFG_SPAWN_UNWIND: u32 = 0x08;
    const CFG_VEL_UNWIND: u32 = 0x0c;
    const CFG_MUTATE: u32 = 0x10;
    const CFG_FX: u32 = 0x14;
    const CFG_OBJ: u32 = 0x18;
    const CFG_NEW_CURVE: u32 = 0x1c;
    const CFG_NEW_OBJ: u32 = 0x20;

    const ENTRY_SNOW_BOX: u32 = 0x002e_4f50;
    const ENTRY_EMITTER7: u32 = 0x002e_1a80;
    const RIDER_GET_VELOCITY: u32 = 0x0014_0910;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(GATE, MAGIC);
        r
    }

    // --- SnowBox_Update -----------------------------------------------------------------------
    // Branches reached: mode 0, mode 1 and other modes (2, 7, 0xffffffff); timer expired and not;
    // in the expired drift both snap zero and nonzero; the wrap cases above/below/inside for x, y
    // and z; rate 60 and 30; density/speed/colour reads of both records; the heading sine/cos
    // table index and the four LCG seed writes.

    fn old_snow_box(c: &mut Cpu) {
        c.release_object(BOX);
        ssx3_ee::s09::f_002e4f50__generated(c);
    }

    fn new_snow_box(c: &mut Cpu) {
        a_snow_box_update(c);
    }

    #[test]
    fn snow_box_update_boundary() {
        fakes::boundary_mapped(
            old_snow_box,
            new_snow_box,
            144,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SNOW_BOX);
                let f = |x: f32| x.to_bits();
                let gp = GAME_GP;
                for a in [
                    RESULT,
                    BOX,
                    BOX + 4,
                    BOX + 8,
                    BOX + 0xc,
                    BOX + 0x10,
                    BOX + 0x14,
                    BOX + 0x18,
                    BOX + 0x1c,
                    BOX + 0x90,
                    BOX + 0x94,
                    BOX + 0xa4,
                    BOX + 0xa8,
                    BOX + 0xac,
                    BOX + 0xb0,
                    REC,
                    REC + 4,
                    REC + 8,
                    REC + 0xc,
                    REC + 0x10,
                    REC + 0x14,
                    REC + 0x18,
                    REC + 0x1c,
                    REC + 0x20,
                    REC + 0x30,
                    RATE_OBJ + 0x10,
                ] {
                    put32(c, a, 0);
                }
                put32(c, gp + SB_GP_RATE_OBJ, RATE_OBJ);
                put32(
                    c,
                    RATE_OBJ + SB_RATE_OBJ_RATE,
                    if seed % 2 == 0 { 60 } else { 30 },
                );
                put32(c, gp + SB_GP_SEED, r.next_u32());
                put32(c, gp.wrapping_sub(SB_HEADING_K1_OFF), f(81.487_33));
                put32(
                    c,
                    gp.wrapping_sub(SB_HEADING_K2_OFF),
                    f(1.0 + (r.next_u32() % 4) as f32),
                );
                for k in 0..4u32 {
                    put32(c, WIND + 4 * k, r.f32(0.1));
                }
                for i in 0..0x280u32 {
                    put32(c, SIN_TABLE + 4 * i, r.f32(1.0));
                }
                put32(
                    c,
                    REC + REC_DENSITY0,
                    f((r.next_u32() % 1000) as f32 * 0.002),
                );
                put32(c, REC + REC_SPEED0, f((r.next_u32() % 100) as f32 * 0.0002));
                put32(c, REC + REC_DENSITY1, f((r.next_u32() % 1000) as f32 * 0.3));
                put32(c, REC + REC_SPEED1, f((r.next_u32() % 100) as f32 * 0.0004));
                put32(c, REC + REC_F4, r.f32(10.0));
                put32(c, REC + REC_HEADING, r.f32(6.0));
                put32(
                    c,
                    REC + REC_RANDOMNESS,
                    f((r.next_u32() % 101) as f32 * 0.01),
                );
                put32(c, REC + REC_WIND, r.f32(0.1));
                for k in 0..8u32 {
                    put32(c, REC + REC_C0 + 4 * k, r.f32(255.0));
                }
                let mode = match seed % 4 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    _ => [7u32, 0xffff_ffff][((seed / 4) % 2) as usize],
                };
                put32(c, BOX + SB_MODE, mode);
                put32(c, BOX + SB_SPEED, f((r.next_u32() % 100) as f32 * 0.1));
                put32(c, BOX + SB_WIND_SCALE, f(1.0));
                let timer = if (seed / 4) % 2 == 0 {
                    0.001f32
                } else {
                    0.5 + (r.next_u32() % 4) as f32
                };
                put32(c, BOX + SB_TIMER, f(timer));
                put32(c, BOX + SB_PERIOD, f(1.0 + (r.next_u32() % 4) as f32));
                put32(
                    c,
                    BOX + SB_SNAP,
                    if (seed / 8) % 2 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    },
                );
                for k in 0..4u32 {
                    put32(c, BOX + SB_VEL + 4 * k, r.f32(2.0));
                    put32(c, BOX + SB_PREV_VEL + 4 * k, r.f32(2.0));
                }
                let size = 2.0 + (r.next_u32() % 50) as f32 * 0.5;
                let h = size * 0.5;
                put32(c, BOX + SB_SIZE, f(size));
                let cases = [(seed / 12) % 3, (seed / 24) % 3, (seed / 48) % 3];
                for k in 0..3u32 {
                    let v = match cases[k as usize] {
                        0 => (r.next_u32() as f32 / u32::MAX as f32 - 0.5) * 0.4 * h,
                        1 => h + 5.0 + (r.next_u32() % 10) as f32,
                        _ => -h - 5.0 - (r.next_u32() % 10) as f32,
                    };
                    put32(c, BOX + SB_POS + 4 * k, f(v));
                }
                put32(c, BOX + SB_POS + 0xc, f(2.0));
                adopt_stale::<SnowBox>(c, BOX);
                c.g[A0][0] = sx(BOX);
                c.g[A1][0] = sx(REC);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cDynamicSprayFX_UpdateEmitter7 -------------------------------------------------------
    // Branches reached: dot d <= 1 (k = d) and d > 1 (k = 1); ramp s < 1 (m = s, including speed
    // below the ramp lower bound) and s >= 1 (m = 1); active zero and nonzero; random draw above
    // and below the threshold; config enabled zero and nonzero; |turn| >= 0.2 (idle) and < 0.2
    // (spawn, both signs); side flag < 0 (flip) and >= 0; rider +0x320 zero/nonzero (normal
    // negation); signed positive/negative v-table delta; velocity getter unwind; spawn unwind;
    // spawn success with post-getter mutations of curve/object/speed/up-scale/colour (reloaded at
    // the old points); idle and spawn call time steps read from their three distinct gp slots;
    // high bits in the fx argument. Not reached: none (all branches have fixture cases).

    fn fake_spawn_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spawn_at),
                ssx3_ee::s12::f_003717c0__generated,
            );
        }
        c.bus.write64(JOURNAL + 0x00, c.g[T0][0]);
        c.bus.write64(JOURNAL + 0x08, c.g[A0][0]);
        c.bus.write32(JOURNAL + 0x10, c.f[12]);
        for (r, off) in [(A1, 0x20u32), (A2, 0x30), (A3, 0x40)] {
            let ptr = c.g[r][0] as u32;
            for w in 0..4u32 {
                let v = if ptr == 0 {
                    0
                } else {
                    c.bus.read32(ptr.wrapping_add(4 * w))
                };
                c.bus.write32(JOURNAL + off + 4 * w, v);
            }
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_SPAWN_RET);
        if c.bus.read32(CFG + CFG_SPAWN_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_get_velocity(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_velocity),
                ssx3_ee::s01::f_00140910__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        if c.bus.read32(CFG + CFG_MUTATE) != 0 {
            let fx = c.bus.read32(CFG + CFG_FX);
            let new_curve = c.bus.read32(CFG + CFG_NEW_CURVE);
            put32(c, fx + FX_CURVE, new_curve);
            let new_obj = c.bus.read32(CFG + CFG_NEW_OBJ);
            // The `_vb$6cRider` word may be adopted.
            store32(c, fx + FX_OBJ, new_obj);
            let speed = c.bus.read32(NEW_DATA + 0x00);
            put32(c, fx + FX_SPEED, speed);
            let up_scale = c.bus.read32(NEW_DATA + 0x04);
            put32(c, fx + FX_UP_SCALE, up_scale);
            for k in 0..4u32 {
                let color = c.bus.read32(NEW_DATA + 0x10 + 4 * k);
                put32(c, fx + FX_COLOR + 4 * k, color);
            }
        }
        c.g[V0][0] = sx(this.wrapping_add(RIDER_VEL));
        if c.bus.read32(CFG + CFG_VEL_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00140910),
                fake_get_velocity,
                prev_cell(fake_get_velocity),
            );
        });
    }

    fn old_emitter7(c: &mut Cpu) {
        ssx3_ee::s09::f_002e1a80__generated(c);
    }

    fn new_emitter7(c: &mut Cpu) {
        a_dynamic_spray_fx_update_emitter7(c);
    }

    #[test]
    fn dynamic_spray_fx_update_emitter7_boundary() {
        arm();
        fakes::boundary(old_emitter7, new_emitter7, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_EMITTER7);
            let f = |x: f32| x.to_bits();
            let gp = GAME_GP;
            for a in 0..0x100u32 / 4 {
                put32(c, RESULT + 4 * a, 0);
                put32(c, CFG + 4 * a, 0);
            }
            for a in 0..0x200u32 / 4 {
                put32(c, JOURNAL + 4 * a, 0);
            }
            put32(c, CFG + CFG_FX, FX);
            put32(c, CFG + CFG_OBJ, OBJ);
            put32(c, CFG + CFG_NEW_CURVE, NEW_CURVE);
            put32(c, CFG + CFG_NEW_OBJ, NEW_OBJ);
            put64(c, CFG + CFG_SPAWN_RET, full64(&mut r));
            put32(c, CFG + CFG_SPAWN_UNWIND, (seed % 19 == 0) as u32);
            put32(c, CFG + CFG_VEL_UNWIND, (seed % 23 == 0) as u32);
            put32(c, CFG + CFG_MUTATE, (seed % 7 == 0) as u32);

            fill(c, &mut r, FX, 0x200 / 4);
            fill(c, &mut r, OBJ, 0x900 / 4);
            fill(c, &mut r, SPRAY_CFG, 0x80 / 4);
            fill(c, &mut r, CURVE, 0x800 / 4);
            fill(c, &mut r, NEW_OBJ, 0x500 / 4);
            fill(c, &mut r, NEW_CURVE, 0x800 / 4);
            fill(c, &mut r, NEW_DATA, 0x40 / 4);
            fill(c, &mut r, EM, 0x40 / 4);

            // V-table at rider+0x6c0: slot +0x10 points at Rider_GetVelocity. Some seeds use a
            // negative delta other than -0x6c0 to exercise the signed halfword.
            let delta: i16 = if seed % 5 == 0 { -0x700 } else { -0x6c0 };
            put16(c, VT + RIDER_VT_SLOT_VELOCITY, delta as u16);
            put32(c, VT + RIDER_VT_SLOT_VELOCITY + 4, RIDER_GET_VELOCITY);

            // Choose the gate/branch category.
            let cat = seed % 12;
            let active = (cat != 0) as u32;
            let enabled = if cat == 2 { 0u32 } else { 1 };
            let turn = match cat {
                3 => 0.5f32,
                10 => -0.5,
                11 => -0.1,
                _ => 0.05,
            };
            let (dot_target, lean, speed) = match cat {
                0 => (0.5f32, 0.0f32, 1300.0f32),
                1 => (0.0, 0.0, 1300.0),
                2 => (0.5, 0.0, 1300.0),
                3 => (-0.5, 5.0, 900.0),
                4 => (0.5, 5.0, 900.0),  // d <= 1, ramp < 1
                5 => (1.0, 0.0, 1300.0), // d > 1, ramp >= 1
                6 => (-0.5, 5.0, 300.0), // speed below ramp lower bound
                _ => (0.5, 2.0, 900.0),
            };
            put32(c, FX + FX_OBJ, OBJ);
            put32(c, FX + FX_EMITTERS, EM);
            put32(c, FX + FX_CURVE, CURVE);
            put32(c, FX + FX_CFG, SPRAY_CFG);
            put32(c, FX + FX_ACTIVE, active);
            put32(
                c,
                FX + FX_SIDE,
                if seed % 2 == 0 { f(-1.0) } else { f(1.0) },
            );
            put32(c, FX + FX_SPEED, f(speed));
            put32(c, FX + FX_UP_SCALE, f(2.0));
            put32(c, FX + FX_TURN, f(turn));
            put_vec(c, FX + FX_DIR, [f(dot_target), 0, 0, 0]);
            let normal = if seed % 13 == 0 {
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()]
            } else {
                [r.f32(10.0), r.f32(10.0), r.f32(10.0), r.f32(2.0)]
            };
            put_vec(c, FX + FX_NORMAL, normal);
            put_vec(
                c,
                FX + FX_COLOR,
                [r.f32(1.0), r.f32(1.0), r.f32(1.0), r.f32(1.0)],
            );
            put_vec(
                c,
                FX + FX_POS,
                [r.f32(10.0), r.f32(10.0), r.f32(10.0), r.f32(1.0)],
            );
            put_vec(c, OBJ + RIDER_SIDE_AXIS, [f(1.0), 0, 0, 0]);
            put_vec(
                c,
                OBJ + RIDER_UP,
                [r.f32(10.0), r.f32(10.0), r.f32(10.0), r.f32(2.0)],
            );
            put_vec(
                c,
                OBJ + RIDER_VEL,
                [r.f32(10.0), r.f32(10.0), r.f32(10.0), r.f32(2.0)],
            );
            put32(c, OBJ + RIDER_LEAN, f(lean));
            put32(c, OBJ + RIDER_FLAG_320, (seed % 2) as u32);
            put32(c, OBJ + RIDER_VTABLE_6C0, VT);
            put32(c, SPRAY_CFG + CFG_ENABLED, enabled);
            put32(c, SPRAY_CFG + CFG_THROW_SCALE, f(4.0));
            put32(c, CURVE + CURVE_730, r.f32(3.0));
            put32(c, CURVE + CURVE_734, r.f32(3.0));
            put32(c, CURVE + CURVE_738, r.f32(3.0));
            put_vec(
                c,
                NEW_OBJ + RIDER_UP,
                [r.f32(10.0), r.f32(10.0), r.f32(10.0), r.f32(2.0)],
            );
            put32(c, NEW_CURVE + CURVE_730, r.f32(3.0));
            put32(c, NEW_CURVE + CURVE_734, r.f32(3.0));
            put32(c, NEW_CURVE + CURVE_738, r.f32(3.0));
            put32(c, NEW_DATA + 0x00, r.f32(2.0));
            put32(c, NEW_DATA + 0x04, r.f32(1.0));
            for k in 0..4u32 {
                put32(c, NEW_DATA + 0x10 + 4 * k, r.f32(1.0));
            }

            put32(c, gp + SPRAY_GP_SEED, r.next_u32());
            for (off, v) in [
                (GP_RAMP_LO, 416.66669f32),
                (GP_RAMP_RANGE, 1250.0),
                (GP_LEAN_BIAS, 0.1),
                (GP_RAND_SCALE, 0.4),
                (GP_TURN_LIMIT, 0.2),
                (GP_DT_POS, 1.0 / 60.0),
                (GP_W_SCALE, 0.3),
                (GP_DT_SPAWN, 1.0 / 50.0),
                (GP_DT_IDLE, 1.0 / 40.0),
            ] {
                put32(c, gp.wrapping_sub(off), f(v));
            }
            c.g[A0][0] = high_bits(&mut r, seed) | FX as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
            if (seed / 12) % 2 == 1 {
                adopt_stale::<VbPtr>(c, FX + FX_OBJ);
            }
        });
    }
}
