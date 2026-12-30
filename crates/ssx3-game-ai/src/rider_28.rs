//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-28`): `Player_LoadState`
//! (0x128680), `Rider_DispatchQueryTable` (`cRider::getMissionInt`, 0x122ee8),
//! `Rider_ResetAtMatrix` (`cRider::transport`, 0x123210), `Rider_GetEventSwitchStartPos`
//! (`cRider::GetNISEndPosition`, 0x123f38), `Rider_OnFinishRace` (`cRider::doFinishEvent`,
//! 0x125108) and `cRider_isIntersecting` (0x108c28).
//!
//! The world, the stage, its entry list, the metrix and the animation objects stay in guest RAM
//! at their layout (other areas still read them), through the named offsets below; the rider is
//! the typed `Rider` (`read_rider`, `with_rider`) apart from its `cBeing`/script block.
//! Every local of the old bodies is a Rust value; only what a register-level callee reads or
//! fills through a pointer is lent guest memory ([`ssx3_game_base::scratch::lend`]) around that
//! call and read back right after: `Rider_ResetAtMatrix` the position (`+0`) and direction
//! (`+0x10`) `Rider_Place` reads, `Rider_GetEventSwitchStartPos` the ray's two end points (`+0`,
//! `+0x10`), the hit record (`+0x20`, `0x80` bytes) and the ray object (`+0xa0`, `0xb0` bytes).
//!
//! Floats: the VU0 macro code (the matrix times a vector, the scale and add of vectors, the
//! squared length and its `sqrt`) goes through [`VuF32`] lane by lane in the old instruction
//! order; the FPU compares (`c.lt.s`, `c.eq.s`, `c.le.s`) go through [`FpuF32`]. No other float
//! arithmetic exists in these bodies.
//!
//! `Rider_DispatchQueryTable`: the jump table (`0x457e30`, 19 words) is resolved at write time:
//! query 0 main state is 2, 1 sub state is 9, 2 main state 1 or (2 with the FX object's word
//! `+0x30` equal to 1), 3 main state 0, 4 main state 4, 5/6/7 sub state 5 and the spin
//! sub-control's `isGrabHeld`/`isTweakHeld`/`isUberHeld` of the FX object `+0x230` (answers a
//! non-zero 64-bit register), 8 the metrix word `+0x198`, 9/10 the rider word `+0x330` is 1/2,
//! 11 the rider float `+0x2fc` is not zero, 12-14 zero, 15/16/17 the metrix words
//! `+0x138`/`+0x13c`/`+0x19c`, 18 the animation sequence test; a query of 19 or more (as an
//! unsigned word) answers 0. The functions are `oe` (jump-table re-entry): the typed bodies
//! start at the entry only (the old `__entries` resume belongs to unwinding register-level
//! code).
//!
//! Not reproduced on purpose: cycle charges, the old frames' register saves, the event delivered
//! at the back edge of `cRider_isIntersecting`'s loop (native code charges no cycles),
//! register and FPR leftovers (`f0`/`f1`/`f20`, FCC, VU0 registers and flags, `v1`, `at`), and
//! the stale argument registers the old bodies left for callees that do not read them (see the
//! tests' `map`). Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::metrix::RiderStats;
use ssx3_game_base::race::rider_handler::{WIPEOUT_MOTION, read_wipeout_motion};
use ssx3_game_base::race::{
    Ai, GameCamera, GameModule, RiderMetrix, read_metrix, read_rider, with_rider,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::view_man::view_camera;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `void RiderBase_LoadState(...)` (`cRiderHandler::readFromReplayFrame`), what `Player_LoadState`
/// forwards to with its own arguments.
const RIDER_BASE_LOAD_STATE: u32 = 0x0011_1d98;
/// `void cReplay_eventReset(void* replay, int key)` (`Replay_OnRiderReset`).
const REPLAY_ON_RIDER_RESET: u32 = 0x0027_0970;
/// `void cRiderMetrix_evReset(void* metrix, int mode)`.
#[cfg(test)]
const METRIX_ON_RIDER_RESET: u32 = 0x0011_9368;
/// `void cRider_setMotionState(cRider*, int)` (`Rider_SetMainState`).
#[cfg(test)]
const RIDER_SET_MAIN_STATE: u32 = 0x0011_fe78;
/// `void cRider_setControlState(cRider*, int)` (`Rider_SetSubState`).
#[cfg(test)]
const RIDER_SET_SUB_STATE: u32 = 0x0011_fec8;
/// `int cRider_getMotionState(cRider*)` (`Rider_GetMainState`).
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
/// `int cRider_getControlState(cRider*)` (`Rider_GetSubState`).
const RIDER_GET_SUB_STATE: u32 = 0x0011_fee8;
/// `void cRider_putAt(cRider*, const Vec4* pos, const Vec4* dir, int mode, float t /*f12*/)`
/// (`Rider_Place`).
#[cfg(test)]
const RIDER_PLACE: u32 = 0x0011_d660;
/// `void cRider_cancelRiderTransitions(cRider*)` (`Rider_StopTransition`).
#[cfg(test)]
const RIDER_STOP_TRANSITION: u32 = 0x0012_5038;
/// `void cRiderHandler_resetRiderFX(void*)` (`RiderBase_ResetFX`).
#[cfg(test)]
const RIDER_BASE_RESET_FX: u32 = 0x0011_1890;
/// `void cAttachedEmitterFX_clearDisableSnowTrailSpray(void*)` (`AttachedEmitterFX_Reset`).
#[cfg(test)]
const EMITTER_FX_RESET: u32 = 0x002f_1a00;
/// `float cRiderMetrix_evFinishRace(void* metrix)` (`RiderMetrix_OnRaceFinished`; the result
/// is not used).
#[cfg(test)]
const METRIX_FINISH_RACE: u32 = 0x0011_93e0;
/// `void cGameModeMan_raceFinish(void* self, int riderIndex, tRiderStats* stats)`
/// (`GameModeMan_OnRiderFinished`).
const MODE_MAN_RACE_FINISH: u32 = 0x0023_8358;
/// `void cChaseCameraController_switchCamera_EndRace(void* self)`
/// (`ChaseCamController_StartPostRaceCamera`).
#[cfg(test)]
const CHASE_CAMERA_END_RACE: u32 = 0x0016_2258;
/// `cSSXAudio* cAudioInterface_bxAudio()` (`SSXAudioSystem_GetInstance`).
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `void cSSXAudio_OnFinishEvent(void* self, void* rider)` (`SSXAudioSystem_OnRiderFinish`).
const AUDIO_ON_FINISH: u32 = 0x0028_6ea0;
/// `cSpinControl_isGrabHeld(void*)`, `..._isTweakHeld`, `..._isUberHeld`.
const SPIN_IS_GRAB_HELD: u32 = 0x0013_5eb0;
const SPIN_IS_TWEAK_HELD: u32 = 0x0013_5ef0;
const SPIN_IS_UBER_HELD: u32 = 0x0013_5f30;
/// `int cRiderAnimBase_getCurrentAnimCategory(void* anim, int layer)`.
const ANIM_CURRENT_CATEGORY: u32 = 0x0031_1ae8;
/// `cAnimSequence* cRiderAnimBase_getCurrentAnimSequence(void* anim, int layer)`.
#[cfg(test)]
const ANIM_CURRENT_SEQUENCE: u32 = 0x0031_1b20;
/// `int tEventFlags_isSet1(void* flags, int event)`.
const EVENT_FLAGS_IS_SET: u32 = 0x0014_46a0;
/// `void* GetSSXActorHeader(void* entity)` (`ScriptRider_GetParams`).
const GET_SCRIPT_PARAMS: u32 = 0x0027_c958;
/// `float* cPathSys_getStartpoint(void* paths, int type, int id)` (`PathData_FindMarker`).
#[cfg(test)]
const PATH_GET_START_POINT: u32 = 0x0026_b5e0;
/// `cWorldLine::cWorldLine(this, lo, hi, float /*f12*/, int precision)` (`CollSegment_ctor`).
#[cfg(test)]
const WORLD_LINE_CTOR: u32 = 0x0032_e100;
/// `float cBXNash_terrainIntersect1(void* nash, cWorldLine* ray, tIntersectInfo* out, int a3)`
/// (`Nash_FindClosestContact`; the result in `f0`).
#[cfg(test)]
const NASH_TERRAIN_INTERSECT: u32 = 0x0033_6850;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The world pointer (`gp - 0x848`): `+0x84` the stage, `+0xc0` the game mode manager.
const GP_WORLD: u32 = 0x848;
const WORLD_STAGE: u32 = 0x84;
const WORLD_MODE_MAN: u32 = 0xc0;
/// The game link (`gp - 0x204`), null offline: the local and remote finished flags.
const GP_GAME_COMM: u32 = 0x204;
const COMM_LOCAL_FINISHED: u32 = 0xa0;
const COMM_REMOTE_FINISHED: u32 = 0xa4;
/// The stage is the `GameModule`; its view manager (`view_man`) holds `PlayerCamera[2]` at `+4`
/// (`view_camera`).
#[cfg(test)]
const LIST_FIRST: u32 = 4;
/// The section manager's location id.
const SECTION_LOCATION: u32 = 0x1bc;
/// An entry is a `GameCamera`: the vtable pointer of its controller is at `+0x14`.
const OBJ_VTABLE: u32 = 0x14;
/// `Rider` fields still read raw: the `cBeing`/script block (`+0x6c0..`), not named by `Rider`.
const R_INDEX_OBJ: u32 = 0x6c0;
const R_SCRIPT_ENTITY: u32 = 0x6d8;
const R_IN_USE: u32 = 0x6e4;
/// The object at `rider + 0x6c0`: vtable pointer at `+0`; slot 7 (`{i16 delta; i16; u32 fn}` at
/// `+0x38`) is `getAIIndex`.
const INDEX_OBJ_VTABLE: u32 = 0;
const INDEX_SLOT: u32 = 7;
/// The camera controller's vtable slot 3 (`{delta at +0x18, fn at +0x1c}`): snap to the rider.
const CONTROLLER_SLOT: u32 = 3;
/// The spin sub-control of the FX object at `rider + 0x77c`.
const FX_SPIN_CONTROL: u32 = 0x230;
/// The metrix: the totals block (`+0xfc`).
const METRIX_TOTALS: u32 = 0xfc;
/// The animation sequence's event flags.
const SEQ_EVENT_FLAGS: u32 = 0xb0;
/// The id at `+0x78` of the instance record `cRider_isIntersecting` is given (not a rider).
const R_ID: u32 = 0x78;
/// The script record's selector byte (`+5`).
const SCRIPT_SELECTOR: u32 = 5;
/// The path system (`.bss`), the constant vector (`0x500000 - 0xec0`) and the z axis
/// (`0x500000 - 0xea0`).
const PATHS: u32 = 0x004d_33a0;
const CONST_VECTOR: u32 = 0x0050_0000 - 0xec0;
const Z_AXIS: u32 = 0x0050_0000 - 0xea0;
/// A start point's x, y, z floats.
const SP_X: u32 = 8;
const SP_Y: u32 = 0xc;
const SP_Z: u32 = 0x10;
/// `.lit4` words (`gp`-relative, subtracted): the lift of mode 4, -7000.0, the ray's float.
const LIT_LIFT: u32 = 0x78a8;
const LIT_BELOW: u32 = 0x78a4;
const LIT_RAY: u32 = 0x78a0;
/// The jump table of `Rider_DispatchQueryTable` has this many words.
const QUERY_COUNT: u32 = 0x13;

/// The float bits the code builds with `lui`: 1.0, 2.0, -2.0, 100.0, 200.0.
const F_ONE: u32 = 0x3f80_0000;
const F_TWO: u32 = 0x4000_0000;
const F_MINUS_TWO: u32 = 0xc000_0000;
const F_HUNDRED: u32 = 0x42c8_0000;
const F_TWO_HUNDRED: u32 = 0x4348_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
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

/// `vadd.xyzw`: `a + b`.
fn vadd(a: V4, b: V4) -> V4 {
    std::array::from_fn(|l| a[l] + b[l])
}

/// `vmulx.xyzw`: every lane times the scalar (moved to `vf3.x` through `qmtc2`).
fn vscale(v: V4, s: VuF32) -> V4 {
    std::array::from_fn(|l| v[l] * s)
}

/// The 4x4 matrix (rows `m`) times the vector `v`, lane by lane in the accumulator order of the
/// old `vmulax`/`vmadday`/`vmaddaz`/`vmaddw` sequence.
fn mat_mul(m: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = m[0][l] * v[0];
        let acc = VuF32::madd(acc, m[1][l], v[1]);
        let acc = VuF32::madd(acc, m[2][l], v[2]);
        VuF32::madd(acc, m[3][l], v[3])
    })
}

