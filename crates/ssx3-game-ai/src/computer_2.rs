//! `src/ai/computer.cpp` (`ComputerActorRider`, the rider AI), native (`docs/plans/single-loop.md`,
//! cluster n7, list `list-n7-ai-computer-2`): the start-gate steering step, the per-level
//! difficulty tables, the "should the path reset" check, the human-rider helpers, the attack target
//! search and the timed event deadline.
//!
//! The AI actor stays in guest RAM through the named offsets below, but for its own fields
//! (`ComputerFields`) and its rider pointer (`+0x18`, the `_vb$6cRider` word, through
//! `ssx3_game_base::vbase`); the rider's named fields go through the typed `Rider`
//! (`read_rider`/`with_rider`). Calls into code that is still register-level (the frame
//! counter, the random generator, the arctangent, the rider state getters, the aggression
//! interface, the rider's virtual `getAIIndex`) stay `gcall`/`gvcall`s by address, so the call logs
//! match the old bodies'. The old bodies leave a float in `f12` for the calls after the angle
//! computations (the angle, or the angle error in the attack search); the boundary oracle compares
//! `f12` and `f13` at every call, so the typed bodies set `f12` where the old ones did.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order. The `.lit4`
//! constants are read from guest memory (`gp - off`) where the old bodies loaded them (the tick
//! pass patches that pool).
//!
//! Tick rate (`ssx3_game_base::tick`): the conversions the hand-written ports had stay, all exact
//! at 60: the start-gate clock is converted to 60 Hz frames before `180 - now` and its jitter
//! re-roll period is `ticks_from_frames60(20)`; the wrong-way and stuck limits of the path-reset
//! check are `ticks_from_frames60(61)` / `(223)`; the attack cooldown is `ticks_from_frames60(120)`;
//! the timed event deadline `seconds * 60` is converted when positive. The `% 6` of the attack
//! search is a load spread and stays in ticks.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames (the velocity copies of
//! the old bodies), register and FCC leftovers, and the stale `a0`..`a3` of calls whose callee does
//! not take them (`AI_GetFrameCounter`, `Math_Atan`, `RandU`, the aggression instance getter).

use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields, with_computer_fields};
use ssx3_game_base::race::{Ai, GameModule, read_air_predictor, read_rider, with_rider};
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ----------------------------------------------------

/// `int AI_GetFrameCounter()` (0x1298c8): the AI tick counter.
const AI_GET_FRAME_COUNTER: u32 = 0x0012_98c8;
/// `u32 RandU()` (0x317810).
const RAND_U: u32 = 0x0031_7810;
/// `Math_Atan(x in f12)` (0x31c228): `f0` out.
const MATH_ATAN: u32 = 0x0031_c228;
/// `BEAggressionInt* BEAggressionInt_GetInstance()` (0x155a50).
const AGGRESSION_INSTANCE: u32 = 0x0015_5a50;

// --- Guest data. ---------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals and `.lit4` constants are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The AI manager pointer, at `gp - 0x848`.
const AI_MANAGER_PTR: u32 = GP_BASE - 0x848;

/// The own fields of the computer rider (`ComputerFields`), at the address `ai + OWN_FIELDS`.
fn own(ai: u32) -> u32 {
    ai.wrapping_add(OWN_FIELDS)
}

// --- Field offsets (`docs/investigation/structs/rider.md`, the AI actor layout). -----------------

/// The AI actor (`ComputerActorRider`): the rider object it drives (the ground motion's
/// `_vb$6cRider` word, read through `vbase`).
const AI_RIDER: u32 = 0x18;
/// The path direction (negative: the course runs the other way).
#[cfg(test)]
const AI_DIR: u32 = 0xe70;
/// Frames the rider has been stuck / heading the wrong way.
#[cfg(test)]
const AI_STUCK_TIME: u32 = 0xe74;
#[cfg(test)]
const AI_WRONG_TIME: u32 = 0xe78;

/// The rider object (`ai->+0x18`): the motion object inside it (`cBeing` part, left in guest RAM:
/// vtable pointer at its first word; slot 7 answers the rider's index in the race).
const R_MOTION: u32 = 0x6c0;
const SLOT_AI_INDEX: u32 = 7;
/// The AI manager: the rider list holder (`+0x84`), its array (`+0xc`), the rider count at `+0x78`
/// of the array.
const AIM_HOLDER: u32 = 0x84;
#[cfg(test)]
const HOLDER_ARRAY: u32 = 0xc;
#[cfg(test)]
const ARRAY_COUNT: u32 = 0x78;

/// The control word with its steering field (6 bits at 12..17) cleared.
const STEER_MASK: u32 = 0xfffc_0fff;

// --- Helpers. ------------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// An FPU constant.
fn fc(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// `div` remainder as the hardware leaves it (`d == 0`: `n`; `MIN / -1`: 0).
fn rem_s(n: i32, d: i32) -> i32 {
    if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    }
}

/// `cvt.w.s` then `cvt.s.w`, minus one when that rounded up: the FPU floor of the old bodies.
fn floor_fpu(x: FpuF32) -> FpuF32 {
    let t = FpuF32::from_i32(x.to_i32());
    if x.lt(t) { t - fc(1.0) } else { t }
}

/// `x - floor(x * inv_two_pi + 0.5) * two_pi` (the angle wrapped into -pi..pi); the two `.lit4`
/// offsets are the constants' places below `gp`.
fn wrap_angle(c: &mut Cpu, x: FpuF32, inv_two_pi: u32, two_pi: u32) -> FpuF32 {
    let inv = lit(c, inv_two_pi);
    let whole = floor_fpu(x * inv + fc(0.5));
    let tp = lit(c, two_pi);
    x - whole * tp
}

/// The `.lit4` entries (offsets below `gp`) an arctangent quadrant fix-up uses.
struct AtanLits {
    /// `+pi/2`: x is 0 and `0 <= y`.
    half_pos: u32,
    /// `-pi/2`: x is 0 and `y < 0`.
    half_neg: u32,
    /// Added when `x < 0` and `0 < y`.
    pi_add: u32,
    /// Subtracted when `x < 0` and not `0 < y`.
    pi_sub: u32,
}

/// `atan2(y, x)` the way the AI code builds it: 0 / plus-minus pi/2 for `x == 0`, else
/// `Math_Atan(y / x)` with a pi fix-up for `x < 0`. The old bodies leave the angle in `f12`
/// (`f12 = y / x` while `Math_Atan` runs), and so do these.
fn heading_angle(c: &mut Cpu, x: FpuF32, y: FpuF32, l: AtanLits) -> R<FpuF32> {
    let angle = if x.eq_s(FpuF32::ZERO) {
        if y.eq_s(FpuF32::ZERO) {
            y
        } else if FpuF32::ZERO.le(y) {
            lit(c, l.half_pos)
        } else {
            lit(c, l.half_neg)
        }
    } else {
        c.f[12] = y.div(x).0;
        gcall(c, MATH_ATAN, NO_ARGS)?;
        let a = FpuF32(c.f[0]);
        if x.lt(FpuF32::ZERO) {
            if FpuF32::ZERO.lt(y) {
                a + lit(c, l.pi_add)
            } else {
                a - lit(c, l.pi_sub)
            }
        } else {
            a
        }
    };
    c.f[12] = angle.0;
    Ok(angle)
}

/// The rider's heading vector (x, y): the second row of its matrix (`+0x1b0`).
fn velocity_xy(c: &mut Cpu, rider: u32) -> (FpuF32, FpuF32) {
    let row = read_rider(c, rider, |r| r.matrix[1]);
    (FpuF32::from_f32(row[0]), FpuF32::from_f32(row[1]))
}

/// `rider->getAIIndex()`: virtual slot 7 of the motion object inside the rider.
fn ai_index(c: &mut Cpu, ai: u32) -> R<i32> {
    let rider = vbase(c, ai.wrapping_add(AI_RIDER));
    Ok(gvcall(c, rider.wrapping_add(R_MOTION), 0, SLOT_AI_INDEX, &[])? as i32)
}

// --- ThinkGate. ----------------------------------------------------------------------------------

