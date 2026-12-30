//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-12`): `Rider_EstimateFinishTime`,
//! `Rider_EstimateFinalScore`, `Rider_ForceReset`, `Rider_UpdateFromScript`, `Quat_FromEuler`,
//! `Rider_StopTransition`, `Rider_AddVelocity`, `Rider_CheckRaceFinish`,
//! `Rider_MarkQuitRequested`, `Rider_SetBoostEnabled`, `Rider_ApplyWindForce`,
//! `Rider_EmptyProgressHook`, `Rider_GetSyncChecksum`, `Player_GetTrickButton`,
//! `Player_GetUberGrindButton`, `Player_PulseRumble` and `SSXAudioSystem_ArcadeSay20A8`.
//!
//! The rider's fields go through the typed rider (`read_rider` / `with_rider`). The player's input and rumble words go through `PlayerFields`. The
//! game object chain and the other records the register-level code still reads stay in guest RAM
//! at their layout, through the named offsets below. Everything the
//! old bodies parked on their stacks is a Rust value, except the buffers a register-level callee
//! fills or reads (`ScriptRider_ReadFields`, `Math_SinCos`, the wind impulse), which are lent
//! guest memory ([`ssx3_game_base::scratch::lend`]) for the time of their calls (the script
//! fields take the old frame's 0x30 bytes below its lowest register save).
//!
//! Floats: FPU code goes through [`FpuF32`] in the old operation order; the VU0 code of the wind
//! force (`vmul`, the `adda`/`madda`/`madd` dot product, `vmulx`) through [`VuF32`].
//!
//! Tick rate: the "30 - AI index" floor of `Rider_EstimateFinishTime` is a speed per 60 Hz tick
//! and follows the rate (`rate_step_60`, exact at 60); the `.lit4` steps follow the rate by
//! themselves, and so does the wind push's taken share (`0x49b88c`, `PerTick::Share`).
//!
//! Not reproduced on purpose: cycle charges, the old frames' register and FPR saves, FCC, VU0
//! register and FPR leftovers, and the argument registers the old bodies left stale for callees
//! that do not read them: `a1`..`a3` of `Rider_GetStartDistToFinish`, `Rider_GetMainState`,
//! `ScriptRider_ReadFields`, `SSXAudioSystem_IsArcadeSpeechOn`, `Rider_OnFinishRace` (the
//! DNF-check call leaves `a1 = 4`, not read), `WorldPainter_GetWeather28/20`. Kernel services:
//! none. `gcall`'s 32-bit results are used where the old body tests a register loaded with `lw`;
//! the tests of callee answers (`v0 != 0`) read the full 64-bit register as the old body does.

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{
    GATE_CONTROL, RESET_CONTROL, with_gate_control, with_reset_control,
};
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_player_fields, with_player_fields};
use ssx3_game_base::race::{Ai, GameModule, read_metrix, read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;

// --- Guest functions. --------------------------------------------------------------------------

const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const FIXUNSSFSI: u32 = 0x0041_39f8;
const READ_FIELDS: u32 = 0x0027_c9b0;
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `GameModule_GetTransitionMan(module, index)` and `cTransitionMan_Stop(man)`.
const GET_TRANSITION_MAN: u32 = 0x0023_0698;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const IS_ARCADE_SPEECH_ON: u32 = 0x0029_f160;
const AUDIO_FIND_RIDER: u32 = 0x0028_5d98;
const AUDIO_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const SPEECH_SET_EVENT_CONTEXT: u32 = 0x002b_1458;

// --- Rider fields. -----------------------------------------------------------------------------

/// The rider's position and velocity quads, whose addresses go to `AirPredictor_Prime`.
const R_POSITION: u32 = 0x110;
const R_VELOCITY: u32 = 0x1e0;
/// The base object (`cScriptObjRider`, which the typed rider leaves in guest RAM).
const R_BASE: u32 = 0x6c0;

/// Base object vtable slots (`{i16 delta; i16; fn}` at `slot * 8`): `+0x20` adds an impulse,
/// `+0x38` answers the AI index, `+0x40` answers whether the race is on.
const SLOT_ADD_IMPULSE: u32 = 4;
const SLOT_AI_INDEX: u32 = 7;
const SLOT_RACING: u32 = 8;

/// The game object (`gp - 0x848`): `+0x84` the world, whose `+0xc` -> `+0xc` is the tick count,
/// `+0x84` the race state record, `+0x214` the race phase; `+0xc0` the game mode manager
/// (`GameModeMan`: `is_timed_event` and `time_limit`, the race deadline).
const GP_GAME: u32 = 0x848;
const G_WORLD: u32 = 0x84;
const G_SETTINGS: u32 = 0xc0;
#[cfg(test)]
const S_DEADLINE_ON: u32 = 0x88;
#[cfg(test)]
const S_SECONDS: u32 = 0x78;
const T_STATE: u32 = 0x78;

/// `.lit4` words (`gp`-relative).
const LIT_PER_SECOND: u32 = 0x787c;
const LIT_AIR_STEP: u32 = 0x7880;
const LIT_WIND_MAX: u32 = 0x7878;
const LIT_WIND_PER_UNIT: u32 = 0x7874;
const LIT_WIND_MIN: u32 = 0x7870;
const LIT_DEG_TO_RAD: u32 = 0x786c;
const LIT_ANGLE_INDEX: u32 = 0x7868;
const LIT_WIND_IMPULSE: u32 = 0x7864;

/// The BE race state byte, the settings flags (bit 9: no deadline), the DNF table, and the
/// sine table the wind direction reads (`cos` is 0x80 entries on).
const BE_RACE_STATE: u32 = 0x0053_5c10;
const SETTINGS_FLAGS: u32 = 0x0053_08d0;
const QUIT_TABLE: u32 = 0x0053_66d0;
const WIND_TABLE: u32 = 0x0050_4fb8;
/// The game object's speech hook table: the function called to say an arcade line (`gp + 0x173c`).
const GP_SPEECH_HOOK: u32 = 0x173c;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const THIRTY: FpuF32 = FpuF32(0x41f0_0000);
const THOUSAND: FpuF32 = FpuF32(0x447a_0000);

// --- Helpers. ----------------------------------------------------------------------------------

type V4 = [VuF32; 4];

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let g = gp(c);
    rdf(c, g.wrapping_sub(off))
}

/// The game object pointer (`gp - 0x848`).
fn game(c: &mut Cpu) -> u32 {
    let g = gp(c);
    rd32(c, g.wrapping_sub(GP_GAME))
}

/// The race's tick count: the game module's AI's `event_timer_tick`.
fn event_ticks(c: &mut Cpu, module: u32) -> u32 {
    let ai = c.read_object::<GameModule, _>(module, |m| m.ai);
    c.read_object::<Ai, _>(ai, |a| a.event_timer_tick) as u32
}

fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product in `vf4.x`: `vmul`, `adda.x` (x plus y), `madda.x`, `madd.x` with
/// `vf6.x = 1`.
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// An amount per 60 Hz tick as the amount per tick at the game's rate (unchanged at 60).
fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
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

/// A rider's finish time as an FPU value.
fn finish_time(c: &mut Cpu, r: u32) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, r, |x| x.finish_time))
}

/// A rider's estimated distance to the finish as an FPU value.
fn dist_to_finish(c: &mut Cpu, r: u32) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, r, |x| x.dist_to_finish))
}

// --- Rider_EstimateFinishTime (0x122d78). --------------------------------------------------------

/// `int Rider_EstimateFinishTime(Rider* r)`: the tick count plus the estimate distance over the
/// speed `(start dist - estimate) / ticks`, which is raised to `30 - AI index` (per tick) when
/// lower.
pub fn rider_estimate_finish_time(c: &mut Cpu, r: u32) -> R<u32> {
    let g = game(c);
    let world = rd32(c, g.wrapping_add(G_WORLD));
    let ticks = event_ticks(c, world);
    crate::computer_13::call_rider_get_start_dist_to_finish(c, r)?;
    let start = FpuF32(c.f[0]);
    let est = dist_to_finish(c, r);
    let n = FpuF32::from_i32(ticks as i32);
    let mut speed = (start - est).div(n);
    let base = r.wrapping_add(R_BASE);
    let idx = gvcall(c, base, 0, SLOT_AI_INDEX, &[])?;
    let floor = THIRTY - FpuF32::from_i32(idx as i32);
    let floor = rate_step_60(c, floor);
    if speed.lt(floor) {
        let idx = gvcall(c, base, 0, SLOT_AI_INDEX, &[])?;
        let floor = THIRTY - FpuF32::from_i32(idx as i32);
        speed = rate_step_60(c, floor);
    }
    let est = dist_to_finish(c, r);
    Ok(ticks.wrapping_add(est.div(speed).to_i32() as u32))
}

fn a_rider_estimate_finish_time(c: &mut Cpu) {
    adapt(c, e_rider_estimate_finish_time)
}