/// `gcall`, answering the whole 64-bit `v0` (the old bodies test the full register).
fn gcall64(c: &mut Cpu, f: u32, a: impl AsRef<[u32]>) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_word(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Player_LoadState. -------------------------------------------------------------------------

/// `void Player_LoadState(...)` (0x128680): forwards its own four argument registers (and
/// `f12`, untouched) to `RiderBase_LoadState` in a 16-byte frame that only holds `ra`.
pub fn player_load_state(c: &mut Cpu, a: [u32; 4]) -> R<()> {
    gcall(c, RIDER_BASE_LOAD_STATE, a)?;
    Ok(())
}

fn a_player_load_state(c: &mut Cpu) {
    adapt(c, e_player_load_state)
}

fn e_player_load_state(c: &mut Cpu, a: &Args) -> Done {
    let args = [a.w(0), a.w(1), a.w(2), a.w(3)];
    player_load_state(c, args)?;
    Ok(Out::VOID)
}

// --- cRider_isIntersecting. --------------------------------------------------------------------

/// `bool cRider_isIntersecting(Rider* a, Rider* b)` (0x00108c28): whether the id at `+0x78` of
/// `b` is in `a`'s list at `+0x5b8`, an array of up to 64 ids ended by -1 (an empty list when
/// the first word is -1; the terminator is only looked for after a non-match, so an id of -1
/// never matches).
pub fn rider_is_intersecting(c: &mut Cpu, a: u32, b: u32) -> bool {
    let list = read_rider(c, a, |x| x.visited_ids);
    if list[0] == u32::MAX {
        return false;
    }
    let id = rd32(c, b.wrapping_add(R_ID));
    for (i, &visited) in list.iter().enumerate() {
        if visited == id {
            return true;
        }
        if i + 1 >= 64 || list[i + 1] == u32::MAX {
            return false;
        }
    }
    false
}

fn a_rider_is_intersecting(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let hit = rider_is_intersecting(c, arg(c, 0), arg(c, 1));
    done_word(c, ra, Ok(hit as u32));
}

// --- Rider_OnFinishRace. -----------------------------------------------------------------------

/// `void Rider_OnFinishRace(Rider* self)` (0x125108, `cRider::doFinishEvent`): online, a human
/// that has not failed to finish sets the link's local (`+0xa0`) or remote (`+0xa4`) finished
/// flag; the metrix is told; the finish tick is the race clock plus the penalty ticks and a
/// negative finish time is zeroed; the game mode manager hears of the finish (AI index, the
/// metrix totals); a rider with a view index below 2 switches that view's chase camera to the
/// end-race camera (the physics base of the entry `view + 1`); the audio system is told; a rider
/// that did not finish (flag 1) loses its celebration word.
pub fn rider_on_finish_race(c: &mut Cpu, r: u32) -> R<()> {
    let gpv = gp(c);
    let comm = rd32(c, gpv.wrapping_sub(GP_GAME_COMM));
    if comm != 0 {
        let (did_not_finish, is_human, is_local) =
            read_rider(c, r, |x| (x.did_not_finish, x.is_human, x.is_local));
        if did_not_finish == 0 && is_human != 0 {
            let flag = if is_local == 0 {
                COMM_REMOTE_FINISHED
            } else {
                COMM_LOCAL_FINISHED
            };
            wr32(c, comm.wrapping_add(flag), 1);
        }
    }

    let metrix = read_rider(c, r, |x| x.metrix);
    crate::ridermetrix_3::call_on_race_finished(c, metrix)?;

    let world = rd32(c, gpv.wrapping_sub(GP_WORLD));
    let stage = rd32(c, world.wrapping_add(WORLD_STAGE));
    let (time, penalty) = read_rider(c, r, |x| {
        (FpuF32::from_f32(x.finish_time), x.penalty_ticks as u32)
    });
    let block = c.read_object::<GameModule, _>(stage, |g| g.ai);
    let clock = c.read_object::<Ai, _>(block, |a| a.event_timer_tick) as u32;
    let finish_tick = clock.wrapping_add(penalty) as i32;
    let zero_time = time.lt(FpuF32::ZERO);
    with_rider(c, r, |x| {
        x.finish_tick = finish_tick;
        if zero_time {
            x.finish_time = FpuF32::ZERO.to_f32();
        }
    });

    let world = rd32(c, gpv.wrapping_sub(GP_WORLD));
    let mode_man = rd32(c, world.wrapping_add(WORLD_MODE_MAN));
    let index = gvcall(
        c,
        r.wrapping_add(R_INDEX_OBJ),
        INDEX_OBJ_VTABLE,
        INDEX_SLOT,
        &[],
    )?;
    let metrix = read_rider(c, r, |x| x.metrix);
    // The score records copy and compare the totals through the pointer, a doubleword at a time.
    let stats = metrix.wrapping_add(METRIX_TOTALS);
    c.peek_span(metrix, RiderMetrix::SIZE, |c| {
        gcall(c, MODE_MAN_RACE_FINISH, [mode_man, index, stats])
    })?;

    let view = read_rider(c, r, |x| x.view_index) as u32;
    let world = rd32(c, gpv.wrapping_sub(GP_WORLD));
    if view < 2 {
        let stage = rd32(c, world.wrapping_add(WORLD_STAGE));
        let list = c.read_object::<GameModule, _>(stage, |g| g.view_man);
        let entry = view_camera(c, list, view);
        let base = c.read_object::<GameCamera, _>(entry, |g| g.chase_controller);
        ssx3_game_camera::camera::call_chase_cam_start_post_race_camera(c, base)?;
    }

    let audio = gcall(c, AUDIO_GET_INSTANCE, [])?;
    gcall(c, AUDIO_ON_FINISH, [audio, r])?;
    if read_rider(c, r, |x| x.did_not_finish) == 1 {
        with_rider(c, r, |x| x.should_celebrate_at_finish = 0);
    }
    Ok(())
}

fn a_rider_on_finish_race(c: &mut Cpu) {
    adapt(c, e_rider_on_finish_race)
}

fn e_rider_on_finish_race(c: &mut Cpu, a: &Args) -> Done {
    rider_on_finish_race(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_DispatchQueryTable. -----------------------------------------------------------------

/// `int Rider_DispatchQueryTable(Rider* self, int query)` (0x122ee8, `cRider::getMissionInt`):
/// the query-table jump table, see the module comment. Answers the register `v0` (a boolean as
/// 0/1, or a raw word).
pub fn rider_dispatch_query_table(c: &mut Cpu, r: u32, query: u32) -> R<u32> {
    if query >= QUERY_COUNT {
        return Ok(0);
    }
    let main = |c: &mut Cpu| gcall64(c, RIDER_GET_MAIN_STATE, [r]);
    let sub = |c: &mut Cpu| gcall64(c, RIDER_GET_SUB_STATE, [r]);
    // The sub state 5 queries: the spin sub-control of the FX object answers non-zero.
    let spin_held = |c: &mut Cpu, f: u32| -> R<u32> {
        if sub(c)? != 5 {
            return Ok(0);
        }
        let fx = read_rider(c, r, |x| x.rider_handler);
        Ok((gcall64(c, f, [fx.wrapping_add(FX_SPIN_CONTROL)])? != 0) as u32)
    };
    let total = |c: &mut Cpu, f: fn(&RiderStats) -> i32| {
        let metrix = read_rider(c, r, |x| x.metrix);
        read_metrix(c, metrix, |m| f(&m.totals)) as u32
    };
    match query {
        0 => Ok((main(c)? == 2) as u32),
        1 => Ok((sub(c)? == 9) as u32),
        2 => {
            if main(c)? == 1 {
                return Ok(1);
            }
            if main(c)? != 2 {
                return Ok(0);
            }
            let fx = read_rider(c, r, |x| x.rider_handler);
            let motion = fx.wrapping_add(WIPEOUT_MOTION);
            Ok((read_wipeout_motion(c, motion, |x| x.wipeout_motion_state) == 1) as u32)
        }
        3 => Ok((main(c)? == 0) as u32),
        4 => Ok((main(c)? == 4) as u32),
        5 => spin_held(c, SPIN_IS_GRAB_HELD),
        6 => spin_held(c, SPIN_IS_TWEAK_HELD),
        7 => spin_held(c, SPIN_IS_UBER_HELD),
        8 => Ok(total(c, |t| t.total_points)),
        9 => Ok((read_rider(c, r, |x| x.press_mode) == 1) as u32),
        10 => Ok((read_rider(c, r, |x| x.press_mode) == 2) as u32),
        11 => {
            let v = FpuF32::from_f32(read_rider(c, r, |x| x.boost_strength));
            Ok(!v.eq_s(FpuF32::ZERO) as u32)
        }
        12..=14 => Ok(0),
        15 => Ok(total(c, |t| t.num_perfect_landing_bonus)),
        16 => Ok(total(c, |t| t.num_last_second_landing_bonus)),
        17 => Ok(total(c, |t| t.total_style_points)),
        _ => {
            // 18: animation category 13 with the sequence's event 0 set and event 1 clear.
            let anim = read_rider(c, r, |x| x.rider_anim);
            if gcall64(c, ANIM_CURRENT_CATEGORY, [anim, 1])? != 0xd {
                return Ok(0);
            }
            let anim = read_rider(c, r, |x| x.rider_anim);
            let seq = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, 1)?;
            let flags = seq.wrapping_add(SEQ_EVENT_FLAGS);
            if gcall64(c, EVENT_FLAGS_IS_SET, [flags, 0])? == 0 {
                return Ok(0);
            }
            let anim = read_rider(c, r, |x| x.rider_anim);
            let seq = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, 1)?;
            let flags = seq.wrapping_add(SEQ_EVENT_FLAGS);
            Ok((gcall64(c, EVENT_FLAGS_IS_SET, [flags, 1])? == 0) as u32)
        }
    }
}

fn a_rider_dispatch_query_table(c: &mut Cpu) {
    adapt(c, e_rider_dispatch_query_table)
}

fn e_rider_dispatch_query_table(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_dispatch_query_table(c, a.w(0), a.w(1))?))
}

