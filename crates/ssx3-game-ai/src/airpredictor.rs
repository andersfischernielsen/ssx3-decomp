//! `src/ai/airpredictor.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-airpredictor-1`): the rider's jump simulator (`cAirPredictor`, 0xb0 bytes).
//!
//! The predictor is `ssx3_game_base::race::AirPredictor` (fields read and changed through
//! `read_air_predictor` / `with_air_predictor`); register-level readers (camera, sound, the
//! replay frame's methods) see its bytes through the pointer windows (`peek_span`/`lend_span`
//! around the replay frame methods, `lend_at` around `Step`'s vectors). Sim state: 0
//! simulating, 1 landed, 2 checking objects, 3 gave up.
//!
//! Calls into code that is still register-level (`AirPredictor_Reset`, `_SetLaunchState`,
//! `_Simulate`, `_Step` themselves, the world-line constructor, the terrain and static-object
//! intersection queries, the replay frame's virtual read/write) stay `gcall`s by address, with
//! the registers the old bodies set (`f12` = 1.0 and `a3` = 1 for the world line, the fifth
//! argument `t0` of `_Step`). The buffers those callees fill (the world line, the contact
//! record, the two ends of the swept segment; the stepped position and velocity) are lent guest
//! memory (`ssx3_game_base::scratch::lend`), the world line as large as the old frame gave it.
//!
//! Floats: FPU arithmetic and compares go through [`FpuF32`] in the old operation order, the
//! VU0 macro code (vector add, subtract, scale by a register, the four-lane dot product, its
//! reciprocal square root and square root) through [`VuF32`] lane by lane in the old
//! instruction order, as the camera crate does.
//!
//! Tick rate: `Update` is the 60 Hz algorithm exactly (its tick step, the 0.2 s relaunch margin
//! and the 0.01 s blend threshold are the executable's constants, `tick::NOT_A_STEP`: the
//! flight is simulated in fixed 1/60 s steps). Above 60 Hz the time left over after those steps
//! is often under the 0.01 s threshold (1/240, 2/240 at 240 Hz), where the original would hold
//! the last step for those ticks; the state is then interpolated the same way, so the rider
//! moves every tick (the old hand-written port's addition, kept; it only runs off 60 Hz).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames other
//! than the buffers above, VU0 register/accumulator and FCC leftovers, FPU register leftovers
//! and the scratch values left in registers.

use crate::abi::ret;
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{GameModule, read_air_predictor, with_air_predictor};
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `AirPredictor_SetLaunchState(ap, pos, vel)` (`initLaunch`).
const SET_LAUNCH_STATE: u32 = 0x0011_3618;
/// `float AirPredictor_Step(ap, pos, vel, out_pos, out_vel)`.
const AIR_PREDICTOR_STEP: u32 = 0x0011_39a0;
/// `float cBXNash_terrainIntersect1(nash, line, hit, 0)`.
const TERRAIN_INTERSECT: u32 = 0x0033_6850;
/// `float cBXNash_staticObjectIntersect1(nash, line, hit, 0)`.
const STATIC_OBJECT_INTERSECT: u32 = 0x0033_78c0;

// --- Guest data. -------------------------------------------------------------------------------

/// The predictor's fields are `ssx3_game_base::race::AirPredictor`. These offsets are the
/// pointers handed to register-level callees (`Step`'s vectors) and the size of the replay
/// frame's copy.
const AP_SIM_POS: u32 = 0x50;
const AP_SIM_VEL: u32 = 0x60;
const AP_TICK_POS: u32 = 0x70;
const AP_TICK_VEL: u32 = 0x80;
const AP_SIZE: u32 = 0xb0;

const SS_SIM: i32 = 0;
const SS_SIM_DONE: i32 = 1;
const SS_SIM_CHECK_OBJECTS: i32 = 2;
const SS_SIM_CHECK_OBJECTS_DONE: i32 = 3;

/// The static vectors (`t4vect_Zero`, `_Origin`, `_XAxis`, `_ZAxis`) and the zero 2-vector.
const T4VECT_ZERO: u32 = 0x004f_f120;
const T4VECT_ORIGIN: u32 = 0x004f_f130;
const T4VECT_XAXIS: u32 = 0x004f_f140;
const T4VECT_ZAXIS: u32 = 0x004f_f160;
const T2VECT_ZERO: u32 = 0x004a_5960;

/// The surface the predictor reports when it gives up.
const SURFACE_GAVE_UP: i32 = 13;

/// `.lit4` constants, gp-relative (subtracted from `gp`).
const GP_STEP_STEP: u32 = 0x7c50; // seconds per step (1/60)
const GP_STEP_DRAG: u32 = 0x7c4c; // per-step horizontal drag (-0.2/60)
const GP_STEP_GRAVITY_FALLING: u32 = 0x7c48; // -1900/60
const GP_STEP_GRAVITY_RISING: u32 = 0x7c44; // -850/60
const GP_SIM_DISTANCE: u32 = 0x7c74; // the forecast distance budget (270000)
const GP_SIM_QUANTUM: u32 = 0x7c70; // the forecast quantum (1/60)
const GP_SIM_HEADING: u32 = 0x7c6c; // the heading limit (0.99)
const GP_SIM_EXTENSION: u32 = 0x7c68; // the segment extension (0.02)
const GP_SIM_BACKTRACK: u32 = 0x7c64; // the contact backtrack step (1/60)
const GP_UPDATE_RELAUNCH: u32 = 0x7c60; // -0.2
const GP_UPDATE_STEP: u32 = 0x7c5c; // 1/60
const GP_UPDATE_BLEND_MIN: u32 = 0x7c58; // 0.01
const GP_UPDATE_BLEND_SCALE: u32 = 0x7c54; // 59.999996
/// `gp - 0x848`: the application; `+0x84` the game (`GameModule`, whose `nash` is its collision world).
const GP_APP: u32 = 0x848;
const APP_GAME: u32 = 0x84;
/// 60.0f: the air time after which the predictor gives up.
const GIVE_UP_TIME: u32 = 0x4270_0000;

/// The guest memory `Simulate` lends its callees: the ends of the swept segment (read by the
/// world line's constructor), the contact record (`tIntersectInfo`, 0x80 bytes, filled by the
/// sweep: `+0` position, `+0x10` normal, `+0x4c` surface, `+0x54` patch, `+0x6c`/`+0x70` u and
/// v) and the world-line object (0xe0 bytes, as the old frame gave it).
const SIM_LEND: u32 = 0x1a0;
const SIM_LINE: u32 = 0xc0;
const SIM_HIT: u32 = 0x40;
const SIM_END: u32 = 0x10;
const SIM_START: u32 = 0x00;
const HIT_POSITION: u32 = 0x00;
const HIT_NORMAL: u32 = 0x10;
const HIT_SURFACE: u32 = 0x4c;
const HIT_PATCH: u32 = 0x54;
const HIT_U: u32 = 0x6c;
const HIT_V: u32 = 0x70;
/// A hit patch: its surface flags (`+0xa`) and resource id (`+0x150`).
const PATCH_FLAGS: u32 = 0xa;
const PATCH_RID: u32 = 0x150;
/// The stepped position and velocity `Update` lends the step (it fills them).
const UPDATE_LEND: u32 = 0x20;
const UPDATE_NEXT_POS: u32 = 0x00;
const UPDATE_NEXT_VEL: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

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

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let a = gp(c).wrapping_sub(off);
    rdf(c, a)
}