/// `void ComputerActorRider_ThinkGate(ComputerActorRider *ai, ControlInput *in)` (0x10b790): the
/// AI's steering input at the start gate.
///
/// `t = 180 - now` (60 Hz frames left of the start countdown; `now` is the AI frame counter, in
/// ticks). Riders with an index below 4 push off (steer +31, `0x1f000`) once
/// `t < 33 - (index - 1) * 10`; riders below index 3 lean back (steer -31, `0x21000`) while
/// `t < 72`. Otherwise the gate jitter `+0xdf0` (a random -1..1, re-rolled every 20 frames) is
/// written, scaled by 31, into the 6-bit steering field.
///
/// Tick rate: off 60 `now` is converted to 60 Hz frames (`now * 60 / rate`) so the thresholds
/// keep their wall-clock times; the re-roll period is `ticks_from_frames60(20)`.
pub fn computer_actor_rider_think_gate(c: &mut Cpu, ai: u32, input: u32) -> R<()> {
    let now = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)? as i32;
    let rate = tick::rate(c);
    let frames = if rate != 60 {
        fc(((now as f64) * 60.0 / rate as f64) as f32)
    } else {
        FpuF32::from_i32(now)
    };
    let left = fc(180.0) - frames;
    let index = ai_index(c, ai)?;
    let push_before = fc(33.0) - FpuF32::from_i32(index.wrapping_sub(1).wrapping_mul(10));

    // The steering bits to or into the cleared field, once one of the two cases applies.
    let mut steer: Option<u32> = None;
    if left.lt(push_before) {
        let index = ai_index(c, ai)?;
        if index < 4 {
            steer = Some(0x1_f000);
        }
    }
    if steer.is_none() && left.lt(fc(72.0)) {
        let index = ai_index(c, ai)?;
        if index < 3 {
            steer = Some(0x2_1000);
        }
    }
    if let Some(bits) = steer {
        let w = rd32(c, input);
        wr32(c, input, (w & STEER_MASK) | bits);
        return Ok(());
    }

    // Re-roll the jitter every 20 frames.
    let tick_now = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)? as i32;
    let period = tick::ticks_from_frames60(c, 20) as i32;
    let jitter = if rem_s(tick_now, period) == 0 {
        // A random 0..1 (the unsigned u32 as a float), scaled.
        let r = gcall(c, RAND_U, NO_ARGS)?;
        let f = if (r as i32) < 0 {
            let half = FpuF32::from_i32(((r >> 1) | (r & 1)) as i32);
            half + half
        } else {
            FpuF32::from_i32(r as i32)
        };
        let k = lit(c, 0x7e0c);
        let v = (f * k).to_f32();
        with_computer_fields(c, own(ai), |o| o.desired_speed = v);
        // A random sign.
        let r = gcall(c, RAND_U, NO_ARGS)?;
        let mut j = FpuF32::from_f32(read_computer_fields(c, own(ai), |o| o.desired_speed));
        if r & 1 == 0 {
            j = -j;
            let v = j.to_f32();
            with_computer_fields(c, own(ai), |o| o.desired_speed = v);
        }
        j
    } else {
        FpuF32::from_f32(read_computer_fields(c, own(ai), |o| o.desired_speed))
    };
    // steer = (int)(jitter * 31) & 0x3f.
    let n = (jitter * fc(31.0)).to_i32() as u32;
    let w = rd32(c, input);
    wr32(c, input, (w & STEER_MASK) | ((n & 0x3f) << 12));
    Ok(())
}

// --- ApplyDifficulty. ----------------------------------------------------------------------------

/// A skill value source: a `.lit4` offset below `gp`, or 0 for the immediate 100.0.
fn skill(c: &mut Cpu, off: u32) -> FpuF32 {
    if off == 0 { fc(100.0) } else { lit(c, off) }
}

/// Table A (levels 1..5, every mode): skill A, skill B, the rider's far-behind threshold, far-ahead
/// threshold and the boost flag it stores (`.lit4` offsets below `gp`; 0 is 100.0).
const LEVELS_A: [(u32, u32, u32, u32, u32); 5] = [
    (0, 0x7dd4, 0x7dd0, 0x7dcc, 0),
    (0x7dc4, 0x7dc8, 0x7dc0, 0x7dbc, 1),
    (0x7db4, 0x7db8, 0x7db0, 0x7dac, 1),
    (0x7da4, 0x7da8, 0x7da0, 0x7d9c, 1),
    (0x7d94, 0x7d98, 0x7d90, 0x7d8c, 1),
];
/// Mode 0 overrides: skill A, skill B, far-ahead threshold.
const LEVELS_MODE0: [(u32, u32, u32); 5] = [
    (0, 0x7d88, 0x7d84),
    (0x7d80, 0x7d7c, 0x7d78),
    (0x7d74, 0x7d70, 0x7d6c),
    (0x7d68, 0x7d64, 0x7d24),
    (0x7d60, 0x7d5c, 0x7d58),
];
/// Mode 2 overrides: skill A, skill B, far-ahead threshold (level 1: both skills 100.0).
const LEVELS_MODE2: [(u32, u32, u32); 5] = [
    (0, 0, 0x7d54),
    (0x7d50, 0x7d4c, 0x7d48),
    (0x7d44, 0x7d40, 0x7d3c),
    (0x7d38, 0x7d34, 0x7d30),
    (0x7d2c, 0x7d28, 0x7d24),
];

/// `void ComputerActorRider_ApplyDifficulty(ComputerActorRider *self, int level, int mode)`
/// (0x10c4f8): choose the AI's skill values and the rider's tuning record for a difficulty level
/// 1..5 (table A); modes 0 and 2 then override both skills and the far-ahead threshold. Skill B is
/// finally scaled by 0.01 (`.lit4` at `gp - 0x7d20`). An unknown level changes nothing but that
/// scaling. (The old body dispatched through the jump tables at `0x456a90`, `0x456ab0` and
/// `0x456ad0`.)
pub fn computer_actor_rider_apply_difficulty(c: &mut Cpu, this: u32, level: u32, mode: u32) {
    let i = level.wrapping_sub(1);
    let in_range = i < 5;
    if in_range {
        let (a, b, behind, ahead, boost) = LEVELS_A[i as usize];
        let rider = vbase(c, this.wrapping_add(AI_RIDER));
        let va = skill(c, a);
        let vb = skill(c, b);
        with_computer_fields(c, own(this), |o| {
            o.rider_difficulty = va.to_f32();
            o.trick_difficulty = vb.to_f32();
        });
        let behind = lit(c, behind).to_f32();
        let ahead = lit(c, ahead).to_f32();
        with_rider(c, rider, |r| {
            r.rubber_band_behind = behind;
            r.rubber_band_ahead = ahead;
            r.glue_strength_level = boost as i32;
        });
    }
    let table = match mode {
        0 => Some(&LEVELS_MODE0),
        2 => Some(&LEVELS_MODE2),
        _ => None,
    };
    if let (Some(t), true) = (table, in_range) {
        let (a, b, ahead) = t[i as usize];
        let rider = vbase(c, this.wrapping_add(AI_RIDER));
        let va = skill(c, a);
        let vb = skill(c, b);
        with_computer_fields(c, own(this), |o| {
            o.rider_difficulty = va.to_f32();
            o.trick_difficulty = vb.to_f32();
        });
        let ahead = lit(c, ahead).to_f32();
        with_rider(c, rider, |r| r.rubber_band_ahead = ahead);
    }
    let b = FpuF32::from_f32(read_computer_fields(c, own(this), |o| o.trick_difficulty));
    let k = lit(c, 0x7d20);
    with_computer_fields(c, own(this), |o| o.trick_difficulty = (b * k).to_f32());
}

// --- InitDifficulty_2. ---------------------------------------------------------------------------

/// `void ComputerActorRider_InitDifficulty_2(ComputerActorRider *self)` (0x10cab8): a tail wrapper
/// around `ComputerActorRider_InitDifficulty` (which reads `a0` only); answers the callee's `v0`.
pub fn computer_actor_rider_init_difficulty_2(c: &mut Cpu, this: u32) -> R<u32> {
    crate::computer_10::call_computer_actor_rider_init_difficulty(c, this)
}

// --- ResetTrickCounts. ---------------------------------------------------------------------------

/// `void ComputerActorRider_ResetTrickCounts(Rider *self)` (0x10d170): zero the fifteen trick-count
/// triplets (`+0xef4 - 0x78`, `+0xef4 - 0x3c` and `+0xef4`, four bytes apart).
pub fn computer_actor_rider_reset_trick_counts(c: &mut Cpu, this: u32) {
    with_computer_fields(c, own(this), |o| {
        o.grab_history_counter = [0; 15];
        o.uber_history_counter = [0; 15];
        o.tweak_history_counter = [0; 15];
    });
}

