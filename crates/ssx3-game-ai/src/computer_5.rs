//! `src/ai/computer.cpp` (the AI manager's group update, the rider handler's save and the AI
//! path choice), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-computer-5`): `AI_UpdateRiderRelations` (`cAI::UpdateGroupAI`),
//! `AI_UpdateRacePositions` (`cAI::UpdateRankingPlacement`), `RiderBase_SaveState`
//! (`cRiderHandler::writeToReplayFrame`) and `Rider_SelectRacePath`
//! (`cRider::checkTrackPathSwitch`'s path choice).
//!
//! The AI manager and the replay stream stay in guest RAM where the register-level code reads
//! them, through the named offsets below; the rider's named fields go through the typed
//! [`Rider`] (`read_rider` / `with_rider`), the positions the riders' virtual `getPosition`
//! answers by address too when they are the riders' own `position`; the rider handler's rider
//! pointer (`+0x18`, `_vb$6cRider`) through `ssx3_game_base::vbase`. Everything the bodies call (the rider
//! position getter, `Math_Atan`, the aggression interface, the shell sort, the audio system, the
//! path data, the sub-state savers, the stream's `Write`) is still register-level and stays a
//! `gcall` / `gvcall` by address, so the call logs match the old bodies' (the float arguments the
//! old bodies leave in `f12`, and nothing in `f13`, are set where they set them and left alone
//! elsewhere). The buffers the callees fill or read (the sort arrays, the path and point
//! records, the stream's id words) are lent guest memory (`scratch::lend`); the other
//! temporaries are Rust values.
//!
//! Floats: FPU arithmetic through [`FpuF32`] in the old operation order; the VU0 macro code (the
//! position difference, the squared lengths, the scaled velocity) through [`VuF32`] lane by lane
//! (the dot products as `vmul`, `adda.x`, `madda.x`, `madd.x`).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! register saves, VU0 register / accumulator / `Q` leftovers, FCC leftovers, `f0`, `f1`, `f2`
//! and the other scratch float registers, the dead `raceTime <= 10.0` compare of
//! `AI_UpdateRacePositions`, the stale `a1`..`a3` of calls whose callee does not take them, and
//! the stack garbage `AI_UpdateRacePositions` sorts when the rank mode is neither 1 nor 2 (the
//! sort keys are zeroed instead). Every callee's `v0` is taken as its low 32 bits. No tick-rate
//! conversion applies: the only frame-derived value is the "every sixth frame" load spreading,
//! which stays in ticks.