fn e_rider_estimate_finish_time(c: &mut Cpu, a: &Args) -> Done {
    let r = a.w(0);
    Ok(Out::word(rider_estimate_finish_time(c, r)?))
}

// --- Rider_EstimateFinalScore (0x122e50). --------------------------------------------------------

/// `int Rider_EstimateFinalScore(Rider* r)`: the row count plus one, plus the distance past 1000
/// times rows per remaining distance (at least 1).
pub fn rider_estimate_final_score(c: &mut Cpu, r: u32) -> R<u32> {
    let metrix = read_rider(c, r, |x| x.metrix);
    let rows = read_metrix(c, metrix, |m| m.totals.total_points) as u32;
    let n = rows.wrapping_add(1);
    crate::computer_13::call_rider_get_start_dist_to_finish(c, r)?;
    let start = FpuF32(c.f[0]);
    let est = dist_to_finish(c, r);
    let mut left = start - est;
    if left.lt(FpuF32::ONE) {
        left = FpuF32::ONE;
    }
    let mut past = est - THOUSAND;
    let per = FpuF32::from_i32(n as i32).div(left);
    if past.lt(FpuF32::ZERO) {
        past = FpuF32::ZERO;
    }
    Ok(n.wrapping_add((past * per).to_i32() as u32))
}

fn a_rider_estimate_final_score(c: &mut Cpu) {
    adapt(c, e_rider_estimate_final_score)
}

fn e_rider_estimate_final_score(c: &mut Cpu, a: &Args) -> Done {
    let r = a.w(0);
    Ok(Out::word(rider_estimate_final_score(c, r)?))
}

// --- Rider_ForceReset (0x1235f8). ----------------------------------------------------------------

/// `void Rider_ForceReset(Rider* r)`: flag the reset control, sub-state 9, main state 3, clear
/// the gate state.
pub fn rider_force_reset(c: &mut Cpu, r: u32) -> R<()> {
    let handler = read_rider(c, r, |x| x.rider_handler);
    with_reset_control(c, handler.wrapping_add(RESET_CONTROL), |x| {
        x.is_auto_reset = 1
    });
    crate::rider_main_state::call_rider_set_sub_state(c, r, 9)?;
    crate::rider_main_state::call_rider_set_main_state(c, r, 3)?;
    let handler = read_rider(c, r, |x| x.rider_handler);
    with_gate_control(c, handler.wrapping_add(GATE_CONTROL), |x| x.gate_state = 0);
    Ok(())
}

fn a_rider_force_reset(c: &mut Cpu) {
    adapt(c, e_rider_force_reset)
}

fn e_rider_force_reset(c: &mut Cpu, a: &Args) -> Done {
    let r = a.w(0);
    rider_force_reset(c, r)?;
    Ok(Out::VOID)
}

// --- Rider_UpdateFromScript (0x123da8). ----------------------------------------------------------

/// `void Rider_UpdateFromScript(Rider* r, Script* script, _, int a3, float f12, float f13)`: with
/// a script track (`+0xac4`), read the script fields (0x30 bytes) and apply them, then update the
/// sounds; `a3` is the third argument of both.
pub fn rider_update_from_script(
    c: &mut Cpu,
    r: u32,
    script: u32,
    a3: u32,
    f12: u32,
    f13: u32,
) -> R<()> {
    if read_rider(c, r, |x| x.is_in_nis) == 0 {
        return Ok(());
    }
    lend(c, 0x30, |c, buf| {
        gcall(c, READ_FIELDS, [script, buf])?;
        crate::rider_20::call_rider_apply_script_track(c, r, buf, a3, f12, f13)?;
        c.f[13] = f13;
        crate::rider_21::call_rider_update_script_sounds(c, r, buf, a3, f12)?;
        Ok(())
    })
}

fn a_rider_update_from_script(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (r, script, a3) = (arg(c, 0), arg(c, 1), arg(c, 3));
    let (f12, f13) = (c.f[12], c.f[13]);
    let v = rider_update_from_script(c, r, script, a3, f12, f13);
    done_void(c, ra, v);
}

// --- Quat_FromEuler (0x1241c0). ------------------------------------------------------------------

/// `Math_SinCos(angle)` into a lent pair: the sine and the cosine.
fn sin_cos(c: &mut Cpu, angle: FpuF32) -> R<(FpuF32, FpuF32)> {
    c.f[12] = angle.0;
    lend(c, 0x10, |c, at| {
        gcall(c, MATH_SIN_COS, [at, at + 4])?;
        Ok((rdf(c, at), rdf(c, at + 4)))
    })
}

/// `void Quat_FromEuler(_, Quat* out, float x, float y, float z)` (`out` in `a1`, the angles in
/// `f12`..`f14`): the quaternion `(x, y, z, w)` from the half-angle sines and cosines of the
/// three angles (z first, then y, then x).
pub fn quat_from_euler(c: &mut Cpu, out: u32, x: FpuF32, y: FpuF32, z: FpuF32) -> R<()> {
    let (s1, c1) = sin_cos(c, z * HALF)?;
    let (s2, c2) = sin_cos(c, y * HALF)?;
    let (s3, c3) = sin_cos(c, x * HALF)?;
    let c1c2 = c1 * c2;
    let c2c3 = c2 * c3;
    let s1s2 = s1 * s2;
    let s2s3 = s2 * s3;
    let t1 = c1 * s2;
    let t2 = s1 * c2;
    let qx = s1 * c2c3 - c1 * s2s3;
    let qy = t1 * c3 + t2 * s3;
    let qw = c1 * c2c3 + s1 * s2s3;
    let qz = c1c2 * s3 - s1s2 * c3;
    let q = [VuF32(qx.0), VuF32(qy.0), VuF32(qz.0), VuF32(qw.0)];
    wrq(c, out, q);
    Ok(())
}

fn a_quat_from_euler(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let out = arg(c, 1);
    let (x, y, z) = (farg(c, 0), farg(c, 1), farg(c, 2));
    let v = quat_from_euler(c, out, x, y, z);
    done_void(c, ra, v);
}

// --- Rider_StopTransition (0x125038). ------------------------------------------------------------

/// `void Rider_StopTransition(Rider* r)`: with a transition index (`+0x870`) of a transition
/// manager that is in state 1, stop it.
pub fn rider_stop_transition(c: &mut Cpu, r: u32) -> R<()> {
    let g = game(c);
    let world = rd32(c, g.wrapping_add(G_WORLD));
    if c.read_object::<GameModule, _>(world, |m| m.view_man) == 0 {
        return Ok(());
    }
    let index = read_rider(c, r, |x| x.view_index as u32);
    if (index as i32) < 0 {
        return Ok(());
    }
    let man = gcall(c, GET_TRANSITION_MAN, [world, index])?;
    if rd32(c, man.wrapping_add(T_STATE)) != 1 {
        return Ok(());
    }
    let g = game(c);
    let index = read_rider(c, r, |x| x.view_index as u32);
    let world = rd32(c, g.wrapping_add(G_WORLD));
    let man = gcall(c, GET_TRANSITION_MAN, [world, index])?;
    ssx3_game_visualfx::angerfx_2::call_transition_stop(c, man)?;
    Ok(())
}

fn a_rider_stop_transition(c: &mut Cpu) {
    adapt(c, e_rider_stop_transition)
}

fn e_rider_stop_transition(c: &mut Cpu, a: &Args) -> Done {
    let r = a.w(0);
    rider_stop_transition(c, r)?;
    Ok(Out::VOID)
}

// --- Rider_AddVelocity (0x1250a8). ---------------------------------------------------------------

/// `void Rider_AddVelocity(Rider* r, const Vec4* v)`: add `v` to the velocity (`+0x1e0`); in main
/// state 1, prime the air predictor with the new velocity.
pub fn rider_add_velocity(c: &mut Cpu, r: u32, v: u32) -> R<()> {
    let b = rdq(c, v);
    with_rider(c, r, |x| {
        let a = lanes(x.velocity);
        x.velocity = floats([a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]);
    });
    if crate::rider_accessors::call_get_main_state(c, r)? != 1 {
        return Ok(());
    }
    let air = read_rider(c, r, |x| x.air_predictor);
    c.f[12] = lit(c, LIT_AIR_STEP).0;
    crate::airpredictor::call_air_predictor_prime(
        c,
        air,
        r.wrapping_add(R_POSITION),
        r.wrapping_add(R_VELOCITY),
        c.f[12],
    )?;
    Ok(())
}

fn a_rider_add_velocity(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (r, v) = (arg(c, 0), arg(c, 1));
    let res = rider_add_velocity(c, r, v);
    done_void(c, ra, res);
}

// --- Rider_CheckRaceFinish (0x125228). -----------------------------------------------------------