// --- ShouldResetPath. ----------------------------------------------------------------------------

/// `int ComputerActorRider_ShouldResetPath(ComputerActorRider *self)` (0x10d1a0):
/// `d = wrap(heading - atan2(vel.y, vel.x))`. While the course runs the other way (`dir < 0`) a
/// heading error over pi/3 counts a wrong-way frame (`+0xe78`), otherwise the counter clears. Then
/// the rider's main state: 2 adds a stuck frame (`+0xe74`); 4 with wrong-way frames resets at once
/// (answers 1); 1 or a speed below 1000 clears the stuck counter, and an air predictor height over
/// 30 in state 1 resets (answers 1); anything else adds a stuck frame. Reports stuck when the
/// wrong-way frames reach the limit (`61` frames) or the stuck counter its (`223` frames), except
/// in sub state 8, where the verdict stands; any other sub state needs `dir < 0` as well.
///
/// Tick rate: the two limits are `ticks_from_frames60` of 61 and 223 (exact at 60).
pub fn computer_actor_rider_should_reset_path(c: &mut Cpu, this: u32) -> R<u32> {
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    let (x, y) = velocity_xy(c, rider);
    let angle = heading_angle(
        c,
        x,
        y,
        AtanLits {
            half_pos: 0x7d14,
            half_neg: 0x7d18,
            pi_add: 0x7d10,
            pi_sub: 0x7d0c,
        },
    )?;

    // d = wrap(heading - angle).
    let heading = FpuF32::from_f32(read_rider(c, rider, |r| r.path_heading));
    let err = heading - angle;
    let d = wrap_angle(c, err, 0x7d08, 0x7d04);
    let dir = read_computer_fields(c, own(this), |o| o.target_id);
    let wrong_time = if dir >= 0 {
        0
    } else {
        let limit = lit(c, 0x7d00);
        if limit.lt(d.abs()) {
            (read_computer_fields(c, own(this), |o| o.bad_heading_time) as u32).wrapping_add(1)
        } else {
            0
        }
    };
    with_computer_fields(c, own(this), |o| o.bad_heading_time = wrong_time as i32);

    let wrong_limit = tick::ticks_from_frames60(c, 61) as i64;
    let mut wrong = !((wrong_time as i32 as i64) < wrong_limit);
    let mut add_stuck = false;
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    if crate::rider_accessors::call_get_main_state(c, rider)? == 2 {
        wrong = false;
        add_stuck = true;
    } else {
        // State 4 with wrong-way frames resets at once.
        let rider = vbase(c, this.wrapping_add(AI_RIDER));
        if crate::rider_accessors::call_get_main_state(c, rider)? == 4
            && read_computer_fields(c, own(this), |o| o.bad_heading_time) > 0
        {
            return Ok(1);
        }
        // State 1 or a speed below 1000 clears the stuck counter.
        let rider = vbase(c, this.wrapping_add(AI_RIDER));
        let mut check_predictor = true;
        if crate::rider_accessors::call_get_main_state(c, rider)? == 1 {
            with_computer_fields(c, own(this), |o| o.wander_time = 0);
        } else {
            let rider = vbase(c, this.wrapping_add(AI_RIDER));
            let speed = FpuF32::from_f32(read_rider(c, rider, |r| r.path_dist_xy));
            if speed.lt(fc(1000.0)) {
                with_computer_fields(c, own(this), |o| o.wander_time = 0);
            } else {
                add_stuck = true;
                check_predictor = false;
            }
        }
        if check_predictor {
            // State 1 with the predictor more than 30 above resets.
            wrong = false;
            let rider = vbase(c, this.wrapping_add(AI_RIDER));
            if crate::rider_accessors::call_get_main_state(c, rider)? == 1 {
                let rider = vbase(c, this.wrapping_add(AI_RIDER));
                let pred = read_rider(c, rider, |r| r.air_predictor);
                let height = FpuF32::from_f32(read_air_predictor(c, pred, |a| a.cur_air_time));
                if fc(30.0).lt(height) {
                    return Ok(1);
                }
            }
        }
    }
    if add_stuck {
        with_computer_fields(c, own(this), |o| {
            o.wander_time = o.wander_time.wrapping_add(1)
        });
    }

    // stuck = wrong || stuck frames at the limit.
    let stuck_limit = tick::ticks_from_frames60(c, 223) as i64;
    let stuck_time = read_computer_fields(c, own(this), |o| o.wander_time) as i64;
    let stuck = wrong || !(stuck_time < stuck_limit);
    // Sub state 8 keeps the verdict; any other needs dir < 0 too.
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    if crate::rider_accessors::call_get_sub_state(c, rider)? == 8 {
        return Ok(stuck as u32);
    }
    if stuck {
        let dir = read_computer_fields(c, own(this), |o| o.target_id);
        Ok((dir < 0) as u32)
    } else {
        Ok(0)
    }
}

// --- Human rider helpers. ------------------------------------------------------------------------

/// `int ComputerActorRider_FindHumanRiderIndex(ComputerActor *self)` (0x10d8f8): the index of the
/// first of the rider's six relations (`+0x0`, stride 0x24) whose `valid` and `is_human` words are
/// both set, or -1.
pub fn computer_actor_rider_find_human_rider_index(c: &mut Cpu, this: u32) -> u32 {
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    let found = read_rider(c, rider, |r| {
        r.relations
            .iter()
            .position(|p| p.valid != 0 && p.is_human != 0)
    });
    found.map_or(u32::MAX, |i| i as u32)
}

/// The shared tail of `IsFarBehindHuman` / `IsFarAheadOfHuman`: the human rider's finish distance
/// minus this actor's rider's (`+0x4d0`), against the rider's threshold at `threshold_off`.
fn far_from_human(c: &mut Cpu, this: u32, behind: bool) -> R<u32> {
    let human = crate::rider_motion::call_get_human_rider(c, this)?;
    if human == 0 {
        return Ok(0);
    }
    crate::computer_4::call_rider_get_dist_to_finish(c, human)?;
    let human_dist = FpuF32(c.f[0]);
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    let (own, threshold) = read_rider(c, rider, |r| {
        let threshold = if behind {
            r.rubber_band_behind
        } else {
            r.rubber_band_ahead
        };
        (r.dist_to_finish, threshold)
    });
    let (own, threshold) = (FpuF32::from_f32(own), FpuF32::from_f32(threshold));
    let diff = human_dist - own;
    let far = if behind {
        diff.lt(threshold)
    } else {
        threshold.lt(diff)
    };
    Ok(far as u32)
}

/// `bool ComputerActorRider_IsFarBehindHuman(ComputerActorRider *self)` (0x10d938): false without a
/// human rider; else the human's finish distance minus this actor's rider's is below the rider's
/// threshold (`+0xdc`).
pub fn computer_actor_rider_is_far_behind_human(c: &mut Cpu, this: u32) -> R<u32> {
    far_from_human(c, this, true)
}

/// `bool ComputerActorRider_IsFarAheadOfHuman(ComputerActorRider *self)` (0x10d990): false without
/// a human rider; else the rider's threshold (`+0xe0`) is below the human's finish distance minus
/// this actor's rider's.
pub fn computer_actor_rider_is_far_ahead_of_human(c: &mut Cpu, this: u32) -> R<u32> {
    far_from_human(c, this, false)
}

/// `bool ComputerActorRider_IsRivalTarget(ComputerActor *self, uint id)` (0x10d9e8): false unless
/// the actor's rider (`+0x18`) has an opponent record (`+0xf0`) whose id (`+0xf8`) equals `id`.
pub fn computer_actor_rider_is_rival_target(c: &mut Cpu, this: u32, id: u32) -> u32 {
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    read_rider(c, rider, |r| {
        r.pissed_off != 0 && r.pissed_ai_index as u32 == id
    }) as u32
}

// --- FindAttackTarget. ---------------------------------------------------------------------------

/// `bool ComputerActorRider_FindAttackTarget(ComputerActorRider *ai, int *side)` (0x10dbf0): on
/// every 6th tick, look for another rider (not our own index) closer than 200 whose direction
/// differs from our velocity's heading by between pi/6 and 5 pi/6, against whom the aggression
/// interface gives a rival level of at least 3, when the last attack is more than 120 frames
/// old. Writes the side (`error > 0`) to `*side`, stamps the attack time (rider `+0xf4`) and
/// answers 1; else 0.
///
/// The old body leaves the heading error (`angle - the other rider's direction`) in `f12` for the
/// calls after it, and so does this one.
///
/// Tick rate: the cooldown is `ticks_from_frames60(120)` ticks (exact at 60). The `% 6` spreads
/// the search over ticks and stays in ticks.
pub fn computer_actor_rider_find_attack_target(c: &mut Cpu, ai: u32, side: u32) -> R<u32> {
    search_attack_target(c, ai, &mut |c: &mut Cpu, right| wr32(c, side, right as u32))
}