use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider::{Rider, RiderPair};
use ssx3_game_base::race::rider_handler::{
    AirMotion, BoardPressControl, CheatFx, FinishLineControl, GateControl, GroundMotion,
    HandplantControl, HandplantMotion, NaturalAirControl, RailslideControl, RailslideMotion,
    ResetControl, SpinControl, UberGrindControl, WipeoutControl, WipeoutMotion,
};
use ssx3_game_base::race::{
    Ai, read_hint, read_metrix, read_rider, read_track_path, with_path_info, with_rider,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ----------------------------------------------------

/// `AI_UpdateRacePositions(ai)` (0x10f998): in this file.
const UPDATE_RACE_POSITIONS: u32 = 0x0010_f998;
/// `float Math_Atan(float x /*f12*/)` (0x31c228): answers in `f0`.
const MATH_ATAN: u32 = 0x0031_c228;
/// `BEAggressionInt_GetInstance()` (0x155a50).
const AGGRESSION_GET_INSTANCE: u32 = 0x0015_5a50;
/// `SSXAudioSystem_GetInstance()` (0x28b180).
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `SSXAudioSystem_OnRacePositionChange(audio, rider, behind, ahead, old_position /*t0*/,
/// new_position /*t1*/)` (0x299e28).
const AUDIO_ON_POSITION_CHANGE: u32 = 0x0029_9e28;
/// `RiderAnim_SaveState(anim, stream)` (0x104d68).
const ANIM_SAVE_STATE: u32 = 0x0010_4d68;
/// `RiderModel_SaveState(model, stream)` (0x310ea8).
const MODEL_SAVE_STATE: u32 = 0x0031_0ea8;
/// `AirPredictor_SaveState(predictor, stream)` (0x113aa0).
const AIR_PREDICTOR_SAVE_STATE: u32 = 0x0011_3aa0;
/// `RiderMetrix_SaveState(metrix, stream)` (0x1174b0).
const METRIX_SAVE_STATE: u32 = 0x0011_74b0;
/// `float Path_GetClosestPoint(path, probe, out_point, out, 1 /*t0*/)` (0x26a428): answers the
/// distance along the path in `f0`.
const PATH_CLOSEST_POINT: u32 = 0x0026_a428;

/// The sub-state `SaveState(self + offset, stream)` functions of `RiderBase`, in the order the
/// old body saved them: (offset, size of the typed part, address).
const SUB_STATE_SAVERS: [(u32, u32, u32); 16] = [
    (0x000, GroundMotion::SIZE, 0x0013_f848),
    (0x020, AirMotion::SIZE, 0x0013_acb0),
    (0x030, WipeoutMotion::SIZE, 0x0013_8ad8),
    (0x0b0, RailslideMotion::SIZE, 0x0013_c5e0),
    (0x110, HandplantMotion::SIZE, 0x0013_9970),
    (0x1d0, BoardPressControl::SIZE, 0x0013_1598),
    (0x210, NaturalAirControl::SIZE, 0x0012_fbf0),
    (0x230, SpinControl::SIZE, 0x0013_61f8),
    (0x290, GateControl::SIZE, 0x0012_c558),
    (0x2b0, RailslideControl::SIZE, 0x0013_2840),
    (0x2c0, WipeoutControl::SIZE, 0x0012_e708),
    (0x350, ResetControl::SIZE, 0x0012_f5b0),
    (0x360, FinishLineControl::SIZE, 0x0012_c9c0),
    (0x370, HandplantControl::SIZE, 0x0013_30b8),
    (0x390, UberGrindControl::SIZE, 0x0013_68e8),
    (0xd20, CheatFx::SIZE, 0x002f_6a58),
];

// --- Guest data and constants. -------------------------------------------------------------------

/// The course path data (`D_004D33A0`).
const PATH_DATA: u32 = 0x004d_33a0;

/// The PS2 floats the old bodies load from `.sdata` (`gp - 0x7cac` .. `gp - 0x7c80`) or build with
/// `lui`: -50000, 50000, pi, -pi/2, pi/2, 1/(2 pi), 2 pi, 0.5, 1e37, 1592, 796.
const MIN_DIST: FpuF32 = FpuF32(0xc743_5000);
const MAX_DIST: FpuF32 = FpuF32(0x4743_5000);
const PI: FpuF32 = FpuF32(0x4049_0fdb);
const NEG_HALF_PI: FpuF32 = FpuF32(0xbfc9_0fdb);
const HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
const INV_TWO_PI: FpuF32 = FpuF32(0x3e22_f983);
const TWO_PI: FpuF32 = FpuF32(0x40c9_0fdb);
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const BEST_START: FpuF32 = FpuF32(0x7cf0_bdc2);
const PATH_LOST: FpuF32 = FpuF32(0x44c7_0000);
const PATH_AHEAD: FpuF32 = FpuF32(0x4447_0000);

// --- Field offsets. ------------------------------------------------------------------------------

// The AI manager is `race::Ai` (`tick`, the `riders` table, `race_rank_type`, `riders_allocated`
// and `actors_allocated`, the number of riders that take no part).

/// The rider's position object (the `cBeing` base, virtual `getPosition` at slot 5), handed to
/// `gvcall`.
const R_POS_OBJ: u32 = 0x6c0;
const SLOT_GET_POSITION: u32 = 5;
/// The rider's `position` quad (what `Rider_GetPosition` answers the address of).
const R_POSITION_QUAD: u32 = 0x110;

/// `RiderBase`: the rider (`+0x18`, the ground motion's `_vb$6cRider` word, read through
/// `vbase`) and its state words.
const RB_RIDER: u32 = 0x18;
const RB_MAIN_STATE: u32 = 0xde0;
const RB_SUB_STATE: u32 = 0xde4;
/// A target object's id word.
const TARGET_ID: u32 = 0x150;
/// The stream's `Write(buf, len)`: slot 1 of its vtable (`{ short delta; short; fn }` at `+8`).
const SLOT_STREAM_WRITE: u32 = 1;

/// `Rider_SelectRacePath`: the AI state object (its `+0x14` word is reset to -1 when the path
/// jumped) and a path's distance float.
#[cfg(test)]
const AI_STATE_RESET: u32 = 0x14;

// --- Helpers. ------------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `a - b`, lane by lane (`vsub`).
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `a + b`, lane by lane (`vadd`).
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// A VU result as an FPU value (the bits move through `qmfc2` / `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

// --- AI_UpdateRiderRelations. --------------------------------------------------------------------

/// The rider at `index` of the AI's rider table (a halt when the index is past it).
fn ai_rider(c: &mut Cpu, ai: u32, index: u32) -> R<u32> {
    match c.read_object::<Ai, _>(ai, |a| a.riders.get(index as usize).copied()) {
        Some(r) => Ok(r),
        None => {
            (c.hooks.fatal)(
                c,
                UPDATE_RACE_POSITIONS,
                "AI rider tables: rider index past the AI's table",
            );
            Err(Unwound)
        }
    }
}

/// The quad `getPosition` answered for `rider` (`lq`): the typed `position` when it is that
/// field (at a 16-byte aligned address, where `lq` reads exactly the field), else the guest quad
/// through a window.
fn rider_position_at(c: &mut Cpu, rider: u32, at: u32) -> V4 {
    if at & 0xf == 0 && at == rider.wrapping_add(R_POSITION_QUAD) {
        return lanes(read_rider(c, rider, |x| x.position));
    }
    c.peek_at(&[at], |c| rdq(c, at))
}

/// Change the relation record of `rider` towards the rider at table index `other`.
fn set_pair(c: &mut Cpu, rider: u32, other: u32, f: impl FnOnce(&mut RiderPair)) {
    with_rider(c, rider, |r| {
        if let Some(pair) = r.relations.get_mut(other as usize) {
            f(pair);
        }
    });
}

/// One (i, j) pair of [`ai_update_rider_relations`], `i < j`: when rider i tracks rider j, the
/// planar distance between them (stored in both records), the angle `atan2(dy, dx)` from j to i
/// (stored raw in j's record) and its opposite wrapped into `[-pi, pi)` (stored in i's), and
/// whether the rivalry level of i towards j is at least 2 (stored in i's record).
fn relate_pair(c: &mut Cpu, ai: u32, i: u32, j: u32) -> R<()> {
    let rider_i = ai_rider(c, ai, i)?;
    // A pair past the six records cannot happen (the AI has six riders).
    let valid = read_rider(c, rider_i, |r| r.relations.get(j as usize).map(|p| p.valid));
    if valid.unwrap_or(0) == 0 {
        return Ok(());
    }

    // Both positions (virtual getPosition), their difference.
    let pos_i = gvcall(
        c,
        rider_i.wrapping_add(R_POS_OBJ),
        0,
        SLOT_GET_POSITION,
        &[],
    )?;
    let rider_j = ai_rider(c, ai, j)?;
    let pos_j = gvcall(
        c,
        rider_j.wrapping_add(R_POS_OBJ),
        0,
        SLOT_GET_POSITION,
        &[],
    )?;
    let a = rider_position_at(c, rider_i, pos_i);
    let b = rider_position_at(c, rider_j, pos_j);
    let d = vsub(a, b);
    let (dx, dy) = (fp(d[0]), fp(d[1]));
    let zero = FpuF32::ZERO;
    let dist = (dx * dx + dy * dy).sqrt();
    let dx_zero = dx.eq_s(zero);

    // The angle atan2(dy, dx): `f12` carries it, as in the old body.
    let angle = if !dx_zero {
        // atan(dy / dx), corrected by pi for dx < 0.
        c.f[12] = dy.div(dx).0;
        gcall(c, MATH_ATAN, NO_ARGS)?;
        let mut angle = FpuF32(c.f[0]);
        c.f[12] = angle.0;
        if dx.lt(zero) {
            angle = if zero.lt(dy) { angle + PI } else { angle - PI };
            c.f[12] = angle.0;
        }
        angle
    } else {
        // dx == 0: dy (zero), pi/2 (dy > 0) or -pi/2 (dy < 0).
        let mut angle = dy;
        c.f[12] = dy.0;
        if !dy.eq_s(zero) {
            angle = if zero.le(dy) { HALF_PI } else { NEG_HALF_PI };
            c.f[12] = angle.0;
        }
        angle
    };

    // The opposite angle, wrapped: (angle + pi) - floor((angle + pi) / 2 pi + 0.5) * 2 pi.
    let opposite = angle + PI;
    let t = opposite * INV_TWO_PI + HALF;
    let mut whole = FpuF32::from_i32(t.to_i32());
    if t.lt(whole) {
        whole = whole - FpuF32::ONE;
    }
    let wrapped = opposite - whole * TWO_PI;

    let rider_i = ai_rider(c, ai, i)?;
    set_pair(c, rider_i, j, |p| p.distance = dist.to_f32());
    let rider_j = ai_rider(c, ai, j)?;
    set_pair(c, rider_j, i, |p| p.distance = dist.to_f32());
    set_pair(c, rider_i, j, |p| p.angle = wrapped.to_f32());
    set_pair(c, rider_j, i, |p| p.angle = angle.to_f32());

    // The rivalry level.
    let _iface = gcall(c, AGGRESSION_GET_INSTANCE, NO_ARGS)?;
    let level = ssx3_game_be::player_queries::call_rival_level(c, i, j)? as i32;
    let rider_i = ai_rider(c, ai, i)?;
    let aggressive = if level < 2 { 0 } else { 1 };
    set_pair(c, rider_i, j, |p| p.aggressive = aggressive);
    Ok(())
}

/// `void AI_UpdateRiderRelations(cAI *ai)` (0x10f560, `cAI::UpdateGroupAI`): every sixth frame,
/// update the race positions, then (with at least two riders taking part) reset each rider's
/// distance window to -50000 / 50000 and relate each pair of riders (i < j), then update the
/// rivals.
pub fn ai_update_rider_relations(c: &mut Cpu, ai: u32) -> R<()> {
    let frame = c.read_object::<Ai, _>(ai, |a| a.tick);
    if frame % 6 != 0 {
        return Ok(());
    }
    call_ai_update_race_positions(c, ai)?;
    let (count, skip) = c.read_object::<Ai, _>(ai, |a| (a.riders_allocated, a.actors_allocated));
    let n = count.wrapping_sub(skip);
    if n < 2 {
        return Ok(());
    }
    for i in 0..n as u32 {
        let rider = ai_rider(c, ai, i)?;
        with_rider(c, rider, |r| r.rubber_band_behind = MIN_DIST.to_f32());
        let rider = ai_rider(c, ai, i)?;
        with_rider(c, rider, |r| r.rubber_band_ahead = MAX_DIST.to_f32());
        for j in i + 1..n as u32 {
            relate_pair(c, ai, i, j)?;
        }
    }
    crate::rider_motion::call_update_rivals(c, ai)?;
    Ok(())
}

// --- AI_UpdateRacePositions. ---------------------------------------------------------------------

/// `void AI_UpdateRacePositions(cAI *ai)` (0x10f998, `cAI::UpdateRankingPlacement`): once every
/// rider is loaded, give each rider a sort key (rank mode 1: finished riders `0xffff`, others
/// `-(int)(distance to finish + 20 * position)`; mode 2: finished riders `-65535` (`0xffff0001`),
/// others their score), shell-sort the rider indices by key, then store each rider's new position
/// and tell the audio system (with the riders just behind and ahead) about every rider whose
/// position changed. Another rank mode leaves the keys as they are (zero here).
pub fn ai_update_race_positions(c: &mut Cpu, ai: u32) -> R<()> {
    let mode = c.read_object::<Ai, _>(ai, |a| a.race_rank_type);
    if mode == 0 {
        return Ok(());
    }
    if crate::rider_roster::call_all_riders_loaded(c, ai)? == 0 {
        return Ok(());
    }
    // The lent buffer the sort reorders: the rider indices at `+0` and the sort keys at `+0x20`
    // (eight each).
    lend(c, 0x40, |c, buf| {
        let (idx, keys) = (buf, buf + 0x20);
        for k in 0..8 {
            wr32(c, keys + 4 * k, 0);
        }
        let mut count = c.read_object::<Ai, _>(ai, |a| a.riders_allocated);
        if count > 0 {
            let mut i = 0u32;
            loop {
                let mode = c.read_object::<Ai, _>(ai, |a| a.race_rank_type);
                wr32(c, idx + 4 * i, i);
                let rider = ai_rider(c, ai, i)?;
                if mode == 1 {
                    // Rank by distance to the finish.
                    if read_rider(c, rider, |r| r.is_actor) != 0 {
                        wr32(c, keys + 4 * i, 0xffff);
                    } else {
                        crate::computer_4::call_rider_get_dist_to_finish(c, rider)?;
                        let dist = FpuF32(c.f[0]);
                        let position = read_rider(c, rider, |r| r.race_ranking);
                        let bias = FpuF32::from_i32(position.wrapping_mul(0x14));
                        let key = (dist + bias).to_i32();
                        wr32(c, keys + 4 * i, 0u32.wrapping_sub(key as u32));
                    }
                } else if mode == 2 {
                    // Rank by score.
                    if read_rider(c, rider, |r| r.is_actor) == 0 {
                        let score = read_rider(c, rider, |r| r.metrix);
                        let points = read_metrix(c, score, |x| x.totals.total_points) as u32;
                        wr32(c, keys + 4 * i, points);
                    } else {
                        wr32(c, keys + 4 * i, 0xffff_0001);
                    }
                }
                count = c.read_object::<Ai, _>(ai, |a| a.riders_allocated);
                i += 1;
                if (i as i32) >= count {
                    break;
                }
            }
        }
        ssx3_game_libc::mem::call_ea_shell_sort_pairs(c, count as u32, keys, idx)?;

        // The new positions.
        let at = |c: &mut Cpu, n: i32| -> R<u32> {
            let i = rd32(c, idx + 4 * n as u32);
            ai_rider(c, ai, i)
        };
        let count = c.read_object::<Ai, _>(ai, |a| a.riders_allocated);
        let mut k = 0i32;
        while k < count {
            let rider = at(c, k)?;
            let old = read_rider(c, rider, |r| r.race_ranking) as u32;
            if old != k as u32 {
                let ahead = if k > 0 { at(c, k - 1)? } else { 0 };
                let last = c
                    .read_object::<Ai, _>(ai, |a| a.riders_allocated)
                    .wrapping_sub(1);
                let behind = if k < last { at(c, k + 1)? } else { 0 };
                let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
                let rider = at(c, k)?;
                let old = read_rider(c, rider, |r| r.race_ranking) as u32;
                c.g[T0][0] = sx(old);
                c.g[T1][0] = sx(k as u32);
                gcall(c, AUDIO_ON_POSITION_CHANGE, [audio, rider, behind, ahead])?;
            }
            let rider = at(c, k)?;
            with_rider(c, rider, |r| r.race_ranking = k);
            k += 1;
            if k >= c.read_object::<Ai, _>(ai, |a| a.riders_allocated) {
                break;
            }
        }
        Ok(())
    })
}

// --- RiderBase_SaveState. ------------------------------------------------------------------------

/// `stream->Write(buf, len)`: virtual slot 1 of the replay stream.
fn stream_write(c: &mut Cpu, stream: u32, buf: u32, len: u32) -> R<()> {
    // The stream copies the bytes in bulk: a rider block is written back for it first.
    c.peek_span(buf, len, |c| {
        gvcall(c, stream, 0, SLOT_STREAM_WRITE, &[buf, len])
    })?;
    Ok(())
}

/// The id word of an intersect hint: `-1`, or the id of the patch the hint names.
fn target_id(c: &mut Cpu, this: u32, field: fn(&Rider) -> u32) -> u32 {
    let rider = vbase(c, this + RB_RIDER);
    let record = read_rider(c, rider, field);
    let target = read_hint(c, record, |h| h.patch);
    if target != 0 {
        rd32(c, target.wrapping_add(TARGET_ID))
    } else {
        0xffff_ffff
    }
}

/// `void RiderBase_SaveState(RiderBase *this, Stream *stream)` (0x111ac0): write the rider's
/// 0x6c0-byte block, the animation, model, air-predictor and metrics states, both target ids
/// (-1 for none) with their 16-byte records, the main and sub-state words, every embedded
/// sub-state, the two 32-byte blocks and the track and AI path indices.
pub fn rider_base_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    // The lent words the stream writes: the path indices at `+0` / `+4`, the target ids at `+8`
    // and `+0xc`.
    lend(c, 0x10, |c, buf| {
        let rider = vbase(c, this + RB_RIDER);
        stream_write(c, stream, rider, 0x6c0)?;

        let parts: [(fn(&Rider) -> u32, u32); 4] = [
            (|r| r.rider_anim, ANIM_SAVE_STATE),
            (|r| r.anim_model, MODEL_SAVE_STATE),
            (|r| r.air_predictor, AIR_PREDICTOR_SAVE_STATE),
            (|r| r.metrix, METRIX_SAVE_STATE),
        ];
        for (field, saver) in parts {
            let rider = vbase(c, this + RB_RIDER);
            let part = read_rider(c, rider, field);
            gcall(c, saver, [part, stream])?;
        }

        // The targets: their ids, then the 16-byte records.
        let targets: [(fn(&Rider) -> u32, u32); 2] =
            [(|r| r.line_hint, 0x8), (|r| r.wall_hint, 0xc)];
        for (field, slot) in targets {
            let id = target_id(c, this, field);
            wr32(c, buf + slot, id);
            stream_write(c, stream, buf + slot, 4)?;
            let rider = vbase(c, this + RB_RIDER);
            let record = read_rider(c, rider, field);
            stream_write(c, stream, record, 0x10)?;
        }

        stream_write(c, stream, this.wrapping_add(RB_MAIN_STATE), 4)?;
        stream_write(c, stream, this.wrapping_add(RB_SUB_STATE), 4)?;

        for (offset, size, saver) in SUB_STATE_SAVERS {
            // The saver reads the part through the pointer: the typed part is written back first.
            let part = this.wrapping_add(offset);
            c.peek_span(part, size, |c| gcall(c, saver, [part, stream]))?;
        }

        let blocks: [fn(&Rider) -> u32; 2] = [|r| r.ai_path_hint, |r| r.track_path_hint];
        for field in blocks {
            let rider = vbase(c, this + RB_RIDER);
            let block = read_rider(c, rider, field);
            stream_write(c, stream, block, 0x20)?;
        }

        // The path indices.
        let rider = vbase(c, this + RB_RIDER);
        let path = read_rider(c, rider, |r| r.track_path);
        let track = ssx3_game_path::pathsys::call_get_track_path_index(c, PATH_DATA, path)?;
        wr32(c, buf, track);
        let rider = vbase(c, this + RB_RIDER);
        let path = read_rider(c, rider, |r| r.ai_path);
        let ai = ssx3_game_path::pathsys::call_get_ai_path_index(c, PATH_DATA, path)?;
        wr32(c, buf + 4, ai);
        stream_write(c, stream, buf, 8)?;
        Ok(())
    })
}