/// An FPU value as a VU lane and back (the bits move through `mfc1` / `qmtc2`, `qmfc2` /
/// `mtc1`).
fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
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

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar (broadcast from `vf3.x`).
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x
/// plus lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// A call with the registers `t0..t3` (the fifth to eighth argument) set too.
fn gcall_t(c: &mut Cpu, f: u32, a: [u32; 4], t: [u32; 4]) -> R<u32> {
    for (i, v) in t.iter().enumerate() {
        c.g[T0 + i][0] = sx(*v);
    }
    gcall(c, f, a)
}

/// `AirPredictor_Step` by address; the new speed (`f0`).
fn call_step(c: &mut Cpu, ap: u32, pos: u32, vel: u32, out_pos: u32, out_vel: u32) -> R<FpuF32> {
    gcall_t(
        c,
        AIR_PREDICTOR_STEP,
        [ap, pos, vel, out_pos],
        [out_vel, 0, 0, 0],
    )?;
    Ok(FpuF32(c.f[0]))
}

// --- Reset, Prime, the replay frame. -----------------------------------------------------------

/// `void AirPredictor_Reset(AirPredictor *ap)` (0x113198): no sim state, zero times, no landing
/// patch (`-1`), the guessed landing normal the Z axis, its velocity zero and its patch
/// coordinates zero.
pub fn air_predictor_reset(c: &mut Cpu, ap: u32) {
    let z_axis = floats(rdq(c, T4VECT_ZAXIS));
    let zero = floats(rdq(c, T4VECT_ZERO));
    // `t2vect_Zero`: the old body copied the doubleword with `ldl/ldr` and `sdl/sdr`.
    let u = f32::from_bits(rd32(c, T2VECT_ZERO));
    let v = f32::from_bits(rd32(c, T2VECT_ZERO.wrapping_add(4)));
    with_air_predictor(c, ap, |x| {
        x.sim_state = 0;
        x.cur_air_time = 0.0;
        x.total_air_time = 0.0;
        x.apex_time = 0.0;
        x.prev_tick_time = 0.0;
        x.guess_land_normal = z_axis;
        x.guess_land_velocity = zero;
        x.guess_land_surface = -1;
        x.guess_land_patch_rid = u32::MAX;
        x.guess_land_patch_uv = [u, v];
    });
}

/// `void AirPredictor_Prime(AirPredictor *ap, LaunchState *state, Vec4 *pos, float terminal)`
/// (0x1135b8): reset the predictor, store the terminal velocity and start the launch.
pub fn air_predictor_prime(c: &mut Cpu, ap: u32, state: u32, pos: u32, terminal: FpuF32) -> R<()> {
    call_air_predictor_reset(c, ap)?;
    with_air_predictor(c, ap, |x| x.terminal_vel = terminal.to_f32());
    gcall(c, SET_LAUNCH_STATE, [ap, state, pos])?;
    Ok(())
}

/// `void AirPredictor_ClearAirTime(AirPredictor *p)` (0x113998): the total air time back to 0.
pub fn air_predictor_clear_air_time(c: &mut Cpu, p: u32) {
    with_air_predictor(c, p, |x| x.total_air_time = 0.0);
}

/// A replay frame's method `{ i16 delta; i16; fn }` at `off` of the table at `frame + 0`,
/// called with `(frame + delta, ap, 0xb0)`; the frame goes in `a3` too, as the old body left it.
/// The method reads the predictor's bytes (`writes` false) or fills them.
fn replay_call(c: &mut Cpu, ap: u32, frame: u32, off: u32, writes: bool) -> R<()> {
    let vt = rd32(c, frame);
    let delta = c.lh(vt.wrapping_add(off)) as u32;
    let f = rd32(c, vt.wrapping_add(off + 4));
    let args = [frame.wrapping_add(delta), ap, AP_SIZE, frame];
    if writes {
        c.lend_span(ap, AP_SIZE, |c| gcall(c, f, args))?;
    } else {
        c.peek_span(ap, AP_SIZE, |c| gcall(c, f, args))?;
    }
    Ok(())
}

/// `void AirPredictor_SaveState(AirPredictor *ap, ReplayFrame *out)` (0x113aa0): the frame's
/// write method (slot `+8`) takes the 0xb0 bytes of the predictor.
pub fn air_predictor_save_state(c: &mut Cpu, ap: u32, out: u32) -> R<()> {
    replay_call(c, ap, out, 0x8, false)
}

/// `void AirPredictor_LoadState(AirPredictor *ap, ReplayFrame *in)` (0x113ad8): the frame's
/// read method (slot `+0x10`) fills the 0xb0 bytes of the predictor.
pub fn air_predictor_load_state(c: &mut Cpu, ap: u32, from: u32) -> R<()> {
    replay_call(c, ap, from, 0x10, true)
}

// --- Step. -------------------------------------------------------------------------------------

/// `float AirPredictor_Step(AirPredictor *ap, const Vec4 *pos, const Vec4 *vel, Vec4 *out_pos,
/// Vec4 *out_vel)` (0x1139a0): one step of the flight: `out_pos = pos + vel * step`;
/// `out_vel = vel + (drag x, drag y, gravity, 0)` (gravity is weaker while rising), scaled down
/// to the terminal velocity (`+0xa8`) when faster. Returns the new speed (`f0`). Input and output
/// may be the same vectors.
pub fn air_predictor_step(
    c: &mut Cpu,
    ap: u32,
    pos: u32,
    vel: u32,
    out_pos: u32,
    out_vel: u32,
) -> FpuF32 {
    let max = FpuF32::from_f32(read_air_predictor(c, ap, |x| x.terminal_vel));
    // In place on the predictor's own vectors (the simulation, the 1/60 s ticks): typed.
    let sim = (ap.wrapping_add(AP_SIM_POS), ap.wrapping_add(AP_SIM_VEL));
    let tick = (ap.wrapping_add(AP_TICK_POS), ap.wrapping_add(AP_TICK_VEL));
    if (pos, vel) == (out_pos, out_vel) && ((pos, vel) == sim || (pos, vel) == tick) {
        let own_sim = (pos, vel) == sim;
        let (p, v) = read_air_predictor(c, ap, |x| {
            if own_sim {
                (lanes(x.cur_sim_pos), lanes(x.cur_sim_vel))
            } else {
                (lanes(x.prev_tick_pos), lanes(x.prev_tick_vel))
            }
        });
        let (p, v, speed) = step_values(c, p, v, max);
        with_air_predictor(c, ap, |x| {
            let (xp, xv) = if own_sim {
                (&mut x.cur_sim_pos, &mut x.cur_sim_vel)
            } else {
                (&mut x.prev_tick_pos, &mut x.prev_tick_vel)
            };
            *xp = floats(p);
            *xv = floats(v);
        });
        return speed;
    }
    // Other vectors (the rider's fields, a caller's buffer) may alias: the old order of reads
    // and writes.
    c.lend_at(&[pos, vel, out_pos, out_vel], |c| {
        let step = lit(c, GP_STEP_STEP);
        let moved = vscale(rdq(c, vel), vu(step));
        let next_pos = vadd(rdq(c, pos), moved);
        wrq(c, out_pos, next_pos);
        let drag = lit(c, GP_STEP_DRAG);
        let mut gravity = lit(c, GP_STEP_GRAVITY_FALLING);
        let vx = rdf(c, vel);
        let vz = rdf(c, vel.wrapping_add(8));
        let vy = rdf(c, vel.wrapping_add(4));
        let dx = vx * drag;
        let dy = vy * drag;
        if FpuF32::ZERO.lt(vz) {
            gravity = lit(c, GP_STEP_GRAVITY_RISING);
        }
        let next_vel = vadd(rdq(c, vel), [vu(dx), vu(dy), vu(gravity), VuF32::ZERO]);
        wrq(c, out_vel, next_vel);
        // |out_vel| (xyzw) through the VU's square root.
        let v = rdq(c, out_vel);
        let speed = fp(VuF32::sqrt(vdot(v, v)));
        if max.lt(speed) {
            let k = max.div(speed);
            let scaled = vscale(rdq(c, out_vel), vu(k));
            wrq(c, out_vel, scaled);
            return max;
        }
        speed
    })
}