/// [`computer_actor_rider_find_attack_target`] for typed callers: whether the target is on the
/// right, if there is one.
pub(crate) fn computer_actor_rider_find_attack_side(c: &mut Cpu, ai: u32) -> R<Option<bool>> {
    let mut side = None;
    search_attack_target(c, ai, &mut |_: &mut Cpu, right| side = Some(right))?;
    Ok(side)
}

/// The search. `publish` gets the side before the attack time is asked for.
fn search_attack_target(c: &mut Cpu, ai: u32, publish: &mut impl FnMut(&mut Cpu, bool)) -> R<u32> {
    let now = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)? as i32;
    if rem_s(now, 6) != 0 {
        return Ok(0);
    }
    let mgr = rd32(c, AI_MANAGER_PTR);
    let holder = rd32(c, mgr.wrapping_add(AIM_HOLDER));
    let array = c.read_object::<GameModule, _>(holder, |g| g.ai);
    let count = c.read_object::<Ai, _>(array, |a| a.riders_allocated);
    if count <= 0 {
        return Ok(0);
    }
    let lo = lit(c, 0x7cdc);
    let hi = lit(c, 0x7cd8);
    let mut i: i32 = 0;
    loop {
        if attack_candidate(c, ai, publish, i as u32, lo, hi)? {
            return Ok(1);
        }
        i = i.wrapping_add(1);
        let count = c.read_object::<Ai, _>(array, |a| a.riders_allocated);
        if i >= count {
            return Ok(0);
        }
    }
}

/// One rider `i` of `FindAttackTarget`: true when it is the target (the side is published and the
/// attack time written), false to go on with the next one.
fn attack_candidate(
    c: &mut Cpu,
    ai: u32,
    publish: &mut impl FnMut(&mut Cpu, bool),
    i: u32,
    lo: FpuF32,
    hi: FpuF32,
) -> R<bool> {
    // Not ourselves.
    let own = ai_index(c, ai)? as u32;
    if own == i {
        return Ok(false);
    }
    // Closer than 200.
    let rider = vbase(c, ai.wrapping_add(AI_RIDER));
    let dist = read_rider(c, rider, |r| r.relations[i as usize].distance);
    if !FpuF32::from_f32(dist).lt(fc(200.0)) {
        return Ok(false);
    }

    // The direction of our velocity; the error against the one to rider i, wrapped.
    let (x, y) = velocity_xy(c, rider);
    let angle = heading_angle(
        c,
        x,
        y,
        AtanLits {
            half_pos: 0x7cd0,
            half_neg: 0x7cd4,
            pi_add: 0x7ce0,
            pi_sub: 0x7ce0,
        },
    )?;
    let rider = vbase(c, ai.wrapping_add(AI_RIDER));
    let other = FpuF32::from_f32(read_rider(c, rider, |r| r.relations[i as usize].angle));
    let err = angle - other;
    c.f[12] = err.0;
    let d = wrap_angle(c, err, 0x7ccc, 0x7cc8);
    let ad = d.abs();
    // |d| between lo and hi.
    if !lo.lt(ad) || !ad.lt(hi) {
        return Ok(false);
    }

    // A rival (level 3 or more).
    let _instance = gcall(c, AGGRESSION_INSTANCE, NO_ARGS)?;
    let index = ai_index(c, ai)?;
    let level = ssx3_game_be::player_queries::call_rival_level(c, index as u32, i)? as i32;
    if level < 3 {
        return Ok(false);
    }

    // The cooldown: last attack + 120 frames is before now.
    let rider = vbase(c, ai.wrapping_add(AI_RIDER));
    let last = read_rider(c, rider, |r| r.last_punch_tick) as u32;
    let cooldown = tick::ticks_from_frames60(c, 120);
    let deadline = last.wrapping_add(cooldown) as i32;
    let now = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)? as i32;
    if !(deadline < now) {
        return Ok(false);
    }

    // Attack: the side is d > 0; stamp the time.
    publish(c, FpuF32::ZERO.lt(d));
    let stamp = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)?;
    let rider = vbase(c, ai.wrapping_add(AI_RIDER));
    with_rider(c, rider, |r| r.last_punch_tick = stamp as i32);
    Ok(true)
}

// --- Rider_SetTimedEvent. ------------------------------------------------------------------------

/// `void Rider_SetTimedEvent(Rider *self, int mode, float seconds)` (0x10e028): the boost timer.
/// `mode == 0` clears it (`+0x358 = 0`, deadline `+0x354 = -1`); otherwise `+0x358 = mode` and the
/// deadline is the AI frame counter plus `seconds * 60` (truncated).
///
/// Tick rate: the counter it is added to counts ticks (one per tick), so off 60 a positive
/// `seconds * 60` is converted with `ticks_from_frames60` (exact at 60).
pub fn rider_set_timed_event(c: &mut Cpu, this: u32, mode: u32, seconds: FpuF32) -> R<()> {
    if mode == 0 {
        with_rider(c, this, |r| {
            r.reaction_event_type = 0;
            r.reaction_event_tick = -1;
        });
        return Ok(());
    }
    let mut frames = (seconds * fc(60.0)).to_i32();
    if tick::rate(c) != 60 && frames > 0 {
        frames = tick::ticks_from_frames60(c, frames as u32) as i32;
    }
    let now = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)?;
    with_rider(c, this, |r| {
        r.reaction_event_type = mode as i32;
        r.reaction_event_tick = now.wrapping_add(frames as u32) as i32;
    });
    Ok(())
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Put the caller's return address back (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The same with a 32-bit result in `v0`.
fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_computer_actor_rider_think_gate(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_think_gate)
}

fn e_computer_actor_rider_think_gate(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_think_gate(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_apply_difficulty(c: &mut Cpu) {
    let ra = c.g[RA][0];
    computer_actor_rider_apply_difficulty(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, Ok(()));
}

fn a_computer_actor_rider_init_difficulty_2(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_init_difficulty_2)
}

fn e_computer_actor_rider_init_difficulty_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_init_difficulty_2(
        c,
        a.w(0),
    )?))
}

fn a_computer_actor_rider_reset_trick_counts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    computer_actor_rider_reset_trick_counts(c, arg(c, 0));
    done_void(c, ra, Ok(()));
}

fn a_computer_actor_rider_should_reset_path(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_should_reset_path)
}

fn e_computer_actor_rider_should_reset_path(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_should_reset_path(
        c,
        a.w(0),
    )?))
}

fn a_computer_actor_rider_find_human_rider_index(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_find_human_rider_index)
}

fn e_computer_actor_rider_find_human_rider_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_find_human_rider_index(
        c,
        a.w(0),
    )))
}

fn a_computer_actor_rider_is_far_behind_human(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_is_far_behind_human)
}

fn e_computer_actor_rider_is_far_behind_human(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_is_far_behind_human(
        c,
        a.w(0),
    )?))
}

fn a_computer_actor_rider_is_far_ahead_of_human(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_is_far_ahead_of_human)
}

fn e_computer_actor_rider_is_far_ahead_of_human(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_is_far_ahead_of_human(
        c,
        a.w(0),
    )?))
}

fn a_computer_actor_rider_is_rival_target(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_is_rival_target)
}

