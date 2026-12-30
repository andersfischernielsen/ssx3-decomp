//! Native versions of the seven callees of the n8 `audit-extra-1` list that had only register-level
//! bodies: `ComputerActorRider_GetHumanRider`, `AI_UpdateRivals`, `Rider_TickAnimation`,
//! `Rider_Translate`, `Rider_DeflectAlongWall`, `Input_QuantizeStickDirection` and
//! `RiderMetrix_ResetTrick`. The old bodies are in `ai.rs`, `rider_states.rs`, `dispatch.rs`,
//! `misc.rs` and `rider_logic.rs`; the generated twins are the oracle of the tests.
//!
//! The riders are read through the typed rider and the metrix through its typed struct; the AI manager and the stick values stay in guest RAM where
//! register-level code still reads them, through named offsets. Calls into code that is still
//! register-level (the animation controller, the collision object, `EA_MemSet`, the aggression
//! queries, `Math_Atan` and `Math_SinCos`) stay `gcall` by address; `Math_SinCos` writes its two
//! results into lent guest memory (`scratch::lend`), read back right after the call.
//!
//! Results of register-level callees keep their width: `FindHumanRiderIndex` and `GetRivalLevel`
//! return a 64-bit `v0` that the old bodies test whole (`< 0`, `== 4`) and then use through its
//! low word (the index shifted into an offset, the level stored), and the aggression instance is
//! handed on in a whole 64-bit register. They are read as `u64` and forwarded as `u64`; the
//! tests answer them with high words and noncanonical values.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the argument
//! registers the old bodies left stale, the VU0 registers the vector code used as scratch, and
//! the event delivery points inside the loops of `AI_UpdateRivals`.

use crate::abi::{arg, farg, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule, Rider, read_rider, with_metrix, with_rider};

type R<T> = Result<T, Unwound>;

/// A VU0 vector register (lanes x, y, z, w).
type V4 = [VuF32; 4];

const GP_BASE: u32 = 0x004a_30f0;

/// `int ComputerActorRider_FindHumanRiderIndex(this)`.
const FIND_HUMAN_RIDER_INDEX: u32 = 0x0010_d8f8;
/// `BEAggressionInt_GetInstance()` and `GetRivalLevel(instance, i, j)`.
const AGGRESSION_INSTANCE: u32 = 0x0015_5a50;
const RIVAL_LEVEL: u32 = 0x0015_5b50;
/// `Math_Atan(f12)` (result in `f0`) and `Math_SinCos(f12, float* sin, float* cos)`.
const MATH_ATAN: u32 = 0x0031_c228;
const MATH_SIN_COS: u32 = 0x0031_be50;

/// The application object (`gp - 0x848`): its manager (`+0x84`) and the manager's AI (`+0xc`).
const GP_APP: u32 = 0x848;
const APP_MANAGER: u32 = 0x84;
#[cfg(test)]
const MANAGER_AI: u32 = 0xc;

/// The AI manager: the six rider pointers, their count, and the "rivalries on" flag.
#[cfg(test)]
const AI_RIDERS: u32 = 0x28;
#[cfg(test)]
const AI_RIDER_COUNT: u32 = 0x78;
#[cfg(test)]
const AI_RIVALS_ENABLED: u32 = 0x80;
/// The wall contact's normal.
const CONTACT_NORMAL: u32 = 0x10;

/// `.lit4` constants of `Input_QuantizeStickDirection` (`gp - off`): the angles for a vertical
/// stick (y < 0, y > 0), the atan quadrant corrections (added for y > 0, subtracted otherwise)
/// and the final snap-to-zero threshold.
const STICK_DOWN_ANGLE: u32 = 0x7b68;
const STICK_UP_ANGLE: u32 = 0x7b64;
const STICK_ADD_PI: u32 = 0x7b60;
const STICK_SUB_PI: u32 = 0x7b5c;
const STICK_SNAP: u32 = 0x7b58;

/// `.lit4` constants of `Rider_DeflectAlongWall` (`gp - off`): -pi/2 and pi/2 (atan2 with
/// x = 0), +pi and -pi (quadrant fix), the deflection limit (110 degrees) and the largest step per
/// call (20 degrees).
const WALL_MINUS_HALF_PI: u32 = 0x7eec;
const WALL_HALF_PI: u32 = 0x7ee8;
const WALL_PI_ADD: u32 = 0x7ee4;
const WALL_PI_SUB: u32 = 0x7ee0;
const WALL_LIMIT: u32 = 0x7edc;
const WALL_STEP: u32 = 0x7ed8;

/// The trick ids of the `cRiderMetrix` (`cur_trick_grab_list`): three words, `EA_MemSet` to 0.
const METRIX_TRICK_IDS: u32 = 0x60;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// The float literal at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `vrsqrt Q, vf0w, dot` and `vmulq`: the vector times `1 / sqrt(dot(a, a))`.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    [a[0] * q, a[1] * q, a[2] * q, a[3] * q]
}