/// `bool Rider_CheckRaceFinish(Rider* r)`: while the race is on and the rider has no finish time:
/// past the race deadline (seconds times a rate, as ticks, against the tick count; unless the
/// settings disable it) the rider is a did-not-finish and says its line; a did-not-finish rider
/// finishes when the race phase is 4. The answer is whether the finish time is not negative.
pub fn rider_check_race_finish(c: &mut Cpu, r: u32) -> R<bool> {
    let base = r.wrapping_add(R_BASE);
    gvcall(c, base, 0, SLOT_RACING, &[base])?;
    'finish: {
        if c.g[V0][0] == 0 {
            break 'finish;
        }
        let t = finish_time(c, r);
        if FpuF32::ZERO.le(t) {
            break 'finish;
        }
        let inst = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        gcall(c, BE_GET_INTERFACE, [inst, 0])?;
        if c.lb(BE_RACE_STATE) == 4 {
            break 'finish;
        }
        let g = game(c);
        let settings = rd32(c, g.wrapping_add(G_SETTINGS));
        if read_game_mode_man(c, settings, |m| m.is_timed_event) != 0 {
            let flags = rd32(c, SETTINGS_FLAGS);
            if (flags as i32 >> 9) & 1 == 0 {
                let world = rd32(c, g.wrapping_add(G_WORLD));
                let secs = read_game_mode_man(c, settings, |m| m.time_limit);
                let limit = event_ticks(c, world);
                // An unsigned-to-float conversion: a negative count is halved (keeping the low
                // bit) and doubled.
                let f = if (secs as i32) >= 0 {
                    FpuF32::from_i32(secs as i32)
                } else {
                    let h = (secs >> 1) | (secs & 1);
                    let f = FpuF32::from_i32(h as i32);
                    f + f
                };
                let per = lit(c, LIT_PER_SECOND);
                c.f[12] = (f * per).0;
                // Stays on `gcall`: a test's fake records the argument a direct call would drop.
                let whole = gcall(c, FIXUNSSFSI, [secs, settings])?;
                if (whole as i32).wrapping_mul(60) < limit as i32 {
                    with_rider(c, r, |x| x.did_not_finish = 1);
                    crate::rider_28::call_rider_on_finish_race(c, r)?;
                    let inst = gcall(c, AUDIO_GET_INSTANCE, [])?;
                    call_ssx_audio_system_arcade_say20a8(c, inst, r, 2)?;
                    break 'finish;
                }
            }
        }
        if read_rider(c, r, |x| x.did_not_finish) == 1 {
            let g = game(c);
            let world = rd32(c, g.wrapping_add(G_WORLD));
            if c.read_object::<GameModule, _>(world, |m| m.current_state_id) == 4 {
                crate::rider_28::call_rider_on_finish_race(c, r)?;
            }
        }
    }
    let t = finish_time(c, r);
    Ok(FpuF32::ZERO.le(t))
}

fn a_rider_check_race_finish(c: &mut Cpu) {
    adapt(c, e_rider_check_race_finish)
}

fn e_rider_check_race_finish(c: &mut Cpu, a: &Args) -> Done {
    let r = a.w(0);
    Ok(Out::word(rider_check_race_finish(c, r).map(|b| b as u32)?))
}

// --- Rider_MarkQuitRequested (0x1253d0). ---------------------------------------------------------

/// `void Rider_MarkQuitRequested(Rider* r)`: a rider with a negative finish time becomes a
/// did-not-finish, and its AI index entry in the DNF table is set.
pub fn rider_mark_quit_requested(c: &mut Cpu, r: u32) -> R<()> {
    let t = finish_time(c, r);
    if FpuF32::ZERO.le(t) {
        return Ok(());
    }
    with_rider(c, r, |x| x.did_not_finish = 1);
    let base = r.wrapping_add(R_BASE);
    let idx = gvcall(c, base, 0, SLOT_AI_INDEX, &[base])?;
    wr32(c, (idx << 2).wrapping_add(QUIT_TABLE), 1);
    Ok(())
}

fn a_rider_mark_quit_requested(c: &mut Cpu) {
    adapt(c, e_rider_mark_quit_requested)
}

fn e_rider_mark_quit_requested(c: &mut Cpu, a: &Args) -> Done {
    let r = a.w(0);
    rider_mark_quit_requested(c, r)?;
    Ok(Out::VOID)
}

// --- Rider_SetBoostEnabled (0x125958). -----------------------------------------------------------

/// `void Rider_SetBoostEnabled(Rider* r, int on)`: the flag is tested as the whole register.
pub fn rider_set_boost_enabled(c: &mut Cpu, r: u32, on: u64) {
    with_rider(c, r, |x| {
        x.uber_flags = on as u32 as i32;
        if on == 0 {
            x.uber_timer = 0.0;
            x.uber_level = 0;
        }
    });
}

fn a_rider_set_boost_enabled(c: &mut Cpu) {
    let (r, on) = (arg(c, 0), arg64(c, 1));
    rider_set_boost_enabled(c, r, on);
    ret(c);
}

// --- Rider_ApplyWindForce (0x125970). ------------------------------------------------------------

/// `void Rider_ApplyWindForce(Rider* r)`: for a human rider in a wind above the minimum (the
/// weather's speed, capped), with the wind direction `(cos, sin, 0, 0)` of the weather's angle
/// from the table: when the wind speed exceeds the rider's velocity along it, push the base with
/// an impulse of the difference along the direction, times a factor.
pub fn rider_apply_wind_force(c: &mut Cpu, r: u32) -> R<()> {
    if read_rider(c, r, |x| x.is_human) == 0 {
        return Ok(());
    }
    let max = lit(c, LIT_WIND_MAX);
    let ai = read_rider(c, r, |x| x.ai_index as u32);
    ssx3_game_visualfx::angerfx_2::call_get_weather28(c, ai)?;
    let wind = FpuF32(c.f[0]);
    let per = lit(c, LIT_WIND_PER_UNIT);
    let mut speed = wind * per;
    if max.lt(speed) {
        speed = max;
    }
    let min = lit(c, LIT_WIND_MIN);
    if !min.le(speed) {
        return Ok(());
    }
    let ai = read_rider(c, r, |x| x.ai_index as u32);
    ssx3_game_visualfx::angerfx_2::call_get_weather20(c, ai)?;
    let angle = FpuF32(c.f[0]);
    let to_rad = lit(c, LIT_DEG_TO_RAD);
    let to_index = lit(c, LIT_ANGLE_INDEX);
    let idx = ((angle * to_rad) * to_index).to_i32() as u32 & 0x1ff;
    let sin = rd32(c, WIND_TABLE.wrapping_add(idx << 2));
    let cos = rd32(c, WIND_TABLE.wrapping_add((idx + 0x80) << 2));
    let dir: V4 = [VuF32(cos), VuF32(sin), VuF32::ZERO, VuF32::ZERO];
    let vel = lanes(read_rider(c, r, |x| x.velocity));
    let along = FpuF32(vdot(vel, dir).0);
    let diff = speed - along;
    if !FpuF32::ZERO.lt(diff) {
        return Ok(());
    }
    let k = lit(c, LIT_WIND_IMPULSE);
    let impulse = vscale(vscale(dir, VuF32(diff.0)), VuF32(k.0));
    let base = r.wrapping_add(R_BASE);
    lend(c, 0x10, |c, at| {
        wrq(c, at, impulse);
        gvcall(c, base, 0, SLOT_ADD_IMPULSE, &[at, base])?;
        Ok(())
    })
}

fn a_rider_apply_wind_force(c: &mut Cpu) {
    adapt(c, e_rider_apply_wind_force)
}

fn e_rider_apply_wind_force(c: &mut Cpu, a: &Args) -> Done {
    let r = a.w(0);
    rider_apply_wind_force(c, r)?;
    Ok(Out::VOID)
}

// --- Rider_EmptyProgressHook (0x125ad0). ---------------------------------------------------------

fn a_rider_empty_progress_hook(c: &mut Cpu) {
    ret(c);
}

// --- Rider_GetSyncChecksum (0x125ad8). -----------------------------------------------------------

/// `float Rider_GetSyncChecksum(Rider* r)` (the float's bits in `v0`): the sum of seven words of
/// the rider, in the old order.
pub fn rider_get_sync_checksum(c: &mut Cpu, r: u32) -> u32 {
    let (p, q) = read_rider(c, r, |x| (x.position, x.rotation));
    let f = FpuF32::from_f32;
    let b = f(q[0]) + f(q[1]);
    let a = f(p[0]) + f(p[1]);
    let b = b + f(q[2]);
    let a = a + f(p[2]);
    let b = b + f(q[3]);
    (a + b).0
}

fn a_rider_get_sync_checksum(c: &mut Cpu) {
    adapt(c, e_rider_get_sync_checksum)
}

fn e_rider_get_sync_checksum(c: &mut Cpu, a: &Args) -> Done {
    let r = a.w(0);
    Ok(Out::word(rider_get_sync_checksum(c, r)))
}