/// `AirPredictor_Step` on values, for distinct input and output vectors: the next position,
/// the next velocity (capped at `max`) and the speed.
fn step_values(c: &mut Cpu, pos: V4, vel: V4, max: FpuF32) -> (V4, V4, FpuF32) {
    let step = lit(c, GP_STEP_STEP);
    let next_pos = vadd(pos, vscale(vel, vu(step)));
    let drag = lit(c, GP_STEP_DRAG);
    let gravity = if FpuF32::ZERO.lt(fp(vel[2])) {
        lit(c, GP_STEP_GRAVITY_RISING)
    } else {
        lit(c, GP_STEP_GRAVITY_FALLING)
    };
    let (dx, dy) = (fp(vel[0]) * drag, fp(vel[1]) * drag);
    let next_vel = vadd(vel, [vu(dx), vu(dy), vu(gravity), VuF32::ZERO]);
    let speed = fp(VuF32::sqrt(vdot(next_vel, next_vel)));
    if max.lt(speed) {
        return (next_pos, vscale(next_vel, vu(max.div(speed))), max);
    }
    (next_pos, next_vel, speed)
}

// --- Simulate. ---------------------------------------------------------------------------------

/// `void AirPredictor_Simulate(AirPredictor *ap)` (0x113200): step the simulated flight until
/// its direction changes (the new velocity is no longer within 0.99 of the speed along the
/// old unit velocity) or its step budget (`270000 / terminal velocity`) runs out, then sweep
/// the segment travelled, longer by 2% at each end, against the terrain (state 0) or the static
/// objects (any other state). A hit facing the motion becomes the guessed landing: its position,
/// the air time rewound by the unused part of the last step, the velocity blended by the hit
/// parameter, the normal and surface (state 2 gives up with the Z axis and surface 13: state 3),
/// and the patch's flags, resource id and u/v when the state is then 1, else -1.
pub fn air_predictor_simulate(c: &mut Cpu, ap: u32) -> R<()> {
    ssx3_game_base::scratch::lend(c, SIM_LEND, |c, buf| simulate(c, ap, buf))
}

fn simulate(c: &mut Cpu, ap: u32, buf: u32) -> R<()> {
    let pos_p = ap.wrapping_add(AP_SIM_POS);
    let vel_p = ap.wrapping_add(AP_SIM_VEL);
    let line = buf.wrapping_add(SIM_LINE);
    let hit = buf.wrapping_add(SIM_HIT);
    let end_p = buf.wrapping_add(SIM_END);
    let start_p = buf.wrapping_add(SIM_START);

    let distance = lit(c, GP_SIM_DISTANCE);
    let (prev_pos, prev_vel, max_speed) = read_air_predictor(c, ap, |x| {
        (lanes(x.cur_sim_pos), lanes(x.cur_sim_vel), x.terminal_vel)
    });
    // The old unit velocity.
    let v = prev_vel;
    let unit_prev = vscale(v, VuF32::rsqrt(VuF32::ONE, vdot(v, v)));
    let quantum = lit(c, GP_SIM_QUANTUM);
    let max_speed = FpuF32::from_f32(max_speed);
    let max_steps = distance.div(max_speed);
    let heading = lit(c, GP_SIM_HEADING);
    let mut sub_steps = FpuF32::ZERO;

    loop {
        let prev_z = with_air_predictor(c, ap, |x| {
            x.total_air_time = (FpuF32::from_f32(x.total_air_time) + quantum).to_f32();
            FpuF32::from_f32(x.cur_sim_pos[2])
        });
        sub_steps = sub_steps + FpuF32::ONE;
        let speed = call_step(c, ap, pos_p, vel_p, pos_p, vel_p)?;
        let new_vel = with_air_predictor(c, ap, |x| {
            if prev_z.le(FpuF32::from_f32(x.cur_sim_pos[2])) {
                // Still rising: the apex.
                x.apex_time = x.total_air_time;
                x.guess_apex_pos = x.cur_sim_pos;
            }
            lanes(x.cur_sim_vel)
        });
        if max_steps.lt(sub_steps) {
            break;
        }
        let limit = speed * heading;
        let along = fp(vdot(unit_prev, new_vel));
        if along.lt(limit) {
            break;
        }
    }

    // The segment travelled, longer by 2% at each end.
    let seg_end = read_air_predictor(c, ap, |x| lanes(x.cur_sim_pos));
    let ray = vsub(seg_end, prev_pos);
    let extension = lit(c, GP_SIM_EXTENSION);
    let ray = vscale(ray, vu(extension));
    wrq(c, start_p, vsub(prev_pos, ray));
    wrq(c, end_p, vadd(seg_end, ray));
    ssx3_game_intersect::riderspheretree_3::call_coll_segment_ctor(
        c,
        line,
        end_p,
        start_p,
        1,
        FpuF32::ONE.0,
    )?;

    // The sweep: the terrain while simulating, the static objects otherwise.
    let state = read_air_predictor(c, ap, |x| x.sim_state);
    let app = rd32(c, gp(c).wrapping_sub(GP_APP));
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let nash = c.read_object::<GameModule, _>(game, |g| g.nash);
    let query = if state != 0 {
        STATIC_OBJECT_INTERSECT
    } else {
        TERRAIN_INTERSECT
    };
    gcall(c, query, [nash, line, hit, 0])?;
    let param = FpuF32(c.f[0]);
    if !FpuF32::ZERO.le(param) {
        return Ok(());
    }
    let normal = rdq(c, hit.wrapping_add(HIT_NORMAL));
    if !fp(vdot(ray, normal)).lt(FpuF32::ZERO) {
        return Ok(());
    }

    // A landing: the hit point, the air time rewound by the unused part of the last step, the
    // velocity blended between the old and the new by the hit parameter.
    let backtrack = lit(c, GP_SIM_BACKTRACK);
    let rewind = sub_steps * (param * backtrack);
    let hit_position = floats(rdq(c, hit.wrapping_add(HIT_POSITION)));
    let rest = FpuF32::ONE - param;
    let from_old = vscale(prev_vel, vu(param));
    let from_new = vscale(
        read_air_predictor(c, ap, |x| lanes(x.cur_sim_vel)),
        vu(rest),
    );
    let land_velocity = floats(vadd(from_old, from_new));
    let (land_normal, land_surface) = if state == SS_SIM_CHECK_OBJECTS {
        (floats(rdq(c, T4VECT_ZAXIS)), SURFACE_GAVE_UP)
    } else {
        (
            floats(rdq(c, hit.wrapping_add(HIT_NORMAL))),
            rd32(c, hit.wrapping_add(HIT_SURFACE)) as i32,
        )
    };
    let new_state = if state == SS_SIM_CHECK_OBJECTS {
        SS_SIM_CHECK_OBJECTS_DONE
    } else {
        SS_SIM_DONE
    };
    // The patch: only a hit on one in state 1 records it.
    let patch = rd32(c, hit.wrapping_add(HIT_PATCH));
    let landed = if patch != 0 && new_state == SS_SIM_DONE {
        let u = f32::from_bits(rd32(c, hit.wrapping_add(HIT_U)));
        let flags = c.lhu(patch.wrapping_add(PATCH_FLAGS)) as u16 as i16;
        let v = f32::from_bits(rd32(c, hit.wrapping_add(HIT_V)));
        let rid = rd32(c, patch.wrapping_add(PATCH_RID));
        Some((u, v, flags, rid))
    } else {
        None
    };
    with_air_predictor(c, ap, |x| {
        x.guess_land_position = hit_position;
        x.total_air_time = (FpuF32::from_f32(x.total_air_time) - rewind).to_f32();
        x.guess_land_velocity = land_velocity;
        x.sim_state = new_state;
        x.guess_land_normal = land_normal;
        x.guess_land_surface = land_surface;
        match landed {
            Some((u, v, flags, rid)) => {
                x.surface_flags = flags;
                x.guess_land_patch_uv = [u, v];
                x.guess_land_patch_rid = rid;
            }
            None => {
                x.surface_flags = -1;
                x.guess_land_patch_rid = u32::MAX;
            }
        }
    });
    Ok(())
}

