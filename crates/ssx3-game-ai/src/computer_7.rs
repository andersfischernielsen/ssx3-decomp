//! `src/ai/computer.cpp` (the rider event handlers and the AI's rubber band), native
//! (`docs/plans/single-loop.md`, cluster n7, list `list-n7-ai-computer-7`):
//! `Rider_ReportRiderHit0` (`cRider::flagEventBump`), `Rider_BankTrickBoost`
//! (`cRider::flagEventLand`), `ComputerActorRider_ComputeRubberBand` (`cComputer::setupWarp`) and
//! `Rider_StartWipeout` (`cRider::flagEventWipeout`).
//!
//! The riders, their metrics, the animation controller and the model stay in guest RAM where the
//! register-level code reads them, through the named offsets below. Everything the bodies call
//! (the audio system, the aggression interface, the metrics, the boost and timed-event setters,
//! the animation controller, the math library, the rider's virtual methods) is still
//! register-level and stays a `gcall` / `gvcall` by address, so the call logs match the old
//! bodies': the float arguments the old bodies leave in `f12` are set where they set them (and
//! left alone elsewhere), `t0` is set where a callee takes it. The buffers the callees of
//! `Rider_StartWipeout` fill (the sampled pose, the part transform, the sine/cosine pair, the
//! rotated axis and the root transform) are lent guest memory (`scratch::lend`); the spin quad
//! and the scaled pose quad are Rust values.
//!
//! Floats: FPU arithmetic through [`FpuF32`] in the old operation order; the VU0 macro code of
//! `Rider_StartWipeout` (the vector rotations by a quaternion and the quaternion products that
//! carry the rider's pose into the fallen model's) through [`VuF32`] lane by lane, in the old
//! instruction order (`vcross`, `vrotate`, `vqmul` below).
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames and register saves (lent
//! memory only where a callee reads or fills a buffer), the stores of `Rider_StartWipeout` into
//! its frame that no callee reads, VU0 register / accumulator / `Q` leftovers, FCC leftovers, `f0`
//! and the other scratch float registers, and the stale argument registers of calls whose callee
//! does not take them. Every callee's `v0` is taken as its low 32 bits. No tick-rate conversion
//! applies: the `5.0` of the wipeout's animation speed scales an impact speed, the `60.0` of the
//! uber timer is a duration in seconds.

use crate::abi::{arg, farg, set_fret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::local_pose_entry;
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::race::{GameModule, read_metrix, read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ----------------------------------------------------

/// `SSXAudioSystem_GetInstance()` (0x28b180).
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `SSXAudioSystem_PlayRiderCollisionSound(audio, a, b)` (0x298488).
const PLAY_COLLISION_SOUND: u32 = 0x0029_8488;
/// `SSXAudioSystem_SpeechRiderCollision(audio, b, a, 1, 0 /*t0*/)` (0x2a0a30).
const SPEECH_COLLISION: u32 = 0x002a_0a30;
/// `BEAggressionInt_GetInstance()` (0x155a50).
const AGGRESSION_GET_INSTANCE: u32 = 0x0015_5a50;
/// `BEAggressionInt_AddAggression(iface, from, to, 0)` (0x155bf0).
const ADD_AGGRESSION: u32 = 0x0015_5bf0;
/// `BELibrary_GetInstance()` (0x14dc80).
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
/// `BELibrary_GetInterface(be, kind)` (0x14dd58).
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `float RiderMetrix_LandTrick(metrix, differs, a1, a2, a3 /*t0*/)` (0x119d40): the boost, in
/// `f0` (`f12` is the caller's own).
const LAND_TRICK: u32 = 0x0011_9d40;
/// `RiderBase_TriggerDynamicSpray(spray, info, info + 0x10 /* or +0x20 */, word, f12 = amount)`
/// (0x111aa0).
const TRIGGER_DYNAMIC_SPRAY: u32 = 0x0011_1aa0;
/// `Rider_SetTimedEvent(rider, kind, f12 = 0.0)` (0x10e028).
const SET_TIMED_EVENT: u32 = 0x0010_e028;
/// `BECharInt_IsTrickScoreAboveRating(iface, target, score)` (0x149778).
const IS_TRICK_SCORE_ABOVE: u32 = 0x0014_9778;
/// `Rider_AddBoost(rider, 1, f12 = boost)` (0x10e098).
const ADD_BOOST: u32 = 0x0010_e098;
/// `SSXAudioSystem_PlayLandingSound(audio, rider, f12 = boost)` (0x2948d0).
const PLAY_LANDING_SOUND: u32 = 0x0029_48d0;
/// `SSXAudioSystem_PlayWipeoutImpact(audio, rider)` (0x296310).
const PLAY_WIPEOUT_IMPACT: u32 = 0x0029_6310;
/// `SSXAudioSystem_PlayRiderGrunt(audio, rider, 0, 0)` (0x29f660).
const PLAY_RIDER_GRUNT: u32 = 0x0029_f660;
/// `SSXAudioSystem_PlayWipeoutCrowdReaction(audio, rider, f12 = boost)` (0x2961f0).
const PLAY_CROWD_REACTION: u32 = 0x0029_61f0;
/// `AnimController_RotateRoots(ctl, f12 = angle)` (0x311b48).
const ROTATE_ROOTS: u32 = 0x0031_1b48;
/// `Math_SinCos(float *sin, float *cos, f12 = angle)` (0x31be50).
const SIN_COS: u32 = 0x0031_be50;
/// `Rider_UpdateBoardLean(rider, rider + 0x110)` (0x11fa10).
const UPDATE_BOARD_LEAN: u32 = 0x0011_fa10;
/// `Rider_BuildWorldMatrix(rider)` (0x11e098).
const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
/// `AnimController_SampleAnimPose(out, ctl, anim, word)` (0x312660).
const SAMPLE_ANIM_POSE: u32 = 0x0031_2660;
/// `AnimController_PlayAnim(ctl, anim, 0, f12 = -1.0)` (0x3128e8).
const PLAY_ANIM: u32 = 0x0031_28e8;

// --- Guest data. ---------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals and `.lit4` constants are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The AI manager pointer, at `gp - 0x848`.
const AI_MANAGER_PTR: u32 = GP_BASE - 0x848;
/// The audio object `Rider_BankTrickBoost` plays the landing on, at `gp + 0x410`.
const LANDING_AUDIO_PTR: u32 = GP_BASE + 0x410;
/// The word `Rider_StartWipeout` hands the pose sampler, at `gp + 0x1b18`.
const POSE_WORD_PTR: u32 = GP_BASE + 0x1b18;
/// The game mode byte (2: no rubber band).
const GAME_MODE: u32 = 0x0053_5c11;
/// A quad every pose is relative to (`D_004FF130`), and the three floats at `D_004FF160`.
const ORIGIN: u32 = 0x004f_f130;
const ORIGIN_SCALE: u32 = 0x004f_f160;

// --- Field offsets. ------------------------------------------------------------------------------

/// The words these handlers do not read through the typed `Rider`: the computer rider's
/// `_vb$6cRider` word (`+0x18` of the AI actor, the rider the AI steers: a typed `VbPtr` read with
/// `vbase`), the rider's interface (`+0x6c0`, a vtable whose address is handed on: it stays a guest
/// word) and the position (`+0x110`, handed to `Rider_UpdateBoardLean`).
const R_PARAMS: u32 = 0x18;
const R_IFACE: u32 = 0x6c0;
const R_POSITION: u32 = 0x110;

/// The offsets the boundary-test fixtures write raw.
#[cfg(test)]
mod rider_off {
    pub const R_UBER_COUNT: u32 = 0x2f4;
    pub const R_FLAG_A: u32 = 0x320;
    pub const R_FLAG_B: u32 = 0x324;
    pub const R_STATE: u32 = 0x328;
    pub const R_SPRAY: u32 = 0x77c;
    pub const R_MODEL: u32 = 0x780;
    pub const R_ANIM_CTL: u32 = 0x784;
    pub const R_METRIX: u32 = 0x790;
    pub const R_POSE_INDEX: u32 = 0x89c;
    pub const R_ROTATION: u32 = 0x120;
    pub const R_AXIS: u32 = 0x1c0;
    pub const P_MODE: u32 = 0xe4;
    pub const P_DIST: u32 = 0x4d0;
    pub const P_CATCH_UP: u32 = 0xdc;
    pub const P_HOLD_BACK: u32 = 0xe0;
}
#[cfg(test)]
use rider_off::*;

/// `RiderMetrix::totals`, the statistics block the replay is handed.
const M_LAND_BLOCK: u32 = 0xfc;
const M_LAND_BLOCK_SIZE: u32 = 0xac;

/// The impact record (`Rider_StartWipeout`'s fifth argument): the speed, and the spray words.
const HIT_SPEED: u32 = 0x30;
const HIT_SPRAY_B: u32 = 0x20;
const HIT_SPRAY_A: u32 = 0x10;
const HIT_SPRAY_WORD: u32 = 0x4c;

/// The application's game module (`+0x84`, `race::GameModule`, whose `replay` is the replay object).
const AIM_HOLDER: u32 = 0x84;

/// The model (`RiderModel`): the two quad arrays and the four scale floats.
const MODEL_ARRAY_A: u32 = 0x24;
const MODEL_ARRAY_B: u32 = 0x28;
#[cfg(test)]
const MODEL_SCALE: u32 = 0x140;

/// The rider interface's virtual slots (`{ short delta; short; fn }` at `vt + 8 * slot`): the
/// rider's index, whether it attacks, and the animation speed setter.
const SLOT_INDEX: u32 = 7;
const SLOT_ATTACKING: u32 = 8;
const SLOT_SPEED: u32 = 17;

/// The lent buffers of `Rider_StartWipeout`: the axis the rider rotates around (a quad), the
/// sampled pose (0x50 bytes), the part transform (position and quaternion), the root transform
/// (five quads) and the sine/cosine pair.
const WIPEOUT_BYTES: u32 = 0xe0;
const F_AXIS: u32 = 0x0;
const F_POSE: u32 = 0x10;
const F_PART: u32 = 0x60;
const F_PART_QUAT: u32 = 0x70;
const F_TRANSFORM: u32 = 0x80;
const F_SIN_COS: u32 = 0xd0;

// --- Helpers. ------------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant (`gp - off`).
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

/// A quadword store (`sq` / `sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `a - b`, lane by lane (`vsub`).
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `a + b`, lane by lane (`vadd`).
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`): the cross product `a x b` in x, y, z (the w
/// lane is not written: callers that use it clear it).
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// Rotate `v` by the quaternion `q`: `v + 2 w (q x v) + 2 q x (q x v)` in x, y, z (`mula`,
/// two `madda` by `q.w`, `madda` and `madd` of the second cross product), w cleared (`vsub.w`).
fn vrotate(q: V4, v: V4) -> V4 {
    let c1 = vcross(q, v);
    let c2 = vcross(q, c1);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = v[i] * VuF32::ONE;
        let acc = VuF32::madd(acc, c1[i], q[3]);
        let acc = VuF32::madd(acc, c1[i], q[3]);
        let acc = VuF32::madd(acc, c2[i], VuF32::ONE);
        out[i] = VuF32::madd(acc, c2[i], VuF32::ONE);
    }
    out
}

/// The quaternion product `a * b`: x, y, z as `a.xyz * b.w + b.xyz * a.w + a x b`, w as
/// `((a.w b.w - a.x b.x) - a.y b.y) - a.z b.z` (`vmul`, `opmula`/`opmsub`, `mula`/`madda`,
/// `suba`/`msuba`/`msub`, `madd`).
fn vqmul(a: V4, b: V4) -> V4 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cr = vcross(a, b);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = a[i] * b[3];
        let acc = VuF32::madd(acc, b[i], a[3]);
        out[i] = VuF32::madd(acc, cr[i], VuF32::ONE);
    }
    let acc = p[3] - p[0];
    let acc = VuF32::msub(acc, VuF32::ONE, p[1]);
    out[3] = VuF32::msub(acc, VuF32::ONE, p[2]);
    out
}

// --- Rider_ReportRiderHit0. ----------------------------------------------------------------------

/// `void Rider_ReportRiderHit0(Rider *a, Rider *b)` (0x10e228): rider `a` hit rider `b`: play the
/// collision sound and the collision speech (kind 1, variant 0), and add aggression from `b`'s
/// index towards `a`'s (`a`'s and `b`'s indices come from the interface at `+0x6c0`, slot 7).
pub fn rider_report_rider_hit0(c: &mut Cpu, a: u32, b: u32) -> R<()> {
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, PLAY_COLLISION_SOUND, [audio, a, b])?;
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    c.g[T0][0] = 0;
    gcall(c, SPEECH_COLLISION, [audio, b, a, 1])?;
    let aggression = gcall(c, AGGRESSION_GET_INSTANCE, NO_ARGS)?;
    let index_b = gvcall(c, b.wrapping_add(R_IFACE), 0, SLOT_INDEX, &[])?;
    let index_a = gvcall(c, a.wrapping_add(R_IFACE), 0, SLOT_INDEX, &[])?;
    gcall(c, ADD_AGGRESSION, [aggression, index_b, index_a, 0])?;
    Ok(())
}

// --- Rider_BankTrickBoost. -----------------------------------------------------------------------

/// `void Rider_BankTrickBoost(Rider *rider, a1, a2, a3, info /*t0*/, float amount /*f12*/)`
/// (0x10e910): bank the landed trick's metrics (`RiderMetrix_LandTrick`, which answers the
/// boost), tell the replay, advance the ten-trick boost chain (the uber timer is set to 60 s when
/// it fills), spray, raise the timed event the landing earned (3: the chain grew, 2: the trick
/// count grew, 1: the score is above the rating) while the rider attacks, then award the boost,
/// set the animation speed to half the amount and play the landing sound.
pub fn rider_bank_trick_boost(
    c: &mut Cpu,
    rider: u32,
    a1: u32,
    a2: u32,
    a3: u32,
    info: u32,
    amount: FpuF32,
) -> R<()> {
    let (fakie, goofy, metrix) = read_rider(c, rider, |r| {
        (r.is_riding_fakie, r.is_goofy_stance, r.metrix)
    });
    let differs = (fakie ^ goofy) != 0;
    let (tricks_before, chain_before, score_before) = read_metrix(c, metrix, |x| {
        (
            x.totals.num_uber_tricks,
            x.totals.num_combo_chain_links,
            x.totals.total_points as u32,
        )
    });
    c.g[T0][0] = sx(a3);
    gcall(c, LAND_TRICK, [metrix, differs as u32, a1, a2])?;
    let boost = FpuF32(c.f[0]);

    let manager = rd32(c, AI_MANAGER_PTR);
    let (metrix, target) = read_rider(c, rider, |r| (r.metrix, r.ai_index as u32));
    let holder = rd32(c, manager + AIM_HOLDER);
    let (tricks_after, chain_after, score_after) = read_metrix(c, metrix, |x| {
        (
            x.totals.num_uber_tricks,
            x.totals.num_combo_chain_links,
            x.totals.total_points as u32,
        )
    });
    let replay = c.read_object::<GameModule, _>(holder, |g| g.replay);
    let block = metrix.wrapping_add(M_LAND_BLOCK);
    c.peek_span(block, M_LAND_BLOCK_SIZE, |c| {
        ssx3_game_replay::replaycache::call_on_rider_land(c, replay, target, block)
    })?;

    // The ten-trick chain: the count grows by the new tricks, up to ten; full starts the timer.
    let more_tricks = tricks_before < tricks_after;
    if more_tricks {
        let count = read_rider(c, rider, |r| r.uber_level);
        if count < 10 {
            let added = tricks_after.wrapping_sub(tricks_before);
            let room = 10i32.wrapping_sub(count);
            let take = if added < room { added } else { room };
            let count = count.wrapping_add(take);
            with_rider(c, rider, |r| {
                r.uber_level = count;
                if count == 10 {
                    r.uber_timer = 60.0;
                }
            });
        }
    }

    // The spray at the impact, then the timed event while attacking.
    c.f[12] = amount.0;
    let spray = read_rider(c, rider, |r| r.rider_handler);
    let word = rd32(c, info + HIT_SPRAY_WORD);
    gcall(
        c,
        TRIGGER_DYNAMIC_SPRAY,
        [spray, info, info.wrapping_add(HIT_SPRAY_A), word],
    )?;
    let attacking = gvcall(c, rider.wrapping_add(R_IFACE), 0, SLOT_ATTACKING, &[])?;
    if attacking != 0 {
        if chain_before < chain_after {
            c.f[12] = 0;
            gcall(c, SET_TIMED_EVENT, [rider, 3])?;
        } else if more_tricks {
            c.f[12] = 0;
            gcall(c, SET_TIMED_EVENT, [rider, 2])?;
        } else {
            let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
            let iface = gcall(c, BE_GET_INTERFACE, [be, 3])?;
            let target = read_rider(c, rider, |r| r.ai_index) as u32;
            let above = gcall(
                c,
                IS_TRICK_SCORE_ABOVE,
                [iface, target, score_after.wrapping_sub(score_before)],
            )?;
            if above != 0 {
                c.f[12] = 0;
                gcall(c, SET_TIMED_EVENT, [rider, 1])?;
            }
        }
    }

    // The boost, and what follows from it.
    c.f[12] = boost.0;
    gcall(c, ADD_BOOST, [rider, 1])?;
    if FpuF32::ZERO.lt(boost) {
        with_rider(c, rider, |r| r.power_up_trick_timer = 0.0);
    }
    c.f[12] = (amount * FpuF32::from_f32(0.5)).0;
    gvcall(c, rider, R_IFACE, SLOT_SPEED, &[])?;
    let audio = rd32(c, LANDING_AUDIO_PTR);
    c.f[12] = boost.0;
    gcall(c, PLAY_LANDING_SOUND, [audio, rider])?;
    Ok(())
}

// --- ComputerActorRider_ComputeRubberBand. -------------------------------------------------------

/// `float ComputerActorRider_ComputeRubberBand(ComputerActorRider *self)` (0x10def0): the AI
/// rider's speed factor against the human rider: 1.0 unless the game applies it (a human rider
/// exists, the rider's mode is set, the game mode is not 2 and its distance to the finish is at
/// least `.lit4 gp-0x7cc4` = 50000); when the human is closer to the finish than the AI's
/// catch-up distance by less than that distance (modes 2 and 3) it speeds up by
/// `((d - k) / k + 1) * 1.1`; when the human is further than the hold-back distance (modes 1 and 3)
/// it slows by `1 / ((d - k2) / k2 + 1) * 0.909` (`d` = the human's distance to the finish minus
/// the rider's).
pub fn computer_actor_rider_compute_rubber_band(c: &mut Cpu, this: u32) -> R<FpuF32> {
    let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    gcall(c, BE_GET_INTERFACE, [be, 0])?;
    let human = c.peek_at(&[this], |c| {
        crate::rider_motion::call_get_human_rider(c, this)
    })?;
    let one = FpuF32::ONE;
    if human == 0 {
        return Ok(one);
    }
    let params = vbase(c, this + R_PARAMS);
    if read_rider(c, params, |r| r.glue_strength_level) == 0 {
        return Ok(one);
    }
    if c.lb(GAME_MODE) as u8 == 2 {
        return Ok(one);
    }
    let own = FpuF32::from_f32(read_rider(c, params, |r| r.dist_to_finish));
    let min = lit(c, 0x7cc4);
    if own.lt(min) {
        return Ok(one);
    }

    // d = the human's distance to the finish minus ours.
    crate::computer_4::call_rider_get_dist_to_finish(c, human)?;
    let human_dist = FpuF32(c.f[0]);
    let params = vbase(c, this + R_PARAMS);
    let (own, catch_up) = read_rider(c, params, |r| (r.dist_to_finish, r.rubber_band_behind));
    let (own, catch_up) = (FpuF32::from_f32(own), FpuF32::from_f32(catch_up));
    let d = human_dist - own;
    if d.lt(catch_up) {
        let mode = read_rider(c, params, |r| r.glue_strength_level) as u32;
        if mode.wrapping_sub(2) < 2 {
            let gain = lit(c, 0x7cc0);
            return Ok(((d - catch_up).div(catch_up) + one) * gain);
        }
    }
    let params = vbase(c, this + R_PARAMS);
    let hold_back = FpuF32::from_f32(read_rider(c, params, |r| r.rubber_band_ahead));
    if hold_back.lt(d) {
        let mode = read_rider(c, params, |r| r.glue_strength_level) as u32;
        if mode == 1 || mode == 3 {
            let gain = lit(c, 0x7cbc);
            let x = (d - hold_back).div(hold_back) + one;
            return Ok(one.div(x) * gain);
        }
    }
    Ok(one)
}

// --- Rider_StartWipeout. -------------------------------------------------------------------------

/// The fall's spin: for the sub-states 3 and 4 the rider's axis is rotated by an angle (`.lit4`
/// `gp - angle_off`), the animation controller's roots are rotated, its origin quad is set and its
/// spin quad becomes `(sin * g0, sin * g1, sin * g2, cos)` from the three floats at
/// `D_004FF160` (`Math_SinCos` of `-0.0`, writing the pair into the lent memory at `s`).
fn wipeout_spin(c: &mut Cpu, rider: u32, s: u32, angle_off: u32) -> R<()> {
    let axis = lanes(read_rider(c, rider, |r| r.matrix[2]));
    wrq(c, s + F_AXIS, axis);
    let angle = lit(c, angle_off);
    crate::rider_orientation::call_rider_rotate_around_axis(c, rider, s + F_AXIS, angle.0)?;
    let ctl = read_rider(c, rider, |r| r.rider_anim);
    c.f[12] = angle.0;
    gcall(c, ROTATE_ROOTS, [ctl])?;
    c.f[12] = 0;
    let origin = c.bus.read128(ORIGIN);
    let ctl = read_rider(c, rider, |r| r.rider_anim);
    c.f[12] = FpuF32::ZERO.0 ^ 0x8000_0000;
    let origin = quad_floats(origin);
    with_anim(c, ctl, |a| a.orientation_offset[0] = origin);
    let sin_cos = s + F_SIN_COS;
    gcall(c, SIN_COS, [sin_cos, sin_cos + 4])?;
    let sin = rdf(c, sin_cos);
    let cos = rd32(c, sin_cos + 4);
    let g0 = rdf(c, ORIGIN_SCALE);
    let g1 = rdf(c, ORIGIN_SCALE + 4);
    let g2 = rdf(c, ORIGIN_SCALE + 8);
    let spin = [(sin * g0).0, (sin * g1).0, (sin * g2).0, cos].map(f32::from_bits);
    with_anim(c, ctl, |a| a.orientation_offset[1] = spin);
    Ok(())
}

/// The four lanes of a quadword, exact bits.
fn quad_floats(q: u128) -> [f32; 4] {
    [0, 1, 2, 3].map(|i| f32::from_bits((q >> (32 * i)) as u32))
}

/// `void Rider_StartWipeout(Rider *rider, int anim, int kind, int word, Impact *hit /*t0*/)`
/// (0x10eb30): the rider crashes. The model's animation speed is set from the impact speed (times
/// 5), the metrics record the wipeout (which answers the boost), the boost, the impact sound, the
/// grunt and the crowd reaction follow, then the impact's spray and the fallen sub-state; sub-
/// states 3 and 4 spin the animation roots. The pose is cleared, sampled and moved to the fallen
/// model: the rider's position and rotation become the sampled part transform carried through
/// the model's per-pose quads (quaternion rotations and products), the world matrix is rebuilt and
/// the inverse of the same transform goes to the animation controller's roots. The animation is
/// started (speed -1) and the rider goes to main state 2, sub-state 8.
pub fn rider_start_wipeout(
    c: &mut Cpu,
    rider: u32,
    anim: u32,
    kind: u32,
    word: u32,
    hit: u32,
) -> R<()> {
    lend(c, WIPEOUT_BYTES, |c, s| {
        // The animation speed from the impact speed.
        let speed = rdf(c, hit + HIT_SPEED);
        c.f[12] = (speed * FpuF32::from_f32(5.0)).0;
        gvcall(c, rider, R_IFACE, SLOT_SPEED, &[])?;
        let metrix = read_rider(c, rider, |r| r.metrix);
        crate::ridermetrix_5::call_on_wipeout(c, metrix, kind)?;
        let boost = FpuF32(c.f[0]);
        c.f[12] = boost.0;
        gcall(c, ADD_BOOST, [rider, 1])?;

        // The sounds.
        let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
        gcall(c, PLAY_WIPEOUT_IMPACT, [audio, rider])?;
        let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
        gcall(c, PLAY_RIDER_GRUNT, [audio, rider, 0, 0])?;
        let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
        c.f[12] = boost.0;
        gcall(c, PLAY_CROWD_REACTION, [audio, rider])?;

        // The spray at the impact, and the fallen sub-state.
        let spray = read_rider(c, rider, |r| r.rider_handler);
        c.f[12] = rdf(c, hit + HIT_SPEED).0;
        gcall(
            c,
            TRIGGER_DYNAMIC_SPRAY,
            [spray, hit, hit.wrapping_add(HIT_SPRAY_B), word],
        )?;
        crate::rider_main_state::call_rider_set_sub_state(c, rider, 0xd)?;

        // Sub-states 3 and 4 spin the animation roots.
        match read_rider(c, rider, |r| r.railslide_mode) {
            3 => wipeout_spin(c, rider, s, 0x7cb8)?,
            4 => wipeout_spin(c, rider, s, 0x7cb4)?,
            _ => {}
        }

        // The rider's motion is cleared and its pose resampled.
        with_rider(c, rider, |r| r.railslide_mode = 0);
        let minus_one = FpuF32(0xbf80_0000);
        crate::rider_5::call_rider_empty_stance_hook(c, rider)?;
        gcall(
            c,
            UPDATE_BOARD_LEAN,
            [rider, rider.wrapping_add(R_POSITION)],
        )?;
        gcall(c, BUILD_WORLD_MATRIX, [rider])?;
        let speed_source = with_rider(c, rider, |r| {
            for k in [0, 2, 8] {
                r.slewed[k].cur = 0.0;
                r.slewed[k].rate = 0.0;
                r.slewed[k].target = 0.0;
            }
            r.press_mode = 0;
            r.slewed[0].target
        });
        c.f[12] = speed_source.to_bits();
        let ctl = read_rider(c, rider, |r| r.rider_anim);
        let word_gp = rd32(c, POSE_WORD_PTR);
        gcall(c, SAMPLE_ANIM_POSE, [s + F_POSE, ctl, anim, word_gp])?;
        let model = read_rider(c, rider, |r| r.anim_model);
        ssx3_game_animation::animmodel::call_sample_part_transform(
            c,
            s + F_PART,
            model,
            s + F_POSE,
            0,
        )?;

        // The model's quads for the rider's pose index.
        let (model, index) = read_rider(c, rider, |r| (r.anim_model, r.bone_hips as u32));
        let (Some(p), Some(quat_b)) = (
            local_pose_entry(c, model, MODEL_ARRAY_A, index),
            local_pose_entry(c, model, MODEL_ARRAY_B, index),
        ) else {
            (c.hooks.fatal)(
                c,
                0x0010_eb30,
                "Rider_StartWipeout: local pose arrays missing or pose index past their block",
            );
            return Ok(());
        };
        let quat_b = quat_b.map(VuF32);
        let [m0, m1, m2, m3] = read_model(c, model, |m| m.scale).map(FpuF32::from_f32);
        let (p0, p1, p2, p3) = (FpuF32(p[0]), FpuF32(p[1]), FpuF32(p[2]), FpuF32(p[3]));
        let scaled: V4 = [
            VuF32((p0 * m0).0),
            VuF32((p1 * m1).0),
            VuF32((p2 * m2).0),
            VuF32((p3 * m3).0),
        ];
        let part_quat = rdq(c, s + F_PART_QUAT);
        let neg = |v: VuF32| VuF32((-FpuF32(v.0)).0);
        let conj: V4 = [
            neg(part_quat[0]),
            neg(part_quat[1]),
            neg(part_quat[2]),
            part_quat[3],
        ];

        // The part transform carried to the fallen model.
        let origin = rdq(c, ORIGIN);
        let part = rdq(c, s + F_PART);
        let rel = vsub(part, origin);
        let rotated = vrotate(conj, rel);
        let flip = VuF32(minus_one.0);
        let flipped = [
            rotated[0] * flip,
            rotated[1] * flip,
            rotated[2] * flip,
            rotated[3] * flip,
        ];
        let pos_e = vadd(flipped, origin);
        let quat_f = vqmul(quat_b, conj);
        let rel_g = vsub(pos_e, origin);
        let rotated_h = vrotate(quat_b, rel_g);
        let pos_i = vadd(rotated_h, scaled);
        let (own_rot, own_pos) = read_rider(c, rider, |r| (r.rotation, r.position));
        let (own_rot, own_pos) = (lanes(own_rot), lanes(own_pos));
        let new_rot = vqmul(own_rot, quat_f);
        let rel_j = vsub(pos_i, origin);
        let rotated_m = vrotate(own_rot, rel_j);
        let new_pos = vadd(rotated_m, own_pos);
        let (new_pos, new_rot) = (floats(new_pos), floats(new_rot));
        with_rider(c, rider, |r| {
            r.position = new_pos;
            r.rotation = new_rot;
        });
        gcall(c, BUILD_WORLD_MATRIX, [rider])?;

        // The inverse of the fallen model's transform goes to the animation roots.
        let quat_conj: V4 = [neg(quat_f[0]), neg(quat_f[1]), neg(quat_f[2]), quat_f[3]];
        let rel_k = vsub(pos_i, origin);
        let rotated_s = vrotate(quat_conj, rel_k);
        let flipped_s = [
            rotated_s[0] * flip,
            rotated_s[1] * flip,
            rotated_s[2] * flip,
            rotated_s[3] * flip,
        ];
        let pos_u = vadd(flipped_s, origin);
        wrq(c, s + F_TRANSFORM, pos_u);
        wrq(c, s + F_TRANSFORM + 0x10, quat_conj);
        wrq(c, s + F_TRANSFORM + 0x20, pos_u);
        wrq(c, s + F_TRANSFORM + 0x30, quat_conj);
        wrq(c, s + F_TRANSFORM + 0x40, pos_u);
        let ctl = read_rider(c, rider, |r| r.rider_anim);
        ssx3_game_animation::rideranimbase::call_anim_controller_transform_roots(
            c,
            ctl,
            s + F_TRANSFORM,
        )?;
        let ctl = read_rider(c, rider, |r| r.rider_anim);
        c.f[12] = minus_one.0;
        gcall(c, PLAY_ANIM, [ctl, anim, 0])?;
        crate::rider_main_state::call_rider_set_sub_state(c, rider, 8)?;
        crate::rider_main_state::call_rider_set_main_state(c, rider, 2)?;
        Ok(())
    })
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Put the caller's return address back (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_report_rider_hit0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_report_rider_hit0(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_rider_bank_trick_boost(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let amount = farg(c, 0);
    let r = rider_bank_trick_boost(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        amount,
    );
    done_void(c, ra, r);
}

fn a_computer_actor_rider_compute_rubber_band(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = computer_actor_rider_compute_rubber_band(c, arg(c, 0));
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_start_wipeout(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_start_wipeout(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// ComputerActorRider_ComputeRubberBand called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_compute_rubber_band(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010def0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_compute_rubber_band)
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
        let r = computer_actor_rider_compute_rubber_band(c, x0);
        if let Ok(v) = r {
            set_fret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_StartWipeout called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_start_wipeout(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010eb30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_start_wipeout)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_start_wipeout(c, x0, x1, x2, x3, x4);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_BankTrickBoost called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_bank_trick_boost(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010e910;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_bank_trick_boost)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let amount = ssx3_game_base::ps2f::FpuF32(f0);
        let r = rider_bank_trick_boost(c, x0, x1, x2, x3, x4, amount);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_e228,
        a_rider_report_rider_hit0,
        "Rider_ReportRiderHit0",
    ),
    (
        0x0010_e910,
        a_rider_bank_trick_boost,
        "Rider_BankTrickBoost",
    ),
    (
        0x0010_def0,
        a_computer_actor_rider_compute_rubber_band,
        "ComputerActorRider_ComputeRubberBand",
    ),
    (0x0010_eb30, a_rider_start_wipeout, "Rider_StartWipeout"),
];

#[cfg(test)]
mod tests {
    /// `RiderMetrix`: the trick count, the chain and the score words.
    const M_TRICKS: u32 = 0x114;
    const M_CHAIN: u32 = 0x134;
    const M_SCORE: u32 = 0x198;
    // The game module's guest layout the fixture writes (the code reads `race::GameModule`).
    const HOLDER_REPLAY: u32 = 0x28;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, fill};

    /// The gate word of this unit's fakes (the real bodies run when it is off).
    const GATE: u32 = DATA + 0x6720;
    const MAGIC: u32 = 0x5e07_0072;

    /// Fixture data (`DATA + 0x10000..0x40000`): the call counters, the word where the wrappers
    /// store `f0`, the records the fakes write, and the answer tables.
    const CNT: u32 = DATA + 0x3f000;
    const RESF: u32 = DATA + 0x3f080;
    const REC: u32 = DATA + 0x3f100;
    const REC_T0: u32 = REC;
    const REC_ROOTS: u32 = REC + 0x100;
    const TBL: u32 = DATA + 0x3e000;
    const T_DIST: u32 = TBL;
    const T_LAND: u32 = TBL + 0x40;
    const T_WIPE: u32 = TBL + 0x80;
    const T_TRICKS: u32 = TBL + 0xc0;
    const T_CHAIN: u32 = TBL + 0xe0;
    const T_SCORE: u32 = TBL + 0x100;
    const T_ATTACK: u32 = TBL + 0x120;
    const T_ABOVE: u32 = TBL + 0x140;
    const T_SINCOS: u32 = TBL + 0x200;
    const T_PART: u32 = TBL + 0x300;
    const T_POSE: u32 = TBL + 0x400;
    const T_ROT: u32 = TBL + 0x500;
    const A_HUMAN: u32 = TBL + 0x600;

    const C_DIST: u32 = 0;
    const C_LAND: u32 = 1;
    const C_WIPE: u32 = 2;
    const C_SINCOS: u32 = 3;
    const C_ATTACK: u32 = 4;
    const C_ABOVE: u32 = 5;
    const C_ROT: u32 = 6;
    const C_PART: u32 = 7;
    const C_POSE: u32 = 8;
    const C_SPEECH: u32 = 9;

    // The objects.
    const F: u32 = DATA + 0x10000;
    const RIDER_A: u32 = F;
    const RIDER_B: u32 = F + 0x1000;
    const VT: u32 = F + 0x2000;
    const METRIX: u32 = F + 0x2200;
    const PARAMS: u32 = F + 0x2600;
    const HUMAN: u32 = F + 0x2e00;
    const MANAGER: u32 = F + 0x3000;
    const HOLDER: u32 = F + 0x3100;
    const INFO: u32 = F + 0x3200;
    const CTL: u32 = F + 0x3400;
    const MODEL: u32 = F + 0x3600;
    const ARRAY_A: u32 = F + 0x3900;
    const ARRAY_B: u32 = F + 0x3a00;
    const REPLAY: u32 = F + 0x3b00;
    const AUDIO: u32 = F + 0x3d00;
    const IFACE: u32 = F + 0x3d40;
    /// Guest functions the fixtures' vtables point at (all three are faked here).
    const FN_INDEX: u32 = 0x0010_4d38;
    const FN_ATTACK: u32 = 0x0010_4d50;
    const FN_SPEED: u32 = 0x0010_48c0;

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

    /// A float's bits from a pool of ordinary values and zeros, now and then arbitrary edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 12 == 0 {
            return r.edge_f32();
        }
        const POOL: [f32; 14] = [
            0.0, 0.0, 1.0, -1.0, 2.0, -2.0, 0.5, -0.5, 3.0, -3.0, 100.0, -100.0, 0.25, 7.0,
        ];
        POOL[r.next_u32() as usize % POOL.len()].to_bits()
    }

    /// A distance-like float: around the thresholds the rubber band compares against.
    fn rp(r: &mut Rng) -> u32 {
        const POOL: [f32; 14] = [
            0.0, 1.0, -1.0, 10.0, 100.0, 1000.0, 49_999.0, 50_000.0, 60_000.0, 70_000.0, -50.0,
            2.5, 0.5, 120_000.0,
        ];
        POOL[r.next_u32() as usize % POOL.len()].to_bits()
    }

    fn rq(c: &mut Cpu, r: &mut Rng, a: u32) {
        for k in 0..4 {
            let v = rf(r);
            put32(c, a + 4 * k, v);
        }
    }

    fn put_lit(c: &mut Cpu, off: u32, v: u32) {
        put32(c, GAME_GP - off, v);
    }

    /// The given slots of the vtable at `vt` (`{ short delta; short; fn }`, each at a random
    /// aligned `this` delta) pointing at the given functions.
    fn put_vt(c: &mut Cpu, r: &mut Rng, vt: u32, slots: &[(u32, u32)]) {
        for &(slot, f) in slots {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(vt + slot * 8, delta as u16);
            put32(c, vt + slot * 8 + 4, f);
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed (words the old body reads but never writes), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0072_0000 ^ entry as u64, 0);
                c.pc = entry;
                for a in (STACK - 0x800..STACK).step_by(4) {
                    c.bus.write32(a, 0);
                }
                fix(c, &mut r);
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

    /// A float answer in `f0` (a function of the call, never a register leftover).
    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        answer(c, 0);
    }

    /// The next call index of fake counter `k`.
    fn next_call(c: &mut Cpu, k: u32) -> u32 {
        let n = c.bus.read32(CNT + 4 * k);
        c.bus.write32(CNT + 4 * k, n + 1);
        n
    }

    fn a0(c: &Cpu) -> u32 {
        c.g[A0][0] as u32
    }

    fn a1(c: &Cpu) -> u32 {
        c.g[A1][0] as u32
    }

    fn copy_words(c: &mut Cpu, from: u32, to: u32, words: u32) {
        for k in 0..words {
            let v = c.bus.read32(from + 4 * k);
            c.bus.write32(to + 4 * k, v);
        }
    }

    /// `RiderMetrix_LandTrick`: the boost from a table; the metrics change by table deltas; `t0` is
    /// recorded.
    fn fake_land_trick_body(c: &mut Cpu) {
        let n = next_call(c, C_LAND);
        let t0 = c.g[T0][0] as u32;
        c.bus.write32(REC_T0 + 4 * n, t0);
        let m = a0(c);
        for (off, table) in [(M_TRICKS, T_TRICKS), (M_CHAIN, T_CHAIN), (M_SCORE, T_SCORE)] {
            let d = c.bus.read32(table + 4 * (n % 8));
            let v = c.bus.read32(m + off);
            c.bus.write32(m + off, v.wrapping_add(d));
        }
        let v = c.bus.read32(T_LAND + 4 * (n % 8));
        answer_f(c, v);
    }

    fn fake_table_f(c: &mut Cpu, counter: u32, table: u32) {
        let n = next_call(c, counter);
        let v = c.bus.read32(table + 4 * (n % 8));
        answer_f(c, v);
    }

    fn fake_table_v(c: &mut Cpu, counter: u32, table: u32) {
        let n = next_call(c, counter);
        let v = c.bus.read32(table + 4 * (n % 8));
        answer(c, v);
    }

    /// `Math_SinCos(sin_out, cos_out)`: two table floats.
    fn fake_sincos_body(c: &mut Cpu) {
        let n = next_call(c, C_SINCOS);
        let (p, q) = (a0(c), a1(c));
        let (x, y) = (
            c.bus.read32(T_SINCOS + 8 * (n % 8)),
            c.bus.read32(T_SINCOS + 8 * (n % 8) + 4),
        );
        c.bus.write32(p, x);
        c.bus.write32(q, y);
        answer(c, 0);
    }

    /// `Rider_RotateAroundAxis(rider, axis)`: the axis quad is overwritten by a table quad.
    fn fake_rotate_body(c: &mut Cpu) {
        let n = next_call(c, C_ROT);
        let to = a1(c);
        copy_words(c, T_ROT + 16 * (n % 4), to, 4);
        answer(c, 0);
    }

    /// `RiderModel_SamplePartTransform(out, ..)`: a position and a quaternion (eight floats).
    fn fake_part_body(c: &mut Cpu) {
        let n = next_call(c, C_PART);
        let to = a0(c);
        copy_words(c, T_PART + 32 * (n % 8), to, 8);
        answer(c, 0);
    }

    /// `AnimController_SampleAnimPose(out, ..)`: a pose record.
    fn fake_pose_body(c: &mut Cpu) {
        let n = next_call(c, C_POSE);
        let to = a0(c);
        copy_words(c, T_POSE + 64 * (n % 4), to, 16);
        answer(c, 0);
    }

    /// `AnimController_TransformRoots(ctl, transform)`: the transform record is recorded.
    fn fake_roots_body(c: &mut Cpu) {
        let from = a1(c);
        copy_words(c, from, REC_ROOTS, 20);
        answer(c, 0);
    }

    fn fake_speech_body(c: &mut Cpu) {
        let n = next_call(c, C_SPEECH);
        let t0 = c.g[T0][0] as u32;
        c.bus.write32(REC + 0x80 + 4 * n, t0);
        answer(c, 0);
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
                for k in 0..16 {
                    c.bus.write32(CNT + 4 * k, 0);
                }
            }
        };
    }

    gated_fakes! {
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated |c| answer(c, AUDIO);
        fake_coll_sound s08 OVERRIDE_00298488 f_00298488__generated |c| answer(c, 0);
        fake_speech s08 OVERRIDE_002A0A30 f_002a0a30__generated |c| fake_speech_body(c);
        fake_aggr_inst s01 OVERRIDE_00155A50 f_00155a50__generated |c| answer(c, IFACE);
        fake_aggr_add s01 OVERRIDE_00155BF0 f_00155bf0__generated |c| answer(c, 0);
        fake_be_inst s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| answer(c, F + 0x3d80);
        fake_be_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| answer(c, F + 0x3dc0);
        fake_human s00 OVERRIDE_0010DEB0 f_0010deb0__generated |c| {
            let v = c.bus.read32(A_HUMAN);
            answer(c, v)
        };
        fake_dist s00 OVERRIDE_00113128 f_00113128__generated |c| fake_table_f(c, C_DIST, T_DIST);
        fake_land_trick s00 OVERRIDE_00119D40 f_00119d40__generated |c| fake_land_trick_body(c);
        fake_on_land s07 OVERRIDE_00270870 f_00270870__generated |c| answer(c, 0);
        fake_spray s00 OVERRIDE_00111AA0 f_00111aa0__generated |c| answer(c, 0);
        fake_timed s00 OVERRIDE_0010E028 f_0010e028__generated |c| answer(c, 0);
        fake_above s01 OVERRIDE_00149778 f_00149778__generated |c| fake_table_v(c, C_ABOVE, T_ABOVE);
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated |c| answer(c, 0);
        fake_land_sound s07 OVERRIDE_002948D0 f_002948d0__generated |c| answer(c, 0);
        fake_on_wipeout s00 OVERRIDE_00119B08 f_00119b08__generated |c| fake_table_f(c, C_WIPE, T_WIPE);
        fake_impact s08 OVERRIDE_00296310 f_00296310__generated |c| answer(c, 0);
        fake_grunt s08 OVERRIDE_0029F660 f_0029f660__generated |c| answer(c, 0);
        fake_crowd s08 OVERRIDE_002961F0 f_002961f0__generated |c| answer(c, 0);
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated |c| answer(c, 0);
        fake_set_main s00 OVERRIDE_0011FE78 f_0011fe78__generated |c| answer(c, 0);
        fake_rotate s00 OVERRIDE_0011DFE0 f_0011dfe0__generated |c| fake_rotate_body(c);
        fake_rot_roots s10 OVERRIDE_00311B48 f_00311b48__generated |c| answer(c, 0);
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| fake_sincos_body(c);
        fake_stance s00 OVERRIDE_00116930 f_00116930__generated |c| answer(c, 0);
        fake_lean s00 OVERRIDE_0011FA10 f_0011fa10__generated |c| answer(c, 0);
        fake_world s00 OVERRIDE_0011E098 f_0011e098__generated |c| answer(c, 0);
        fake_pose s10 OVERRIDE_00312660 f_00312660__generated |c| fake_pose_body(c);
        fake_part s10 OVERRIDE_0030ECD8 f_0030ecd8__generated |c| fake_part_body(c);
        fake_roots s10 OVERRIDE_00311BF0 f_00311bf0__generated |c| fake_roots_body(c);
        fake_play s10 OVERRIDE_003128E8 f_003128e8__generated |c| answer(c, 0);
        fake_v_index s00 OVERRIDE_00104D38 f_00104d38__generated |c| {
            let v = a0(c) ^ 0x1234_5678;
            answer(c, v)
        };
        fake_v_attack s00 OVERRIDE_00104D50 f_00104d50__generated |c| fake_table_v(c, C_ATTACK, T_ATTACK);
        fake_v_speed s00 OVERRIDE_001048C0 f_001048c0__generated |c| answer(c, 0);
    }

    /// The answer tables the fakes read, from the seed's random stream.
    fn tables(c: &mut Cpu, r: &mut Rng) {
        for k in 0..8 {
            let v = rp(r);
            put32(c, T_DIST + 4 * k, v);
            let v = rp(r);
            put32(c, T_LAND + 4 * k, v);
            let v = rf(r);
            put32(c, T_WIPE + 4 * k, v);
            let v = pick(r, &[0, 0, 1, 2, 5, 11]);
            put32(c, T_TRICKS + 4 * k, v);
            let v = pick(r, &[0, 0, 1, 2]);
            put32(c, T_CHAIN + 4 * k, v);
            let v = pick(r, &[0, 0, 3, 100]);
            put32(c, T_SCORE + 4 * k, v);
            let v = pick(r, &[0, 1, 1, 1]);
            put32(c, T_ATTACK + 4 * k, v);
            let v = pick(r, &[0, 1, 1]);
            put32(c, T_ABOVE + 4 * k, v);
        }
        for k in 0..16 {
            let v = rf(r);
            put32(c, T_SINCOS + 4 * k, v);
        }
        for k in 0..64 {
            let v = rf(r);
            put32(c, T_PART + 4 * k, v);
            let v = rf(r);
            put32(c, T_ROT + 4 * (k % 16), v);
        }
        for k in 0..64 {
            let v = r.next_u32();
            put32(c, T_POSE + 4 * k, v);
        }
    }

    // --- Rider_ReportRiderHit0. --------------------------------------------------------------------

    /// Straight-line: the two riders' interface objects at random `this` deltas (the index fake
    /// answers from its `this`, so swapping the riders is caught), `t0` of the speech recorded.
    #[test]
    fn rider_report_rider_hit0_boundary() {
        run(a_rider_report_rider_hit0, 0x0010_e228, 60, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, RIDER_A, 0x400);
            fill(c, r, RIDER_B, 0x400);
            put32(c, RIDER_A + R_IFACE, VT);
            put32(c, RIDER_B + R_IFACE, VT);
            put_vt(c, r, VT, &[(SLOT_INDEX, FN_INDEX)]);
            args(c, &[RIDER_A, RIDER_B]);
        });
    }

    // --- Rider_BankTrickBoost. ---------------------------------------------------------------------

    /// Every branch: the two flag words equal and different; the trick count growing (by 0, 1, 2,
    /// 5, 11) with the uber count below ten (reaching ten or not, the timer set), at ten, above ten
    /// and negative; the chain growing; the rider attacking or not; the timed events 3 (chain), 2
    /// (tricks), and the rating path (event 1 or none); a positive, zero and negative boost (the
    /// pending word cleared or not). `LandTrick`'s `t0` is recorded.
    #[test]
    fn rider_bank_trick_boost_boundary() {
        run(a_rider_bank_trick_boost, 0x0010_e910, 600, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, RIDER_A, 0x400);
            fill(c, r, METRIX, 0x80);
            put32(c, RIDER_A + R_METRIX, METRIX);
            for off in [M_TRICKS, M_CHAIN, M_SCORE] {
                let v = pick(r, &[0, 1, 2, 5, 20, 0xffff_ffff]);
                put32(c, METRIX + off, v);
            }
            let a = pick(r, &[0, 1, 5]);
            put32(c, RIDER_A + R_FLAG_A, a);
            let b = pick(r, &[0, 1, 5]);
            put32(c, RIDER_A + R_FLAG_B, b);
            let n = pick(r, &[0, 3, 7, 9, 10, 12, 0xffff_fffd, 8]);
            put32(c, RIDER_A + R_UBER_COUNT, n);
            put32(c, RIDER_A + R_IFACE, VT);
            put_vt(
                c,
                r,
                VT,
                &[(SLOT_ATTACKING, FN_ATTACK), (SLOT_SPEED, FN_SPEED)],
            );
            put32(c, GAME_GP - 0x848, MANAGER);
            put32(c, MANAGER + AIM_HOLDER, HOLDER);
            put32(c, HOLDER + HOLDER_REPLAY, REPLAY);
            put32(c, GAME_GP + 0x410, AUDIO);
            fill(c, r, INFO, 0x40);
            let (p1, p2, p3) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[RIDER_A, p1, p2, p3, INFO]);
            c.f[12] = rf(r);
        });
    }

    // --- ComputerActorRider_ComputeRubberBand. -----------------------------------------------------

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RESF, v);
            }
        };
    }

    store_f0!(new_rubber_band, a_computer_actor_rider_compute_rubber_band);

    /// Every branch: no human rider, the mode zero, game mode 2, the own distance below the
    /// minimum, `d` below the catch-up distance with mode 2, 3 and another (falling through to the
    /// hold-back test), the hold-back distance below `d` with mode 1, 3 and another. The result
    /// (`f0`) is stored by both wrappers and compared with the RAM.
    #[test]
    fn computer_actor_rider_compute_rubber_band_boundary() {
        run(new_rubber_band, 0x0010_def0, 800, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, RIDER_A, 0x40);
            put32(c, RIDER_A + R_PARAMS, PARAMS);
            fill(c, r, PARAMS, 0x140);
            let mode = pick(r, &[0, 1, 2, 3, 4, 1, 2, 3, 0xffff_ffff]);
            put32(c, PARAMS + P_MODE, mode);
            let own = rp(r);
            put32(c, PARAMS + P_DIST, own);
            let k = rp(r);
            put32(c, PARAMS + P_CATCH_UP, k);
            let k2 = rp(r);
            put32(c, PARAMS + P_HOLD_BACK, k2);
            let human = pick(r, &[HUMAN, HUMAN, HUMAN, 0]);
            put32(c, A_HUMAN, human);
            let game_mode = pick(r, &[0, 1, 2, 5, 0xff, 0, 1]) as u8;
            c.bus.write8(GAME_MODE, game_mode);
            let min = pick(r, &[0x4743_5000, 0x4743_5000, 0x4743_5000, 0, 0x4800_0000]);
            put_lit(c, 0x7cc4, min);
            let alt = rp(r);
            let gain = pick(r, &[0x3f8c_cccd, 0x3f8c_cccd, 0x4000_0000, alt]);
            put_lit(c, 0x7cc0, gain);
            let alt = rp(r);
            let gain2 = pick(r, &[0x3f68_ba2e, 0x3f68_ba2e, 0x3f00_0000, alt]);
            put_lit(c, 0x7cbc, gain2);
            args(c, &[RIDER_A]);
            // Half of the runs, after every raw write: the actor's `_vb$6cRider` word is a
            // live typed word with wrong bytes behind it.
            crate::difftest::maybe_stale::<ssx3_game_base::vbase::VbPtr>(c, r, RIDER_A + R_PARAMS);
        });
    }

    // --- Rider_StartWipeout. -----------------------------------------------------------------------

    /// Every branch: the rider's state 3 (the first spin variant), 4 (the second) and others (no
    /// spin); the model's pose index 0..3; arbitrary quaternions, positions and scales (zeros and
    /// edge floats among them, so the rotations and products hit zero and degenerate lanes). The
    /// fakes fill the sampled pose, the part transform, the sine/cosine pair and the rotated
    /// axis; the root transform record the old body hands to `TransformRoots` is recorded, so the
    /// whole vector chain is compared with the RAM it leaves in the rider.
    #[test]
    fn rider_start_wipeout_boundary() {
        run(a_rider_start_wipeout, 0x0010_eb30, 500, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, RIDER_A, 0x400);
            put32(c, RIDER_A + R_IFACE, VT);
            put_vt(c, r, VT, &[(SLOT_SPEED, FN_SPEED)]);
            put32(c, RIDER_A + R_METRIX, METRIX);
            put32(c, RIDER_A + R_SPRAY, REPLAY);
            put32(c, RIDER_A + R_ANIM_CTL, CTL);
            put32(c, RIDER_A + R_MODEL, MODEL);
            let state = pick(r, &[3, 4, 3, 4, 0, 1, 7, 0xffff_ffff]);
            put32(c, RIDER_A + R_STATE, state);
            let index = pick(r, &[0, 1, 2, 3]);
            put32(c, RIDER_A + R_POSE_INDEX, index);
            rq(c, r, RIDER_A + R_POSITION);
            rq(c, r, RIDER_A + R_ROTATION);
            rq(c, r, RIDER_A + R_AXIS);
            fill(c, r, CTL, 0x40);
            fill(c, r, MODEL, 0x80);
            put32(c, MODEL + MODEL_ARRAY_A, ARRAY_A);
            c.note_block(ARRAY_A, 16 * 4);
            put32(c, MODEL + MODEL_ARRAY_B, ARRAY_B);
            c.note_block(ARRAY_B, 16 * 4);
            for k in 0..4 {
                let v = rf(r);
                put32(c, MODEL + MODEL_SCALE + 4 * k, v);
            }
            for k in 0..4 {
                rq(c, r, ARRAY_A + 16 * k);
                rq(c, r, ARRAY_B + 16 * k);
            }
            rq(c, r, ORIGIN);
            for k in 0..3 {
                let v = rf(r);
                put32(c, ORIGIN_SCALE + 4 * k, v);
            }
            for off in [0x7cb8, 0x7cb4] {
                let v = rf(r);
                put_lit(c, off, v);
            }
            let w = r.next_u32();
            put32(c, GAME_GP + 0x1b18, w);
            fill(c, r, INFO, 0x40);
            let speed = rf(r);
            put32(c, INFO + HIT_SPEED, speed);
            let (anim, kind, word) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[RIDER_A, anim, kind, word, INFO]);
        });
    }
}