/// `OPMULA` + `OPMSUB` (and `w = w - w` = 0): the cross product `a x b`.
fn cross(a: V4, b: V4) -> V4 {
    [
        VuF32::msub(a[1] * b[2], b[1], a[2]),
        VuF32::msub(a[2] * b[0], b[2], a[0]),
        VuF32::msub(a[0] * b[1], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The quaternion product `a * b` as the old code computes it: `xyz = a.xyz * b.w + b.xyz * a.w
/// + a x b`, `w = a.w b.w - a.x b.x - a.y b.y - a.z b.z`.
fn qmul(a: V4, b: V4) -> V4 {
    let cr = cross(a, b);
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = VuF32::madd(a[i] * b[3], b[i], a[3]);
        out[i] = VuF32::madd(acc, cr[i], VuF32::ONE);
    }
    let acc = p[3] - p[0];
    let acc = VuF32::msub(acc, VuF32::ONE, p[1]);
    out[3] = VuF32::msub(acc, VuF32::ONE, p[2]);
    out
}

/// A call whose whole 64-bit `v0` the caller tests or forwards; the integer arguments are whole
/// 64-bit registers (the unused ones zero).
fn gcall_wide(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

/// `Rider* ComputerActorRider_GetHumanRider(ComputerActorRider* this)` (0x10deb0): the rider the
/// application's AI keeps at the human's index, or null when there is no human. The index is the
/// whole 64-bit `v0` of `FindHumanRiderIndex`: negative as a 64-bit value means no human, and
/// the slot offset comes from its low word only.
pub fn computer_actor_rider_get_human_rider(c: &mut Cpu, this: u32) -> R<u32> {
    let index = gcall_wide(c, FIND_HUMAN_RIDER_INDEX, [sx(this), 0, 0, 0])?;
    if (index as i64) < 0 {
        return Ok(0);
    }
    let app = rd32(c, GP_BASE.wrapping_sub(GP_APP));
    let manager = rd32(c, app.wrapping_add(APP_MANAGER));
    let ai = c.read_object::<GameModule, _>(manager, |g| g.ai);
    rider_slot(c, ai, index as u32 as usize)
}

/// `ai.riders[i]`; an index past the table is a state the game never reaches: halt.
fn rider_slot(c: &mut Cpu, ai: u32, i: usize) -> R<u32> {
    match c.read_object::<Ai, _>(ai, |a| a.riders.get(i).copied()) {
        Some(v) => Ok(v),
        None => {
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "AI rider index past the six rider slots");
            Err(Unwound)
        }
    }
}

/// `void AI_UpdateRivals(AI* ai)` (0x10f878): when rivalries are on, give every rider its rival:
/// the last other rider at level 4 (flag and index), and the level towards the last rider
/// compared. The rider count and the rider slots are read again after every call, as the callees
/// may change them. The level is the whole 64-bit `v0` of `GetRivalLevel`: only exactly 4 makes a
/// rival, and its low word is what is stored; the instance is handed on as the whole register.
pub fn ai_update_rivals(c: &mut Cpu, ai: u32) -> R<()> {
    if c.read_object::<Ai, _>(ai, |a| a.computers_allocated) <= 0 {
        return Ok(());
    }
    let read_count = |c: &mut Cpu| c.read_object::<Ai, _>(ai, |a| a.riders_allocated);
    let mut count = read_count(c);
    if count <= 0 {
        return Ok(());
    }
    let mut i: i32 = 0;
    loop {
        let rider = rider_slot(c, ai, i as u32 as usize)?;
        with_rider(c, rider, |r| r.pissed_off = 0);
        let rider = rider_slot(c, ai, i as u32 as usize)?;
        with_rider(c, rider, |r| r.pissed_ai_index = -1);
        count = read_count(c);
        if count > 0 {
            let mut j: i32 = 0;
            loop {
                if i != j {
                    let instance = gcall_wide(c, AGGRESSION_INSTANCE, [0; 4])?;
                    let level =
                        gcall_wide(c, RIVAL_LEVEL, [instance, sx(i as u32), sx(j as u32), 0])?;
                    let mut rider = rider_slot(c, ai, i as u32 as usize)?;
                    if level == 4 {
                        with_rider(c, rider, |r| r.pissed_off = 1);
                        rider = rider_slot(c, ai, i as u32 as usize)?;
                        with_rider(c, rider, |r| r.pissed_ai_index = j);
                        rider = rider_slot(c, ai, i as u32 as usize)?;
                    }
                    with_rider(c, rider, |r| r.pissed_off_type = level as u32 as i32);
                }
                count = read_count(c);
                j = j.wrapping_add(1);
                if j >= count {
                    count = read_count(c);
                    break;
                }
            }
        }
        i = i.wrapping_add(1);
        if i >= count {
            return Ok(());
        }
    }
}

/// `void Rider_TickAnimation(Rider* rider, float dt)` (0x11eb60): advance the animation
/// controller by `dt` and dispatch its end-of-animation events.
pub fn rider_tick_animation(c: &mut Cpu, rider: u32, dt: FpuF32) -> R<()> {
    c.f[12] = dt.0;
    let (flag, anim) = read_rider(c, rider, |r| (r.update_min_anim_only as u32, r.rider_anim));
    ssx3_game_fe::menu_preview_fx_support::call_anim_controller_update_a(c, anim, flag, c.f[12])?;
    let anim = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::rideranimbase::call_anim_controller_dispatch_end_events(c, anim)?;
    Ok(())
}

/// Add `*(Vec4*)delta` to a rider vector (the delta is read again every time).
fn shift(c: &mut Cpu, rider: u32, delta: u32, field: impl FnOnce(&mut Rider) -> &mut [f32; 4]) {
    let d = rdq(c, delta);
    with_rider(c, rider, |r| {
        let v = field(r);
        *v = floats(vadd(lanes(*v), d));
    });
}

/// `void Rider_Translate(Rider* rider, Vec4* delta)` (0x106538): add `*delta` to the position
/// (`+0x110`) and the model position (`+0x9d0`), move the collision sphere tree by it, then add
/// it to the bounds (`+0x400`, `+0x410`).
pub fn rider_translate(c: &mut Cpu, rider: u32, delta: u32) -> R<()> {
    shift(c, rider, delta, |r| &mut r.position);
    shift(c, rider, delta, |r| &mut r.model_offset);
    let collision = read_rider(c, rider, |r| r.sphere_tree);
    // The old body leaves the delta in `a1` (the `jal` at 0x106570).
    ssx3_game_intersect::riderspheretree_7::call_rider_sphere_tree_translate(c, collision, delta)?;
    shift(c, rider, delta, |r| &mut r.bounds_min);
    shift(c, rider, delta, |r| &mut r.bounds_max);
    Ok(())
}

/// `void RiderMetrix_ResetTrick(cRiderMetrix* m)` (0x117838): clear the trick in progress:
/// counters and flags 0, the multiplier 1.0, the timers that mean "unused" -1.0 and the three
/// trick ids.
pub fn rider_metrix_reset_trick(c: &mut Cpu, m: u32) -> R<()> {
    with_metrix(c, m, |x| {
        x.init_trick_is_fakie = 0;
        x.init_trick_is_pipe = 0;
        x.init_trick_is_late_spin = 0;
        x.init_trick_railslide_mode = 0;
        x.init_trick_press_mode = 0;
        x.cur_trick_power = 0.0;
        x.cur_trick_point_mult = 1.0;
        x.cur_trick_style_power = 0.0;
        x.cur_trick_railslide_mode = 0;
        x.cur_trick_railslide_dist = -1.0;
        x.cur_trick_press_mode = 0;
        x.cur_trick_press_sec = -1.0;
        x.cur_trick_air_sec = -1.0;
        x.cur_trick_spin_ang = 0.0;
        x.cur_trick_flip_ang = 0.0;
        x.cur_grab_power_per_tick = 0.0;
        x.cur_grab_hold_sec = -1.0;
        x.cur_trick_total_grab_hold_sec = 0.0;
        x.cur_trick_max_grab_hold_sec = 0.0;
        x.cur_trick_num_grabs = 0;
        x.cur_trick_num_tweaks = 0;
        x.cur_trick_num_ubers = 0;
        x.cur_trick_num_super_ubers = 0;
        x.cur_trick_is_uber = 0;
        x.cur_trick_uber_grind_hold_sec = -1.0;
        x.cur_trick_uber_grind = 0;
        x.cur_trick_num_uber_grinds = 0;
        x.cur_trick_handplant_hold_sec = -1.0;
        x.cur_trick_handplant = 0;
        x.cur_trick_num_handplants = 0;
        x.cur_trick_bonus_points = 0;
        x.cur_trick_big_air_bonus_level = 0;
        x.cur_trick_long_grab_bonus_level = 0;
        x.cur_trick_long_press_bonus_level = 0;
        x.cur_trick_long_plant_bonus_level = 0;
        x.cur_trick_long_rail_bonus_level = 0;
    });
    let ids = m.wrapping_add(METRIX_TRICK_IDS);
    c.lend_span(ids, 12, |c| {
        ssx3_game_libc::mem::call_ea_mem_set(c, ids, 0, 12)
    })?;
    Ok(())
}

/// Whether a stick component counts as zero: `|v| <= eps` (`le`) or `|v| < eps` (`!le`).
fn is_small(v: FpuF32, eps: FpuF32, le: bool) -> bool {
    let v = v.abs();
    if le { v.le(eps) } else { v.lt(eps) }
}

/// `v`, or `+0` when it counts as zero.
fn snap(v: FpuF32, eps: FpuF32, le: bool) -> FpuF32 {
    if is_small(v, eps, le) {
        FpuF32::ZERO
    } else {
        v
    }
}

/// Zero `*p` when it counts as zero (the old body's store; nothing is stored otherwise).
fn snap_to_zero(c: &mut Cpu, p: u32, eps: FpuF32, le: bool) {
    if is_small(rdf(c, p), eps, le) {
        wr32(c, p, 0);
    }
}

/// The rider's `mSlewed` channels (19 of `cur`, `rate`, `target`).
const RIDER_SLEWED: u32 = 0x1f0;
const SLEWED_STRIDE: u32 = 0xc;
const SLEWED_COUNT: u32 = 19;

/// The word of `rider`'s `mSlewed` channels at `ptr`: (channel, word), or `None`.
fn slewed_word(rider: u32, ptr: u32) -> Option<(usize, usize)> {
    let rel = ptr.wrapping_sub(rider.wrapping_add(RIDER_SLEWED));
    (rel < SLEWED_COUNT * SLEWED_STRIDE && rel.is_multiple_of(4)).then_some((
        (rel / SLEWED_STRIDE) as usize,
        (rel % SLEWED_STRIDE / 4) as usize,
    ))
}

fn channel_word(r: &Rider, (i, k): (usize, usize)) -> FpuF32 {
    let ch = &r.slewed[i];
    FpuF32::from_f32(match k {
        0 => ch.cur,
        1 => ch.rate,
        _ => ch.target,
    })
}

fn set_channel_word(r: &mut Rider, (i, k): (usize, usize), v: FpuF32) {
    let ch = &mut r.slewed[i];
    let w = match k {
        0 => &mut ch.cur,
        1 => &mut ch.rate,
        _ => &mut ch.target,
    };
    *w = f32::from_bits(v.0);
}

/// `void Input_QuantizeStickDirection(Rider*, float* y, float* x, float step, float eps)`
/// (0x1158b8): snap the stick vector (x, y) to the nearest multiple of the angle `step`, keeping
/// its length (clamped to [-1, 1] per axis); components within `eps` count as zero, and results
/// below the snap threshold become zero.
///
/// When `y` and `x` are two different words of the rider's own `mSlewed` channels (the prewind
/// release passes the lean and pitch slews), they are read and written through the typed rider
/// ([`quantize_stick`] on the values). Any other pair (a caller's stack copy, aliased words) keeps
/// the old stores through the pointers, in the old order, with the words lent to the callees.
pub fn input_quantize_stick_direction(
    c: &mut Cpu,
    rider: u32,
    step: FpuF32,
    eps: FpuF32,
    y_ptr: u32,
    x_ptr: u32,
) -> R<()> {
    if let (Some(yw), Some(xw)) = (slewed_word(rider, y_ptr), slewed_word(rider, x_ptr))
        && yw != xw
    {
        let (x, y) = read_rider(c, rider, |r| (channel_word(r, xw), channel_word(r, yw)));
        let (x, y) = quantize_stick(c, step, eps, x, y)?;
        with_rider(c, rider, |r| {
            set_channel_word(r, xw, x);
            set_channel_word(r, yw, y);
        });
        return Ok(());
    }
    c.lend_at(&[y_ptr, x_ptr], |c| {
        quantize_stick_direction_at(c, step, eps, y_ptr, x_ptr)
    })
}

/// The stick vector `(x, y)` quantized by value: the components that end up in `x` and `y`.
pub fn quantize_stick(
    c: &mut Cpu,
    step: FpuF32,
    eps: FpuF32,
    x: FpuF32,
    y: FpuF32,
) -> R<(FpuF32, FpuF32)> {
    let x = snap(x, eps, true);
    let y = snap(y, eps, true);
    let Some((x, y)) = snap_to_step(c, step, x, y)? else {
        return Ok((x, y));
    };
    let threshold = lit(c, STICK_SNAP);
    Ok((snap(x, threshold, false), snap(y, threshold, false)))
}

/// The pointer form: every store at its old point (the pointers can alias).
fn quantize_stick_direction_at(
    c: &mut Cpu,
    step: FpuF32,
    eps: FpuF32,
    y_ptr: u32,
    x_ptr: u32,
) -> R<()> {
    snap_to_zero(c, x_ptr, eps, true);
    snap_to_zero(c, y_ptr, eps, true);
    let x = rdf(c, x_ptr);
    let y = rdf(c, y_ptr);
    let Some((new_x, new_y)) = snap_to_step(c, step, x, y)? else {
        return Ok(());
    };
    wrf(c, x_ptr, new_x);
    wrf(c, y_ptr, new_y);
    let threshold = lit(c, STICK_SNAP);
    snap_to_zero(c, x_ptr, threshold, false);
    snap_to_zero(c, y_ptr, threshold, false);
    Ok(())
}

/// The vector `(x, y)` turned to the nearest multiple of `step` with its length, each axis
/// clamped to [-1, 1]; `None` for a vector of length 0.
fn snap_to_step(c: &mut Cpu, step: FpuF32, x: FpuF32, y: FpuF32) -> R<Option<(FpuF32, FpuF32)>> {
    let zero = FpuF32::ZERO;
    let len = (x * x + y * y).sqrt();
    if len.eq_s(zero) {
        return Ok(None);
    }
    // The stick angle, atan2(y, x).
    let angle = if x.eq_s(zero) {
        if y.eq_s(zero) {
            y
        } else if zero.le(y) {
            lit(c, STICK_UP_ANGLE)
        } else {
            lit(c, STICK_DOWN_ANGLE)
        }
    } else {
        c.f[12] = y.div(x).0;
        gcall(c, MATH_ATAN, [])?;
        let a = FpuF32(c.f[0]);
        if !x.lt(zero) {
            a
        } else if zero.lt(y) {
            a + lit(c, STICK_ADD_PI)
        } else {
            a - lit(c, STICK_SUB_PI)
        }
    };
    // Round angle / step to the nearest integer (half away from 0).
    let steps = angle.div(step);
    let half = if angle.lt(zero) {
        FpuF32(0xbf00_0000)
    } else {
        FpuF32(0x3f00_0000)
    };
    let n = (steps + half).to_i32();
    c.f[12] = (FpuF32::from_i32(n) * step).0;
    let (sin, cos) = sin_cos(c)?;
    let lo = FpuF32(0xbf80_0000);
    let hi = FpuF32(0x3f80_0000);
    let new_x = cos * len;
    let clamped_x = if lo.le(new_x) { new_x.min(hi) } else { lo };
    let new_y = sin * len;
    let clamped_y = if lo.le(new_y) { new_y.min(hi) } else { lo };
    Ok(Some((clamped_x, clamped_y)))
}

/// `Math_SinCos(f12, &sin, &cos)`: the two results are lent to it and read back right after.
fn sin_cos(c: &mut Cpu) -> R<(FpuF32, FpuF32)> {
    ssx3_game_base::scratch::lend(c, 8, |c, at| -> R<(FpuF32, FpuF32)> {
        gcall(c, MATH_SIN_COS, [at, at.wrapping_add(4)])?;
        Ok((rdf(c, at), rdf(c, at.wrapping_add(4))))
    })
}

/// `void Rider::DeflectAlongWall(WallContact* contact)` (0x1065b0): with the wall normal
/// `n = norm(up x contact.normal)` and `t = up x n`, the heading angle relative to the wall is
/// `atan2(fwd . n, fwd . t)`. A positive angle is pushed towards +110 degrees, a negative one
/// towards -110 degrees, by at most 20 degrees per call; when that turn `d` is non-zero the
/// rider's orientation is rotated by `-d` about up (a quaternion from `Math_SinCos(-d / 2)`,
/// multiplied on the left).
pub fn rider_deflect_along_wall(c: &mut Cpu, rider: u32, contact: u32) -> R<()> {
    let up = lanes(read_rider(c, rider, |r| r.matrix[2]));
    let normal = rdq(c, contact.wrapping_add(CONTACT_NORMAL));
    let n = vnormalize(cross(up, normal));
    let t = cross(up, n);
    let forward = lanes(read_rider(c, rider, |r| r.matrix[1]));
    let x = FpuF32(vdot(forward, t).0);
    let y = FpuF32(vdot(forward, n).0);

    // The angle, atan2(y, x).
    let zero = FpuF32::ZERO;
    let angle = if x.eq_s(zero) {
        if y.eq_s(zero) {
            y
        } else if zero.le(y) {
            lit(c, WALL_HALF_PI)
        } else {
            lit(c, WALL_MINUS_HALF_PI)
        }
    } else {
        c.f[12] = y.div(x).0;
        gcall(c, MATH_ATAN, [])?;
        let a = FpuF32(c.f[0]);
        if !x.lt(zero) {
            a
        } else if zero.lt(y) {
            a + lit(c, WALL_PI_ADD)
        } else {
            a - lit(c, WALL_PI_SUB)
        }
    };

    // The turn: limit - angle clamped to [0, step] for a positive angle, -limit - angle clamped
    // to [-step, 0] otherwise.
    let limit = lit(c, WALL_LIMIT);
    let step = lit(c, WALL_STEP);
    let turn = if zero.lt(angle) {
        let rest = limit - angle;
        if zero.le(rest) { rest.min(step) } else { zero }
    } else {
        let rest = -limit - angle;
        if (-step).le(rest) {
            rest.min(zero)
        } else {
            -step
        }
    };
    if turn.eq_s(zero) {
        return Ok(());
    }

    // Rotate the orientation by -turn about up.
    let half_turn = -turn * FpuF32(0x3f00_0000);
    let up = lanes(read_rider(c, rider, |r| r.matrix[2]));
    c.f[12] = half_turn.0;
    let (sin, cos) = sin_cos(c)?;
    let q = [
        VuF32((sin * FpuF32(up[0].0)).0),
        VuF32((sin * FpuF32(up[1].0)).0),
        VuF32((sin * FpuF32(up[2].0)).0),
        VuF32(cos.0),
    ];
    with_rider(c, rider, |r| {
        r.rotation = floats(qmul(lanes(r.rotation), q))
    });
    Ok(())
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done_void`] for the function that returns a word in `v0`.
fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_get_human_rider(c: &mut Cpu) {
    adapt(c, e_get_human_rider)
}

fn e_get_human_rider(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::word(computer_actor_rider_get_human_rider(c, this)?))
}

fn a_update_rivals(c: &mut Cpu) {
    adapt(c, e_update_rivals)
}

fn e_update_rivals(c: &mut Cpu, a: &Args) -> Done {
    let ai = a.w(0);
    ai_update_rivals(c, ai)?;
    Ok(Out::VOID)
}

fn a_tick_animation(c: &mut Cpu) {
    adapt(c, e_tick_animation)
}

fn e_tick_animation(c: &mut Cpu, a: &Args) -> Done {
    let rider = a.w(0);
    let dt = a.f(0);
    rider_tick_animation(c, rider, dt)?;
    Ok(Out::VOID)
}

fn a_translate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (rider, delta) = (arg(c, 0), arg(c, 1));
    let r = rider_translate(c, rider, delta);
    done_void(c, ra, r);
}

fn a_deflect_along_wall(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (rider, contact) = (arg(c, 0), arg(c, 1));
    let r = rider_deflect_along_wall(c, rider, contact);
    done_void(c, ra, r);
}

fn a_quantize_stick_direction(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (rider, y, x) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let (step, eps) = (farg(c, 0), farg(c, 1));
    let r = input_quantize_stick_direction(c, rider, step, eps, y, x);
    done_void(c, ra, r);
}

fn a_reset_trick(c: &mut Cpu) {
    adapt(c, e_reset_trick)
}

fn e_reset_trick(c: &mut Cpu, a: &Args) -> Done {
    let m = a.w(0);
    rider_metrix_reset_trick(c, m)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_Translate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_translate(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00106538;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_translate)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (rider, delta) = (x0, x1);
        let r = rider_translate(c, rider, delta);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_GetHumanRider called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_human_rider(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010deb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_human_rider)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = x0;
        let r = computer_actor_rider_get_human_rider(c, this);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_UpdateRivals called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_rivals(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010f878;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_rivals)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let ai = x0;
        let r = ai_update_rivals(c, ai);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_ResetTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset_trick(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00117838;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_reset_trick)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let m = x0;
        let r = rider_metrix_reset_trick(c, m);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_DeflectAlongWall called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_deflect_along_wall(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001065b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_deflect_along_wall)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (rider, contact) = (x0, x1);
        let r = rider_deflect_along_wall(c, rider, contact);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_TickAnimation called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tick_animation(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011eb60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tick_animation)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let rider = x0;
        let dt = ssx3_game_base::ps2f::FpuF32(f0);
        let r = rider_tick_animation(c, rider, dt);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Input_QuantizeStickDirection called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_quantize_stick_direction(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001158b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_quantize_stick_direction)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (rider, y, x) = (x0, x1, x2);
        let (step, eps) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        let r = input_quantize_stick_direction(c, rider, step, eps, y, x);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0010_6538, a_translate, "Rider_Translate"),
    (0x0010_65b0, a_deflect_along_wall, "Rider_DeflectAlongWall"),
    (
        0x0010_deb0,
        a_get_human_rider,
        "ComputerActorRider_GetHumanRider",
    ),
    (0x0010_f878, a_update_rivals, "AI_UpdateRivals"),
    (
        0x0011_58b8,
        a_quantize_stick_direction,
        "Input_QuantizeStickDirection",
    ),
    (0x0011_7838, a_reset_trick, "RiderMetrix_ResetTrick"),
    (0x0011_eb60, a_tick_animation, "Rider_TickAnimation"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};

    const SEEDS: u32 = 200;
    const RIDER_ANIM: u32 = 0x784;
    const RIDER_TRANSLATED: [u32; 4] = [0x110, 0x9d0, 0x400, 0x410];
    const RIDER_ORIENTATION: u32 = 0x120;
    const RIDER_FORWARD: u32 = 0x1b0;
    const RIDER_UP: u32 = 0x1c0;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x6c4;
    const MAGIC: u32 = 0x4e38_4501;
    const STACK: u32 = crate::difftest::SP;

    /// Where the wrapper stores `v0`, and the answers of the fakes (one word each).
    const RES: u32 = DATA + 0x5_0000;
    const ANS: u32 = DATA + 0x5_0010;
    /// What the fakes answer or change: the human index, the aggression instance, the salt of the
    /// rival levels, the rider count a rival query writes (when the flag is set), the rider slot
    /// pointer it swaps in (when non-zero) and the animation pointer the controller update
    /// swaps in (when non-zero). The index, the instance and the level are whole 64-bit `v0`
    /// values: the word after the low word is the high word (the level's applies to odd `j`).
    const A_INDEX: u32 = 0;
    const A_INDEX_HI: u32 = 7;
    const A_INSTANCE: u32 = 1;
    const A_INSTANCE_HI: u32 = 8;
    const A_SALT: u32 = 2;
    const A_LEVEL_HI: u32 = 9;
    const A_COUNT: u32 = 3;
    const A_COUNT_ON: u32 = 4;
    const A_SWAP: u32 = 5;
    const A_ANIM: u32 = 6;
    /// The fold (two words) of the whole argument registers the rival query was called with.
    const A_SEEN: u32 = 12;
    /// The delta pointer the collision object was moved by.
    const A_MOVED: u32 = 14;

    /// Fixture areas (all within `DATA + 0x5_0000..0x6_0000`).
    const RIDER: u32 = DATA + 0x5_1000;
    const DELTA: u32 = DATA + 0x5_2000;
    const METRIX: u32 = DATA + 0x5_3000;
    const AI: u32 = DATA + 0x5_4000;
    const RIVALS: u32 = DATA + 0x5_5000;
    const RIVAL_SIZE: u32 = 0x200;
    const APP: u32 = DATA + 0x5_6000;
    const MANAGER: u32 = DATA + 0x5_6200;
    const STICK: u32 = DATA + 0x5_7000;
    const WALL: u32 = DATA + 0x5_7800;

    /// Finite float values (the PS2 float has no NaN or infinity).
    const POOL: [f32; 10] = [0.0, 1.0, -1.0, 0.5, 2.5, -7.25, 100.0, 1500.0, 1e-3, 3.0];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    fn ans(c: &mut Cpu, i: u32) -> u32 {
        c.bus.read32(ANS + 4 * i)
    }

    /// A whole 64-bit answer from two words.
    fn ans64(c: &mut Cpu, lo: u32, hi: u32) -> u64 {
        ((ans(c, hi) as u64) << 32) | ans(c, lo) as u64
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    /// `GetRivalLevel(instance, i, j)`: a level from the pair and the salt, with a high word on
    /// odd `j` (so a level of exactly 4 comes with and without one); it also changes what the
    /// caller reads again afterwards (the rider count, the slot of rider `i`), when asked, and
    /// folds the whole argument registers into a RAM word, which the call log compares only on the
    /// low word for a canonical argument.
    fn rival_level(c: &mut Cpu) -> u64 {
        let (a0, a1, a2) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
        let seen = c.bus.read64(ANS + 4 * A_SEEN);
        let seen = seen.rotate_left(9) ^ a0 ^ a1.rotate_left(21) ^ a2.rotate_left(42);
        c.bus.write64(ANS + 4 * A_SEEN, seen);
        let (i, j) = (a1 as u32, a2 as u32);
        if ans(c, A_COUNT_ON) != 0 {
            let count = ans(c, A_COUNT);
            put32(c, AI + AI_RIDER_COUNT, count);
        }
        let swap = ans(c, A_SWAP);
        if swap != 0 {
            put32(c, AI + AI_RIDERS + 4 * (i & 7), swap);
        }
        let low = i
            .wrapping_mul(5)
            .wrapping_add(j.wrapping_mul(3))
            .wrapping_add(ans(c, A_SALT))
            % 6;
        let high = if j & 1 == 1 { ans(c, A_LEVEL_HI) } else { 0 };
        ((high as u64) << 32) | low as u64
    }

    /// `AnimController_Update`: swaps the rider's controller pointer when asked.
    fn anim_update(c: &mut Cpu) -> u32 {
        let anim = ans(c, A_ANIM);
        if anim != 0 {
            put32(c, RIDER + RIDER_ANIM, anim);
        }
        0
    }

    /// `EA_MemSet(p, v, n)`.
    fn mem_set(c: &mut Cpu) -> u32 {
        let p = c.g[A0][0] as u32;
        let v = c.g[A1][0] as u8;
        let n = (c.g[A2][0] as u32).min(0x100);
        for i in 0..n {
            c.bus.write8(p.wrapping_add(i), v);
        }
        p
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let f: fn(&mut Cpu) -> u64 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_find_human s00 OVERRIDE_0010D8F8 f_0010d8f8__generated |c| ans64(c, A_INDEX, A_INDEX_HI);
        fake_aggression s01 OVERRIDE_00155A50 f_00155a50__generated |c| ans64(c, A_INSTANCE, A_INSTANCE_HI);
        fake_rival_level s01 OVERRIDE_00155B50 f_00155b50__generated |c| rival_level(c);
        fake_anim_update s10 OVERRIDE_003123C0 f_003123c0__generated |c| sx(anim_update(c));
        fake_anim_events s10 OVERRIDE_00312490 f_00312490__generated |_| 0;
        fake_collision s10 OVERRIDE_00329B40 f_00329b40__generated |c| {
            let delta = c.g[A1][0] as u32;
            put32(c, ANS + 4 * A_MOVED, delta);
            0
        };
        fake_mem_set s14 OVERRIDE_003E6448 f_003e6448__generated |c| sx(mem_set(c));
    }

    /// Store `v0` after the call: the wrapper of the function that returns a word.
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    /// A scrambled machine at `entry` (with the game image when `image` is set: the real
    /// `Math_Atan`, `Math_SinCos` and `.lit4`), the fakes armed, the stack window and the answers
    /// zeroed, then `fix`.
    fn run(
        typed: fn(&mut Cpu),
        entry: u32,
        image: bool,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4501 ^ entry as u64, 0);
                if image {
                    elf_image(c);
                }
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK - 0x400 + off, 0);
                }
                for i in 0..16 {
                    put32(c, ANS + 4 * i, 0);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The human index the AI keeps at `+0x28`; the result is the rider pointer, or 0 when there
    /// is no human. The index is a whole 64-bit `v0`: eight kinds by seed, canonical and not
    /// (a high word on a valid index, positive or negative; the canonical negatives).
    #[test]
    fn get_human_rider_boundary() {
        store_v0!(t, a_get_human_rider);
        run(t, 0x0010_deb0, false, SEEDS, &|c, r, seed| {
            fill(c, r, AI, 0x100);
            put32(c, APP + APP_MANAGER, MANAGER);
            put32(c, MANAGER + MANAGER_AI, AI);
            put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
            // The human's index is a rider slot (0..5); the typed port halts past the six slots.
            let valid = r.next_u32() % 6;
            let negative_low = pick(r, &[u32::MAX, 0x8000_0000, 0xffff_fff0, 0xc000_0001]);
            let (low, high) = match seed % 8 {
                0 | 1 => (valid, 0),
                2 => (negative_low, u32::MAX),
                3 => (valid, pick(r, &[1, 0x7fff_ffff, 0x1234_5678])),
                4 => (valid, pick(r, &[u32::MAX, 0x8000_0000, 0xdead_beef])),
                // A negative low word always comes sign-extended (`FindHumanRiderIndex`
                // returns an `int`); another high word under it is not a value the game makes.
                5 => (negative_low, u32::MAX),
                6 => (valid, 0),
                _ => (valid, pick(r, &[1, 0x7fff_ffff])),
            };
            put32(c, ANS + 4 * A_INDEX, low);
            put32(c, ANS + 4 * A_INDEX_HI, high);
            let this = r.next_u32();
            args(c, &[this]);
        });
    }

    /// Rivalries off, no riders, and one to six riders (a negative count too): the level
    /// answers of the pairs hit level 4 for some of them; on some seeds the level query changes
    /// the rider count or swaps the rider slot, which the loops must read again. The level is a
    /// whole 64-bit `v0` (odd `j`: a high word, so a low word of 4 is not a rival but is
    /// stored), and the instance goes on as a noncanonical register on some seeds (the fake
    /// folds the whole argument registers into RAM).
    #[test]
    fn ai_update_rivals_boundary() {
        run(a_update_rivals, 0x0010_f878, false, SEEDS, &|c, r, seed| {
            fill(c, r, AI, 0x40);
            for k in 0..8 {
                fill(c, r, RIVALS + RIVAL_SIZE * k, RIVAL_SIZE / 4);
                put32(c, AI + AI_RIDERS + 4 * k, RIVALS + RIVAL_SIZE * k);
            }
            let count = pick(r, &[0, 1, 2, 3, 4, 6, 6, u32::MAX]);
            put32(c, AI + AI_RIDER_COUNT, count);
            let enabled = pick(r, &[0, 1, 1, 1, 7, u32::MAX]);
            put32(c, AI + AI_RIVALS_ENABLED, enabled);
            let instance = r.next_u32();
            put32(c, ANS + 4 * A_INSTANCE, instance);
            let (instance_noise, level_noise) = (r.next_u32() | 1, r.next_u32() | 1);
            if seed % 3 != 0 {
                let high = pick(r, &[u32::MAX, 1, 0x8000_0000, instance_noise]);
                put32(c, ANS + 4 * A_INSTANCE_HI, high);
            }
            if seed % 2 == 0 {
                let high = pick(r, &[u32::MAX, 1, 0x8000_0000, level_noise]);
                put32(c, ANS + 4 * A_LEVEL_HI, high);
            }
            let salt = r.next_u32() % 6;
            put32(c, ANS + 4 * A_SALT, salt);
            if seed % 5 == 0 {
                put32(c, ANS + 4 * A_COUNT_ON, 1);
                let to = pick(r, &[0, 1, 2, 3, 6]);
                put32(c, ANS + 4 * A_COUNT, to);
            }
            if seed % 7 == 0 {
                put32(c, ANS + 4 * A_SWAP, RIVALS + RIVAL_SIZE * 7);
            }
            args(c, &[AI]);
        });
    }

    /// The controller update and the dispatch with the step in `f12`; on some seeds the update
    /// swaps the rider's controller pointer, which the dispatch must read again.
    #[test]
    fn rider_tick_animation_boundary() {
        run(
            a_tick_animation,
            0x0011_eb60,
            false,
            SEEDS,
            &|c, r, seed| {
                fill(c, r, RIDER, 0x300);
                c.f[12] = pickf(r, &POOL);
                let swap = if seed % 3 == 0 { r.next_u32() | 1 } else { 0 };
                put32(c, ANS + 4 * A_ANIM, swap);
                args(c, &[RIDER]);
            },
        );
    }

    /// The four vectors moved by a separate delta, and by a delta that is one of the moved
    /// vectors (read again after each move); the collision object pointer is a word of the rider.
    #[test]
    fn rider_translate_boundary() {
        run(a_translate, 0x0010_6538, false, SEEDS, &|c, r, seed| {
            for w in 0..0x2c0 {
                let v = if w % 3 == 0 {
                    r.edge_f32()
                } else {
                    pickf(r, &POOL)
                };
                put32(c, RIDER + 4 * w, v);
            }
            for w in 0..4 {
                let v = if w == 3 {
                    r.edge_f32()
                } else {
                    pickf(r, &POOL)
                };
                put32(c, DELTA + 4 * w, v);
            }
            let delta = match seed % 6 {
                0 => RIDER + RIDER_TRANSLATED[0],
                1 => RIDER + RIDER_TRANSLATED[2],
                2 => RIDER + RIDER_TRANSLATED[1],
                _ => DELTA,
            };
            args(c, &[RIDER, delta]);
        });
    }

    /// Every field the reset writes starts at random bits (and the trick ids go through the
    /// `EA_MemSet` fake).
    #[test]
    fn rider_metrix_reset_trick_boundary() {
        run(a_reset_trick, 0x0011_7838, false, SEEDS, &|c, r, _| {
            fill(c, r, METRIX, 0x80);
            args(c, &[METRIX]);
        });
    }

    /// A stick vector (x at `STICK`, y at `STICK + 4`, or two of the rider's slews): zero, on an
    /// axis, tiny (within eps), or anywhere in [-1.5, 1.5]^2; steps of pi/4, pi/8 or random; the
    /// real `Math_Atan` / `Math_SinCos` and the game's `.lit4`.
    #[test]
    fn input_quantize_stick_direction_boundary() {
        run(
            a_quantize_stick_direction,
            0x0011_58b8,
            true,
            300,
            &|c, r, seed| {
                let mut comp = |k: u32| -> u32 {
                    match k % 6 {
                        0 => 0,
                        1 => 0x8000_0000,
                        2 => r.f32(0.05),
                        3 => r.edge_f32(),
                        _ => r.f32(1.5),
                    }
                };
                let (x, y) = match seed % 5 {
                    0 => (0, comp(seed / 5)),
                    1 => (comp(seed / 5), 0),
                    _ => (comp(seed / 5), comp(seed / 7 + 3)),
                };
                // A quarter of the seeds: a stack-like pair (the pointer path). The others: the
                // rider's lean and pitch slews (`mSlewed[0].cur` and `[5].cur`, as the prewind
                // release passes them; the value path), on a guest rider for a quarter of the
                // seeds and on a typed rider for half.
                let (xp, yp) = match (seed >> 3) % 4 {
                    0 => (STICK, STICK + 4),
                    _ => (RIDER + 0x1f0, RIDER + 0x22c),
                };
                put32(c, xp, x);
                put32(c, yp, y);
                if (seed >> 3) % 4 >= 2 {
                    c.object::<Rider>(RIDER);
                }
                c.f[12] = match seed % 4 {
                    0 => std::f32::consts::FRAC_PI_4.to_bits(),
                    1 => std::f32::consts::FRAC_PI_8.to_bits(),
                    2 => (0.3f32).to_bits(),
                    _ => r.f32(2.0) & 0x7fff_ffff | 0x3c00_0000,
                };
                c.f[13] = match seed % 3 {
                    0 => (0.1f32).to_bits(),
                    1 => 0,
                    _ => r.f32(0.2) & 0x7fff_ffff,
                };
                args(c, &[RIDER, yp, xp]);
            },
        );
    }

    /// Four random words in [-1, 1] at `addr`.
    fn deflect_vec(c: &mut Cpu, r: &mut Rng, addr: u32) {
        for i in 0..4 {
            let v = r.f32(1.0);
            put32(c, addr + 4 * i, v);
        }
    }

    /// Random up, forward and normal vectors (forward sometimes along the wall normal or the
    /// tangent, so x = 0 or y = 0, and sometimes zero: no turn), random orientation
    /// quaternions; the real `Math_Atan` / `Math_SinCos` and the game's `.lit4`.
    #[test]
    fn rider_deflect_along_wall_boundary() {
        run(
            a_deflect_along_wall,
            0x0010_65b0,
            true,
            300,
            &|c, r, seed| {
                // Up mostly vertical, the wall normal mostly horizontal.
                let up = [r.f32(0.3), 1.0f32.to_bits(), r.f32(0.3), r.next_u32()];
                for (i, w) in up.iter().enumerate() {
                    put32(c, RIDER + RIDER_UP + 4 * i as u32, *w);
                }
                deflect_vec(c, r, WALL + CONTACT_NORMAL);
                let normal_y = r.f32(0.2);
                put32(c, WALL + CONTACT_NORMAL + 4, normal_y);
                deflect_vec(c, r, RIDER + RIDER_ORIENTATION);
                match seed % 6 {
                    0 => {
                        // Zero forward: x = y = 0.
                        for i in 0..4 {
                            put32(c, RIDER + RIDER_FORWARD + 4 * i, 0);
                        }
                    }
                    1 => {
                        // Forward along up with up exactly vertical: both dots are 0.
                        put32(c, RIDER + RIDER_UP, 0);
                        put32(c, RIDER + RIDER_UP + 8, 0);
                        put32(c, RIDER + RIDER_FORWARD, 0);
                        let y = r.f32(1.0);
                        put32(c, RIDER + RIDER_FORWARD + 4, y);
                        put32(c, RIDER + RIDER_FORWARD + 8, 0);
                    }
                    2 => {
                        // Up vertical, normal along x: n along z, t along x; a forward without
                        // x gives x = 0, and y = 0 when its z is.
                        put32(c, RIDER + RIDER_UP, 0);
                        put32(c, RIDER + RIDER_UP + 8, 0);
                        put32(c, WALL + CONTACT_NORMAL, 1.0f32.to_bits());
                        put32(c, WALL + CONTACT_NORMAL + 4, 0);
                        put32(c, WALL + CONTACT_NORMAL + 8, 0);
                        put32(c, RIDER + RIDER_FORWARD, 0);
                        let y = r.f32(1.0);
                        put32(c, RIDER + RIDER_FORWARD + 4, y);
                        let z = pickf(r, &[0.0, 1.0, -1.0, 0.5, -0.5]);
                        put32(c, RIDER + RIDER_FORWARD + 8, z);
                    }
                    _ => deflect_vec(c, r, RIDER + RIDER_FORWARD),
                }
                args(c, &[RIDER, WALL]);
            },
        );
    }
}