// --- Update. -----------------------------------------------------------------------------------

/// The state at the current time out of the stepped one and the next: `pos` and `vel` get
/// `next * k + tick * (1 - k)` (the position's `w` 1.0). `next` is the pair the step at
/// `buf` wrote.
fn blend(c: &mut Cpu, ap: u32, pos: u32, vel: u32, buf: u32, k: FpuF32) {
    let rest = FpuF32::ONE - k;
    let next_pos = rdq(c, buf.wrapping_add(UPDATE_NEXT_POS));
    let a = vscale(next_pos, vu(k));
    let (tick_pos, tick_vel) =
        read_air_predictor(c, ap, |x| (lanes(x.prev_tick_pos), lanes(x.prev_tick_vel)));
    let b = vscale(tick_pos, vu(rest));
    wrq(c, pos, vadd(a, b));
    let next_vel = rdq(c, buf.wrapping_add(UPDATE_NEXT_VEL));
    let a = vscale(next_vel, vu(k));
    let b = vscale(tick_vel, vu(rest));
    wrq(c, vel, vadd(a, b));
    wrf(c, pos.wrapping_add(0xc), FpuF32::ONE);
}

/// `void AirPredictor_Update(AirPredictor *ap, Vec4 *pos, Vec4 *vel, float dt)` (0x113648):
/// advance the flight by `dt` and write the state at the current time to `pos`/`vel`. Past 60 s
/// of simulated time it gives up (state 2: a fixed landing frame and surface 13, state 3; any
/// other: re-launch from `pos`/`vel` in state 2); else a landed sim (state 1) more than 0.2 s
/// behind the clock is re-launched, and the sim (states 0 and 2) runs until its state changes
/// or it passes the clock plus `dt`. The flight (`+0x70`, `+0x80`) is then stepped in fixed
/// 1/60 s steps (`+0xa4` counting the time done), and a remainder over 0.01 s is blended
/// between the last step and the next. The clock (`+0xa0`) advances by `dt`.
pub fn air_predictor_update(c: &mut Cpu, ap: u32, pos: u32, vel: u32, dt: FpuF32) -> R<()> {
    // `pos` and `vel` are usually the rider's own fields.
    c.lend_at(&[pos, vel], |c| {
        update(c, ap, pos, vel, dt)?;
        if tick::rate(c) != 60 {
            update_off_60(c, ap, pos, vel);
        }
        Ok(())
    })
}

fn update(c: &mut Cpu, ap: u32, pos: u32, vel: u32, dt: FpuF32) -> R<()> {
    let total = FpuF32::from_f32(read_air_predictor(c, ap, |x| x.total_air_time));
    if FpuF32(GIVE_UP_TIME).lt(total) {
        if read_air_predictor(c, ap, |x| x.sim_state) != SS_SIM_CHECK_OBJECTS {
            gcall(c, SET_LAUNCH_STATE, [ap, pos, vel])?;
            with_air_predictor(c, ap, |x| x.sim_state = SS_SIM_CHECK_OBJECTS);
        } else {
            let origin = floats(rdq(c, T4VECT_ORIGIN));
            let x_axis = floats(rdq(c, T4VECT_XAXIS));
            let z_axis = floats(rdq(c, T4VECT_ZAXIS));
            with_air_predictor(c, ap, |x| {
                x.sim_state = SS_SIM_CHECK_OBJECTS_DONE;
                x.guess_land_position = origin;
                x.guess_land_velocity = x_axis;
                x.guess_land_normal = z_axis;
                x.guess_land_surface = SURFACE_GAVE_UP;
            });
        }
    } else {
        let (mut state, cur) =
            read_air_predictor(c, ap, |x| (x.sim_state, FpuF32::from_f32(x.cur_air_time)));
        if state == SS_SIM_DONE {
            let margin = lit(c, GP_UPDATE_RELAUNCH);
            if (total - cur).lt(margin) {
                gcall(c, SET_LAUNCH_STATE, [ap, pos, vel])?;
            }
            state = read_air_predictor(c, ap, |x| x.sim_state);
        }
        if state == SS_SIM || state == SS_SIM_CHECK_OBJECTS {
            // One run, then more while the state is unchanged and the sim is behind the clock.
            loop {
                call_air_predictor_simulate(c, ap)?;
                let (now, cur, total) = read_air_predictor(c, ap, |x| {
                    (
                        x.sim_state,
                        FpuF32::from_f32(x.cur_air_time),
                        FpuF32::from_f32(x.total_air_time),
                    )
                });
                if now != state || !total.lt(cur + dt) {
                    break;
                }
            }
        }
    }

    // The flight in fixed steps.
    let (cur, prev) = read_air_predictor(c, ap, |x| {
        (
            FpuF32::from_f32(x.cur_air_time),
            FpuF32::from_f32(x.prev_tick_time),
        )
    });
    let step = lit(c, GP_UPDATE_STEP);
    let mut since = (cur - prev) + dt;
    let tick_pos = ap.wrapping_add(AP_TICK_POS);
    let tick_vel = ap.wrapping_add(AP_TICK_VEL);
    if step.le(since) {
        loop {
            since = since - step;
            call_step(c, ap, tick_pos, tick_vel, tick_pos, tick_vel)?;
            with_air_predictor(c, ap, |x| {
                x.prev_tick_time = (FpuF32::from_f32(x.prev_tick_time) + step).to_f32();
            });
            if !step.le(since) {
                break;
            }
        }
    }
    let min = lit(c, GP_UPDATE_BLEND_MIN);
    if min.lt(since) {
        ssx3_game_base::scratch::lend(c, UPDATE_LEND, |c, buf| -> R<()> {
            let next_pos = buf.wrapping_add(UPDATE_NEXT_POS);
            let next_vel = buf.wrapping_add(UPDATE_NEXT_VEL);
            call_step(c, ap, tick_pos, tick_vel, next_pos, next_vel)?;
            let scale = lit(c, GP_UPDATE_BLEND_SCALE);
            blend(c, ap, pos, vel, buf, since * scale);
            Ok(())
        })?;
    } else {
        let (tp, tv) =
            read_air_predictor(c, ap, |x| (lanes(x.prev_tick_pos), lanes(x.prev_tick_vel)));
        wrq(c, pos, tp);
        wrq(c, vel, tv);
    }
    with_air_predictor(c, ap, |x| {
        x.cur_air_time = (FpuF32::from_f32(x.cur_air_time) + dt).to_f32();
    });
    Ok(())
}