// --- Player_GetTrickButton (0x1276f0), Player_GetUberGrindButton (0x127848). ---------------------

/// Whether the player's binding (`+0xdf0`, read afresh) holds `button`: the callee's whole `v0`.
fn pressed(c: &mut Cpu, p: u32, button: u32) -> R<bool> {
    let binding = read_player_fields(c, p.wrapping_add(OWN_FIELDS), |f| f.input);
    ssx3_game_fe::menu_input_async_support::call_binding_bool_adapter(c, binding, button)?;
    Ok(c.g[V0][0] != 0)
}

/// `int Player_GetTrickButton(Player* p)`: the index of the first held button of 0x1f..=0x2d
/// (0..=14), or -1.
pub fn player_get_trick_button(c: &mut Cpu, p: u32) -> R<i32> {
    for i in 0..15u32 {
        if pressed(c, p, 0x1f + i)? {
            return Ok(i as i32);
        }
    }
    Ok(-1)
}

/// `int Player_GetUberGrindButton(Player* p)`: the index of the first held button of
/// 0x1b..=0x1e (0..=3), or -1.
pub fn player_get_uber_grind_button(c: &mut Cpu, p: u32) -> R<i32> {
    for i in 0..4u32 {
        if pressed(c, p, 0x1b + i)? {
            return Ok(i as i32);
        }
    }
    Ok(-1)
}

fn a_player_get_trick_button(c: &mut Cpu) {
    adapt(c, e_player_get_trick_button)
}

fn e_player_get_trick_button(c: &mut Cpu, a: &Args) -> Done {
    let p = a.w(0);
    Ok(Out::word(player_get_trick_button(c, p).map(|v| v as u32)?))
}

fn a_player_get_uber_grind_button(c: &mut Cpu) {
    adapt(c, e_player_get_uber_grind_button)
}

fn e_player_get_uber_grind_button(c: &mut Cpu, a: &Args) -> Done {
    let p = a.w(0);
    Ok(Out::word(
        player_get_uber_grind_button(c, p).map(|v| v as u32)?,
    ))
}

// --- Player_PulseRumble (0x1278d0). --------------------------------------------------------------

/// `void Player_PulseRumble(Player* p, float level)`: raise the rumble level to at least `level`
/// (the maximum is left in `f12`, as the old body does).
pub fn player_pulse_rumble(c: &mut Cpu, p: u32, level: FpuF32) {
    let at = p.wrapping_add(OWN_FIELDS);
    let cur = FpuF32::from_f32(read_player_fields(c, at, |f| f.vibration_bump));
    let m = level.max(cur);
    c.f[12] = m.0;
    with_player_fields(c, at, |f| f.vibration_bump = m.to_f32());
}

fn a_player_pulse_rumble(c: &mut Cpu) {
    let p = arg(c, 0);
    let level = FpuF32(c.f[12]);
    player_pulse_rumble(c, p, level);
    ret(c);
}

// --- SSXAudioSystem_ArcadeSay20A8 (0x2a3c00). ----------------------------------------------------

/// `void SSXAudioSystem_ArcadeSay20A8(Audio* self, Rider* obj, int arg)`: with arcade speech on,
/// a rider that is not finished (unless `arg == 2`) and is the one the audio system finds, with no
/// replay playing: set the event context of line 0x20a8 and, if it took, say it through the
/// speech hook.
pub fn ssx_audio_system_arcade_say20a8(c: &mut Cpu, this: u32, obj: u32, arg: u32) -> R<()> {
    gcall(c, IS_ARCADE_SPEECH_ON, [this])?;
    if c.g[V0][0] == 0 || obj == 0 {
        return Ok(());
    }
    if arg != 2 {
        let t = finish_time(c, obj);
        if FpuF32::ZERO.le(t) {
            return Ok(());
        }
    }
    let found = gcall(c, AUDIO_FIND_RIDER, [this, u32::MAX])?;
    if obj != found {
        return Ok(());
    }
    gcall(c, AUDIO_IS_REPLAY_PLAYING, [this])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    c.f[12] = 0;
    c.g[T0][0] = 0xc;
    c.g[T1][0] = 0;
    c.g[T2][0] = 0;
    gcall(
        c,
        SPEECH_SET_EVENT_CONTEXT,
        [this.wrapping_add(0x5560), 0, 0x20a8, 0],
    )?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20a8)?;
    let g = gp(c);
    let hook = rd32(c, g.wrapping_add(GP_SPEECH_HOOK));
    gcall(c, hook, [id, 1, arg])?;
    Ok(())
}