fn e_computer_actor_rider_is_rival_target(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_is_rival_target(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_computer_actor_rider_find_attack_target(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_find_attack_target)
}

fn e_computer_actor_rider_find_attack_target(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_find_attack_target(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_rider_set_timed_event(c: &mut Cpu) {
    adapt(c, e_rider_set_timed_event)
}

fn e_rider_set_timed_event(c: &mut Cpu, a: &Args) -> Done {
    let seconds = a.f(0);
    rider_set_timed_event(c, a.w(0), a.w(1), seconds)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ComputerActorRider_ApplyDifficulty called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_apply_difficulty(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010c4f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_apply_difficulty)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        computer_actor_rider_apply_difficulty(c, x0, x1, x2);
        done_void(c, ra, Ok(()));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_InitDifficulty_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_init_difficulty_2(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010cab8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_init_difficulty_2)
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
        let r = computer_actor_rider_init_difficulty_2(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_IsRivalTarget called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_is_rival_target(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010d9e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_is_rival_target)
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
        let v = computer_actor_rider_is_rival_target(c, x0, x1);
        done_u32(c, ra, Ok(v));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_SetTimedEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_set_timed_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010e028;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_set_timed_event)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let seconds = ssx3_game_base::ps2f::FpuF32(f0);
        let r = rider_set_timed_event(c, x0, x1, seconds);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_b790,
        a_computer_actor_rider_think_gate,
        "ComputerActorRider_ThinkGate",
    ),
    (
        0x0010_c4f8,
        a_computer_actor_rider_apply_difficulty,
        "ComputerActorRider_ApplyDifficulty",
    ),
    (
        0x0010_cab8,
        a_computer_actor_rider_init_difficulty_2,
        "ComputerActorRider_InitDifficulty_2",
    ),
    (
        0x0010_d170,
        a_computer_actor_rider_reset_trick_counts,
        "ComputerActorRider_ResetTrickCounts",
    ),
    (
        0x0010_d1a0,
        a_computer_actor_rider_should_reset_path,
        "ComputerActorRider_ShouldResetPath",
    ),
    (
        0x0010_d8f8,
        a_computer_actor_rider_find_human_rider_index,
        "ComputerActorRider_FindHumanRiderIndex",
    ),
    (
        0x0010_d938,
        a_computer_actor_rider_is_far_behind_human,
        "ComputerActorRider_IsFarBehindHuman",
    ),
    (
        0x0010_d990,
        a_computer_actor_rider_is_far_ahead_of_human,
        "ComputerActorRider_IsFarAheadOfHuman",
    ),
    (
        0x0010_d9e8,
        a_computer_actor_rider_is_rival_target,
        "ComputerActorRider_IsRivalTarget",
    ),
    (
        0x0010_dbf0,
        a_computer_actor_rider_find_attack_target,
        "ComputerActorRider_FindAttackTarget",
    ),
    (0x0010_e028, a_rider_set_timed_event, "Rider_SetTimedEvent"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Rider offsets the fixtures write raw (`Rider` fields: `matrix[1]`, `path_heading`,
    /// `path_dist_xy`, `dist_to_finish`, `air_predictor`, `rubber_band_*`, `pissed_off`,
    /// `pissed_ai_index`, `last_punch_tick`, `reaction_event_*`, `relations`).
    const R_VELOCITY: u32 = 0x1b0;
    const R_HEADING: u32 = 0x4cc;
    const R_SPEED: u32 = 0x4c8;
    const R_DIST_TO_FINISH: u32 = 0x4d0;
    const R_AIR_PREDICTOR: u32 = 0x788;
    /// The air predictor's height (`cur_air_time`).
    const AIRPRED_HEIGHT: u32 = 0xa0;
    const R_FAR_BEHIND: u32 = 0xdc;
    const R_FAR_AHEAD: u32 = 0xe0;
    const R_HAS_ID: u32 = 0xf0;
    const R_ID: u32 = 0xf8;
    const R_LAST_ATTACK: u32 = 0xf4;
    const LINK_SIZE: u32 = 0x24;
    const LINKS: u32 = 6;
    const LINK_DIST: u32 = 0x8;
    const LINK_ANGLE: u32 = 0xc;
    const R_TIMER_DEADLINE: u32 = 0x354;
    const R_TIMER_MODE: u32 = 0x358;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, fill, put_vec, put_words};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 400;
    /// The gate word of this unit's fakes (the real bodies run when it is off), the words where
    /// the wrappers store `v0`, and the call counters of the fakes.
    const GATE: u32 = DATA + 0x6280;
    const MAGIC: u32 = 0x5e07_0028;
    const RESF: u32 = DATA + 0x6284;
    const RES: u32 = DATA + 0x6288;
    const CNT: u32 = DATA + 0x62c0;
    /// Fixture data (`DATA + 0x10000..0x40000`): the answers the fakes give.
    const ANS: u32 = DATA + 0x30000;
    const A_SUB_STATE: u32 = ANS;
    const A_HUMAN: u32 = ANS + 4;
    const A_DIST: u32 = ANS + 8;
    const A_INST: u32 = ANS + 12;
    const A_INIT_V0: u32 = ANS + 16;
    /// Tables the fakes index by their call counter (mod 4 or 6).
    const T_FC: u32 = ANS + 0x40;
    const T_RAND: u32 = ANS + 0x60;
    const T_IDX: u32 = ANS + 0x80;
    const T_MAIN: u32 = ANS + 0xa0;
    const T_LVL: u32 = ANS + 0xc0;
    /// The objects.
    const F: u32 = DATA + 0x10000;
    const AI: u32 = F;
    const RIDER: u32 = F + 0x1000;
    const INPUT: u32 = F + 0x2100;
    const VT: u32 = F + 0x2200;
    const AIMGR: u32 = F + 0x2800;
    const HOLDER: u32 = F + 0x2900;
    const ARRAY: u32 = F + 0x2a00;
    const AIR: u32 = F + 0x3200;
    const OUT: u32 = F + 0x3300;
    /// A guest function with an override slot, the target of the `getAIIndex` virtual method.
    const AIINDEX_FN: u32 = 0x0010_bc98;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i].to_bits()
    }

    fn put_lit(c: &mut Cpu, off: u32, v: u32) {
        put32(c, GAME_GP - off, v);
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed (words the old body reads but never writes), then `fix`. In about half of
    /// the runs whose actor names `RIDER`, its `_vb$6cRider` word is then a live typed word with
    /// wrong bytes behind it (after every raw write; the choice is a hash of the seed, so it does
    /// not follow the fixtures' `seed % n` cases).
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_2800 ^ entry as u64, 0);
                c.pc = entry;
                for a in (STACK - 0x400..STACK).step_by(4) {
                    c.bus.write32(a, 0);
                }
                c.bus.write64(RES, 0);
                c.bus.write32(RESF, 0);
                fix(c, &mut r, seed);
                if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 && c.bus.read32(AI + AI_RIDER) == RIDER
                {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, AI + AI_RIDER);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ---------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// The next call index of fake counter `k`.
    fn next_call(c: &mut Cpu, k: u32) -> u32 {
        let n = c.bus.read32(CNT + 4 * k);
        c.bus.write32(CNT + 4 * k, n + 1);
        n
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
                for k in 0..8 {
                    c.bus.write32(CNT + 4 * k, 0);
                }
            }
        };
    }

    gated_fakes! {
        fake_frame_counter s00 OVERRIDE_001298C8 f_001298c8__generated |c| {
            let n = next_call(c, 0);
            let v = c.bus.read32(T_FC + 4 * (n % 4));
            answer(c, v)
        };
        fake_rand s10 OVERRIDE_00317810 f_00317810__generated |c| {
            let n = next_call(c, 1);
            let v = c.bus.read32(T_RAND + 4 * (n % 4));
            answer(c, v)
        };
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.5) + fc(0.25)).0)
        };
        fake_index s00 OVERRIDE_0010BC98 f_0010bc98__generated |c| {
            let n = next_call(c, 2);
            let v = c.bus.read32(T_IDX + 4 * (n % 4));
            answer(c, v)
        };
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let n = next_call(c, 3);
            let v = c.bus.read32(T_MAIN + 4 * (n % 6));
            answer(c, v)
        };
        fake_sub_state s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let v = c.bus.read32(A_SUB_STATE);
            answer(c, v)
        };
        fake_human s00 OVERRIDE_0010DEB0 f_0010deb0__generated |c| {
            let v = c.bus.read32(A_HUMAN);
            answer(c, v)
        };
        fake_dist s00 OVERRIDE_00113128 f_00113128__generated |c| {
            let v = c.bus.read32(A_DIST);
            answer_f(c, v)
        };
        fake_agg_instance s01 OVERRIDE_00155A50 f_00155a50__generated |c| {
            let v = c.bus.read32(A_INST);
            answer(c, v)
        };
        fake_agg_level s01 OVERRIDE_00155B50 f_00155b50__generated |c| {
            let n = next_call(c, 4);
            let v = c.bus.read32(T_LVL + 4 * (n % 4));
            answer(c, v)
        };
        fake_init_difficulty s00 OVERRIDE_0010C758 f_0010c758__generated |c| {
            let v = c.bus.read32(A_INIT_V0);
            answer(c, v)
        };
    }

    /// The rider at `rider` with the motion object's vtable (slot 7: a random `this` delta and the
    /// faked `getAIIndex`) and the answers of the index fake.
    fn motion_fixture(c: &mut Cpu, r: &mut Rng, rider: u32) {
        put32(c, rider + R_MOTION, VT);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VT + 0x38, delta as u16);
        put32(c, VT + 0x3c, AIINDEX_FN);
        for i in 0..4 {
            let v = pick(r, &[0, 1, 2, 3, 4, 5, 0xffff_ffff, 3, 1, 2]);
            put32(c, T_IDX + 4 * i, v);
        }
    }

    // --- ThinkGate. --------------------------------------------------------------------------------

    /// The gate step: the clock around the push-off / lean-back thresholds for every rider index
    /// (0..5, -1), the second index query failing the `< 4` / `< 3` tests, the jitter re-rolled or
    /// kept (the second counter on / off the 20-tick period), the random answers with and without
    /// the top bit and with an odd / even sign roll, and the input word with random old bits.
    fn gate_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        fill(c, r, AI, 0x400);
        fill(c, r, RIDER, 0x400);
        fill(c, r, INPUT, 4);
        put32(c, AI + AI_RIDER, RIDER);
        motion_fixture(c, r, RIDER);
        let now = pick(
            r,
            &[
                0,
                100,
                120,
                140,
                150,
                157,
                160,
                167,
                170,
                175,
                177,
                179,
                180,
                181,
                200,
                108,
                114,
                0x7fff_ffff,
                0x8000_0000,
            ],
        );
        put32(c, T_FC, now);
        let second = pick(r, &[0, 20, 40, 21, 0xffff_ffec, 7, 0x8000_0000, 60]);
        put32(c, T_FC + 4, second);
        for i in 0..4 {
            let v = r.next_u32();
            put32(c, T_RAND + 4 * i, v);
        }
        let k = pick(r, &[0x3c23_d70a, 0x3c23_d70a, 0x3f80_0000, 0]);
        put_lit(c, 0x7e0c, k);
        args(c, &[AI, INPUT]);
    }

    #[test]
    fn think_gate_boundary() {
        run(
            a_computer_actor_rider_think_gate,
            0x0010_b790,
            2000,
            &|c, r, _| gate_fixture(c, r),
        );
    }

    /// Typed only, at 120 Hz: the clock is halved into 60 Hz frames, so tick 240 is 120 frames
    /// (60 left: the lean-back window for index 1) while at 60 Hz tick 240 is long past the
    /// push-off time.
    #[test]
    fn think_gate_rate() {
        for (hz, bits) in [(60u32, 0x1_f000u32), (120, 0x2_1000)] {
            let mut c = crate::difftest::fresh();
            let mut r = Rng(0x5e07_2801);
            gate_fixture(&mut c, &mut r);
            tick::set_for_test(&mut c, hz);
            put32(&mut c, T_FC, 240);
            for i in 0..4 {
                put32(&mut c, T_IDX + 4 * i, 1);
            }
            put32(&mut c, INPUT, 0);
            let res = computer_actor_rider_think_gate(&mut c, AI, INPUT);
            assert!(res.is_ok());
            assert_eq!(c.bus.read32(INPUT), bits, "rate {hz}");
        }
    }

    // --- ApplyDifficulty. --------------------------------------------------------------------------

    /// Every level (0, 1..5, 6, large, -1, minimum) in every mode (0, 2, others): the `.lit4`
    /// entries hold distinct random floats (so a wrong source shows), the jump tables hold the
    /// real targets (the old body dispatches through them).
    #[test]
    fn apply_difficulty_boundary() {
        run(
            a_computer_actor_rider_apply_difficulty,
            0x0010_c4f8,
            SEEDS,
            &|c, r, seed| {
                fill(c, r, AI, 0x400);
                fill(c, r, RIDER, 0x400);
                put32(c, AI + AI_RIDER, RIDER);
                put_words(
                    c,
                    0x456a90,
                    &[0x10c524, 0x10c55c, 0x10c584, 0x10c5ac, 0x10c5d4],
                );
                put_words(
                    c,
                    0x456ab0,
                    &[0x10c638, 0x10c650, 0x10c664, 0x10c678, 0x10c688],
                );
                put_words(
                    c,
                    0x456ad0,
                    &[0x10c6cc, 0x10c6ec, 0x10c700, 0x10c714, 0x10c728],
                );
                for off in (0x7d20..=0x7dd4u32).step_by(4) {
                    let v = r.f32(100_000.0);
                    put_lit(c, off, v);
                }
                let level = match seed % 12 {
                    s @ 0..=6 => s,
                    7 => 100,
                    8 => 0xffff_ffff,
                    9 => 0x8000_0000,
                    s => s - 9,
                };
                let mode = pick(r, &[0, 0, 2, 2, 1, 3, 0xffff_ffff]);
                args(c, &[AI, level, mode]);
            },
        );
    }

    // --- InitDifficulty_2. -------------------------------------------------------------------------

    /// The forwarder: `InitDifficulty` (a fake) gets `this`, its `v0` comes back.
    #[test]
    fn init_difficulty_2_boundary() {
        store_v0!(t, a_computer_actor_rider_init_difficulty_2);
        run(t, 0x0010_cab8, 100, &|c, r, _| {
            arm(c);
            let v = pick(r, &[0, 1, 0xffff_ffff, 0x1234_5678]);
            put32(c, A_INIT_V0, v);
            let this = pick(r, &[AI, AI + 0x40, RIDER]);
            args(c, &[this]);
        });
    }

    // --- ResetTrickCounts. -------------------------------------------------------------------------

    /// The fifteen triplets are zeroed and nothing around them is touched (random words all
    /// around, the base moved by a few quadwords).
    #[test]
    fn reset_trick_counts_boundary() {
        run(
            a_computer_actor_rider_reset_trick_counts,
            0x0010_d170,
            SEEDS,
            &|c, r, seed| {
                fill(c, r, RIDER, 0x800);
                args(c, &[RIDER + 0x10 * (seed % 4)]);
            },
        );
    }

    // --- ShouldResetPath. --------------------------------------------------------------------------

    /// The velocity in the structured modes (x and y zero, positive or negative: all the angle
    /// cases, the arctangent fake landing on either side of the quadrant fix-ups) or random, the
    /// heading error around pi/3, the direction negative or not, the wrong-way and stuck counters
    /// around their limits, every main state per call (1, 2, 3, 4, 0), the speed around 1000, the
    /// predictor height around 30 and the sub state 8 or not. Wild runs put random floats into the
    /// `.lit4` entries.
    fn reset_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        fill(c, r, AI, 0x400);
        fill(c, r, RIDER, 0x400);
        fill(c, r, AIR, 0x40);
        put32(c, AI + AI_RIDER, RIDER);
        put32(c, RIDER + R_AIR_PREDICTOR, AIR);
        let axis = [0.0f32, 1.0, -1.0, 2.0, -2.0, 5.0];
        if r.next_u32() % 4 == 0 {
            let v = [r.f32(50.0), r.f32(50.0), r.f32(50.0), r.f32(50.0)];
            put_vec(c, RIDER + R_VELOCITY, v);
        } else {
            let v = [pickf(r, &axis), pickf(r, &axis), 0, 0];
            put_vec(c, RIDER + R_VELOCITY, v);
        }
        let heading = pickf(r, &[0.0, 1.0, -1.0, 1.5, -1.5, 3.0, -3.0, 0.5, 7.0, 0.25]);
        put32(c, RIDER + R_HEADING, heading);
        let speed = pickf(r, &[0.0, 500.0, 999.0, 1000.0, 1500.0, 3000.0]);
        put32(c, RIDER + R_SPEED, speed);
        let h = pickf(r, &[0.0, 30.0, 31.0, 15.0, -5.0, 100.0]);
        put32(c, AIR + AIRPRED_HEIGHT, h);
        let dir = pick(
            r,
            &[0, 0xffff_ffff, 1, 0x8000_0000, 0xffff_fffb, 0xffff_ffff],
        );
        put32(c, AI + AI_DIR, dir);
        let wrong = pick(r, &[0, 1, 60, 61, 62, 0xffff_ffff, 100, 59]);
        put32(c, AI + AI_WRONG_TIME, wrong);
        let stuck = pick(r, &[0, 222, 223, 224, 100, 0xffff_ffff, 221]);
        put32(c, AI + AI_STUCK_TIME, stuck);
        for i in 0..6 {
            let v = pick(r, &[1, 2, 3, 4, 0, 1, 2, 4, 1]);
            put32(c, T_MAIN + 4 * i, v);
        }
        let sub = pick(r, &[8, 3, 0, 8]);
        put32(c, A_SUB_STATE, sub);
        let real: [(u32, u32); 7] = [
            (0x7d18, 0xbfc9_0fdb),
            (0x7d14, 0x3fc9_0fdb),
            (0x7d10, 0x4049_0fdb),
            (0x7d0c, 0x4049_0fdb),
            (0x7d08, 0x3e22_f983),
            (0x7d04, 0x40c9_0fdb),
            (0x7d00, 0x3f86_0a92),
        ];
        let wild = r.next_u32() % 6 == 0;
        for (off, bits) in real {
            let v = if wild { r.edge_f32() } else { bits };
            put_lit(c, off, v);
        }
        args(c, &[AI]);
    }

    #[test]
    fn should_reset_path_boundary() {
        store_v0!(t, a_computer_actor_rider_should_reset_path);
        run(t, 0x0010_d1a0, 3000, &|c, r, _| reset_fixture(c, r));
    }

    /// Typed only, at 120 Hz: the stuck limit is 446 ticks (223 frames), so in main state 2 (one
    /// more stuck tick, the verdict kept in sub state 8) a counter of 444 does not report, 445
    /// does, where at 60 Hz both are far past 223.
    #[test]
    fn should_reset_path_rate() {
        for (hz, stuck, reports) in [(120u32, 444u32, false), (120, 445, true), (60, 444, true)] {
            let mut c = crate::difftest::fresh();
            let mut r = Rng(0x5e07_2802);
            reset_fixture(&mut c, &mut r);
            tick::set_for_test(&mut c, hz);
            put_vec(&mut c, RIDER + R_VELOCITY, [0, 0, 0, 0]);
            put32(&mut c, AI + AI_DIR, 1);
            put32(&mut c, AI + AI_STUCK_TIME, stuck);
            put32(&mut c, AI + AI_WRONG_TIME, 0);
            for i in 0..6 {
                put32(&mut c, T_MAIN + 4 * i, 2);
            }
            put32(&mut c, A_SUB_STATE, 8);
            let res = computer_actor_rider_should_reset_path(&mut c, AI);
            assert_eq!(res.ok(), Some(reports as u32), "rate {hz} stuck {stuck}");
        }
    }

    // --- Human rider helpers. ----------------------------------------------------------------------

    /// The six links with the character and model words zero or set in every combination (the
    /// first complete one wins, none gives -1).
    #[test]
    fn find_human_rider_index_boundary() {
        store_v0!(t, a_computer_actor_rider_find_human_rider_index);
        run(t, 0x0010_d8f8, SEEDS, &|c, r, _| {
            fill(c, r, AI, 0x40);
            fill(c, r, RIDER, 0x400);
            put32(c, AI + AI_RIDER, RIDER);
            for i in 0..LINKS {
                let a = pick(r, &[0, 0, 0x1234, 0xffff_ffff]);
                let b = pick(r, &[0, 0, 0x1234, 0x8000_0000]);
                put32(c, RIDER + i * LINK_SIZE, a);
                put32(c, RIDER + i * LINK_SIZE + 4, b);
            }
            args(c, &[AI]);
        });
    }

    fn far_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        fill(c, r, AI, 0x40);
        fill(c, r, RIDER, 0x400);
        put32(c, AI + AI_RIDER, RIDER);
        let h = pick(r, &[0, 0x1234, 0x1234, 0xffff_ffff]);
        put32(c, A_HUMAN, h);
        let f = [0.0f32, 100.0, 500.0, -50.0, 1000.0, 250.0, -250.0, 5.0];
        let d = pickf(r, &f);
        put32(c, A_DIST, d);
        let own = pickf(r, &f);
        put32(c, RIDER + R_DIST_TO_FINISH, own);
        let behind = pickf(r, &f);
        put32(c, RIDER + R_FAR_BEHIND, behind);
        let ahead = pickf(r, &f);
        put32(c, RIDER + R_FAR_AHEAD, ahead);
        if r.next_u32() % 5 == 0 {
            let v = r.edge_f32();
            put32(c, A_DIST, v);
        }
        args(c, &[AI]);
    }

    /// No human rider (the second call is not made), or the distance difference below / equal /
    /// above the threshold.
    #[test]
    fn is_far_behind_human_boundary() {
        store_v0!(t, a_computer_actor_rider_is_far_behind_human);
        run(t, 0x0010_d938, SEEDS, &|c, r, _| far_fixture(c, r));
    }

    #[test]
    fn is_far_ahead_of_human_boundary() {
        store_v0!(t, a_computer_actor_rider_is_far_ahead_of_human);
        run(t, 0x0010_d990, SEEDS, &|c, r, _| far_fixture(c, r));
    }

    /// With and without an opponent record, the id equal or not (sign-extended arguments, as the
    /// compiled callers pass an `int`).
    #[test]
    fn is_rival_target_boundary() {
        store_v0!(t, a_computer_actor_rider_is_rival_target);
        run(t, 0x0010_d9e8, SEEDS, &|c, r, _| {
            fill(c, r, AI, 0x40);
            fill(c, r, RIDER, 0x400);
            put32(c, AI + AI_RIDER, RIDER);
            let has = pick(r, &[0, 1, 0xffff_ffff]);
            put32(c, RIDER + R_HAS_ID, has);
            let id = pick(r, &[0, 5, 0xffff_ffff, 0x8000_0000]);
            put32(c, RIDER + R_ID, id);
            let arg_id = if r.next_u32() % 2 == 0 {
                id
            } else {
                pick(r, &[0, 5, 6, 0xffff_ffff])
            };
            args(c, &[AI, arg_id]);
        });
    }

    // --- FindAttackTarget. -------------------------------------------------------------------------

    /// Every branch of the search: the counter on / off the 6-tick spread, no or several riders
    /// (up to six), our own index skipped, the distance around 200, the heading error inside and
    /// outside the pi/6..5 pi/6 window (the arctangent fake and the quadrant fix-ups, velocity
    /// zero in either axis too), the rival level above / below 3, the last attack inside / outside
    /// the cooldown, and both sides of the error sign. One run in three is biased towards the
    /// attack.
    fn attack_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        fill(c, r, AI, 0x400);
        fill(c, r, RIDER, 0x400);
        fill(c, r, OUT, 4);
        put32(c, AI + AI_RIDER, RIDER);
        motion_fixture(c, r, RIDER);
        put32(c, AI_MANAGER_PTR, AIMGR);
        put32(c, AIMGR + AIM_HOLDER, HOLDER);
        put32(c, HOLDER + HOLDER_ARRAY, ARRAY);
        let easy = r.next_u32() % 3 == 0;
        let count = pick(r, &[0, 1, 2, 3, 5, 6, 0xffff_ffff, 2, 3, 4]);
        put32(c, ARRAY + ARRAY_COUNT, count);
        for i in 0..LINKS {
            let dist = if easy && r.next_u32() % 4 != 0 {
                100.0f32.to_bits()
            } else {
                pickf(r, &[50.0, 150.0, 199.0, 200.0, 300.0, -5.0])
            };
            put32(c, RIDER + i * LINK_SIZE + LINK_DIST, dist);
            let ang = if easy && r.next_u32() % 4 != 0 {
                (-0.75f32).to_bits()
            } else {
                pickf(r, &[-0.75, 0.0, 1.0, 1.5, 3.0, 4.0, 6.0, -2.0, 0.5])
            };
            put32(c, RIDER + i * LINK_SIZE + LINK_ANGLE, ang);
        }
        let last = pick(r, &[0, 100, 1000, 0xffff_ffff, 0x7fff_ff00, 0, 50]);
        put32(c, RIDER + R_LAST_ATTACK, last);
        let axis = [0.0f32, 1.0, -1.0, 2.0, -2.0];
        let (vx, vy) = if easy && r.next_u32() % 4 != 0 {
            (1.0f32.to_bits(), 0)
        } else {
            (pickf(r, &axis), pickf(r, &axis))
        };
        put_vec(c, RIDER + R_VELOCITY, [vx, vy, 0, 0]);
        // The counter: first a multiple of 6 most of the time, then the "now" and the stamp.
        let first = if r.next_u32() % 4 != 0 {
            pick(r, &[0, 6, 12, 1200, 1800, 0xffff_fffa])
        } else {
            pick(r, &[7, 13, 1201, 0xffff_ffff])
        };
        put32(c, T_FC, first);
        let now = pick(r, &[0, 1000, 1200, 2000, 0xffff_fff0, 50, 150, 130, 1000]);
        put32(c, T_FC + 4, now);
        let stamp = r.next_u32();
        put32(c, T_FC + 8, stamp);
        put32(c, A_INST, 0x1234);
        for i in 0..4 {
            let v = if easy {
                pick(r, &[3, 4, 3, 5, 2])
            } else {
                pick(r, &[0, 1, 2, 3, 4, 5, 0xffff_ffff, 3])
            };
            put32(c, T_LVL + 4 * i, v);
        }
        let real: [(u32, u32); 7] = [
            (0x7ce0, 0x4049_0fdb),
            (0x7cdc, 0x3f06_0a92),
            (0x7cd8, 0x4027_8d36),
            (0x7cd4, 0xbfc9_0fdb),
            (0x7cd0, 0x3fc9_0fdb),
            (0x7ccc, 0x3e22_f983),
            (0x7cc8, 0x40c9_0fdb),
        ];
        let wild = r.next_u32() % 8 == 0;
        for (off, bits) in real {
            let v = if wild { r.edge_f32() } else { bits };
            put_lit(c, off, v);
        }
        args(c, &[AI, OUT]);
    }

    #[test]
    fn find_attack_target_boundary() {
        store_v0!(t, a_computer_actor_rider_find_attack_target);
        run(t, 0x0010_dbf0, 3000, &|c, r, _| attack_fixture(c, r));
    }

    /// Two riders, the first a target on the right at tick 1200, unless the last
    /// attack, at `last`, is too recent.
    fn target_fixture(c: &mut Cpu, r: &mut Rng, last: u32) {
        attack_fixture(c, r);
        put32(c, ARRAY + ARRAY_COUNT, 2);
        for i in 0..LINKS {
            put32(c, RIDER + i * LINK_SIZE + LINK_DIST, 100.0f32.to_bits());
            put32(c, RIDER + i * LINK_SIZE + LINK_ANGLE, (-0.75f32).to_bits());
        }
        put32(c, RIDER + R_LAST_ATTACK, last);
        put_vec(c, RIDER + R_VELOCITY, [1.0f32.to_bits(), 0, 0, 0]);
        for i in 0..3 {
            put32(c, T_FC + 4 * i, 1200);
        }
        for i in 0..4 {
            put32(c, T_LVL + 4 * i, 3);
            put32(c, T_IDX + 4 * i, 5);
        }
        let lits: [(u32, u32); 7] = [
            (0x7ce0, 0x4049_0fdb),
            (0x7cdc, 0x3f06_0a92),
            (0x7cd8, 0x4027_8d36),
            (0x7cd4, 0xbfc9_0fdb),
            (0x7cd0, 0x3fc9_0fdb),
            (0x7ccc, 0x3e22_f983),
            (0x7cc8, 0x40c9_0fdb),
        ];
        for (off, bits) in lits {
            put_lit(c, off, bits);
        }
    }

    /// Typed only, at 120 Hz: the cooldown is 240 ticks. With the last attack at 1000 and the
    /// clock at 1200 a 60 Hz run attacks (1120 < 1200) and a 120 Hz run does not (1240).
    #[test]
    fn find_attack_target_rate() {
        for (hz, attacks) in [(60u32, true), (120, false)] {
            let mut c = crate::difftest::fresh();
            let mut r = Rng(0x5e07_2803);
            target_fixture(&mut c, &mut r, 1000);
            tick::set_for_test(&mut c, hz);
            let res = computer_actor_rider_find_attack_target(&mut c, AI, OUT);
            assert_eq!(res.ok(), Some(attacks as u32), "rate {hz}");
        }
    }

    /// The last tick of the cooldown and the first one after it, with the side stored on its own and
    /// on the attack time, which is written later and stays.
    #[test]
    fn find_attack_target_cooldown_and_alias() {
        const CASES: [(u32, u32, u32); 4] = [
            (1079, OUT, 1),
            (1080, OUT, 0),
            (1079, RIDER + R_LAST_ATTACK, 1),
            (1080, RIDER + R_LAST_ATTACK, 0),
        ];
        store_v0!(t, a_computer_actor_rider_find_attack_target);
        let fixture = |c: &mut Cpu, r: &mut Rng, seed: u32| {
            let (last, side, _) = CASES[seed as usize];
            target_fixture(c, r, last);
            args(c, &[AI, side]);
        };
        run(t, 0x0010_dbf0, CASES.len() as u32, &fixture);
        for (seed, (last, _, attacks)) in CASES.into_iter().enumerate() {
            let mut c = crate::difftest::fresh();
            fixture(&mut c, &mut Rng(0x5e07_2804), seed as u32);
            t(&mut c);
            assert_eq!(c.g[V0][0], attacks as u64, "case {seed}");
            let stamp = if attacks == 1 { 1200 } else { last };
            assert_eq!(c.bus.read32(RIDER + R_LAST_ATTACK), stamp, "case {seed}");
        }
    }

    /// The angle error exactly at the upper limit is no attack, on either side; one step inside it is.
    #[test]
    fn find_attack_target_angle_limit() {
        const LIMIT: u32 = 0x4027_8d36;
        const SIGN: u32 = 0x8000_0000;
        const CASES: [(u32, u32); 4] = [
            (LIMIT, 0),
            (LIMIT - 1, 1),
            (LIMIT | SIGN, 0),
            ((LIMIT - 1) | SIGN, 1),
        ];
        store_v0!(t, a_computer_actor_rider_find_attack_target);
        let fixture = |c: &mut Cpu, r: &mut Rng, seed: u32| {
            target_fixture(c, r, 0);
            // Our own direction is the arctangent fake's answer for 0; the difference is exact.
            let other = fc(0.25) - FpuF32(CASES[seed as usize].0);
            for i in 0..LINKS {
                put32(c, RIDER + i * LINK_SIZE + LINK_ANGLE, other.0);
            }
        };
        run(t, 0x0010_dbf0, CASES.len() as u32, &fixture);
        for (seed, (error, attacks)) in CASES.into_iter().enumerate() {
            let mut c = crate::difftest::fresh();
            fixture(&mut c, &mut Rng(0x5e07_2805), seed as u32);
            t(&mut c);
            assert_eq!(c.g[V0][0], attacks as u64, "error {error:08x}");
        }
    }

    // --- Rider_SetTimedEvent. ----------------------------------------------------------------------

    /// Mode 0 (clears) and others (including negative); the seconds zero, fractional, whole,
    /// negative, huge and an edge bit pattern; the counter answered by the fake.
    #[test]
    fn set_timed_event_boundary() {
        run(a_rider_set_timed_event, 0x0010_e028, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, RIDER, 0x400);
            let now = pick(r, &[0, 1000, 0xffff_ff00, 7, 0x7fff_ffff]);
            put32(c, T_FC, now);
            let mode = pick(r, &[0, 0, 1, 2, 5, 0xffff_ffff]);
            let secs = if r.next_u32() % 8 == 0 {
                r.edge_f32()
            } else {
                pickf(
                    r,
                    &[0.0, 0.5, 1.0, 2.0, 2.5, -1.0, 1.0e10, 0.0166, 30.0, -0.0],
                )
            };
            c.f[12] = secs;
            args(c, &[RIDER, mode]);
        });
    }

    /// Typed only, at 120 Hz: one second is 120 ticks (60 frames converted), a negative duration
    /// is not converted, and the clear is the same at any rate.
    #[test]
    fn set_timed_event_rate() {
        for (hz, secs, mode, deadline) in [
            (60u32, 1.0f32, 1u32, 1060u32),
            (120, 1.0, 1, 1120),
            (120, -1.0, 1, 940),
            (120, 1.0, 0, 0xffff_ffff),
        ] {
            let mut c = crate::difftest::fresh();
            let mut r = Rng(0x5e07_2804);
            arm(&mut c);
            fill(&mut c, &mut r, RIDER, 0x400);
            tick::set_for_test(&mut c, hz);
            put32(&mut c, T_FC, 1000);
            let res = rider_set_timed_event(&mut c, RIDER, mode, fc(secs));
            assert!(res.is_ok());
            assert_eq!(
                c.bus.read32(RIDER + R_TIMER_DEADLINE),
                deadline,
                "rate {hz}"
            );
            assert_eq!(c.bus.read32(RIDER + R_TIMER_MODE), mode, "rate {hz}");
        }
    }
}