/// Above or below 60 Hz the time left over after the fixed steps is often under the 0.01 s
/// blend threshold, where the 60 Hz algorithm holds the last step: blend there too, so the
/// state moves every tick. (After `update` the clock has advanced by `dt`: what is left over is
/// the clock minus the time done.)
fn update_off_60(c: &mut Cpu, ap: u32, pos: u32, vel: u32) {
    let left = read_air_predictor(c, ap, |x| {
        FpuF32::from_f32(x.cur_air_time) - FpuF32::from_f32(x.prev_tick_time)
    });
    let min = lit(c, GP_UPDATE_BLEND_MIN);
    if !(FpuF32::ZERO.lt(left) && left.le(min)) {
        return;
    }
    // The typed step writes the next state through guest addresses: lent memory.
    ssx3_game_base::scratch::lend(c, UPDATE_LEND, |c, buf| {
        let next_pos = buf.wrapping_add(UPDATE_NEXT_POS);
        let next_vel = buf.wrapping_add(UPDATE_NEXT_VEL);
        air_predictor_step(
            c,
            ap,
            ap.wrapping_add(AP_TICK_POS),
            ap.wrapping_add(AP_TICK_VEL),
            next_pos,
            next_vel,
        );
        let scale = lit(c, GP_UPDATE_BLEND_SCALE);
        blend(c, ap, pos, vel, buf, left * scale);
    });
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a
/// callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_air_predictor_reset(c: &mut Cpu) {
    adapt(c, e_air_predictor_reset)
}

fn e_air_predictor_reset(c: &mut Cpu, a: &Args) -> Done {
    air_predictor_reset(c, a.w(0));
    Ok(Out::VOID)
}

fn a_air_predictor_prime(c: &mut Cpu) {
    adapt(c, e_air_predictor_prime)
}

fn e_air_predictor_prime(c: &mut Cpu, a: &Args) -> Done {
    air_predictor_prime(c, a.w(0), a.w(1), a.w(2), a.f(0))?;
    Ok(Out::VOID)
}

fn a_air_predictor_update(c: &mut Cpu) {
    adapt(c, e_air_predictor_update)
}

fn e_air_predictor_update(c: &mut Cpu, a: &Args) -> Done {
    air_predictor_update(c, a.w(0), a.w(1), a.w(2), a.f(0))?;
    Ok(Out::VOID)
}

fn a_air_predictor_clear_air_time(c: &mut Cpu) {
    adapt(c, e_air_predictor_clear_air_time)
}

fn e_air_predictor_clear_air_time(c: &mut Cpu, a: &Args) -> Done {
    air_predictor_clear_air_time(c, a.w(0));
    Ok(Out::VOID)
}

fn a_air_predictor_save_state(c: &mut Cpu) {
    adapt(c, e_air_predictor_save_state)
}