// --- Rider_ResetAtMatrix. ----------------------------------------------------------------------

/// The start-grid offset (x, y in the matrix's frame) of the replay key 0..5; zero otherwise.
fn grid_offset(key: u32) -> V4 {
    let (x, y) = match key {
        0 => (F_TWO, 0),
        1 => (F_ONE, 0),
        2 => (F_TWO, F_MINUS_TWO),
        3 => (F_TWO, F_TWO),
        4 => (F_ONE, F_MINUS_TWO),
        5 => (F_TWO, F_ONE),
        _ => (0, 0),
    };
    [VuF32(x), VuF32(y), VuF32::ZERO, VuF32::ZERO]
}

/// `void Rider_ResetAtMatrix(Rider* self, const Matrix* m)` (0x123210, `cRider::transport`):
/// reset the replay events; the position is the matrix's translation row plus the start-grid
/// offset of the key at `+0x86c` (0 to 5, in the matrix's frame, times 100), the direction the
/// constant vector through the matrix; reset the metrix; main and sub state 0; cancel the
/// transitions; tell the first entry's camera controller (slot 3, with the AI index of the
/// object at `+0x6c0`); place the rider (mode 5, blend 0.0, keeping its speed along the new
/// front vector); reset the FX object and the emitter.
pub fn rider_reset_at_matrix(c: &mut Cpu, r: u32, m: u32) -> R<()> {
    let gpv = gp(c);
    let world = rd32(c, gpv.wrapping_sub(GP_WORLD));
    let stage = rd32(c, world.wrapping_add(WORLD_STAGE));
    let key = read_rider(c, r, |x| x.ai_index) as u32;
    let replay = c.read_object::<GameModule, _>(stage, |g| g.replay);
    gcall(c, REPLAY_ON_RIDER_RESET, [replay, key])?;

    // Position and direction.
    let pos = rdq(c, m.wrapping_add(0x30));
    let key = read_rider(c, r, |x| x.ai_index) as u32;
    let rows = [
        rdq(c, m),
        rdq(c, m.wrapping_add(0x10)),
        rdq(c, m.wrapping_add(0x20)),
        rdq(c, m.wrapping_add(0x30)),
    ];
    let shift = vscale(mat_mul(rows, grid_offset(key)), VuF32(F_HUNDRED));
    let pos = vadd(pos, shift);
    let k = rdq(c, CONST_VECTOR);
    let dir = mat_mul(rows, k);

    let metrix = read_rider(c, r, |x| x.metrix);
    crate::ridermetrix_3::call_on_rider_reset(c, metrix, 1)?;
    crate::rider_main_state::call_rider_set_main_state(c, r, 0)?;
    crate::rider_main_state::call_rider_set_sub_state(c, r, 0)?;
    crate::rider_12::call_rider_stop_transition(c, r)?;

    // The camera controller of the first entry hears the AI index. The old body read the
    // vtables and the controller before the first call and the second slot's function
    // after it.
    let world = rd32(c, gpv.wrapping_sub(GP_WORLD));
    let index_obj = r.wrapping_add(R_INDEX_OBJ);
    let vt = rd32(c, index_obj.wrapping_add(INDEX_OBJ_VTABLE));
    let stage = rd32(c, world.wrapping_add(WORLD_STAGE));
    let delta = c.lh(vt.wrapping_add(INDEX_SLOT * 8)) as u32;
    let list = c.read_object::<GameModule, _>(stage, |g| g.view_man);
    let getter = rd32(c, vt.wrapping_add(INDEX_SLOT * 8 + 4));
    let entry = view_camera(c, list, 0);
    let controller = c.read_object::<GameCamera, _>(entry, |g| g.controller);
    let cvt = rd32(c, controller.wrapping_add(OBJ_VTABLE));
    let cdelta = c.lh(cvt.wrapping_add(CONTROLLER_SLOT * 8)) as u32;
    let index = gcall(c, getter, [index_obj.wrapping_add(delta)])?;
    let snap = rd32(c, cvt.wrapping_add(CONTROLLER_SLOT * 8 + 4));
    gcall(c, snap, [controller.wrapping_add(cdelta), index])?;

    // The speed: the length of the velocity quadword (all four lanes, in the VU0 order).
    c.f[12] = 0;
    let v = lanes(read_rider(c, r, |x| x.velocity));
    let sq: V4 = std::array::from_fn(|l| v[l] * v[l]);
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let acc = VuF32::madd(acc, VuF32::ONE, sq[3]);
    let speed = VuF32::sqrt(acc);

    // The position and direction `Rider_Place` reads through its pointers, lent.
    lend(c, 0x20, |c, pos_at| {
        let dir_at = pos_at.wrapping_add(0x10);
        wrq(c, pos_at, pos);
        wrq(c, dir_at, dir);
        crate::rider_23::call_rider_place(c, r, pos_at, dir_at, 5, c.f[12])
    })?;

    let front = lanes(read_rider(c, r, |x| x.matrix[1]));
    let velocity = floats(vscale(front, speed));
    with_rider(c, r, |x| x.velocity = velocity);
    let fx = read_rider(c, r, |x| x.rider_handler);
    crate::computer_3::call_rider_base_reset_fx(c, fx)?;
    let emitter = read_rider(c, r, |x| x.attached_emitter_fx);
    ssx3_game_visualfx::attachedemitterfx::call_attached_emitter_fx_reset(c, emitter)?;
    Ok(())
}