fn a_ssx_audio_system_arcade_say20a8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, obj, a) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let v = ssx_audio_system_arcade_say20a8(c, this, obj, a);
    done_void(c, ra, v);
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_ApplyWindForce called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_apply_wind_force(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00125970;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_apply_wind_force)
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
        let r = x0;
        let v = rider_apply_wind_force(c, r);
        done_void(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Player_GetTrickButton called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_player_get_trick_button(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001276f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_player_get_trick_button)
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
        let p = x0;
        let v = player_get_trick_button(c, p);
        done_word(c, ra, v.map(|v| v as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Player_GetUberGrindButton called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_player_get_uber_grind_button(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00127848;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_player_get_uber_grind_button)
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
        let p = x0;
        let v = player_get_uber_grind_button(c, p);
        done_word(c, ra, v.map(|v| v as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_ForceReset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_force_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001235f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_force_reset)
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
        let r = x0;
        let v = rider_force_reset(c, r);
        done_void(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_StopTransition called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_stop_transition(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00125038;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_stop_transition)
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
        let r = x0;
        let v = rider_stop_transition(c, r);
        done_void(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_SetBoostEnabled called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_set_boost_enabled(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00125958;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_set_boost_enabled)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (r, on) = (x0, ssx3_ee_rt::cpu::sx(x1));
        rider_set_boost_enabled(c, r, on);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_GetSyncChecksum called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_sync_checksum(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00125ad8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_sync_checksum)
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
        let r = x0;
        let v = rider_get_sync_checksum(c, r);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_ArcadeSay20A8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_arcade_say20a8(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a3c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_arcade_say20a8)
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
        let (this, obj, a) = (x0, x1, x2);
        let v = ssx_audio_system_arcade_say20a8(c, this, obj, a);
        done_void(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Quat_FromEuler called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_quat_from_euler(
    c: &mut Cpu,
    x1: u32,
    f0: u32,
    f1: u32,
    f2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001241c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_quat_from_euler)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        c.f[14] = f2;
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [0, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, f1, f2, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.f[14] = f2;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let out = x1;
        let (x, y, z) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
            ssx3_game_base::ps2f::FpuF32(f2),
        );
        let v = quat_from_euler(c, out, x, y, z);
        done_void(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_2d78,
        a_rider_estimate_finish_time,
        "Rider_EstimateFinishTime",
    ),
    (
        0x0012_2e50,
        a_rider_estimate_final_score,
        "Rider_EstimateFinalScore",
    ),
    (0x0012_35f8, a_rider_force_reset, "Rider_ForceReset"),
    (
        0x0012_3da8,
        a_rider_update_from_script,
        "Rider_UpdateFromScript",
    ),
    (0x0012_41c0, a_quat_from_euler, "Quat_FromEuler"),
    (0x0012_5038, a_rider_stop_transition, "Rider_StopTransition"),
    (0x0012_50a8, a_rider_add_velocity, "Rider_AddVelocity"),
    (
        0x0012_5228,
        a_rider_check_race_finish,
        "Rider_CheckRaceFinish",
    ),
    (
        0x0012_53d0,
        a_rider_mark_quit_requested,
        "Rider_MarkQuitRequested",
    ),
    (
        0x0012_5958,
        a_rider_set_boost_enabled,
        "Rider_SetBoostEnabled",
    ),
    (
        0x0012_5970,
        a_rider_apply_wind_force,
        "Rider_ApplyWindForce",
    ),
    (
        0x0012_5ad0,
        a_rider_empty_progress_hook,
        "Rider_EmptyProgressHook",
    ),
    (
        0x0012_5ad8,
        a_rider_get_sync_checksum,
        "Rider_GetSyncChecksum",
    ),
    (
        0x0012_76f0,
        a_player_get_trick_button,
        "Player_GetTrickButton",
    ),
    (
        0x0012_7848,
        a_player_get_uber_grind_button,
        "Player_GetUberGrindButton",
    ),
    (0x0012_78d0, a_player_pulse_rumble, "Player_PulseRumble"),
    (
        0x002a_3c00,
        a_ssx_audio_system_arcade_say20a8,
        "SSXAudioSystem_ArcadeSay20A8",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::hold_live;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::difftest::Portable as _;
    use ssx3_game_base::race::{
        Rider, RiderMetrix,
        rider_handler::{GateControl, ResetControl},
    };
    /// The player's input binding (`+0xdf0`) and rumble level (`+0xdfc`).
    const P_BINDING: u32 = 0xdf0;
    const P_RUMBLE: u32 = 0xdfc;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, put_words};

    // The offsets of typed fields, to fill the block.
    const METRIX_COUNT: u32 = 0x198;

    /// This module's gate word and magic.
    const GATE: u32 = DATA + 0x6410;
    const MAGIC: u32 = 0x5e07_0041;

    // Rider offsets the tests write raw.
    const R_DIST_ESTIMATE: u32 = 0x4d0;
    const R_STATE: u32 = 0x77c;
    const R_FINISH_TIME: u32 = 0x470;
    const R_QUIT: u32 = 0x480;
    const R_METRIX: u32 = 0x790;
    const R_AI_INDEX: u32 = 0x86c;
    const R_TRANSITION: u32 = 0x870;
    const R_IS_HUMAN: u32 = 0x874;
    const R_SCRIPT: u32 = 0xac4;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x30000;
    const PLAYER: u32 = DATA + 0x31000;
    const VT: u32 = DATA + 0x32000;
    const G: u32 = DATA + 0x34000;
    const WORLD: u32 = DATA + 0x34400;
    const CLOCK1: u32 = DATA + 0x34800;
    const SETTINGS: u32 = DATA + 0x35000;
    const TMAN: u32 = DATA + 0x36000;
    const METRIX: u32 = DATA + 0x37000;
    const STATE: u32 = DATA + 0x37400;
    const VEC: u32 = DATA + 0x37800;
    const OUT: u32 = DATA + 0x37900;
    const OBJ: u32 = DATA + 0x37a00;
    const BINDING: u32 = DATA + 0x37c00;
    /// Callee answers: counters (`FX_CNT`) and scripted answers per slot (`FX_ANS`).
    const FX_CNT: u32 = DATA + 0x38000;
    const FX_ANS: u32 = DATA + 0x38100;
    const REC: u32 = DATA + 0x39000;
    const REC_NEXT: u32 = DATA + 0x38ff0;
    const RES: u32 = DATA + 0x3f000;

    const SL_MAIN: u32 = 0;
    const SL_VT: u32 = 1;
    const SL_EVAL: u32 = 2;
    const SL_SPEECH: u32 = 3;
    const SL_FIND: u32 = 4;
    const SL_REPLAY: u32 = 5;
    const SL_CTX: u32 = 6;
    const SL_W28: u32 = 7;
    const SL_W20: u32 = 8;
    const SL_ID: u32 = 9;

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

    fn rec_mem(c: &mut Cpu, at: u32, len: u32) {
        let words: Vec<u32> = (0..len / 4).map(|i| c.bus.read32(at + 4 * i)).collect();
        rec_words(c, &words);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// The `n`-th answer of a slot (the last one repeats after 16).
    fn ans(c: &mut Cpu, slot: u32) -> u32 {
        let cnt = FX_CNT + 4 * slot;
        let n = c.bus.read32(cnt);
        c.bus.write32(cnt, n + 1);
        c.bus.read32(FX_ANS + 0x40 * slot + 4 * n.min(15))
    }

    fn put_ans(c: &mut Cpu, slot: u32, words: &[u32]) {
        put_words(c, FX_ANS + 0x40 * slot, words);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_main s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[1, a0]);
            ans(c, SL_MAIN)
        }
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[2, a0, a1]);
            0
        }
        fake_set_main s00 OVERRIDE_0011FE78 f_0011fe78__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[3, a0, a1]);
            0
        }
        fake_prime s00 OVERRIDE_001135B8 f_001135b8__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[4, a0, a1, a2, f12]);
            0
        }
        // ScriptRider_ReadFields: fills the whole 0x30-byte buffer.
        fake_read_fields s07 OVERRIDE_0027C9B0 f_0027c9b0__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[5, a0]);
            for i in 0..12u32 {
                c.bus.write32(a1 + 4 * i, 0x1000_0000 + i * 0x111 + (a0 & 0xff));
            }
            0
        }
        fake_apply_track s00 OVERRIDE_00124788 f_00124788__generated |c| {
            let (a0, a1, a2, f12, f13) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12], c.f[13]);
            rec_words(c, &[6, a0, a2, f12, f13]);
            rec_mem(c, a1, 0x30);
            0
        }
        fake_sounds s00 OVERRIDE_00125448 f_00125448__generated |c| {
            let (a0, a1, a2, f12, f13) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12], c.f[13]);
            rec_words(c, &[7, a0, a2, f12, f13]);
            rec_mem(c, a1, 0x30);
            0
        }
        fake_stop s09 OVERRIDE_002E4578 f_002e4578__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[8, a0]);
            0
        }
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            rec_words(c, &[9]);
            0x00a0_1230
        }
        fake_be_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[10, a0, a1]);
            0
        }
        fake_on_finish s00 OVERRIDE_00125108 f_00125108__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[11, a0]);
            0
        }
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            rec_words(c, &[12]);
            0x00a0_5670
        }
        fake_say s08 OVERRIDE_002A3C00 f_002a3c00__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            rec_words(c, &[13, a0, a1, a2]);
            0
        }
        // __fixunssfsi: the whole part of f12 (zero when not positive).
        fake_fixuns s15 OVERRIDE_004139F8 f_004139f8__generated |c| {
            let f12 = c.f[12];
            rec_words(c, &[14, f12]);
            let f = f32::from_bits(f12);
            if f > 0.0 { f as u32 } else { 0 }
        }
        // InputBinding_EvalBool: bit n of the scripted mask for the n-th call.
        fake_eval s10 OVERRIDE_00320C48 f_00320c48__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[15, a0, a1]);
            let cnt = FX_CNT + 4 * SL_EVAL;
            let n = c.bus.read32(cnt);
            c.bus.write32(cnt, n + 1);
            let mask = c.bus.read32(FX_ANS + 0x40 * SL_EVAL);
            (mask >> n.min(31)) & 1
        }
        fake_speech_on s08 OVERRIDE_0029F160 f_0029f160__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[16, a0]);
            ans(c, SL_SPEECH)
        }
        fake_find s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[17, a0, a1]);
            ans(c, SL_FIND)
        }
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[18, a0]);
            ans(c, SL_REPLAY)
        }
        // SpeechSystem_SetEventContext: four registers, t0..t2 and f12.
        fake_ctx s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            let regs = [A0, A1, A2, A3, T0, T1, T2].map(|r| reg32(c, r));
            let f12 = c.f[12];
            let mut w = vec![19];
            w.extend_from_slice(&regs);
            w.push(f12);
            rec_words(c, &w);
            ans(c, SL_CTX)
        }
        fake_make_id s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            rec_words(c, &[20, a0, a1, a2]);
            ans(c, SL_ID)
        }
        // The base's vtable methods: slot 7 and 8 (answers by call order) ...
        fake_vt s00 OVERRIDE_00106828 f_00106828__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[21, a0]);
            ans(c, SL_VT)
        }
        // ... the impulse (slot 4: this, the vector, the base) ...
        fake_impulse s00 OVERRIDE_0011F3D8 f_0011f3d8__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            rec_words(c, &[22, a0, a2]);
            rec_mem(c, a1, 0x10);
            0
        }
        // ... and the speech hook function.
        fake_hook s10 OVERRIDE_0031C128 f_0031c128__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            rec_words(c, &[23, a0, a1, a2]);
            0
        }
        fake_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (p, q, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[24, f12, p.wrapping_sub(q)]);
            let sin = FpuF32(f12) * HALF;
            let cos = FpuF32::ONE - sin * sin;
            c.bus.write32(p, sin.0);
            c.bus.write32(q, cos.0);
            0
        }
        fake_w28 s09 OVERRIDE_002EF0A0 f_002ef0a0__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[25, a0]);
            c.f[0] = ans(c, SL_W28);
            0
        }
        fake_w20 s09 OVERRIDE_002EE570 f_002ee570__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[26, a0]);
            c.f[0] = ans(c, SL_W20);
            0
        }
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    /// An old/typed pair of wrappers; `$store` records `v0` for the comparison.
    macro_rules! pair {
        ($n:ident, $ad:ident, $store:expr) => {
            fn $n(c: &mut Cpu) {
                $ad(c);
                if $store {
                    store_v0(c);
                }
            }
        };
    }

    pair!(new_finish_time, a_rider_estimate_finish_time, true);
    pair!(new_final_score, a_rider_estimate_final_score, true);
    pair!(new_reset, a_rider_force_reset, false);
    pair!(new_script, a_rider_update_from_script, false);
    pair!(new_quat, a_quat_from_euler, false);
    pair!(new_stop, a_rider_stop_transition, false);
    pair!(new_add_vel, a_rider_add_velocity, false);
    pair!(new_check, a_rider_check_race_finish, true);
    pair!(new_quit, a_rider_mark_quit_requested, false);
    pair!(new_boost, a_rider_set_boost_enabled, false);
    pair!(new_wind, a_rider_apply_wind_force, false);
    pair!(new_empty, a_rider_empty_progress_hook, false);
    pair!(new_sum, a_rider_get_sync_checksum, true);
    pair!(new_trick, a_player_get_trick_button, true);
    pair!(new_uber, a_player_get_uber_grind_button, true);
    pair!(new_rumble, a_player_pulse_rumble, false);
    pair!(new_say, a_ssx_audio_system_arcade_say20a8, false);

    /// The machine, the game image (`.lit4`, tables), the fakes, and a return address.
    fn init(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        elf_image(c);
        arm(c);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        let g = c.g[GP][0] as u32;
        debug_assert_eq!(g, GAME_GP);
        c.bus.write32(g - GP_GAME, G);
        r
    }

    fn fl(r: &mut Rng, range: f32) -> u32 {
        if r.next_u32() % 9 == 0 {
            r.edge_f32()
        } else {
            r.f32(range)
        }
    }

    /// A vtable at `RIDER + 0x6c0` with `{delta, fn}` for the slots.
    fn set_vt(c: &mut Cpu, r: &mut Rng, slots: &[(u32, u32)]) {
        c.bus.write32(RIDER + R_BASE, VT);
        for (slot, f) in slots {
            let delta = (r.next_u32() % 0x400) as i16 - 0x200;
            c.bus.write32(
                VT + 8 * slot,
                delta as u16 as u32 | (r.next_u32() & 0xffff_0000),
            );
            c.bus.write32(VT + 8 * slot + 4, *f);
        }
    }

    fn rider_noise(c: &mut Cpu, r: &mut Rng) {
        for off in (0..0xb40).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(RIDER + off, w);
        }
    }

    fn test_boundary(new: fn(&mut Cpu), seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
        fakes::boundary_mapped(new, seeds, setup, fakes::kernel_map, &[]);
    }

    /// `Rider_EstimateFinishTime`. By seed: tick count positive/zero/odd, start distance and
    /// estimate around each other (the speed below the floor `30 - index`, so the second call
    /// runs, or not), indices 0..45 (floor negative past 30), edge floats now and then.
    /// Not reachable: none.
    #[test]
    fn rider_estimate_finish_time_boundary() {
        test_boundary(new_finish_time, 800, &|c, seed| {
            c.pc = 0x0012_2d78;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x122d78);
            rider_noise(c, &mut r);
            c.bus.write32(G + G_WORLD, WORLD);
            c.bus.write32(WORLD + 0xc, CLOCK1);
            let ticks = match r.next_u32() % 5 {
                0 => 0,
                1 => r.next_u32() % 10,
                _ => 1 + r.next_u32() % 6000,
            };
            c.bus.write32(CLOCK1 + 0xc, ticks);
            let dist = fl(&mut r, 5000.0);
            let est = fl(&mut r, 5000.0);
            c.bus.write32(RIDER + 0x4d8, dist);
            c.bus.write32(RIDER + R_DIST_ESTIMATE, est);
            set_vt(c, &mut r, &[(SLOT_AI_INDEX, 0x0010_6828)]);
            let i0 = r.next_u32() % 46;
            let i1 = r.next_u32() % 46;
            put_ans(c, SL_VT, &[i0, i1]);
            c.g[A0][0] = sx(RIDER);
        });
    }

    /// The speed raised to the floor, and the rate follows the tick rate (typed only).
    #[test]
    fn rider_estimate_finish_time_rate() {
        let run = |hz: u32| {
            let mut c = crate::difftest::fresh();
            let mut r = init(&mut c, 1, 0x5e07_0041_9999);
            let _ = &mut r;
            c.bus.write32(G + G_WORLD, WORLD);
            c.bus.write32(WORLD + 0xc, CLOCK1);
            c.bus.write32(CLOCK1 + 0xc, 10);
            c.bus.write32(RIDER + 0x4d8, 140.0f32.to_bits());
            c.bus.write32(RIDER + R_DIST_ESTIMATE, 40.0f32.to_bits());
            let mut rng = Rng(7);
            set_vt(&mut c, &mut rng, &[(SLOT_AI_INDEX, 0x0010_6828)]);
            put_ans(&mut c, SL_VT, &[10, 10]);
            tick::set_for_test(&mut c, hz);
            rider_estimate_finish_time(&mut c, RIDER).ok().unwrap()
        };
        // speed 10 against the floor 20 (60 Hz: raised to 20, 40 / 20 = 2) or 10 (120 Hz: not).
        assert_eq!(run(60), 12);
        assert_eq!(run(120), 14);
    }

    /// `Rider_EstimateFinalScore`. By seed: row counts around zero, the remaining distance below
    /// and above 1 (the clamp), the estimate below and above 1000 (the clamp), edge floats.
    #[test]
    fn rider_estimate_final_score_boundary() {
        test_boundary(new_final_score, 800, &|c, seed| {
            c.pc = 0x0012_2e50;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x122e50);
            rider_noise(c, &mut r);
            c.bus.write32(RIDER + R_METRIX, METRIX);
            let rows = if r.next_u32() % 5 == 0 {
                r.next_u32()
            } else {
                r.next_u32() % 3000
            };
            c.bus.write32(METRIX + METRIX_COUNT, rows);
            let dist = fl(&mut r, 3000.0);
            let est = if r.next_u32() % 2 == 0 {
                fl(&mut r, 500.0)
            } else {
                fl(&mut r, 3000.0)
            };
            c.bus.write32(RIDER + 0x4d8, dist);
            c.bus.write32(RIDER + R_DIST_ESTIMATE, est);
            c.g[A0][0] = sx(RIDER);
            hold_live::<Rider>(c, RIDER);
            hold_live::<RiderMetrix>(c, METRIX);
            // The start distance's getter runs at register level here and reads the block.
            c.bus.write32(RIDER + 0x4d8, dist);
        });
    }

    /// `Rider_ForceReset`: straight line; the state object's two words and the two calls.
    #[test]
    fn rider_force_reset_boundary() {
        test_boundary(new_reset, 100, &|c, seed| {
            c.pc = 0x0012_35f8;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x1235f8);
            rider_noise(c, &mut r);
            c.bus.write32(RIDER + R_STATE, STATE);
            for i in 0..0x100u32 {
                let w = r.next_u32();
                c.bus.write32(STATE + 4 * i, w);
            }
            hold_live::<Rider>(c, RIDER);
            hold_live::<ResetControl>(c, STATE + RESET_CONTROL);
            hold_live::<GateControl>(c, STATE + GATE_CONTROL);
            c.g[A0][0] = sx(RIDER);
        });
    }

    /// `Rider_UpdateFromScript`. By seed: no script track (return) or a track (the three calls
    /// with the buffer contents, `a3` and the float arguments compared), edge floats.
    #[test]
    fn rider_update_from_script_boundary() {
        test_boundary(new_script, 300, &|c, seed| {
            c.pc = 0x0012_3da8;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x123da8);
            rider_noise(c, &mut r);
            let track = if r.next_u32() % 3 == 0 {
                0
            } else {
                r.next_u32() | 1
            };
            c.bus.write32(RIDER + R_SCRIPT, track);
            c.g[A0][0] = sx(RIDER);
            c.g[A1][0] = sx(OBJ + 0x10 * (r.next_u32() % 8));
            c.g[A3][0] = sx(r.next_u32());
            c.f[12] = fl(&mut r, 100.0);
            c.f[13] = fl(&mut r, 100.0);
        });
    }

    /// `Quat_FromEuler`. By seed: random angles (plus edge floats) in x, y, z; the result quad.
    #[test]
    fn quat_from_euler_boundary() {
        test_boundary(new_quat, 400, &|c, seed| {
            c.pc = 0x0012_41c0;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x1241c0);
            for i in 0..8u32 {
                let w = r.next_u32();
                c.bus.write32(OUT + 4 * i, w);
            }
            c.g[A1][0] = sx(OUT);
            c.f[12] = fl(&mut r, 7.0);
            c.f[13] = fl(&mut r, 7.0);
            c.f[14] = fl(&mut r, 7.0);
        });
    }

    /// `Rider_StopTransition`. By seed: no transition list, a negative index, the manager's state
    /// 1 or not (the second lookup and the stop).
    #[test]
    fn rider_stop_transition_boundary() {
        test_boundary(new_stop, 400, &|c, seed| {
            c.pc = 0x0012_5038;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x125038);
            rider_noise(c, &mut r);
            c.bus.write32(G + G_WORLD, WORLD);
            let have = if r.next_u32() % 4 == 0 {
                0
            } else {
                r.next_u32() | 1
            };
            c.bus.write32(WORLD + 0x84, have);
            let index = if r.next_u32() % 4 == 0 {
                -1 - (r.next_u32() % 4) as i32
            } else {
                (r.next_u32() % 8) as i32
            };
            c.bus.write32(RIDER + R_TRANSITION, index as u32);
            for i in 0..8u32 {
                let man = TMAN + 0x100 * i;
                c.bus.write32(WORLD + 0x5c + 4 * i, man);
                let st = if r.next_u32() % 3 == 0 {
                    1
                } else {
                    r.next_u32() % 4
                };
                c.bus.write32(man + T_STATE, st);
            }
            c.g[A0][0] = sx(RIDER);
        });
    }

    /// `Rider_AddVelocity`. By seed: random velocity and vector (edge floats), main state 1 or
    /// not (the prime call with `f12` and the new velocity).
    #[test]
    fn rider_add_velocity_boundary() {
        test_boundary(new_add_vel, 400, &|c, seed| {
            c.pc = 0x0012_50a8;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x1250a8);
            rider_noise(c, &mut r);
            for i in 0..4u32 {
                let a = fl(&mut r, 50.0);
                let b = fl(&mut r, 50.0);
                c.bus.write32(RIDER + R_VELOCITY + 4 * i, a);
                c.bus.write32(VEC + 4 * i, b);
            }
            let m = if r.next_u32() % 2 == 0 {
                1
            } else {
                r.next_u32() % 4
            };
            put_ans(c, SL_MAIN, &[m]);
            c.g[A0][0] = sx(RIDER);
            c.g[A1][0] = sx(VEC);
        });
    }

    /// `Rider_CheckRaceFinish`. By seed: the race flag 0/1, the finish time negative/positive/
    /// edge (the early exits and the answer), the BE state 4 or not, no deadline / the settings
    /// flag / a deadline with seconds positive or negative and the limit above or below the
    /// elapsed ticks (the DNF with its audio line), the DNF flag set and the phase 4 or not.
    /// Not reachable: none.
    #[test]
    fn rider_check_race_finish_boundary() {
        test_boundary(new_check, 1600, &|c, seed| {
            c.pc = 0x0012_5228;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x125228);
            rider_noise(c, &mut r);
            set_vt(c, &mut r, &[(SLOT_RACING, 0x0010_6828)]);
            let racing = if r.next_u32() % 4 == 0 { 0 } else { 1 };
            put_ans(c, SL_VT, &[racing]);
            let t = match r.next_u32() % 5 {
                0 => r.edge_f32(),
                1 => r.f32(100.0) & 0x7fff_ffff,
                _ => r.f32(100.0) | 0x8000_0000,
            };
            c.bus.write32(RIDER + R_FINISH_TIME, t);
            let quit = r.next_u32() % 2;
            c.bus.write32(RIDER + R_QUIT, quit);
            c.bus.write8(
                BE_RACE_STATE,
                if r.next_u32() % 4 == 0 {
                    4
                } else {
                    (r.next_u32() % 4) as u8
                },
            );
            c.bus.write32(SETTINGS_FLAGS, r.next_u32());
            c.bus.write32(G + G_WORLD, WORLD);
            c.bus.write32(G + G_SETTINGS, SETTINGS);
            c.bus.write32(WORLD + 0xc, CLOCK1);
            c.bus.write32(
                WORLD + 0x214,
                if r.next_u32() % 2 == 0 {
                    4
                } else {
                    r.next_u32() % 6
                },
            );
            let on = if r.next_u32() % 4 == 0 { 0 } else { 1 };
            c.bus.write32(SETTINGS + S_DEADLINE_ON, on);
            let secs: i32 = match r.next_u32() % 5 {
                0 => -((r.next_u32() % 100_000) as i32) - 1,
                1 => 0,
                _ => (r.next_u32() % 200_000) as i32,
            };
            c.bus.write32(SETTINGS + S_SECONDS, secs as u32);
            let est = (secs.unsigned_abs() as f32 * 0.01667) as u32 * 60;
            let limit = match r.next_u32() % 3 {
                0 => est / 2,
                1 => est,
                _ => est.saturating_mul(2).saturating_add(1),
            };
            c.bus.write32(CLOCK1 + 0xc, limit);
            for slot in [SL_SPEECH, SL_FIND, SL_REPLAY, SL_CTX, SL_ID] {
                put_ans(c, slot, &[1, 1, 1]);
            }
            // Half the seeds: the game mode manager is a live typed object with wrong bytes
            // behind it.
            if seed / 2 % 2 == 1 {
                crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, SETTINGS);
            }
            c.g[A0][0] = sx(RIDER);
        });
    }

    /// `Rider_MarkQuitRequested`: finish time negative (flag, vtable call, table store) or not.
    #[test]
    fn rider_mark_quit_requested_boundary() {
        test_boundary(new_quit, 300, &|c, seed| {
            c.pc = 0x0012_53d0;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x1253d0);
            rider_noise(c, &mut r);
            set_vt(c, &mut r, &[(SLOT_AI_INDEX, 0x0010_6828)]);
            put_ans(c, SL_VT, &[r.next_u32() % 64]);
            let t = match r.next_u32() % 4 {
                0 => r.edge_f32(),
                1 => r.f32(50.0) & 0x7fff_ffff,
                _ => r.f32(50.0) | 0x8000_0000,
            };
            c.bus.write32(RIDER + R_FINISH_TIME, t);
            c.g[A0][0] = sx(RIDER);
        });
    }

    /// `Rider_SetBoostEnabled`: the flag zero, small, negative, or nonzero only in the upper half
    /// (still nonzero as a register: no clear).
    #[test]
    fn rider_set_boost_enabled_boundary() {
        test_boundary(new_boost, 200, &|c, seed| {
            c.pc = 0x0012_5958;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x125958);
            rider_noise(c, &mut r);
            c.g[A0][0] = sx(RIDER);
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_ffff,
                _ => 0x1_0000_0000,
            };
        });
    }

    /// `Rider_ApplyWindForce`. By seed: not human (return), wind speed below the minimum, above
    /// the maximum (capped), between; the angle over the whole table (index masked, negative
    /// angles); the velocity along the wind below and above the speed (the impulse call with the
    /// vector); the `.lit4` constants are fixture values.
    #[test]
    fn rider_apply_wind_force_boundary() {
        test_boundary(new_wind, 1200, &|c, seed| {
            c.pc = 0x0012_5970;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x125970);
            rider_noise(c, &mut r);
            let g = GAME_GP;
            for (off, v) in [
                (LIT_WIND_MAX, 20.0f32),
                (LIT_WIND_PER_UNIT, 1.0),
                (LIT_WIND_MIN, 5.0),
                (LIT_DEG_TO_RAD, 0.017_453_3),
                (LIT_ANGLE_INDEX, 1.422_2),
                (LIT_WIND_IMPULSE, 0.5),
            ] {
                c.bus.write32(g - off, v.to_bits());
            }
            for i in 0..0x300u32 {
                let w = r.f32(1.0);
                c.bus.write32(WIND_TABLE + 4 * i, w);
            }
            let human = if r.next_u32() % 5 == 0 {
                0
            } else {
                1 + r.next_u32() % 3
            };
            c.bus.write32(RIDER + R_IS_HUMAN, human);
            set_vt(c, &mut r, &[(SLOT_ADD_IMPULSE, 0x0011_f3d8)]);
            for i in 0..4u32 {
                let w = fl(&mut r, 30.0);
                c.bus.write32(RIDER + R_VELOCITY + 4 * i, w);
            }
            let wind = r.f32(40.0) & 0x7fff_ffff;
            put_ans(c, SL_W28, &[wind]);
            put_ans(c, SL_W20, &[r.f32(720.0)]);
            c.g[A0][0] = sx(RIDER);
        });
    }

    /// The native `Rider_AddVelocity` behind the base's impulse slot (typed only: the wind-rate
    /// test applies the push for real instead of recording it).
    fn fake_add_velocity_native(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        a_rider_add_velocity(c);
    }

    /// `Rider_ApplyWindForce` relaxes the along-wind velocity toward the wind speed by the taken
    /// share `k = 0.015` per tick (`PerTick::Share` rescales it at the other rates): one 60 Hz
    /// frame of updates ends on the same velocity at every rate. Typed only. The wind is the
    /// weather's 30 units at 0 degrees (speed 833.33 units/s) along +X of the sine table, the
    /// per-tick constant is patched by the real `tick::patch_per_tick`, and the push is applied
    /// by the native `Rider_AddVelocity` through the base's vtable.
    #[test]
    fn wind_push_follows_the_rate() {
        const POOL_K: u32 = 0x0049_b88c;
        const STOCK_K: u32 = 0x3c75_c290;
        assert_eq!(GAME_GP - LIT_WIND_IMPULSE, POOL_K);
        fn cell(hz: u32, vx0: f32) -> Vec<f32> {
            let mut c = crate::difftest::fresh();
            let _ = init(&mut c, 7, 0x5e07_0041_0000 ^ 0x125970);
            hook(0x0012_50a8, fake_add_velocity_native);
            // The stock `.lit4` words (the synthetic image holds hash words there): the wind cap
            // 1388.89, the speed per weather unit 27.78, the minimum 277.78, degrees to radians,
            // radians to the 512-entry table, and the share 0.015 (`tick::PER_TICK`'s stock).
            put_words(
                &mut c,
                GAME_GP - LIT_WIND_MAX,
                &[
                    0x44ad_9c72,
                    0x41de_38e4,
                    0x438a_e38e,
                    0x3c8e_fa36,
                    0x42a2_f983,
                ],
            );
            put_words(&mut c, POOL_K, &[STOCK_K]);
            // The patch rescales the share.
            assert_eq!(c.bus.read32(POOL_K), STOCK_K, "image word 0x49b88c");
            tick::set_for_test(&mut c, hz);
            tick::patch_per_tick(&mut c, hz);
            assert_eq!(
                c.bus.read32(POOL_K),
                tick::per_tick_at(hz, POOL_K, STOCK_K),
                "{hz} Hz share"
            );
            // The sine table (512 entries a turn, `cos` 0x80 on): angle 0 is X = 1, Y = 0.
            for i in 0..0x280u32 {
                let s = (i as f64 * std::f64::consts::TAU / 512.0).psin() as f32;
                c.bus.write32(WIND_TABLE + 4 * i, s.to_bits());
            }
            assert_eq!(c.bus.read32(WIND_TABLE + 4 * 0x80), 1.0f32.to_bits());
            assert_eq!(c.bus.read32(WIND_TABLE), 0);
            // Weather: 30 units at 0 degrees, the same answer for every call.
            put_ans(&mut c, SL_W28, &[30.0f32.to_bits(); 16]);
            put_ans(&mut c, SL_W20, &[0.0f32.to_bits(); 16]);
            // Main state 0 (ground): the AddVelocity tail skips the air-predictor prime.
            put_ans(&mut c, SL_MAIN, &[0; 16]);
            put_words(&mut c, RIDER + R_IS_HUMAN, &[1]);
            put_words(&mut c, RIDER + R_AI_INDEX, &[0]);
            put_words(&mut c, RIDER + R_VELOCITY, &[vx0.to_bits(), 0, 0, 0]);
            // Slot 4 of the base's vtable is `Rider_AddVelocity`; its `this` backs out `R_BASE`.
            c.bus.write32(RIDER + R_BASE, VT);
            c.bus
                .write32(VT + 8 * SLOT_ADD_IMPULSE, (-(R_BASE as i32)) as u16 as u32);
            c.bus.write32(VT + 8 * SLOT_ADD_IMPULSE + 4, 0x0012_50a8);
            let mut frames = Vec::with_capacity(60);
            for _ in 0..60 {
                for _ in 0..hz / 60 {
                    rider_apply_wind_force(&mut c, RIDER).expect("wind push unwound");
                }
                frames.push(f32::from_bits(c.bus.read32(RIDER + R_VELOCITY)));
            }
            frames
        }
        // Below, half-way to, and past the wind speed (no push past it).
        let mut rest60_first = 0.0f32;
        for vx0 in [0.0f32, 400.0, 2000.0] {
            let got = [60u32, 120, 240].map(|hz| cell(hz, vx0));
            if vx0 == 0.0 {
                rest60_first = got[0][0];
            }
            for i in 0..60 {
                let end = [got[0][i], got[1][i], got[2][i]];
                assert!(
                    end.iter().all(|v| (v - end[0]).abs() < 0.05),
                    "from {vx0} frame {i}: 60/120/240 Hz end on {end:?}"
                );
                if vx0 == 2000.0 {
                    for v in end {
                        assert_eq!(
                            v.to_bits(),
                            2000.0f32.to_bits(),
                            "outrun frame {i}: push past the wind"
                        );
                    }
                }
            }
        }
        // Independently specified: the first 60 Hz push from rest is k * wind speed =
        // 0.015 * 833.33 = 12.5. A disabled push (or a fixture that never reaches the rider)
        // fails here.
        assert!(
            (rest60_first - 12.5).abs() < 0.05,
            "first 60 Hz push from rest: {rest60_first}, want ~12.5"
        );
    }

    /// `Rider_EmptyProgressHook`: returns.
    #[test]
    fn rider_empty_progress_hook_boundary() {
        test_boundary(new_empty, 20, &|c, seed| {
            c.pc = 0x0012_5ad0;
            let _ = init(c, seed, 0x5e07_0041_0000 ^ 0x125ad0);
        });
    }

    /// `Rider_GetSyncChecksum`: seven random floats (edge floats now and then); the sum order.
    #[test]
    fn rider_get_sync_checksum_boundary() {
        test_boundary(new_sum, 600, &|c, seed| {
            c.pc = 0x0012_5ad8;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x125ad8);
            rider_noise(c, &mut r);
            for o in [0x110u32, 0x114, 0x118, 0x120, 0x124, 0x128, 0x12c] {
                let w = fl(&mut r, 1.0e4);
                c.bus.write32(RIDER + o, w);
            }
            c.g[A0][0] = sx(RIDER);
        });
    }

    fn player(c: &mut Cpu, r: &mut Rng, mask: u32) {
        for off in (0..0xe00).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(PLAYER + off, w);
        }
        c.bus.write32(PLAYER + P_BINDING, BINDING);
        put_ans(c, SL_EVAL, &[mask]);
        c.g[A0][0] = sx(PLAYER);
    }

    /// `Player_GetTrickButton`: the first held button at each of the 15 places, or none.
    #[test]
    fn player_get_trick_button_boundary() {
        test_boundary(new_trick, 300, &|c, seed| {
            c.pc = 0x0012_76f0;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x1276f0);
            let k = seed % 17;
            let mask = if k >= 15 {
                0
            } else {
                (1 << k) | (r.next_u32() << (k + 1).min(31))
            };
            player(c, &mut r, mask);
        });
    }

    /// `Player_GetUberGrindButton`: the first held button at each of the 4 places, or none.
    #[test]
    fn player_get_uber_grind_button_boundary() {
        test_boundary(new_uber, 200, &|c, seed| {
            c.pc = 0x0012_7848;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x127848);
            let k = seed % 6;
            let mask = if k >= 4 {
                0
            } else {
                (1 << k) | (r.next_u32() << (k + 1))
            };
            player(c, &mut r, mask);
        });
    }

    /// `Player_PulseRumble`: the level above, below and equal to the stored one, edge floats.
    #[test]
    fn player_pulse_rumble_boundary() {
        test_boundary(new_rumble, 400, &|c, seed| {
            c.pc = 0x0012_78d0;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x1278d0);
            let cur = fl(&mut r, 2.0);
            c.bus.write32(PLAYER + P_RUMBLE, cur);
            c.g[A0][0] = sx(PLAYER);
            c.f[12] = match r.next_u32() % 4 {
                0 => cur,
                _ => fl(&mut r, 2.0),
            };
        });
    }

    /// `SSXAudioSystem_ArcadeSay20A8`. By seed: speech off, no object, `arg == 2` or another with
    /// the object's finish time negative/positive, the audio system finding the object or
    /// another, a replay playing, the event context refused or taken (the id and the speech hook
    /// call with `arg`); `t0..t2` and `f12` of the context call are recorded.
    #[test]
    fn ssx_audio_system_arcade_say20a8_boundary() {
        test_boundary(new_say, 1200, &|c, seed| {
            c.pc = 0x002a_3c00;
            let mut r = init(c, seed, 0x5e07_0041_0000 ^ 0x2a3c00);
            c.bus.write32(GAME_GP + GP_SPEECH_HOOK, 0x0031_c128);
            let on = if r.next_u32() % 5 == 0 { 0 } else { 1 };
            put_ans(c, SL_SPEECH, &[on]);
            let obj = if r.next_u32() % 5 == 0 { 0 } else { OBJ };
            let t = match r.next_u32() % 3 {
                0 => r.f32(10.0) & 0x7fff_ffff,
                _ => r.f32(10.0) | 0x8000_0000,
            };
            c.bus.write32(OBJ + R_FINISH_TIME, t);
            let found = if r.next_u32() % 4 == 0 {
                OBJ + 0x100
            } else {
                OBJ
            };
            put_ans(c, SL_FIND, &[found]);
            put_ans(c, SL_REPLAY, &[(r.next_u32() % 4 == 0) as u32]);
            put_ans(c, SL_CTX, &[(r.next_u32() % 4 != 0) as u32]);
            put_ans(c, SL_ID, &[0x1234_0000 + (r.next_u32() & 0xffff)]);
            c.g[A0][0] = sx(0x00a0_0000 + 0x10 * (r.next_u32() % 64));
            c.g[A1][0] = sx(obj);
            c.g[A2][0] = (if r.next_u32() % 3 == 0 {
                2
            } else {
                r.next_u32() % 5
            }) as u64;
        });
    }
}