fn e_air_predictor_save_state(c: &mut Cpu, a: &Args) -> Done {
    air_predictor_save_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_air_predictor_load_state(c: &mut Cpu) {
    adapt(c, e_air_predictor_load_state)
}

fn e_air_predictor_load_state(c: &mut Cpu, a: &Args) -> Done {
    air_predictor_load_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_air_predictor_step(c: &mut Cpu) {
    adapt(c, e_air_predictor_step)
}

fn e_air_predictor_step(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(air_predictor_step(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )))
}

fn a_air_predictor_simulate(c: &mut Cpu) {
    adapt(c, e_air_predictor_simulate)
}

fn e_air_predictor_simulate(c: &mut Cpu, a: &Args) -> Done {
    air_predictor_simulate(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// AirPredictor_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_air_predictor_reset(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113198;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_air_predictor_reset)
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
        air_predictor_reset(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AirPredictor_Simulate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_air_predictor_simulate(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113200;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_air_predictor_simulate)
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
        let r = air_predictor_simulate(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AirPredictor_Prime called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_air_predictor_prime(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001135b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_air_predictor_prime)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = air_predictor_prime(c, x0, x1, x2, ssx3_game_base::ps2f::FpuF32(f0));
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AirPredictor_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_air_predictor_update(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113648;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_air_predictor_update)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = air_predictor_update(c, x0, x1, x2, ssx3_game_base::ps2f::FpuF32(f0));
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AirPredictor_ClearAirTime called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_air_predictor_clear_air_time(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113998;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_air_predictor_clear_air_time)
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
        air_predictor_clear_air_time(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_3198, a_air_predictor_reset, "AirPredictor_Reset"),
    (0x0011_35b8, a_air_predictor_prime, "AirPredictor_Prime"),
    (0x0011_3648, a_air_predictor_update, "AirPredictor_Update"),
    (
        0x0011_3998,
        a_air_predictor_clear_air_time,
        "AirPredictor_ClearAirTime",
    ),
    (
        0x0011_3aa0,
        a_air_predictor_save_state,
        "AirPredictor_SaveState",
    ),
    (
        0x0011_3ad8,
        a_air_predictor_load_state,
        "AirPredictor_LoadState",
    ),
    (0x0011_39a0, a_air_predictor_step, "AirPredictor_Step"),
    (
        0x0011_3200,
        a_air_predictor_simulate,
        "AirPredictor_Simulate",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK_TOP, elf_image, fill, put_vec};

    const SEEDS: u32 = 300;
    /// Predictor offsets the fixtures write raw.
    const AP_TOTAL_AIR_TIME: u32 = 0x98;
    const AP_CUR_AIR_TIME: u32 = 0xa0;
    const AP_PREV_TICK_TIME: u32 = 0xa4;
    const AP_TERMINAL_VEL: u32 = 0xa8;
    const AP_SIM_STATE: u32 = 0xac;
    /// The gate word of this unit's fakes, its magic, where the wrappers store `f0`, and the fake
    /// `Simulate`'s state-change threshold (bits of a float).
    const GATE: u32 = DATA + 0x6070;
    const MAGIC: u32 = 0x5e07_0007;
    const RESF: u32 = DATA + 0x607c;
    const THRESHOLD: u32 = DATA + 0x6074;
    /// The predictor, the position and velocity the callers pass, the replay frame and its table.
    const AP: u32 = DATA + 0x1_0000;
    const POS: u32 = DATA + 0x1_0100;
    const VEL: u32 = DATA + 0x1_0110;
    const FRAME: u32 = DATA + 0x1_0200;
    const FRAME_VT: u32 = DATA + 0x1_0300;
    /// The collision world of Simulate: the application, the game, the grid, a cell tree, one
    /// bounded object with its parts.
    const WORLD: u32 = DATA + 0x2_0000;
    /// `cWorldLine_vtbl` (the vtable `CollSegment_ctor` stores at `+0x50`) and the
    /// implementation of its slot 3, `CollSegment_GetDiameter` (a port).
    const LINE_VTABLE: u32 = 0x0048_e6a8;
    const LINE_GET_IDEAL_PARAM: u32 = 0x0034_0a10;

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `AirPredictor_Reset(ap)`: does nothing (it has its own test).
    fn fake_reset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    /// `AirPredictor_SetLaunchState(ap, pos, vel)`: a re-launch in the sim state 0 with the total
    /// air time back at the clock and the flight at the launch (a function of its arguments).
    fn fake_set_launch(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (ap, pos, vel) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        c.bus.write32(ap + AP_SIM_STATE, 0);
        let cur = c.bus.read32(ap + AP_CUR_AIR_TIME);
        c.bus.write32(ap + AP_TOTAL_AIR_TIME, cur);
        for (from, to) in [
            (pos, AP_SIM_POS),
            (pos, AP_TICK_POS),
            (vel, AP_SIM_VEL),
            (vel, AP_TICK_VEL),
        ] {
            let q = c.bus.read128(from);
            c.bus.write128(ap + to, q);
        }
        answer(c, 0);
    }

    /// `AirPredictor_Simulate(ap)`: 0.03 s more of total air time, and the state changes (to 1,
    /// or 3 from state 2) once it passes the threshold.
    fn fake_simulate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ap = c.g[A0][0] as u32;
        let total = f32::from_bits(c.bus.read32(ap + AP_TOTAL_AIR_TIME)) + 0.03;
        c.bus.write32(ap + AP_TOTAL_AIR_TIME, total.to_bits());
        if total > f32::from_bits(c.bus.read32(THRESHOLD)) {
            let state = c.bus.read32(ap + AP_SIM_STATE);
            c.bus
                .write32(ap + AP_SIM_STATE, if state == 2 { 3 } else { 1 });
        }
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0011_3198, fake_reset);
        hook(0x0011_3618, fake_set_launch);
        hook(0x0011_3200, fake_simulate);
        c.bus.write32(GATE, MAGIC);
    }

    /// Run `f`, then store `f0` (the speed Step answers; the old body's `v0` is scratch).
    fn store_f0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let f0 = c.f[0];
        c.bus.write32(RESF, f0);
    }

    fn step_typed(c: &mut Cpu) {
        store_f0(c, a_air_predictor_step);
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fakes
    /// armed (`gated`), the stack window zeroed, then `fix`.
    fn run(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        gated: bool,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        run_mapped(typed, entry, seeds, gated, fix, fakes::kernel_map);
    }

    /// [`run`] with the calls mapped by `map`.
    fn run_mapped(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        gated: bool,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
        map: fakes::MapFn,
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0007 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                for a in (STACK_TOP - 0x1000..STACK_TOP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                if gated {
                    arm(c);
                }
                c.bus.write32(RESF, 0);
                fix(c, &mut r, seed);
            },
            map,
            // The real callees of Simulate spill the callee-saved registers deep in the stack
            // (below the compared window): the old body's s-registers hold pointers, the typed
            // side's whatever the caller had. Pure scratch.
            &[STACK_TOP - 0x1_0000..STACK_TOP - 0x1000],
        );
    }

    /// The predictor's `.lit4` constants (the test machine has no data image).
    fn predictor_pool(c: &mut Cpu) {
        c.g[GP][0] = sx(GAME_GP);
        for (a, v) in [
            (0x0049_b47c, 0x4883_d600u32),
            (0x0049_b480, tick::STEP_60),
            (0x0049_b484, 0x3f7d_70a4),
            (0x0049_b490, (-0.2f32).to_bits()),
            (0x0049_b494, tick::STEP_60),
            (0x0049_b498, 0.01f32.to_bits()),
            (0x0049_b49c, 59.999996f32.to_bits()),
            (0x0049_b4a0, tick::STEP_60),
            (0x0049_b4a4, (-0.0033333336f32).to_bits()),
            (0x0049_b4a8, (-31.666668f32).to_bits()),
            (0x0049_b4ac, 0xc162_aaab),
        ] {
            c.bus.write32(a, v);
        }
    }

    /// Reset: the constants it copies from random, the predictor full of junk (the unaligned
    /// store of the patch coordinates).
    #[test]
    fn air_predictor_reset_boundary() {
        run(
            a_air_predictor_reset,
            0x0011_3198,
            200,
            false,
            &|c, r, _| {
                for i in 0..4 {
                    c.bus.write32(T4VECT_ZAXIS + i * 4, r.next_u32());
                    c.bus.write32(T4VECT_ZERO + i * 4, r.next_u32());
                }
                for i in 0..2 {
                    c.bus.write32(T2VECT_ZERO + i * 4, r.next_u32());
                }
                fill(c, r, AP, 0x2c);
                c.g[A0][0] = sx(AP);
            },
        );
    }

    /// Prime (Reset and SetLaunchState are faked): the terminal velocity from `f12` (edge
    /// floats) lands at `+0xa8`.
    #[test]
    fn air_predictor_prime_boundary() {
        run(a_air_predictor_prime, 0x0011_35b8, 200, true, &|c, r, _| {
            fill(c, r, AP, 0x2c);
            c.g[A0][0] = sx(AP);
            c.g[A1][0] = sx(DATA + 0x1_0400);
            c.g[A2][0] = sx(DATA + 0x1_0500);
            c.f[12] = r.edge_f32();
        });
    }

    /// ClearAirTime: a leaf.
    #[test]
    fn air_predictor_clear_air_time_boundary() {
        run(
            a_air_predictor_clear_air_time,
            0x0011_3998,
            22,
            false,
            &|c, r, _| {
                fill(c, r, AP, 0x2c);
                c.g[A0][0] = sx(AP);
            },
        );
    }

    /// SaveState / LoadState: the frame's method (a fake target, a random adjustment of `this`)
    /// gets the predictor and 0xb0.
    fn state_fixture(slot: u32) -> impl Fn(&mut Cpu, &mut Rng, u32) {
        move |c, r, _| {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(FRAME_VT + slot, delta as u16);
            c.bus.write32(FRAME_VT + slot + 4, fakes::FAKE + 0x10);
            c.bus.write32(FRAME, FRAME_VT);
            c.g[A0][0] = sx(AP);
            c.g[A1][0] = sx(FRAME);
        }
    }

    #[test]
    fn air_predictor_save_state_boundary() {
        run(
            a_air_predictor_save_state,
            0x0011_3aa0,
            SEEDS,
            false,
            &state_fixture(0x8),
        );
    }

    #[test]
    fn air_predictor_load_state_boundary() {
        run(
            a_air_predictor_load_state,
            0x0011_3ad8,
            SEEDS,
            false,
            &state_fixture(0x10),
        );
    }

    /// Step: random positions and velocities (rising and falling, edge floats), maximum speeds
    /// above and below the result; the result in `f0`.
    #[test]
    fn air_predictor_step_boundary() {
        run(step_typed, 0x0011_39a0, SEEDS, false, &|c, r, seed| {
            elf_image(c);
            c.g[GP][0] = sx(GAME_GP);
            let (out_pos, out_vel) = (DATA + 0x1_0200, DATA + 0x1_0210);
            put_vec(
                c,
                POS,
                [r.f32(5000.0), r.f32(5000.0), r.f32(5000.0), r.f32(2.0)],
            );
            let z = if seed % 9 == 0 {
                r.edge_f32()
            } else {
                r.f32(60.0)
            };
            put_vec(c, VEL, [r.f32(60.0), r.f32(60.0), z, r.f32(1.0)]);
            let max = if seed % 2 == 0 {
                r.f32(30.0) & 0x7fff_ffff
            } else {
                0x4479_c000
            };
            c.bus.write32(AP + AP_TERMINAL_VEL, max);
            c.g[A0][0] = sx(AP);
            c.g[A1][0] = sx(POS);
            c.g[A2][0] = sx(VEL);
            c.g[A3][0] = sx(out_pos);
            c.g[T0][0] = sx(out_vel);
        });
    }

    fn update_typed(c: &mut Cpu) {
        a_air_predictor_update(c);
    }

    /// Update (SetLaunchState and Simulate are faked, Step runs real): a flight in progress at
    /// 60 Hz with total air time before and past the 60 s limit, every sim state (the gave-up
    /// state 2 and 3, a landed sim behind the clock), several `dt` and clocks, with and without
    /// time left over for the blend.
    #[test]
    fn air_predictor_update_boundary() {
        run(update_typed, 0x0011_3648, SEEDS, true, &|c, r, seed| {
            predictor_pool(c);
            for o in (0..AP_SIZE).step_by(4) {
                c.bus.write32(AP + o, 0);
            }
            let f = |r: &mut Rng, lo: f32, hi: f32| {
                lo + (r.next_u32() % 1000) as f32 / 1000.0 * (hi - lo)
            };
            for i in 0..3 {
                c.bus
                    .write32(AP + AP_TICK_POS + 4 * i, f(r, -1000.0, 1000.0).to_bits());
                c.bus
                    .write32(AP + AP_TICK_VEL + 4 * i, f(r, -500.0, 500.0).to_bits());
            }
            c.bus.write32(AP + AP_TICK_POS + 0xc, 1.0f32.to_bits());
            c.bus.write32(AP + AP_TERMINAL_VEL, 2000.0f32.to_bits());
            let state = seed % 4;
            c.bus.write32(AP + AP_SIM_STATE, state);
            let total = [0.0f32, 0.3, 59.9, 60.5, 100.0][(r.next_u32() % 5) as usize];
            let cur = [0.0f32, 0.1, 0.5, 1.0][(r.next_u32() % 4) as usize];
            let prev = [0.0f32, 0.1, 0.4][(r.next_u32() % 3) as usize];
            c.bus.write32(AP + AP_TOTAL_AIR_TIME, total.to_bits());
            c.bus.write32(AP + AP_CUR_AIR_TIME, cur.to_bits());
            c.bus.write32(AP + AP_PREV_TICK_TIME, prev.to_bits());
            // The fake Simulate changes the state once the total passes this.
            let thr = [0.2f32, 0.5, 1.5, 100.0][(r.next_u32() % 4) as usize];
            c.bus.write32(THRESHOLD, thr.to_bits());
            let dt = [1.0f32 / 60.0, 0.02, 0.01, 0.05, 0.004, 0.0][(r.next_u32() % 6) as usize];
            c.f[12] = dt.to_bits();
            c.g[A0][0] = sx(AP);
            c.g[A1][0] = sx(POS);
            c.g[A2][0] = sx(VEL);
        });
    }

    /// The collision world of `Simulate` (one huge cell and one bounded object; all other cell
    /// trees are empty) and the predictor with a flight in progress.
    fn simulate_fixture(c: &mut Cpu, r: &mut Rng, case: u32) {
        use fakes::FAKE;
        elf_image(c);
        c.g[GP][0] = sx(GAME_GP);
        // `cWorldLine_vtbl`, which the segment constructor stores in the swept line: both
        // closest-contact queries call its slot 3 (`GetIdealParam`, `{ delta, fn }` at `+0x18`)
        // once they have hits. The real `CollSegment_GetDiameter` (`f0 = *(this + 0xa0)`) with
        // no `this` adjustment, as in the executable.
        crate::difftest::put_words(c, LINE_VTABLE + 0x18, &[0, LINE_GET_IDEAL_PARAM]);
        // Independently varied literal-pool inputs.
        for (address, value) in [
            (0x49b47c, [0.0f32, 10_000.0, 100_000.0][(case % 3) as usize]),
            (0x49b480, [0.01, 0.025, 0.04][(case / 3 % 3) as usize]),
            (0x49b484, [0.95, 0.9999, 1.01][(case / 9 % 3) as usize]),
            (0x49b488, [0.01, 0.03, 0.05][(case / 27 % 3) as usize]),
            (0x49b48c, [0.007, 0.02, 0.03][(case / 81 % 3) as usize]),
        ] {
            c.bus.write32(address, value.to_bits());
        }
        c.hooks.miss = simulate_collision;
        let _ = r;
        for o in (0..0xb0).step_by(4) {
            c.bus.write32(WORLD + o, 0);
        }
        let ap = WORLD;
        c.bus.write32(ap + AP_SIM_POS + 0xc, 1.0f32.to_bits());
        c.bus.write32(ap + AP_SIM_VEL, 5000.0f32.to_bits());
        // The sweep's starting total: seed 7 runs from 100.0.
        if case == 7 {
            c.bus.write32(ap + AP_TOTAL_AIR_TIME, 100.0f32.to_bits());
        }
        c.bus.write32(
            ap + 0x68,
            if case % 2 == 0 { 600.0f32 } else { -600.0f32 }.to_bits(),
        );
        c.bus.write32(ap + AP_TERMINAL_VEL, 5000.0f32.to_bits());
        c.bus.write32(ap + AP_SIM_STATE, case % 4);
        c.bus.write32(WORLD + 0x300, case);
        c.bus.write16(WORLD + 0x40a, 0x1234);
        c.bus.write32(WORLD + 0x550, 0x8765_4321);
        c.bus.write32(GAME_GP - GP_APP, WORLD + 0x600);
        c.bus.write32(WORLD + 0x684, WORLD + 0x700);
        c.bus.write32(WORLD + 0x720, WORLD + 0x800);
        for (i, x) in [0u32, 0, 1.0f32.to_bits(), 0].into_iter().enumerate() {
            c.bus.write32(T4VECT_ZAXIS + 4 * i as u32, x);
        }
        c.g[A0][0] = sx(ap);
        // One huge cell and one bounded object; all other cell trees are empty.
        let (grid, tree, object, sub, vt) = (
            WORLD + 0x800,
            WORLD + 0x900,
            WORLD + 0xa00,
            WORLD + 0xc00,
            WORLD + 0xd00,
        );
        c.bus.write32(GAME_GP - 0x2dfc, 0.5f32.to_bits());
        c.bus.write32(grid, 20);
        c.bus.write32(grid + 0x10, tree);
        c.bus.write32(tree + 0x20, object);
        c.bus.write32(object + 8, 0x20);
        c.bus.write32(object + 0xc, sub);
        c.bus.write32(object + 0x88, WORLD + 0xf00);
        for k in 0..3 {
            c.bus
                .write32(object + 0x60 + 4 * k, (-100_000.0f32).to_bits());
            c.bus.write32(object + 0x6c + 4 * k, 100_000.0f32.to_bits());
        }
        c.bus.write32(sub + 0xc, vt);
        c.bus.write32(vt + 0x134, FAKE);
        c.bus.write32(vt + 0x13c, FAKE + 0x10);
    }

    /// Only the object's virtual collision delegate is fake (boundary mode: the fake call is
    /// logged as in every other fixture). The predictor's callees, the segment constructor, the
    /// grid traversal and the closest-contact query run real.
    fn simulate_collision(c: &mut Cpu, target: u32) {
        let out = c.g[A2][0] as u32;
        let case = c.bus.read32(WORLD + 0x300);
        fakes::fake_call(c, target);
        if target == fakes::FAKE {
            c.g[V0][0] = 1;
            return;
        }
        assert_eq!(target, fakes::FAKE + 0x10);
        for off in (0..0x80).step_by(4) {
            c.bus.write32(out + off, 0);
        }
        let normal = if case / 16 % 2 == 0 { 1.0f32 } else { -1.0 };
        c.bus.write32(out + 0x10, normal.to_bits());
        c.bus.write32(out, 33.0f32.to_bits());
        c.bus.write32(
            out + 0x40,
            [0.0f32, 0.25, 1.0][(case / 4 % 3) as usize].to_bits(),
        );
        c.bus.write32(out + 0x4c, 7);
        c.bus
            .write32(out + 0x54, if case % 3 == 0 { 0 } else { WORLD + 0x400 });
        c.bus.write32(out + 0x6c, 0.75f32.to_bits());
        c.bus.write32(out + 0x70, 0.125f32.to_bits());
        c.g[V0][0] = if case % 5 == 0 { 0 } else { 1 };
    }

    /// Simulate on a real collision world: rise and fall, the distance and heading exits (the
    /// pool inputs vary with the seed), both sweeps (state 0 and the rest), approaching and
    /// receding contacts, state 2 giving up in 3, a hit with and without a patch, no hit. The
    /// old body's event delivery inside the loop is not reproduced (no event in the fixture).
    #[test]
    fn air_predictor_simulate_boundary() {
        run_mapped(
            a_air_predictor_simulate,
            0x0011_3200,
            243,
            false,
            &|c, r, seed| simulate_fixture(c, r, seed),
            simulate_map,
        );
    }

    /// The calls of `Simulate`'s boundary, with the pointers into the deep stack compared as
    /// stack values. The ports under the sweep lend their buffers below `sp` (the closest-contact
    /// query's 64 hits, the object walk's context, `Collide_VolumeObject`'s contacts), laid out
    /// the same on both sides; only the frame above them differs: the old body's 0x280 bytes
    /// (with its saved registers) against the typed side's lent 0x1a0. That moves every such
    /// buffer 0xe0 bytes and, more than 0x4000 below the fixture's `sp`, out of the harness's
    /// own stack window.
    /// - The object's own collision (the fake at `FAKE + 0x10`, mapped when it is called) gets
    ///   its contact buffer (`a2`) compared by its offset from the caller's `sp`.
    /// - The real callees the trace records (`Nash_CollideObjects` and the rest, mapped after the
    ///   run, when `sp` is the fixture's again) get a pointer into that deeper stack
    ///   (`STACK_TOP - 0x10000..STACK_TOP - 0x4000`, the scratch range `run` skips) as one token,
    ///   as the harness does inside its window.
    fn simulate_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        const DEEP: std::ops::Range<u32> = STACK_TOP - 0x1_0000..STACK_TOP - 0x4000;
        let mut rec = *r;
        if r[0] as u32 == fakes::FAKE + 0x10 {
            let sp = c.g[SP][0] as u32;
            rec[3] = 0x5ac0_0000_0000_0000 | (r[3] as u32).wrapping_sub(sp) as u64;
            return fakes::Map::As(rec);
        }
        let deep: Vec<usize> = (1..5).filter(|&i| DEEP.contains(&(r[i] as u32))).collect();
        if deep.is_empty() {
            return fakes::kernel_map(c, r);
        }
        for i in deep {
            rec[i] = 0x05ac_0000_0000_05ac;
        }
        fakes::Map::As(rec)
    }

    /// Above 60 Hz the flight follows the 60 Hz steps in real time: after one second (60, 120, 240
    /// calls) the velocity is the one 60 steps give, and between steps the state moves every
    /// tick. Typed side only (the old body is 60 Hz only).
    #[test]
    fn air_predictor_update_rate() {
        let fly = |hz: u32| {
            let mut c = crate::difftest::fresh();
            tick::set_for_test(&mut c, hz);
            predictor_pool(&mut c);
            for o in (0..AP_SIZE).step_by(4) {
                c.bus.write32(AP + o, 0);
            }
            c.bus.write32(AP + AP_TICK_POS + 0xc, 1.0f32.to_bits());
            c.bus.write32(AP + AP_TICK_VEL, 100.0f32.to_bits());
            c.bus.write32(AP + AP_TICK_VEL + 8, 600.0f32.to_bits());
            c.bus.write32(AP + AP_TERMINAL_VEL, 5000.0f32.to_bits());
            c.bus.write32(AP + AP_SIM_STATE, 3);
            let mut zs = Vec::new();
            for _ in 0..hz {
                c.g[A0][0] = sx(AP);
                c.g[A1][0] = sx(POS);
                c.g[A2][0] = sx(VEL);
                c.g[SP][0] = sx(STACK_TOP);
                c.g[RA][0] = crate::difftest::RA as u64;
                c.f[12] = (1.0f32 / hz as f32).to_bits();
                c.pc = 0x0011_3648;
                a_air_predictor_update(&mut c);
                assert_eq!(c.pc, crate::difftest::RA, "update did not return");
                zs.push(f32::from_bits(c.bus.read32(POS + 8)));
            }
            (f32::from_bits(c.bus.read32(VEL + 8)), zs)
        };
        let (vz60, _) = fly(60);
        for hz in [120u32, 240] {
            let (vz, zs) = fly(hz);
            assert!((vz - vz60).abs() < 1.0, "{hz} Hz: vz {vz} vs {vz60}");
            assert!(
                zs.windows(2).all(|w| w[1] != w[0]),
                "{hz} Hz: height held for a tick"
            );
        }
    }
}