fn a_rider_reset_at_matrix(c: &mut Cpu) {
    adapt(c, e_rider_reset_at_matrix)
}

fn e_rider_reset_at_matrix(c: &mut Cpu, a: &Args) -> Done {
    rider_reset_at_matrix(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- Rider_GetEventSwitchStartPos. -------------------------------------------------------------

/// The ray's lent block: the end points (`+0`, `+0x10`), the hit record (`sWsRayHit`, `0x80`
/// bytes at `+0x20`, its position first) and the ray object (`cWorldLine`, `0xb0` bytes at
/// `+0xa0`).
const RAY_BLOCK: u32 = 0x150;
const RB_LO: u32 = 0x00;
const RB_HI: u32 = 0x10;
const RB_HIT: u32 = 0x20;
const RB_RAY: u32 = 0xa0;

/// The path system's start point `(type, id)` as the position quadword `(x, y, z, 1.0)`.
fn start_point(c: &mut Cpu, kind: u32, id: u32) -> R<V4> {
    let p = ssx3_game_path::pathsys::call_find_marker(c, PATHS, kind, id)?;
    let x = rd32(c, p.wrapping_add(SP_X));
    let y = rd32(c, p.wrapping_add(SP_Y));
    let z = rd32(c, p.wrapping_add(SP_Z));
    Ok([VuF32(x), VuF32(y), VuF32(z), VuF32(F_ONE)])
}

/// `t4Vector Rider_GetEventSwitchStartPos(Rider* self)` (0x123f38, `cRider::GetNISEndPosition`;
/// the vector is returned in memory at `out`, which is also the answer): the position when the
/// in-use word `+0x6e4` is not positive. Otherwise the selector byte (`+5`) of the script
/// record (`GetSSXActorHeader(self[0x6d8])`) picks the point: 0 the rider's position, 1 the
/// start point (1, AI index), 2 (2, 0), 3 by the section manager's location (below 14 or from
/// 22 (2, 1), 14 to 16 (2, AI index), 17 to 21 (2, 0)), 4 (2, AI index) lifted by the `.lit4`
/// 2999.94 after the snap. A ray from 7000 below to 200 above the point (along the z axis) is
/// tested against the Nash grid (`cWorldLine`, `f12` = 0.979, precision 2) and snaps the point
/// to the hit when the result is not negative.
pub fn rider_get_event_switch_start_pos(c: &mut Cpu, out: u32, r: u32) -> R<u32> {
    if (rd32(c, r.wrapping_add(R_IN_USE)) as i32) <= 0 {
        let p = lanes(read_rider(c, r, |x| x.position));
        wrq(c, out, p);
        return Ok(out);
    }
    let gpv = gp(c);

    let entity = rd32(c, r.wrapping_add(R_SCRIPT_ENTITY));
    let record = gcall(c, GET_SCRIPT_PARAMS, [entity])?;
    let mut pos = lanes(read_rider(c, r, |x| x.position));
    let mut lift = 0u32;
    let selector = c.lb(record.wrapping_add(SCRIPT_SELECTOR)) as u8 as i8;
    match selector {
        1 => {
            let id = read_rider(c, r, |x| x.ai_index) as u32;
            pos = start_point(c, 1, id)?;
        }
        2 => pos = start_point(c, 2, 0)?,
        3 => {
            let world = rd32(c, gpv.wrapping_sub(GP_WORLD));
            let stage = rd32(c, world.wrapping_add(WORLD_STAGE));
            let section = c.read_object::<GameModule, _>(stage, |g| g.section_man);
            let location = rd32(c, section.wrapping_add(SECTION_LOCATION)) as i32;
            pos = if location < 14 {
                start_point(c, 2, 1)?
            } else if location < 17 {
                let id = read_rider(c, r, |x| x.ai_index) as u32;
                start_point(c, 2, id)?
            } else if location < 22 {
                start_point(c, 2, 0)?
            } else {
                start_point(c, 2, 1)?
            };
        }
        4 => {
            let id = read_rider(c, r, |x| x.ai_index) as u32;
            pos = start_point(c, 2, id)?;
            lift = rd32(c, gpv.wrapping_sub(LIT_LIFT));
        }
        _ => {}
    }

    // The ray: the point 7000 below and 200 above along the z axis.
    let below = VuF32(rd32(c, gpv.wrapping_sub(LIT_BELOW)));
    let z = rdq(c, Z_AXIS);
    let lo = vadd(pos, vscale(z, below));
    c.f[12] = rd32(c, gpv.wrapping_sub(LIT_RAY));
    let z = rdq(c, Z_AXIS);
    let hi = vadd(pos, vscale(z, VuF32(F_TWO_HUNDRED)));
    // The end points, the hit record and the ray object, lent (see `RAY_BLOCK`).
    let hit = lend(c, RAY_BLOCK, |c, buf| {
        let (lo_at, hi_at) = (buf.wrapping_add(RB_LO), buf.wrapping_add(RB_HI));
        let (hit_at, ray_at) = (buf.wrapping_add(RB_HIT), buf.wrapping_add(RB_RAY));
        wrq(c, lo_at, lo);
        wrq(c, hi_at, hi);
        ssx3_game_intersect::riderspheretree_3::call_coll_segment_ctor(
            c, ray_at, lo_at, hi_at, 2, c.f[12],
        )?;
        let world = rd32(c, gpv.wrapping_sub(GP_WORLD));
        let stage = rd32(c, world.wrapping_add(WORLD_STAGE));
        let nash = c.read_object::<GameModule, _>(stage, |g| g.nash);
        ssx3_game_intersect::worldsphtree_10::call_nash_find_closest_contact(
            c, nash, ray_at, hit_at, 0,
        )?;
        Ok(FpuF32::ZERO.le(FpuF32(c.f[0])).then(|| rdq(c, hit_at)))
    })?;
    if let Some(at) = hit {
        pos = at;
    }

    // The lift (zero outside mode 4), along the z axis.
    let z = rdq(c, Z_AXIS);
    let pos = vadd(pos, vscale(z, VuF32(lift)));
    wrq(c, out, pos);
    Ok(out)
}

fn a_rider_get_event_switch_start_pos(c: &mut Cpu) {
    adapt(c, e_rider_get_event_switch_start_pos)
}

fn e_rider_get_event_switch_start_pos(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_get_event_switch_start_pos(
        c,
        a.w(0),
        a.w(1),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_OnFinishRace called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_on_finish_race(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00125108;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_on_finish_race)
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
        let r = rider_on_finish_race(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0012_8680, a_player_load_state, "Player_LoadState"),
    (
        0x0012_2ee8,
        a_rider_dispatch_query_table,
        "Rider_DispatchQueryTable",
    ),
    (0x0012_3210, a_rider_reset_at_matrix, "Rider_ResetAtMatrix"),
    (
        0x0012_3f38,
        a_rider_get_event_switch_start_pos,
        "Rider_GetEventSwitchStartPos",
    ),
    (0x0012_5108, a_rider_on_finish_race, "Rider_OnFinishRace"),
    (
        0x0010_8c28,
        a_rider_is_intersecting,
        "cRider_isIntersecting",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::hold_live;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::rider_handler::WipeoutMotion;
    use ssx3_game_base::race::{Rider, with_metrix};
    use ssx3_game_base::view_man::GameViewMan;

    const R_POS: u32 = 0x110;
    const R_FRONT: u32 = 0x1b0;
    const R_VEL: u32 = 0x1e0;
    const R_SCRIPT_FLOAT: u32 = 0x2fc;
    const R_MODE_WORD: u32 = 0x330;
    const R_FINISH_TIME: u32 = 0x470;
    const R_FINISH_TICK: u32 = 0x478;
    const R_PENALTY_TICKS: u32 = 0x47c;
    const R_DID_NOT_FINISH: u32 = 0x480;
    const R_CELEBRATE: u32 = 0x100;
    const R_FX: u32 = 0x77c;
    const R_ANIM: u32 = 0x784;
    const R_METRIX: u32 = 0x790;
    const R_REPLAY_KEY: u32 = 0x86c;
    const R_VIEW_INDEX: u32 = 0x870;
    const R_IS_HUMAN: u32 = 0x874;
    const R_IS_LOCAL: u32 = 0x87c;
    const R_EMITTER: u32 = 0x88c;
    const R_VISITED: u32 = 0x5b8;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, put_vec};

    // The offsets of typed fields, to fill the block.
    const FX_STATE_WORD: u32 = 0x30;
    /// The totals queries 8, 15, 16 and 17 answer.
    const METRIX_Q8: u32 = 0x198;
    const METRIX_Q15: u32 = 0x138;
    const METRIX_Q16: u32 = 0x13c;
    const METRIX_Q17: u32 = 0x19c;
    const METRIX_TOTALS_SIZE: u32 = 0xac;

    const ENTRY_CONTROLLER: u32 = 0xa0;
    const ENTRY_BASE: u32 = 0xa8;

    const CLOCK_TICKS: u32 = 0xc;

    const STAGE_CLOCK_BLOCK: u32 = 0xc;
    const STAGE_NASH: u32 = 0x20;
    const STAGE_REPLAY: u32 = 0x28;
    const STAGE_SECTION_MAN: u32 = 0x78;
    const STAGE_LIST: u32 = 0x84;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6520;
    const MAGIC: u32 = 0x5e07_0052;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x1_0000;
    const OTHER: u32 = DATA + 0x1_0c00;
    const WORLD: u32 = DATA + 0x1_1000;
    const STAGE: u32 = DATA + 0x1_1100;
    const LIST: u32 = DATA + 0x1_1200;
    const ENTRY_A: u32 = DATA + 0x1_1300;
    const ENTRY_B: u32 = DATA + 0x1_1400;
    const SECTION: u32 = DATA + 0x1_1500;
    const MODE_MAN: u32 = DATA + 0x1_1800;
    const CLOCK: u32 = DATA + 0x1_1900;
    const COMM: u32 = DATA + 0x1_1a00;
    const CAM: u32 = DATA + 0x1_2000;
    const BASE_B: u32 = DATA + 0x1_2800;
    const VT_CAM: u32 = DATA + 0x1_3000;
    const VT_INDEX: u32 = DATA + 0x1_3400;
    const FX_OBJ: u32 = DATA + 0x1_4000;
    const METRIX: u32 = DATA + 0x1_5000;
    const ANIM: u32 = DATA + 0x1_5800;
    const CTRL: u32 = DATA + 0x1_5900;
    const PARAMS: u32 = DATA + 0x1_5a00;
    const MARKS: u32 = DATA + 0x1_6000;
    const MATRIX: u32 = DATA + 0x1_7000;
    const OUT: u32 = DATA + 0x1_7800;
    const AUDIO: u32 = DATA + 0x1_7900;
    const REPLAY: u32 = DATA + 0x1_7a00;
    const EMITTER: u32 = DATA + 0x1_7b00;
    const NASH: u32 = DATA + 0x1_7c00;
    /// The fakes' answers (set by the fixtures): the main state answers (two, by call), their
    /// counter, the sub state, the three spin queries, the animation category, the two event
    /// flags answers, the AI index, the Nash result and hit.
    const FXW: u32 = DATA + 0x3_0000;
    const FX_MAIN: u32 = FXW;
    const FX_NMAIN: u32 = FXW + 8;
    const FX_SUB: u32 = FXW + 0xc;
    const FX_SPIN: u32 = FXW + 0x10;
    const FX_CATEGORY: u32 = FXW + 0x20;
    const FX_FLAGS: u32 = FXW + 0x24;
    const FX_INDEX: u32 = FXW + 0x30;
    const FX_NASH: u32 = FXW + 0x34;
    const FX_HIT: u32 = FXW + 0x40;
    /// What the fakes record the pointed-to vectors to, and the old/typed answer (`v0`).
    const RES: u32 = DATA + 0x3_7fe0;
    const REC_NEXT: u32 = DATA + 0x3_7ff0;
    const REC: u32 = DATA + 0x3_8000;
    /// Functions of the unit's neighbourhood used as virtual methods (faked): the AI index
    /// getter (slot 7 of the object at `+0x6c0`) and the camera controller's slot 3.
    const VM_INDEX: u32 = 0x0012_50a8;
    const VM_SNAP: u32 = 0x0012_3e30;

    fn rec_words(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(REC_NEXT);
        if p == 0 {
            p = REC;
        }
        for w in words {
            c.bus.write32(p, *w);
            p += 4;
        }
        c.bus.write32(REC_NEXT, p);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// A gated fake: log the call (the boundary oracle's, through the map), then do what the
    /// callee's outputs and results need. What a callee reads through a pointer is recorded into
    /// RAM so the comparison sees it.
    fn fake_one(c: &mut Cpu, target: u32) {
        let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
        let ra = reg32(c, RA);
        if target == RIDER_PLACE || target == WORLD_LINE_CTOR {
            let mut w = vec![target];
            for p in [a1, a2] {
                for i in 0..4 {
                    w.push(c.bus.read32(p.wrapping_add(4 * i)));
                }
            }
            rec_words(c, &w);
        }
        if target == MODE_MAN_RACE_FINISH {
            let totals: Vec<u32> = (0..METRIX_TOTALS_SIZE)
                .step_by(4)
                .map(|off| c.bus.read32(a2.wrapping_add(off)))
                .collect();
            rec_words(c, &totals);
        }
        fakes::fake(c, target, ra);
        if c.pc != ra {
            return;
        }
        if target == METRIX_FINISH_RACE {
            // The race's points are banked: the totals the records copy are the new ones.
            with_metrix(c, a0, |m| {
                m.totals.total_points = m.totals.total_points.wrapping_add(1000);
            });
        }
        let word = |c: &mut Cpu, at: u32| sx(c.bus.read32(at));
        match target {
            RIDER_GET_MAIN_STATE => {
                let n = c.bus.read32(FX_NMAIN);
                c.bus.write32(FX_NMAIN, n + 1);
                c.g[V0][0] = word(c, FX_MAIN + 4 * (n & 1));
            }
            RIDER_GET_SUB_STATE => c.g[V0][0] = word(c, FX_SUB),
            SPIN_IS_GRAB_HELD | SPIN_IS_TWEAK_HELD | SPIN_IS_UBER_HELD => {
                c.g[V0][0] = word(c, FX_SPIN + 4 * ((target - SPIN_IS_GRAB_HELD) / 0x40));
            }
            ANIM_CURRENT_CATEGORY => c.g[V0][0] = word(c, FX_CATEGORY),
            ANIM_CURRENT_SEQUENCE => c.g[V0][0] = sx(CTRL),
            EVENT_FLAGS_IS_SET => c.g[V0][0] = word(c, FX_FLAGS + 4 * (a1 & 1)),
            GET_SCRIPT_PARAMS => c.g[V0][0] = sx(PARAMS),
            PATH_GET_START_POINT => {
                c.g[V0][0] = sx(MARKS + ((a1 & 3) * 8 + (a2 & 7)) * 0x20);
            }
            NASH_TERRAIN_INTERSECT => {
                c.f[0] = c.bus.read32(FX_NASH);
                for i in 0..4 {
                    let w = c.bus.read32(FX_HIT + 4 * i);
                    c.bus.write32(a2.wrapping_add(4 * i), w);
                }
            }
            VM_INDEX => c.g[V0][0] = word(c, FX_INDEX),
            AUDIO_GET_INSTANCE => c.g[V0][0] = sx(AUDIO),
            _ => {}
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_one(c, $addr);
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_load_state s00 OVERRIDE_00111D98 f_00111d98__generated RIDER_BASE_LOAD_STATE;
        fake_replay s07 OVERRIDE_00270970 f_00270970__generated REPLAY_ON_RIDER_RESET;
        fake_metrix_reset s00 OVERRIDE_00119368 f_00119368__generated METRIX_ON_RIDER_RESET;
        fake_set_main s00 OVERRIDE_0011FE78 f_0011fe78__generated RIDER_SET_MAIN_STATE;
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated RIDER_SET_SUB_STATE;
        fake_get_main s00 OVERRIDE_0011FE98 f_0011fe98__generated RIDER_GET_MAIN_STATE;
        fake_get_sub s00 OVERRIDE_0011FEE8 f_0011fee8__generated RIDER_GET_SUB_STATE;
        fake_place s00 OVERRIDE_0011D660 f_0011d660__generated RIDER_PLACE;
        fake_stop s00 OVERRIDE_00125038 f_00125038__generated RIDER_STOP_TRANSITION;
        fake_reset_fx s00 OVERRIDE_00111890 f_00111890__generated RIDER_BASE_RESET_FX;
        fake_emitter s09 OVERRIDE_002F1A00 f_002f1a00__generated EMITTER_FX_RESET;
        fake_metrix_finish s00 OVERRIDE_001193E0 f_001193e0__generated METRIX_FINISH_RACE;
        fake_race_finish s06 OVERRIDE_00238358 f_00238358__generated MODE_MAN_RACE_FINISH;
        fake_end_race s01 OVERRIDE_00162258 f_00162258__generated CHASE_CAMERA_END_RACE;
        fake_audio_get s07 OVERRIDE_0028B180 f_0028b180__generated AUDIO_GET_INSTANCE;
        fake_audio_finish s07 OVERRIDE_00286EA0 f_00286ea0__generated AUDIO_ON_FINISH;
        fake_grab s01 OVERRIDE_00135EB0 f_00135eb0__generated SPIN_IS_GRAB_HELD;
        fake_tweak s01 OVERRIDE_00135EF0 f_00135ef0__generated SPIN_IS_TWEAK_HELD;
        fake_uber s01 OVERRIDE_00135F30 f_00135f30__generated SPIN_IS_UBER_HELD;
        fake_category s10 OVERRIDE_00311AE8 f_00311ae8__generated ANIM_CURRENT_CATEGORY;
        fake_sequence s10 OVERRIDE_00311B20 f_00311b20__generated ANIM_CURRENT_SEQUENCE;
        fake_flags s01 OVERRIDE_001446A0 f_001446a0__generated EVENT_FLAGS_IS_SET;
        fake_params s07 OVERRIDE_0027C958 f_0027c958__generated GET_SCRIPT_PARAMS;
        fake_marker s07 OVERRIDE_0026B5E0 f_0026b5e0__generated PATH_GET_START_POINT;
        fake_ctor s11 OVERRIDE_0032E100 f_0032e100__generated WORLD_LINE_CTOR;
        fake_nash s11 OVERRIDE_00336850 f_00336850__generated NASH_TERRAIN_INTERSECT;
        fake_vm_index s00 OVERRIDE_001250A8 f_001250a8__generated VM_INDEX;
        fake_vm_snap s00 OVERRIDE_00123E30 f_00123e30__generated VM_SNAP;
    }

    /// The kernel map, and the argument registers a callee does not read zeroed (the old bodies
    /// leave stale values in them).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let ints = match r[0] as u32 {
            RIDER_BASE_LOAD_STATE | RIDER_PLACE | WORLD_LINE_CTOR | NASH_TERRAIN_INTERSECT => 4,
            MODE_MAN_RACE_FINISH | PATH_GET_START_POINT => 3,
            REPLAY_ON_RIDER_RESET
            | METRIX_ON_RIDER_RESET
            | RIDER_SET_MAIN_STATE
            | RIDER_SET_SUB_STATE
            | AUDIO_ON_FINISH
            | ANIM_CURRENT_CATEGORY
            | ANIM_CURRENT_SEQUENCE
            | EVENT_FLAGS_IS_SET
            | VM_SNAP => 2,
            RIDER_STOP_TRANSITION
            | RIDER_BASE_RESET_FX
            | EMITTER_FX_RESET
            | METRIX_FINISH_RACE
            | CHASE_CAMERA_END_RACE
            | RIDER_GET_MAIN_STATE
            | RIDER_GET_SUB_STATE
            | SPIN_IS_GRAB_HELD
            | SPIN_IS_TWEAK_HELD
            | SPIN_IS_UBER_HELD
            | GET_SCRIPT_PARAMS
            | VM_INDEX => 1,
            AUDIO_GET_INSTANCE => 0,
            _ => return fakes::kernel_map(c, r),
        };
        let mut m = *r;
        for (i, reg) in m.iter_mut().enumerate().take(5).skip(1) {
            if i > ints {
                *reg = 0;
            }
        }
        Map::As(m)
    }

    /// The common machine: scrambled registers, the gate, `gp`, the world, the stage, the entry
    /// list with two entries, the rider's objects.
    fn base(c: &mut Cpu, seed: u32, salt: u64, pc: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        arm(c);
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.pc = pc;
        c.bus.write32(GAME_GP - GP_WORLD, WORLD);
        c.bus.write32(WORLD + WORLD_STAGE, STAGE);
        c.bus.write32(WORLD + WORLD_MODE_MAN, MODE_MAN);
        c.bus.write32(STAGE + STAGE_CLOCK_BLOCK, CLOCK);
        c.bus.write32(STAGE + STAGE_NASH, NASH);
        c.bus.write32(STAGE + STAGE_REPLAY, REPLAY);
        c.bus.write32(STAGE + STAGE_SECTION_MAN, SECTION);
        c.bus.write32(STAGE + STAGE_LIST, LIST);
        c.bus.write32(LIST + LIST_FIRST, ENTRY_A);
        c.bus.write32(LIST + LIST_FIRST + 4, ENTRY_B);
        c.bus.write32(ENTRY_A + ENTRY_CONTROLLER, CAM);
        c.bus.write32(ENTRY_A + ENTRY_BASE, CAM);
        c.bus.write32(ENTRY_B + ENTRY_BASE, BASE_B);
        c.bus.write32(CAM + OBJ_VTABLE, VT_CAM);
        c.bus.write32(RIDER + R_METRIX, METRIX);
        c.bus.write32(RIDER + R_FX, FX_OBJ);
        c.bus.write32(RIDER + R_EMITTER, EMITTER);
        c.bus.write32(RIDER + R_ANIM, ANIM);
        // The index object's vtable pointer and its slot 7, the controller's slot 3.
        c.bus
            .write32(RIDER + R_INDEX_OBJ + INDEX_OBJ_VTABLE, VT_INDEX);
        c.bus.write32(VT_INDEX + INDEX_SLOT * 8 + 4, VM_INDEX);
        c.bus.write32(VT_CAM + CONTROLLER_SLOT * 8 + 4, VM_SNAP);
        r
    }

    /// A random float, now and then an edge value; `k` the magnitude.
    fn fl(r: &mut Rng, k: f32) -> u32 {
        if r.next_u32() % 12 == 0 {
            r.edge_f32()
        } else {
            r.f32(k)
        }
    }

    fn put_q(c: &mut Cpu, r: &mut Rng, at: u32, k: f32) {
        let v = [fl(r, k), fl(r, k), fl(r, k), fl(r, k)];
        put_vec(c, at, v);
    }

    // --- Player_LoadState. ---------------------------------------------------------------------

    fn new_load_state(c: &mut Cpu) {
        a_player_load_state(c);
    }

    /// `Player_LoadState`: random `a0`..`a3` (a word with the top bit set now and then) and a
    /// stale `f12`/`f13`, all of which must reach the one callee unchanged. Every seed reaches
    /// the single path.
    #[test]
    fn player_load_state_boundary() {
        fakes::boundary_mapped(
            new_load_state,
            120,
            &|c, seed| {
                let mut r = base(c, seed, 0x5e07_0052_0000 ^ 0x12_8680, 0x0012_8680);
                for reg in [A0, A1, A2, A3] {
                    let w = r.next_u32();
                    c.g[reg][0] = sx(w);
                }
                c.f[12] = r.next_u32();
                c.f[13] = r.next_u32();
            },
            map,
            &[],
        );
    }

    // --- cRider_isIntersecting. ----------------------------------------------------------------

    fn new_is_intersecting(c: &mut Cpu) {
        a_rider_is_intersecting(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    /// `cRider_isIntersecting`. By seed: an empty list (first word -1), lists of 1 to 20 ids, of
    /// 63 and of 64 and 65 ids with no terminator (the scan stops at 64); the searched id is in
    /// the list (first, last, anywhere), absent, or -1 (never matches past the first word).
    /// Every branch is reached: the empty exit, the match, the 64 bound, the terminator exit.
    #[test]
    fn rider_is_intersecting_boundary() {
        fakes::boundary_mapped(
            new_is_intersecting,
            600,
            &|c, seed| {
                let mut r = base(c, seed, 0x5e07_0052_0000 ^ 0x10_8c28, 0x0010_8c28);
                let n = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 63,
                    3 => 64,
                    4 => 65,
                    _ => 1 + r.next_u32() % 20,
                };
                let ids: Vec<u32> = (0..80).map(|_| r.next_u32() % 40).collect();
                for (i, id) in ids.iter().enumerate() {
                    c.bus.write32(RIDER + R_VISITED + 4 * i as u32, *id);
                }
                if n < 64 {
                    c.bus.write32(RIDER + R_VISITED + 4 * n, u32::MAX);
                }
                let last = (n.clamp(1, 64) - 1) as usize;
                let target = match (seed / 7) % 5 {
                    0 => ids[0],
                    1 => ids[last],
                    2 => ids[(r.next_u32() % n.clamp(1, 64)) as usize],
                    3 => 1000 + r.next_u32() % 7,
                    _ => u32::MAX,
                };
                c.bus.write32(OTHER + R_ID, target);
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(OTHER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_OnFinishRace. -------------------------------------------------------------------

    fn new_on_finish_race(c: &mut Cpu) {
        a_rider_on_finish_race(c);
    }

    /// `Rider_OnFinishRace`. By seed: the game link null or present; with it the did-not-finish
    /// word 0, 1 or 2, the human word 0 or not, the local word 0 or not (the remote or the local
    /// flag set, or neither); the finish time negative, -0.0, zero or positive (zeroed or kept);
    /// a random penalty and race clock; the view index 0, 1 (the camera of that entry's base), 2,
    /// 5 and 0x80000000 (none); the index object's vtable delta 0 or 0x10; the did-not-finish
    /// word 1 (the celebration word cleared) or not. Every branch is reached; the callees are
    /// fakes (the AI index getter answers a random word).
    #[test]
    fn rider_on_finish_race_boundary() {
        fakes::boundary_mapped(
            new_on_finish_race,
            700,
            &|c, seed| {
                let mut r = base(c, seed, 0x5e07_0052_0000 ^ 0x12_5108, 0x0012_5108);
                let comm = if seed % 3 == 0 { 0 } else { COMM };
                c.bus.write32(GAME_GP - GP_GAME_COMM, comm);
                c.bus.write32(COMM + COMM_LOCAL_FINISHED, r.next_u32());
                c.bus.write32(COMM + COMM_REMOTE_FINISHED, r.next_u32());
                let dnf = [0u32, 1, 2, 0, 0][(seed / 3 % 5) as usize];
                c.bus.write32(RIDER + R_DID_NOT_FINISH, dnf);
                c.bus
                    .write32(RIDER + R_IS_HUMAN, [0u32, 1, 7][(seed / 7 % 3) as usize]);
                c.bus
                    .write32(RIDER + R_IS_LOCAL, [0u32, 1, 3][(seed / 5 % 3) as usize]);
                let time = [0x8000_0000u32, 0, 0xbf80_0000, 0x3f80_0000, 0x8000_0001]
                    [(seed / 2 % 5) as usize];
                c.bus.write32(RIDER + R_FINISH_TIME, time);
                c.bus.write32(RIDER + R_FINISH_TICK, r.next_u32());
                let penalty = r.next_u32();
                c.bus.write32(RIDER + R_PENALTY_TICKS, penalty);
                c.bus.write32(RIDER + R_CELEBRATE, r.next_u32() | 1);
                let view = [0u32, 1, 2, 5, 0x8000_0000, 1, 0][(seed % 7) as usize];
                c.bus.write32(RIDER + R_VIEW_INDEX, view);
                c.bus.write32(CLOCK + CLOCK_TICKS, r.next_u32());
                let delta = if seed % 2 == 0 { 0u16 } else { 0x10 };
                c.bus.write16(VT_INDEX + INDEX_SLOT * 8, delta);
                let idx = r.next_u32();
                c.bus.write32(FX_INDEX, idx);
                crate::difftest::fill(c, &mut r, METRIX, RiderMetrix::SIZE / 4);
                hold_live::<Rider>(c, RIDER);
                hold_live::<RiderMetrix>(c, METRIX);
                // Half the seeds: the view manager is a live typed object with wrong bytes
                // behind it.
                if seed / 2 % 2 == 1 {
                    crate::difftest::adopt_stale::<GameViewMan>(c, LIST);
                }
                c.g[A0][0] = sx(RIDER);
                c.f[12] = r.next_u32();
                c.f[13] = r.next_u32();
            },
            map,
            &[],
        );
    }

    /// The race clock has moved on from its word in the AI's block: the finish tick is today's.
    #[test]
    fn finish_tick_comes_from_the_typed_ai() {
        let mut c = crate::difftest::fresh();
        base(&mut c, 0, 0, 0x0012_5108);
        c.bus.write32(RIDER + R_VIEW_INDEX, 2);
        c.bus.write32(RIDER + R_PENALTY_TICKS, 5);
        c.bus.write32(CLOCK + CLOCK_TICKS, 100);
        c.object::<Ai>(CLOCK).event_timer_tick = 130;
        c.g[A0][0] = sx(RIDER);
        a_rider_on_finish_race(&mut c);
        assert_eq!(c.bus.read32(RIDER + R_FINISH_TICK), 135);
    }

    // --- Rider_DispatchQueryTable. -------------------------------------------------------------

    fn new_query(c: &mut Cpu) {
        a_rider_dispatch_query_table(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    /// The jump table words of `0x457e30` (the test machine's RAM has zeros there).
    const QUERY_TABLE: [u32; 19] = [
        0x122f24, 0x122f34, 0x122f48, 0x122f90, 0x122fa0, 0x122fb4, 0x122fe0, 0x12300c, 0x123078,
        0x123038, 0x123048, 0x123058, 0x123108, 0x123108, 0x123108, 0x123084, 0x123090, 0x12309c,
        0x1230a8,
    ];

    /// `Rider_DispatchQueryTable`. The query is `seed % 24` (every table entry, 19 to 21 out of
    /// range, and two odd words 0xffffffff and 0x80000013); the two main state answers come from
    /// {0, 1, 2, 4, 9, a negative word}, the sub state from {5, 9, 0, 3}, the spin queries from
    /// {0, 1, 0x100, -1}, the category 13 or other, the two event flag answers 0, 1 or -1; the FX
    /// word `+0x30` 0, 1 or 2; the rider words (`+0x330` 0, 1, 2, 3; the float `+0x2fc` zero,
    /// -0.0, a denormal, 1.0 or random) and the metrix words random. Every table entry and every
    /// early exit of the sub-state 5 queries and of query 18 is reached by some seed.
    #[test]
    fn rider_dispatch_query_table_boundary() {
        fakes::boundary_mapped(
            new_query,
            1100,
            &|c, seed| {
                let mut r = base(c, seed, 0x5e07_0052_0000 ^ 0x12_2ee8, 0x0012_2ee8);
                for (i, w) in QUERY_TABLE.iter().enumerate() {
                    c.bus.write32(0x0045_7e30 + 4 * i as u32, *w);
                }
                let query = match seed % 24 {
                    22 => 0xffff_ffff,
                    23 => 0x8000_0013,
                    q => q,
                };
                let states = [0u32, 1, 2, 4, 9, 0xffff_fff0, 2, 1];
                let pick = |r: &mut Rng, s: &[u32]| s[(r.next_u32() as usize) % s.len()];
                let w = pick(&mut r, &states);
                c.bus.write32(FX_MAIN, w);
                let w = pick(&mut r, &states);
                c.bus.write32(FX_MAIN + 4, w);
                let w = pick(&mut r, &[5, 5, 9, 0, 3]);
                c.bus.write32(FX_SUB, w);
                for i in 0..3 {
                    let w = pick(&mut r, &[0, 1, 0x100, 0xffff_ffff, 1]);
                    c.bus.write32(FX_SPIN + 4 * i, w);
                }
                let w = pick(&mut r, &[0xd, 0xd, 0xd, 5, 0xffff_fff3]);
                c.bus.write32(FX_CATEGORY, w);
                let w = pick(&mut r, &[0, 1, 0xffff_ffff, 1, 0]);
                c.bus.write32(FX_FLAGS, w);
                let w = pick(&mut r, &[0, 1, 0xffff_ffff, 0, 0]);
                c.bus.write32(FX_FLAGS + 4, w);
                let w = pick(&mut r, &[0, 1, 2, 1]);
                c.bus.write32(FX_OBJ + FX_STATE_WORD, w);
                let w = pick(&mut r, &[0, 1, 2, 3, 1, 2]);
                c.bus.write32(RIDER + R_MODE_WORD, w);
                let rf = r.f32(10.0);
                let f =
                    [0u32, 0x8000_0000, 0x0000_0001, 0x3f80_0000, rf][(r.next_u32() % 5) as usize];
                c.bus.write32(RIDER + R_SCRIPT_FLOAT, f);
                for off in [METRIX_Q8, METRIX_Q15, METRIX_Q16, METRIX_Q17] {
                    let w = r.next_u32();
                    c.bus.write32(METRIX + off, w);
                }
                hold_live::<Rider>(c, RIDER);
                hold_live::<RiderMetrix>(c, METRIX);
                hold_live::<WipeoutMotion>(c, FX_OBJ + WIPEOUT_MOTION);
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(query);
                c.f[12] = r.next_u32();
                c.f[13] = r.next_u32();
            },
            map,
            &[],
        );
    }

    // --- Rider_ResetAtMatrix. ------------------------------------------------------------------

    fn new_reset(c: &mut Cpu) {
        a_rider_reset_at_matrix(c);
    }

    /// `Rider_ResetAtMatrix`. By seed: the replay key 0 to 5 (each grid offset), 6, 100 and
    /// 0xffffffff (no offset); the matrix rows and the constant vector random floats (a lane
    /// now and then an edge value, one seed in seven with huge values so the products clamp);
    /// the velocity random (now and then zero, huge or an edge lane: the speed and its square
    /// root), the front vector random; the two vtable deltas 0 or 0x10 and 0 or 0x20; a stale
    /// `f12` at entry (it reaches the first calls unchanged and is 0.0 from `Rider_Place` on);
    /// the virtual methods are faked (the AI index getter answers a random word, which the snap
    /// call receives). `Rider_Place`'s two vectors are recorded. Every branch (the seven key
    /// cases) is reached.
    #[test]
    fn rider_reset_at_matrix_boundary() {
        fakes::boundary_mapped(
            new_reset,
            700,
            &|c, seed| {
                let mut r = base(c, seed, 0x5e07_0052_0000 ^ 0x12_3210, 0x0012_3210);
                let key = [0u32, 1, 2, 3, 4, 5, 6, 100, 0xffff_ffff][(seed % 9) as usize];
                c.bus.write32(RIDER + R_REPLAY_KEY, key);
                let huge = seed % 7 == 0;
                let range = if huge { 1.0e30 } else { 10.0 };
                for i in 0..4 {
                    put_q(c, &mut r, MATRIX + 0x10 * i, range);
                }
                let mut k = [fl(&mut r, 2.0), fl(&mut r, 2.0), fl(&mut r, 2.0), F_ONE];
                if seed % 11 == 0 {
                    k = [F_ONE, 0, 0, 0];
                }
                put_vec(c, CONST_VECTOR, k);
                let vrange = if huge { 1.0e20 } else { 30.0 };
                put_q(c, &mut r, RIDER + R_VEL, vrange);
                if seed % 13 == 0 {
                    put_vec(c, RIDER + R_VEL, [0, 0, 0, 0]);
                }
                put_q(c, &mut r, RIDER + R_FRONT, 2.0);
                let d0 = [0u16, 0x10][(seed / 3 % 2) as usize];
                let d1 = [0u16, 0x20][(seed / 5 % 2) as usize];
                c.bus.write16(VT_INDEX + INDEX_SLOT * 8, d0);
                c.bus.write16(VT_CAM + CONTROLLER_SLOT * 8, d1);
                let idx = r.next_u32();
                c.bus.write32(FX_INDEX, idx);
                // Half the seeds: the view manager is a live typed object with wrong bytes
                // behind it.
                if seed / 2 % 2 == 1 {
                    crate::difftest::adopt_stale::<GameViewMan>(c, LIST);
                }
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(MATRIX);
                c.f[12] = 0x3f00_1234 ^ r.next_u32();
                c.f[13] = r.next_u32();
            },
            map,
            &[],
        );
    }

    // --- Rider_GetEventSwitchStartPos. ---------------------------------------------------------

    fn new_start_pos(c: &mut Cpu) {
        a_rider_get_event_switch_start_pos(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    /// The jump table words of `0x457e80` (zeros in the test machine).
    const START_TABLE: [u32; 5] = [0x1240a0, 0x123fa4, 0x123fc0, 0x123fdc, 0x12405c];

    /// `Rider_GetEventSwitchStartPos`. By seed: the in-use word 0, negative or positive (the
    /// position is returned at once for the first two); the selector byte 0 to 4 (each case),
    /// 5, 0x7f and -1 (the position is kept); with selector 3 the location 0, 13, 14, 16, 17,
    /// 21, 22, 40 and negative; the replay key random (the AI index of the start points); the
    /// start points random floats; the position, the z axis and the `.lit4` words (-7000.0,
    /// 0.979, the lift) written; the Nash result negative, -0.0, zero, 1.0 or positive random
    /// (the hit replaces the point or not) and the hit random. The ray's end points are recorded
    /// through the fake of the world-line constructor. Every case and branch is reached.
    #[test]
    fn rider_get_event_switch_start_pos_boundary() {
        fakes::boundary_mapped(
            new_start_pos,
            900,
            &|c, seed| {
                let mut r = base(c, seed, 0x5e07_0052_0000 ^ 0x12_3f38, 0x0012_3f38);
                for (i, w) in START_TABLE.iter().enumerate() {
                    c.bus.write32(0x0045_7e80 + 4 * i as u32, *w);
                }
                c.bus.write32(GAME_GP - LIT_LIFT, 2999.9426f32.to_bits());
                c.bus.write32(GAME_GP - LIT_BELOW, (-7000.0f32).to_bits());
                c.bus.write32(GAME_GP - LIT_RAY, 0.979_166_7f32.to_bits());
                put_q(c, &mut r, Z_AXIS, 1.0);
                if seed % 5 == 0 {
                    put_vec(c, Z_AXIS, [0, 0, F_ONE, 0]);
                }
                let in_use = [1u32, 5, 0, 0x8000_0000, 2, 1, 1][(seed % 7) as usize];
                c.bus.write32(RIDER + R_IN_USE, in_use);
                put_q(c, &mut r, RIDER + R_POS, 100.0);
                c.bus.write32(RIDER + R_SCRIPT_ENTITY, OTHER);
                let key = r.next_u32();
                c.bus.write32(RIDER + R_REPLAY_KEY, key);
                let selector = [0u8, 1, 2, 3, 4, 5, 0x7f, 0xff, 3, 4, 3][(seed / 7 % 11) as usize];
                c.bus.write8(PARAMS + SCRIPT_SELECTOR, selector);
                let location =
                    [0u32, 13, 14, 16, 17, 21, 22, 40, 0xffff_fff0][(seed / 3 % 9) as usize];
                c.bus.write32(SECTION + SECTION_LOCATION, location);
                for i in 0..0x100 {
                    let w = fl(&mut r, 5000.0);
                    c.bus.write32(MARKS + 4 * i, w);
                }
                let rf = r.f32(3.0);
                let nash =
                    [0xbf80_0000u32, 0x8000_0000, 0, 0x3f80_0000, rf][(seed / 2 % 5) as usize];
                c.bus.write32(FX_NASH, nash);
                for i in 0..4 {
                    let w = fl(&mut r, 5000.0);
                    c.bus.write32(FX_HIT + 4 * i, w);
                }
                c.g[A0][0] = sx(OUT);
                c.g[A1][0] = sx(RIDER);
                c.f[12] = r.next_u32();
                c.f[13] = r.next_u32();
            },
            map,
            &[],
        );
    }
}