// --- Rider_SelectRacePath. -----------------------------------------------------------------------

/// `void Rider_SelectRacePath(Rider *this, bool skip_current)` (0x1127f0): pick the race path for
/// the AI. The probe point is the position, moved ahead along the velocity by the look-ahead
/// distance (`Rider_GetAIPathLookAheadDist(this, 1)`, divided by the speed; the position itself
/// when standing still); of up to three nearby track paths (`PathData_FindNearTrackPaths`),
/// optionally skipping the current one, choose the one minimising |pos - closest point|^2 +
/// |probe - point 796 further along|^2 (`Path_GetClosestPoint`, `Path_GetPointAtDistance`). When
/// the current path's distance disagrees with the rider's by more than 1592, the AI state's
/// `+0x14` is reset to -1. The choice goes to `track_path`.
pub fn rider_select_race_path(c: &mut Cpu, this: u32, skip_current: bool) -> R<()> {
    // The lent buffers the path queries read and fill: the near paths at `+0`, the closest point
    // at `+0x10`, the probe at `+0x20`, the point ahead at `+0x30` and the closest point's out
    // word at `+0x40`. The offsets between them are Rust values.
    lend(c, 0x50, |c, s| {
        let zero = FpuF32::ZERO;
        let vel = lanes(read_rider(c, this, |r| r.velocity));
        let speed = fp(VuF32::sqrt(vdot(vel, vel)));
        let mut best = BEST_START;
        let mut best_path = read_rider(c, this, |r| r.track_path);
        let probe = s + 0x20;
        if speed.eq_s(zero) {
            let pos = lanes(read_rider(c, this, |r| r.position));
            wrq(c, probe, pos);
        } else {
            // probe = pos + vel * (lookahead / |vel|)
            crate::computer_4::call_rider_get_ai_path_look_ahead_dist(c, this, 1)?;
            let scale = VuF32(FpuF32(c.f[0]).div(speed).0);
            let vel = lanes(read_rider(c, this, |r| r.velocity));
            let step = [
                vel[0] * scale,
                vel[1] * scale,
                vel[2] * scale,
                vel[3] * scale,
            ];
            let pos = lanes(read_rider(c, this, |r| r.position));
            let at = vadd(pos, step);
            wrq(c, probe, at);
        }

        // Up to three track paths near the probe.
        let mut left = ssx3_game_bx::bxstringctor_3::call_path_data_find_near_track_paths(
            c, PATH_DATA, probe, s, 3,
        )? as i32;
        let mut cursor = s;
        while left > 0 {
            let slot = rd32(c, cursor);
            let current = read_rider(c, this, |r| r.track_path);
            if skip_current && slot == current {
                left -= 1;
            } else {
                // The closest point (at +0x10) and its distance along the path (in `f0`).
                c.g[T0][0] = 1;
                gcall(c, PATH_CLOSEST_POINT, [slot, probe, s + 0x10, s + 0x40])?;
                let along = FpuF32(c.f[0]);
                c.f[12] = along.0;
                let path = rd32(c, cursor);
                if path == read_rider(c, this, |r| r.track_path) {
                    let track_dist = FpuF32::from_f32(read_rider(c, this, |r| r.dist_to_finish));
                    let path_dist =
                        FpuF32::from_f32(read_track_path(c, path, |p| p.base_distance_left));
                    let jump = (path_dist - track_dist - along).abs();
                    if PATH_LOST.lt(jump) {
                        let state = read_rider(c, this, |r| r.track_path_hint);
                        with_path_info(c, state, |p| p.node_id = -1);
                    }
                }
                let ahead = along + PATH_AHEAD;
                c.f[12] = ahead.0;

                // dist = |pos - closest|^2 + |probe - ahead|^2
                let path = rd32(c, cursor);
                ssx3_game_bx::bxstringctor_3::call_path_get_point_at_distance(
                    c,
                    s + 0x30,
                    path,
                    0,
                    c.f[12],
                )?;
                let (probe_q, ahead_q) = (rdq(c, probe), rdq(c, s + 0x30));
                let to_ahead = vsub(probe_q, ahead_q);
                let pos = lanes(read_rider(c, this, |r| r.position));
                let closest = rdq(c, s + 0x10);
                let to_closest = vsub(pos, closest);
                let near = fp(vdot(to_closest, to_closest));
                let far = fp(vdot(to_ahead, to_ahead));
                let total = near + far;
                left -= 1;
                if total.lt(best) {
                    best_path = rd32(c, cursor);
                    best = total;
                }
            }
            cursor += 4;
        }

        with_rider(c, this, |r| r.track_path = best_path);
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

fn a_ai_update_rider_relations(c: &mut Cpu) {
    adapt(c, e_ai_update_rider_relations)
}

fn e_ai_update_rider_relations(c: &mut Cpu, a: &Args) -> Done {
    ai_update_rider_relations(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ai_update_race_positions(c: &mut Cpu) {
    adapt(c, e_ai_update_race_positions)
}

fn e_ai_update_race_positions(c: &mut Cpu, a: &Args) -> Done {
    ai_update_race_positions(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_base_save_state(c: &mut Cpu) {
    adapt(c, e_rider_base_save_state)
}

fn e_rider_base_save_state(c: &mut Cpu, a: &Args) -> Done {
    rider_base_save_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_select_race_path(c: &mut Cpu) {
    adapt(c, e_rider_select_race_path)
}

fn e_rider_select_race_path(c: &mut Cpu, a: &Args) -> Done {
    rider_select_race_path(c, a.w(0), a.w(1) != 0)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// AI_UpdateRiderRelations called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_update_rider_relations(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010f560;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_update_rider_relations)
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
        let r = ai_update_rider_relations(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBase_SaveState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_save_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111ac0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_save_state)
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
        let r = rider_base_save_state(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_UpdateRacePositions called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_update_race_positions(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010f998;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_update_race_positions)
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
        let r = ai_update_race_positions(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_SelectRacePath called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_select_race_path(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001127f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_select_race_path)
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
        let r = rider_select_race_path(c, x0, x1 != 0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_f560,
        a_ai_update_rider_relations,
        "AI_UpdateRiderRelations",
    ),
    (
        0x0010_f998,
        a_ai_update_race_positions,
        "AI_UpdateRacePositions",
    ),
    (0x0011_1ac0, a_rider_base_save_state, "RiderBase_SaveState"),
    (
        0x0011_27f0,
        a_rider_select_race_path,
        "Rider_SelectRacePath",
    ),
];

#[cfg(test)]
mod tests {
    /// A track path's distance float (`base_distance_left`).
    const PATH_DIST: u32 = 0x38;
    use ssx3_game_base::difftest::Portable as _;
    /// The score object's points word.
    const SCORE_POINTS: u32 = 0x198;
    // The rider's guest layout the fixtures write (the code reads `race::rider::Rider`).
    const REL_SIZE: u32 = 0x24;
    const REL_VALID: u32 = 0x0;
    const R_POSITION: u32 = 0xec;
    const R_SCORE_OBJ: u32 = 0x790;
    const R_FINISHED: u32 = 0x878;
    const R_ANIM: u32 = 0x784;
    const R_MODEL: u32 = 0x780;
    const R_AIR_PREDICTOR: u32 = 0x788;
    const R_METRIX: u32 = 0x790;
    const R_TARGET0: u32 = 0x864;
    const R_TARGET1: u32 = 0x868;
    const R_BLOCK0: u32 = 0xabc;
    const R_BLOCK1: u32 = 0xac0;
    const R_POS: u32 = 0x110;
    const R_VEL: u32 = 0x1e0;
    const R_TRACK_DIST: u32 = 0x4d0;
    const R_CURRENT_PATH: u32 = 0xab4;
    const R_AI_STATE: u32 = 0xac0;
    // The AI manager's guest layout the fixtures write (the code reads `race::Ai`).
    const AI_FRAME: u32 = 0x8;
    const AI_RIDERS: u32 = 0x28;
    const AI_RANK_MODE: u32 = 0x74;
    const AI_COUNT: u32 = 0x78;
    const AI_SKIP: u32 = 0x84;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, fill};

    /// The gate word of this unit's fakes (the real bodies run when it is off) and the call
    /// counters of the fakes (the last one is the stream write cursor).
    const GATE: u32 = DATA + 0x62b0;
    const MAGIC: u32 = 0x5e07_002b;
    const C_LEVEL: u32 = 0;
    const C_POS: u32 = 1;
    const C_ATAN: u32 = 2;
    const C_DIST: u32 = 3;
    const C_POINT: u32 = 4;
    const C_INDEX: u32 = 5;
    const C_CLOSE: u32 = 6;
    const C_OUT: u32 = 7;

    /// Fixture data (`DATA + 0x10000..0x40000`).
    const F: u32 = DATA + 0x10000;
    /// The answers the fakes give: words and tables.
    const ANS: u32 = DATA + 0x30000;
    /// The fakes' call counters (fixture range).
    const CNT: u32 = ANS + 0x80;
    const A_LOADED: u32 = ANS;
    const A_NEAR: u32 = ANS + 4;
    const A_LOOK: u32 = ANS + 8;
    /// Nonzero: `getPosition` answers the rider's own `position` (`this` rounded down to its
    /// 0x1000-aligned rider, plus 0x110) instead of a table quad.
    const A_POS_OWN: u32 = ANS + 12;
    /// Float and quad tables indexed by a call counter (eight entries each).
    const T_POS: u32 = ANS + 0x100;
    const T_DIST: u32 = ANS + 0x200;
    const T_CLOSE: u32 = ANS + 0x240;
    const T_POINT: u32 = ANS + 0x300;
    const T_INDEX: u32 = ANS + 0x400;
    const T_LEVEL: u32 = ANS + 0x440;
    /// The stream write's output record.
    const OUT: u32 = ANS + 0x1000;

    // The objects.
    const AI: u32 = F;
    const VT: u32 = F + 0x200;
    const IFACE: u32 = F + 0x300;
    const AUDIO: u32 = F + 0x340;
    const SCORE: u32 = F + 0x400;
    const SCORE_SIZE: u32 = 0x200;
    const RIDERS: u32 = F + 0x2000;
    const RIDER_SIZE: u32 = 0x1000;
    /// The save fixture.
    const BASE: u32 = F + 0x8000;
    const STREAM: u32 = F + 0x9000;
    const STREAM_VT: u32 = F + 0x9100;
    const RIDER: u32 = F + 0xa000;
    const PARTS: u32 = F + 0xc000;
    const RECORDS: u32 = F + 0xc400;
    const TARGETS: u32 = F + 0xc800;
    const BLOCKS: u32 = F + 0xcc00;
    /// The path fixture.
    const PATHS: u32 = F + 0xd000;
    const AISTATE: u32 = F + 0xd400;
    /// Guest functions the fixtures' vtables point at (both are faked here): the rider's
    /// `getPosition` and the stream's `Write`.
    const FN_POS: u32 = 0x0014_dc80;
    const FN_WRITE: u32 = 0x0014_dd58;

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

    fn rq(c: &mut Cpu, r: &mut Rng, a: u32) {
        for k in 0..4 {
            let v = rf(r);
            put32(c, a + 4 * k, v);
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed (words the old body reads but never writes), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_002b_0000 ^ entry as u64, 0);
                c.pc = entry;
                for a in (STACK - 0x400..STACK).step_by(4) {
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

    fn a2(c: &Cpu) -> u32 {
        c.g[A2][0] as u32
    }

    fn copy_quad(c: &mut Cpu, from: u32, to: u32) {
        let q = c.bus.read128(from);
        c.bus.write128(to, q);
    }

    /// `getPosition`: one of the table's quads by call index, or the rider's own `position`
    /// (`A_POS_OWN`).
    fn fake_get_position(c: &mut Cpu) {
        let n = next_call(c, C_POS);
        if c.bus.read32(A_POS_OWN) != 0 {
            let rider = a0(c) & !0xfff;
            return answer(c, rider + R_POS);
        }
        answer(c, T_POS + 16 * (n % 8));
    }

    /// `Math_Atan`: the host's `atan` of `f12`, every fifth answer a negative out-of-range value
    /// (so the wrap's floor step is reached).
    fn fake_atan(c: &mut Cpu) {
        let n = next_call(c, C_ATAN);
        let x = f32::from_bits(c.f[12]);
        let v = if n % 5 == 4 {
            -(x.patan().abs() + 4.0)
        } else {
            x.patan()
        };
        answer_f(c, v.to_bits());
    }

    fn fake_level(c: &mut Cpu) {
        let n = next_call(c, C_LEVEL);
        let v = c.bus.read32(T_LEVEL + 4 * (n % 8));
        answer(c, v);
    }

    fn fake_dist(c: &mut Cpu) {
        let n = next_call(c, C_DIST);
        let v = c.bus.read32(T_DIST + 4 * (n % 8));
        answer_f(c, v);
    }

    /// `Write(buf, len)`: appends the bytes to the output record.
    fn fake_write(c: &mut Cpu) {
        let (buf, len) = (a1(c), a2(c));
        let at = c.bus.read32(CNT + 4 * C_OUT);
        for k in 0..len {
            let b = c.bus.read8(buf + k);
            c.bus.write8(OUT + at + k, b);
        }
        c.bus.write32(CNT + 4 * C_OUT, at + len);
        answer(c, 0);
    }

    /// `EA_ShellSortPairs(n, keys, values)`: an insertion sort of the pairs by key.
    fn fake_sort(c: &mut Cpu) {
        let (n, keys, vals) = (a0(c) as i32, a1(c), a2(c));
        let n = n.clamp(0, 8) as u32;
        for i in 1..n {
            let (k, v) = (c.bus.read32(keys + 4 * i), c.bus.read32(vals + 4 * i));
            let mut j = i;
            while j > 0 && (c.bus.read32(keys + 4 * (j - 1)) as i32) > k as i32 {
                let (pk, pv) = (
                    c.bus.read32(keys + 4 * (j - 1)),
                    c.bus.read32(vals + 4 * (j - 1)),
                );
                c.bus.write32(keys + 4 * j, pk);
                c.bus.write32(vals + 4 * j, pv);
                j -= 1;
            }
            c.bus.write32(keys + 4 * j, k);
            c.bus.write32(vals + 4 * j, v);
        }
        answer(c, 0);
    }

    fn fake_loaded(c: &mut Cpu) {
        let v = c.bus.read32(A_LOADED);
        answer(c, v);
    }

    fn fake_index(c: &mut Cpu) {
        let n = next_call(c, C_INDEX);
        let v = c.bus.read32(T_INDEX + 4 * (n % 16));
        answer(c, v);
    }

    fn fake_look(c: &mut Cpu) {
        let v = c.bus.read32(A_LOOK);
        answer_f(c, v);
    }

    /// `PathData_FindNearTrackPaths(paths, probe, out, max)`: writes the first `count` paths.
    fn fake_near(c: &mut Cpu) {
        let out = a2(c);
        let count = c.bus.read32(A_NEAR);
        for k in 0..count.min(3) {
            put32(c, out + 4 * k, PATHS + 0x40 * k);
        }
        answer(c, count);
    }

    /// `Path_GetClosestPoint(path, probe, out_point, ..)`: writes a point, answers a distance.
    fn fake_closest(c: &mut Cpu) {
        let n = next_call(c, C_CLOSE);
        let out = a2(c);
        copy_quad(c, T_POINT + 16 * (n % 8), out);
        let v = c.bus.read32(T_CLOSE + 4 * (n % 8));
        answer_f(c, v);
    }

    /// `Path_GetPointAtDistance(out_point, path, 0)`: writes a point.
    fn fake_point_at(c: &mut Cpu) {
        let n = next_call(c, C_POINT);
        let out = a0(c);
        copy_quad(c, T_POINT + 16 * ((n + 3) % 8), out);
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
                for k in 0..8 {
                    c.bus.write32(CNT + 4 * k, 0);
                }
            }
        };
    }

    gated_fakes! {
        fake_race_positions s00 OVERRIDE_0010F998 f_0010f998__generated |c| answer(c, 0);
        fake_rivals s00 OVERRIDE_0010F878 f_0010f878__generated |c| answer(c, 0);
        fake_atan_slot s10 OVERRIDE_0031C228 f_0031c228__generated |c| fake_atan(c);
        fake_aggr_inst s01 OVERRIDE_00155A50 f_00155a50__generated |c| answer(c, IFACE);
        fake_aggr_level s01 OVERRIDE_00155B50 f_00155b50__generated |c| fake_level(c);
        fake_pos_slot s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| fake_get_position(c);
        fake_write_slot s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| fake_write(c);
        fake_loaded_slot s00 OVERRIDE_0012A180 f_0012a180__generated |c| fake_loaded(c);
        fake_dist_slot s00 OVERRIDE_00113128 f_00113128__generated |c| fake_dist(c);
        fake_sort_slot s14 OVERRIDE_003E6328 f_003e6328__generated |c| fake_sort(c);
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated |c| answer(c, AUDIO);
        fake_position_change s08 OVERRIDE_00299E28 f_00299e28__generated |c| answer(c, 0);
        fake_save_anim s00 OVERRIDE_00104D68 f_00104d68__generated |c| answer(c, 0);
        fake_save_model s10 OVERRIDE_00310EA8 f_00310ea8__generated |c| answer(c, 0);
        fake_save_air s00 OVERRIDE_00113AA0 f_00113aa0__generated |c| answer(c, 0);
        fake_save_metrix s00 OVERRIDE_001174B0 f_001174b0__generated |c| answer(c, 0);
        fake_save_0 s01 OVERRIDE_0013F848 f_0013f848__generated |c| answer(c, 0);
        fake_save_1 s01 OVERRIDE_0013ACB0 f_0013acb0__generated |c| answer(c, 0);
        fake_save_2 s01 OVERRIDE_00138AD8 f_00138ad8__generated |c| answer(c, 0);
        fake_save_3 s01 OVERRIDE_0013C5E0 f_0013c5e0__generated |c| answer(c, 0);
        fake_save_4 s01 OVERRIDE_00139970 f_00139970__generated |c| answer(c, 0);
        fake_save_5 s00 OVERRIDE_00131598 f_00131598__generated |c| answer(c, 0);
        fake_save_6 s00 OVERRIDE_0012FBF0 f_0012fbf0__generated |c| answer(c, 0);
        fake_save_7 s01 OVERRIDE_001361F8 f_001361f8__generated |c| answer(c, 0);
        fake_save_8 s00 OVERRIDE_0012C558 f_0012c558__generated |c| answer(c, 0);
        fake_save_9 s01 OVERRIDE_00132840 f_00132840__generated |c| answer(c, 0);
        fake_save_10 s00 OVERRIDE_0012E708 f_0012e708__generated |c| answer(c, 0);
        fake_save_11 s00 OVERRIDE_0012F5B0 f_0012f5b0__generated |c| answer(c, 0);
        fake_save_12 s00 OVERRIDE_0012C9C0 f_0012c9c0__generated |c| answer(c, 0);
        fake_save_13 s01 OVERRIDE_001330B8 f_001330b8__generated |c| answer(c, 0);
        fake_save_14 s01 OVERRIDE_001368E8 f_001368e8__generated |c| answer(c, 0);
        fake_save_15 s09 OVERRIDE_002F6A58 f_002f6a58__generated |c| answer(c, 0);
        fake_track_index s07 OVERRIDE_0026B508 f_0026b508__generated |c| fake_index(c);
        fake_ai_index s07 OVERRIDE_0026B550 f_0026b550__generated |c| fake_index(c);
        fake_look_slot s00 OVERRIDE_00112588 f_00112588__generated |c| fake_look(c);
        fake_near_slot s07 OVERRIDE_0026B178 f_0026b178__generated |c| fake_near(c);
        fake_closest_slot s07 OVERRIDE_0026A428 f_0026a428__generated |c| fake_closest(c);
        fake_point_slot s07 OVERRIDE_0026AB20 f_0026ab20__generated |c| fake_point_at(c);
    }

    /// The `.sdata` floats the old bodies load through `gp` (zero in the test machine otherwise):
    /// -50000, 50000, pi, -pi/2, pi/2, 1/(2 pi), 2 pi at `gp - 0x7cac..0x7c94`, 1e37 at
    /// `gp - 0x7c80`.
    fn consts(c: &mut Cpu) {
        for (off, v) in [
            (0x7cac, MIN_DIST),
            (0x7ca8, MAX_DIST),
            (0x7ca4, PI),
            (0x7ca0, NEG_HALF_PI),
            (0x7c9c, HALF_PI),
            (0x7c98, INV_TWO_PI),
            (0x7c94, TWO_PI),
            (0x7c80, BEST_START),
        ] {
            put32(c, GAME_GP - off, v.0);
        }
    }

    /// The answer tables the fakes read, from the seed's random stream.
    fn tables(c: &mut Cpu, r: &mut Rng) {
        consts(c);
        put32(c, A_POS_OWN, 0);
        for k in 0..8 {
            rq(c, r, T_POS + 16 * k);
            rq(c, r, T_POINT + 16 * k);
            let v = rf(r);
            put32(c, T_DIST + 4 * k, v);
            let v = rf(r);
            put32(c, T_CLOSE + 4 * k, v);
            let v = pick(r, &[0, 1, 2, 3, 2, 1, 0, 5]);
            put32(c, T_LEVEL + 4 * k, v);
        }
        for k in 0..16 {
            let v = r.next_u32();
            put32(c, T_INDEX + 4 * k, v);
        }
    }

    // --- AI_UpdateRiderRelations. ------------------------------------------------------------------

    /// Every branch: the frame not a multiple of six, fewer than two riders taking part, a pair
    /// that is not tracked, dx nonzero with x < 0 and y > 0 / y <= 0 or x > 0, dx zero with dy
    /// zero / positive / negative (the positions come from a table with many equal and zero
    /// coordinates), the angle wrap with and without the floor correction (every fifth `atan` is
    /// out of range), the rivalry level below 2 and from 2 up.
    #[test]
    fn ai_update_rider_relations_boundary() {
        run(a_ai_update_rider_relations, 0x0010_f560, 600, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, AI, 0x40);
            let frame = pick(r, &[0, 6, 12, 1, 5, 18, 0xffff_fffa, 7]);
            put32(c, AI + AI_FRAME, frame);
            let count = pick(r, &[2, 3, 4, 5, 6, 6]);
            put32(c, AI + AI_COUNT, count);
            let skip = pick(r, &[0, 0, 0, 1, 2, 5]);
            put32(c, AI + AI_SKIP, skip);
            for i in 0..8 {
                let rider = RIDERS + RIDER_SIZE * i;
                put32(c, AI + AI_RIDERS + 4 * i, rider);
                fill(c, r, rider, 0x100);
                for j in 0..8 {
                    let v = pick(r, &[1, 1, 0, 2]);
                    put32(c, rider + REL_SIZE * j + REL_VALID, v);
                }
                put32(c, rider + R_POS_OBJ, VT);
            }
            let delta = pick(r, &[0, 0, 4, 8]);
            put32(c, VT + 0x28, delta);
            put32(c, VT + 0x2c, FN_POS);
            // Modes 1 and 2: `getPosition` answers each rider's own `position` (the read
            // of the typed field); odd modes adopt the riders as live typed objects with
            // wrong bytes behind them (after every raw write).
            let mode = r.next_u32() % 4;
            if matches!(mode, 1 | 2) {
                put32(c, A_POS_OWN, 1);
                for i in 0..8 {
                    rq(c, r, RIDERS + RIDER_SIZE * i + R_POS);
                }
            }
            if mode % 2 == 1 {
                for i in 0..8 {
                    crate::difftest::adopt_stale::<Rider>(c, RIDERS + RIDER_SIZE * i);
                }
            }
            args(c, &[AI]);
        });
    }

    // --- AI_UpdateRacePositions. -------------------------------------------------------------------

    /// Every branch: rank mode 0 (nothing), riders not loaded, mode 1 with finished and running
    /// riders (the distance answers from a table, the position scales it), mode 2 with finished
    /// riders and scores, another mode (zero keys), no riders, the sort permuting the indices so
    /// that riders do and do not change position, the first and last rider (no rider ahead /
    /// behind) and a single rider.
    #[test]
    fn ai_update_race_positions_boundary() {
        run(a_ai_update_race_positions, 0x0010_f998, 600, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, AI, 0x40);
            let mode = pick(r, &[1, 1, 2, 2, 0, 3, 1, 2]);
            put32(c, AI + AI_RANK_MODE, mode);
            let loaded = pick(r, &[1, 1, 1, 0]);
            put32(c, A_LOADED, loaded);
            let count = pick(r, &[0, 1, 2, 3, 4, 5, 6, 3, 4]);
            put32(c, AI + AI_COUNT, count);
            for i in 0..8 {
                let rider = RIDERS + RIDER_SIZE * i;
                put32(c, AI + AI_RIDERS + 4 * i, rider);
                fill(c, r, rider, 0x300);
                let finished = pick(r, &[0, 0, 1, 0]);
                put32(c, rider + R_FINISHED, finished);
                let pos = pick(r, &[i, i, 0, 1, 2, 3, 7, 0xffff_ffff, 100]);
                put32(c, rider + R_POSITION, pos);
                let score = SCORE + SCORE_SIZE * i;
                put32(c, rider + R_SCORE_OBJ, score);
                let points = pick(r, &[0, 5, 0xffff_fff0, 100, 7, 7, 3, 1000]);
                put32(c, score + SCORE_POINTS, points);
            }
            args(c, &[AI]);
        });
    }

    // --- RiderBase_SaveState. ----------------------------------------------------------------------

    /// Every branch: a target slot whose record points to an object (its id is written) or to
    /// none (-1), for both targets; the stream's slot with a zero or non-zero `this` delta. The
    /// fake `Write` copies the bytes it is given into a record the test compares, so the id words
    /// and the path indices in the scratch frame are checked as well as the call arguments.
    #[test]
    fn rider_base_save_state_boundary() {
        run(a_rider_base_save_state, 0x0011_1ac0, 400, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, BASE, 0x400);
            fill(c, r, RIDER, 0x700);
            put32(c, BASE + RB_RIDER, RIDER);
            for (k, field) in [R_ANIM, R_MODEL, R_AIR_PREDICTOR, R_METRIX]
                .into_iter()
                .enumerate()
            {
                put32(c, RIDER + field, PARTS + 0x10 * k as u32);
            }
            for (k, field) in [R_TARGET0, R_TARGET1].into_iter().enumerate() {
                let record = RECORDS + 0x20 * k as u32;
                put32(c, RIDER + field, record);
                fill(c, r, record, 4);
                let target = TARGETS + 0x200 * k as u32;
                fill(c, r, target, 0x80);
                let t = pick(r, &[target, 0, target]);
                put32(c, record, t);
            }
            put32(c, RIDER + R_BLOCK0, BLOCKS);
            put32(c, RIDER + R_BLOCK1, BLOCKS + 0x40);
            fill(c, r, BLOCKS, 0x20);
            put32(c, STREAM, STREAM_VT);
            let delta = pick(r, &[0, 0, 4, 0x10]);
            put32(c, STREAM_VT + 8, delta);
            put32(c, STREAM_VT + 0xc, FN_WRITE);
            // Half of the runs: the `_vb$6cRider` word and the rider it names are live typed
            // objects with wrong bytes behind them (after every raw write).
            if r.next_u32() % 2 == 1 {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, BASE + RB_RIDER);
                crate::difftest::adopt_stale::<Rider>(c, RIDER);
            }
            args(c, &[BASE, STREAM]);
        });
    }

    // --- Rider_SelectRacePath. ---------------------------------------------------------------------

    /// Every branch: standing still (the probe is the position) or moving (the look-ahead scaled
    /// by the speed); no near path, one, two or three; skipping the current path or not, with the
    /// current path among the near ones or not; the current path's jump above 1592 (the AI state
    /// reset) or not; a path closer than the best and one that is not.
    #[test]
    fn rider_select_race_path_boundary() {
        run(a_rider_select_race_path, 0x0011_27f0, 800, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, RIDER, 0x400);
            let moving = pick(r, &[0, 1, 1, 1]);
            if moving == 0 {
                for k in 0..4 {
                    put32(c, RIDER + R_VEL + 4 * k, 0);
                }
            } else {
                rq(c, r, RIDER + R_VEL);
            }
            rq(c, r, RIDER + R_POS);
            let t = rf(r);
            put32(c, RIDER + R_TRACK_DIST, t);
            put32(c, RIDER + R_AI_STATE, AISTATE);
            put32(c, AISTATE + AI_STATE_RESET, 0x1234);
            let current = pick(r, &[PATHS, PATHS + 0x40, PATHS + 0x80, PATHS + 0xc0, 0]);
            put32(c, RIDER + R_CURRENT_PATH, current);
            for k in 0..4 {
                let path = PATHS + 0x40 * k;
                fill(c, r, path, 0x10);
                let d = pick(r, &[0x4000_0000, 0x4500_0000, 0x4460_0000, 0, 0xc500_0000]);
                put32(c, path + PATH_DIST, d);
            }
            let near = pick(r, &[0, 1, 2, 3, 3, 2, 1]);
            put32(c, A_NEAR, near);
            let look = pick(r, &[0x4120_0000, 0x42c8_0000, 0, 0xc120_0000, 0x4447_0000]);
            put32(c, A_LOOK, look);
            let skip = pick(r, &[0, 1, 1, 0]);
            args(c, &[RIDER, skip]);
        });
    }
}
