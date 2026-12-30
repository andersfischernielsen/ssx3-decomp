//! `src/ai/motion/wipeoutmotion.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-wipeoutmotion-2`): the wipeout state's entry (`gainFocus`), its velocity setter
//! (`throwRider`), the air step (`stepAirMotion`), the thrown board's collision with the world
//! (`resolveThrownBoard`) and the replay-frame writer (`writeToReplayFrame`).
//!
//! The wipeout state's named fields go through `WipeoutMotion` (`read_wipeout_motion`/
//! `with_wipeout_motion`); its rider pointer is its `_vb$6cRider` word (a typed `VbPtr`, read
//! with `vbase`); its sphere tree and box words and the intersection records stay in guest RAM
//! through the named offsets below; the rider is the typed `Rider`. Calls into code that is
//! still register-level (the air predictor, the rider's orientation helpers, the world query, the
//! hull, the random and sine helpers, the virtual methods of hit objects and of the replay
//! interface) are `gcall`s by address, so the call logs match the old bodies'; the float
//! arguments `f12`/`f13` are set where the old body set them and left alone elsewhere. The
//! records a register-level callee fills or reads (the hit record, the hull query, the vectors
//! handed on by pointer, the sine and cosine words) are lent guest memory (`scratch::lend`); a
//! vector or an out pair of one call is lent for that call alone and read back right after it.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order, the VU0 macro code
//! (vector add, subtract, scale by a register, the four-lane dot product, the square root)
//! through [`VuF32`] lane by lane in the old instruction order. The vector scratch of the old
//! bodies (the stack copies between two VU0 operations) is a Rust value.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames and saved registers, VU0 register and accumulator leftovers, FCC leftovers, the stale argument
//! registers of the old bodies that the callees ignore, and the scratch values left in registers.

use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{read_wipeout_motion, with_wipeout_motion};
use ssx3_game_base::race::{GameModule, read_air_predictor, read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
pub type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `AirPredictor_Update(predictor, position, velocity, f12 = dt)`.
pub const AIR_UPDATE: u32 = 0x0011_3648;
/// `AirPredictor_Prime(predictor, position, velocity, f12 = launch speed)`.
pub const AIR_PRIME: u32 = 0x0011_35b8;
/// `Rider_UpdateOrientation(rider, &predictor->+0x20, &predictor->+0x10, f12, f13)`.
pub const UPDATE_ORIENTATION: u32 = 0x0012_1aa0;
/// `Rider_BuildWorldMatrix(rider)`.
pub const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
/// `EA_MemAllocNamed(size, name, 0, 0)` and `RiderSphereTree_ctor(memory)`.
pub const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
pub const TREE_CTOR: u32 = 0x0032_9910;
/// `RiderWipeoutState_BuildBoardSpheres(state)` (list 1).
pub const BUILD_SPHERES: u32 = 0x0013_7550;
/// `CollHull_ctor(query, sphere tree, 1)` and `CollHull_dtor(query, flags)`.
pub const HULL_CTOR: u32 = 0x0032_f650;
pub const HULL_DTOR: u32 = 0x0032_f708;
/// `Nash_FindClosestContact(nash, query, hit, hint)`: the depth in `f0`.
pub const FIND_CLOSEST: u32 = 0x0033_6850;
/// `RiderSphereTree_Translate(tree, offset)`.
pub const TREE_TRANSLATE: u32 = 0x0032_9b40;
/// `Rand_FloatRange(f12 = low, f13 = high)` (`f0`) and `Math_SinCos(&sin, &cos, f12 = angle)`.
pub const RAND_RANGE: u32 = 0x0031_7830;
pub const SIN_COS: u32 = 0x0031_be50;

// --- Guest data. -------------------------------------------------------------------------------

/// The name of the sphere tree's allocation (`D_00458210`).
pub const TREE_NAME: u32 = 0x0045_8210;
/// The size of a `RiderSphereTree`.
pub const TREE_SIZE: u32 = 0x2b0;
/// The zero vector (`t4vect_Zero`).
pub const T4VECT_ZERO: u32 = 0x004f_f120;

/// The wipeout state: the launched flag (`+0x0`), the pending flag (`+0x4`), the board's velocity
/// (`+0x10`) and angular velocity (`+0x20`) quads, the spin of the rider (`+0x30`), the rider
/// (`+0x40`, the `_vb$6cRider` word: `vbase`), its sphere tree (`+0x44`), and the board's swept
/// box (`+0x50`, `+0x60`).
pub const WS_RIDER: u32 = 0x40;
pub const WS_TREE: u32 = 0x44;
pub const WS_BOX_A: u32 = 0x50;
pub const WS_BOX_B: u32 = 0x60;

/// Rider offsets: position and velocity are handed to register-level callees by pointer (the
/// rest are for the other wipeout units and the tests; the typed `Rider` names them).
pub const R_POSITION: u32 = 0x110;
pub const R_ROOT_OVERRIDE: u32 = 0x150;
pub const R_VELOCITY: u32 = 0x1e0;
pub const R_TIME_SCALE: u32 = 0x300;
pub const R_GROUND_NORMAL: u32 = 0x370;
pub const R_AIR_PREDICTOR: u32 = 0x788;

/// The hull query: its box corners (`+0x20`, `+0x30`).
pub const Q_BOX_A: u32 = 0x20;
pub const Q_BOX_B: u32 = 0x30;

/// The intersection record: the normal (`+0x10`) and the hit instance (`+0x50`); the instance's
/// owner is at `+0xc`, and the owner's vtable (at `+0xc`) has the force method at `+0x158`.
pub const HIT_INORM: u32 = 0x10;
pub const HIT_INST: u32 = 0x50;

/// `.lit4` constants at `gp - off`.
pub const LIT_TICK: u32 = 0x7278;
pub const LIT_ONE_TICK: u32 = 0x7274;
pub const LIT_SIXTY: u32 = 0x7270;
pub const LIT_TURN_RATE: u32 = 0x726c;
pub const LIT_THROW_SPEED: u32 = 0x72bc;
pub const LIT_LAUNCH_SPEED: u32 = 0x72c0;
pub const LIT_PUSH: u32 = 0x72ac;
pub const LIT_HARD: u32 = 0x72a8;
pub const LIT_STEEP: u32 = 0x72a4;
pub const LIT_MIN_BOUNCE: u32 = 0x72a0;
pub const LIT_BOUNCE_FORCE: u32 = 0x729c;
pub const LIT_SPIN_DAMP: u32 = 0x7298;
pub const LIT_SPIN_LIMIT: u32 = 0x7294;
pub const LIT_PITCH_LO: u32 = 0x7290;
pub const LIT_PITCH_HI: u32 = 0x728c;
pub const LIT_YAW_HI: u32 = 0x7288;
pub const LIT_YAW_LO: u32 = 0x7284;
pub const LIT_DEG_TO_RAD: u32 = 0x7280;
pub const LIT_REST_FORCE: u32 = 0x727c;
/// The global the application object is at (`gp - 0x848`): its game at `+0x84` (the typed
/// `GameModule`, whose collision grid is its `nash`) and its timer rate at `+0x10`.
pub const GP_APP: u32 = 0x848;
pub const APP_GAME: u32 = 0x84;
#[cfg(test)]
pub const GAME_NASH: u32 = 0x20;
pub const APP_TIMER_HZ: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

pub fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

pub fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

pub fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off` (the register, as the old bodies read it).
pub fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`) and back.
pub fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

pub fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
pub fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

pub fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `lq` then `sq`: a quadword copied as it is.
pub fn copyq(c: &mut Cpu, from: u32, to: u32) {
    let q = c.bus.read128(from);
    c.bus.write128(to, q);
}

/// `vadd.xyzw` / `vsub.xyzw`.
pub fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

pub fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar (broadcast from `vf3.x`).
pub fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
pub fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// Finish a function that made calls: the caller's return address back (nothing if a callee
/// unwound). `v0` is left as the last callee set it, as the old bodies leave it.
pub fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Enter. --------------------------------------------------------------------------------------

/// `void RiderWipeoutState_Enter(state, launched)` (0x136c40; `cWipeoutMotion::gainFocus`): the
/// sphere tree is created on first use (`EA_MemAllocNamed(0x2b0, name)` then the tree's
/// constructor); the rider's position is copied to the state's two box words (`+0x50`, `+0x60`).
/// A launched wipeout (`launched != 0`) sets the state word to 1 and primes the rider's air
/// predictor with the launch speed (`f12`) at the rider's position and velocity. Otherwise the
/// velocity loses its part along the rider's ground normal, `vel -= up * dot(vel, up)`, and the
/// state word is 0. Either way the pending flag (`+0x4`) and the rider's two words `+0x2dc` and
/// `+0x2e0` are cleared.
pub fn enter(c: &mut Cpu, state: u32, launched: u32) -> R<()> {
    if rd32(c, state + WS_TREE) == 0 {
        let memory =
            ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, TREE_SIZE, TREE_NAME, 0, 0)?;
        let tree = ssx3_game_intersect::sphere_tree::call_rider_sphere_tree_ctor(c, memory)?;
        wr32(c, state + WS_TREE, tree);
    }
    let rider = vbase(c, state + WS_RIDER);
    let position = lanes(read_rider(c, rider, |r| r.position));
    wrq(c, state + WS_BOX_A, position);
    wrq(c, state + WS_BOX_B, position);
    if launched != 0 {
        with_wipeout_motion(c, state, |s| s.wipeout_motion_state = 1);
        c.f[12] = lit(c, LIT_LAUNCH_SPEED).0;
        let predictor = read_rider(c, rider, |r| r.air_predictor);
        crate::airpredictor::call_air_predictor_prime(
            c,
            predictor,
            rider + R_POSITION,
            rider + R_VELOCITY,
            c.f[12],
        )?;
    } else {
        // `vel -= up * dot(vel, up)`.
        let (vel, up) = read_rider(c, rider, |r| (lanes(r.velocity), lanes(r.ground_normal)));
        let part = vscale(up, vdot(vel, up));
        with_rider(c, rider, |r| {
            r.velocity = floats(vsub(lanes(r.velocity), part));
        });
        with_wipeout_motion(c, state, |s| s.wipeout_motion_state = 0);
    }
    with_wipeout_motion(c, state, |s| s.force_natural_air = 0);
    with_rider(c, rider, |r| {
        r.spin_rate = 0.0;
        r.flip_rate = 0.0;
    });
    Ok(())
}

fn a_enter(c: &mut Cpu) {
    adapt(c, e_enter)
}

fn e_enter(c: &mut Cpu, a: &Args) -> Done {
    enter(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- SetVelocity. --------------------------------------------------------------------------------

/// `void RiderWipeoutState_SetVelocity(state, vel, ang)` (0x136de0; `cWipeoutMotion::throwRider`):
/// the quad at `ang` goes to the state's spin (`+0x30`), the quad at `vel` to the rider's
/// velocity. When the state word is set (launched) the rider's air predictor is primed with the
/// throw speed (`f12`) at the rider's position and velocity; otherwise the velocity loses its
/// part along the rider's ground normal, `vel -= up * dot(up, *vel)`. The pending flag (`+0x4`)
/// is cleared either way.
pub fn set_velocity(c: &mut Cpu, state: u32, vel: u32, ang: u32) -> R<()> {
    let spin = c.peek_at(&[ang], |c| rdq(c, ang));
    with_wipeout_motion(c, state, |s| s.rider_ang_velocity = floats(spin));
    let rider = vbase(c, state + WS_RIDER);
    let thrown = c.peek_at(&[vel], |c| rdq(c, vel));
    with_rider(c, rider, |r| r.velocity = floats(thrown));
    if read_wipeout_motion(c, state, |s| s.wipeout_motion_state) != 0 {
        let rider = vbase(c, state + WS_RIDER);
        c.f[12] = lit(c, LIT_THROW_SPEED).0;
        let predictor = read_rider(c, rider, |r| r.air_predictor);
        crate::airpredictor::call_air_predictor_prime(
            c,
            predictor,
            rider + R_POSITION,
            rider + R_VELOCITY,
            c.f[12],
        )?;
        with_wipeout_motion(c, state, |s| s.force_natural_air = 0);
    } else {
        let rider = vbase(c, state + WS_RIDER);
        let up = lanes(read_rider(c, rider, |r| r.ground_normal));
        let thrown = c.peek_at(&[vel], |c| rdq(c, vel));
        let along = vdot(up, thrown);
        let part = vscale(up, along);
        with_rider(c, rider, |r| {
            r.velocity = floats(vsub(lanes(r.velocity), part));
        });
        with_wipeout_motion(c, state, |s| s.force_natural_air = 0);
    }
    Ok(())
}

fn a_set_velocity(c: &mut Cpu) {
    adapt(c, e_set_velocity)
}

fn e_set_velocity(c: &mut Cpu, a: &Args) -> Done {
    set_velocity(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

// --- UpdateAir. ----------------------------------------------------------------------------------

/// `void RiderWipeoutState_UpdateAir(state)` (0x137750; `cWipeoutMotion::stepAirMotion`): one
/// airborne tick, `dt = time scale * (1/60)`. The air predictor advances by `dt` at the rider's
/// position and velocity. In a ballistic flight (mode 1 or 3) the rider is re-aimed along the
/// predicted path: `Rider_UpdateOrientation(rider, predictor + 0x20, predictor + 0x10, f12, f13)`
/// with `f12` the time scale over the time left (`clock - start`) when that is at least one tick
/// and the time scale times 60 when it is less, and `f13` the time scale times the turn rate.
/// The spin (`+0x30`) decays by `1 - 1.5 dt` and the rider's world matrix is rebuilt.
pub fn update_air(c: &mut Cpu, state: u32) -> R<()> {
    let tick = lit(c, LIT_TICK);
    let rider = vbase(c, state + WS_RIDER);
    let (rate, predictor) = read_rider(c, rider, |r| {
        (FpuF32::from_f32(r.time_scale), r.air_predictor)
    });
    let dt = rate * tick;
    crate::airpredictor::call_air_predictor_update(
        c,
        predictor,
        rider + R_POSITION,
        rider + R_VELOCITY,
        dt.0,
    )?;

    let rider = vbase(c, state + WS_RIDER);
    let predictor = read_rider(c, rider, |r| r.air_predictor);
    let mode = read_air_predictor(c, predictor, |a| a.sim_state);
    if mode == 1 || mode == 3 {
        let rider = vbase(c, state + WS_RIDER);
        let one_tick = lit(c, LIT_ONE_TICK);
        let predictor = read_rider(c, rider, |r| r.air_predictor);
        let (start, clock) = read_air_predictor(c, predictor, |a| {
            (
                FpuF32::from_f32(a.cur_air_time),
                FpuF32::from_f32(a.total_air_time),
            )
        });
        let left = clock - start;
        let rate = FpuF32::from_f32(read_rider(c, rider, |r| r.time_scale));
        let aim = if one_tick.le(left) {
            rate.div(left)
        } else {
            rate * lit(c, LIT_SIXTY)
        };
        c.f[12] = aim.0;
        let rate = FpuF32::from_f32(read_rider(c, rider, |r| r.time_scale));
        let turn = lit(c, LIT_TURN_RATE);
        c.f[13] = (rate * turn).0;
        let predictor = read_rider(c, rider, |r| r.air_predictor);
        crate::rider_14::call_rider_update_orientation(
            c,
            rider,
            predictor + 0x20,
            predictor + 0x10,
            c.f[12],
            c.f[13],
        )?;
    }

    // `spin *= 1 - 1.5 dt`.
    let decay = FpuF32::ONE - dt * FpuF32(0x3fc0_0000);
    with_wipeout_motion(c, state, |s| {
        s.rider_ang_velocity = floats(vscale(lanes(s.rider_ang_velocity), vu(decay)));
    });
    let rider = vbase(c, state + WS_RIDER);
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;
    Ok(())
}

fn a_update_air(c: &mut Cpu) {
    adapt(c, e_update_air)
}

fn e_update_air(c: &mut Cpu, a: &Args) -> Done {
    update_air(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- SaveState. ----------------------------------------------------------------------------------

/// `void RiderWipeoutState_SaveState(this, iface)` (0x138ad8; `writeToReplayFrame`):
/// `iface->v01(this, 0x40)`: slot 1 (at `+0x8`) of the interface's vtable, `{ short delta; short;
/// fn }`, called with the interface moved by the delta, the state and the size of its saved
/// record. `iface` is also left in `a3`, as the old body leaves it.
pub fn save_state(c: &mut Cpu, this: u32, iface: u32) -> R<()> {
    let vt = rd32(c, iface);
    let delta = c.lh(vt.wrapping_add(0x8)) as u32;
    let f = rd32(c, vt.wrapping_add(0xc));
    gcall(c, f, [iface.wrapping_add(delta), this, 0x40, iface])?;
    Ok(())
}

fn a_save_state(c: &mut Cpu) {
    adapt(c, e_save_state)
}

fn e_save_state(c: &mut Cpu, a: &Args) -> Done {
    save_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- PostUpdateRootPose. -------------------------------------------------------------------------

/// `void RiderWipeoutState_PostUpdateRootPose(state)` (0x137138;
/// `cWipeoutMotion::resolveThrownBoard`): while the rider's root pose override is active, the
/// board is collided with the world. `BuildBoardSpheres` runs, a hull query is built from the
/// state's sphere tree and its box corners are copied to the state's box words (`+0x50`,
/// `+0x60`), then the world's collision grid is asked for the closest contact. With no contact
/// (depth < 0) only the hull is destroyed. On a contact at `depth` the board, the sphere tree
/// and the box are pushed out by `normal * 1.1 * depth`. A hard hit (`-normal . vel >= 555.6`) or
/// a steep one (`normal.z < 0.8`) bounces: the velocity gains `normal * (v + max(v / 2, 27.8))`
/// with `v = -normal . vel`, the hit object's owner (vtable slot at `+0x158`/`+0x15c`) is told
/// with the impulse scaled by the timer rate and a constant, the angular velocity is damped, and
/// when it is slower than the limit it gets a random spin (a random direction from a random
/// pitch and yaw, times a random 45 to 180 degrees in radians). Otherwise the owner is told with
/// the velocity scaled by the timer rate and a constant and the velocity and angular velocity
/// become the zero vector. The hull is destroyed at the end.
///
/// Lent guest memory holds the hit record (`+0x0`, its normal at `+0x10`, its instance at
/// `+0x50`) and the hull query (`+0x80`, box corners at `+0xa0`, `+0xb0`); the push vector, the
/// force handed to the owner and each sine/cosine pair are lent for their call alone.
pub fn post_update_root_pose(c: &mut Cpu, state: u32) -> R<()> {
    let rider = vbase(c, state + WS_RIDER);
    if read_rider(c, rider, |r| r.use_root_pose_override) == 0 {
        return Ok(());
    }
    lend(c, TB_LENT, |c, buf| thrown_board(c, state, buf))
}

const TB_HIT: u32 = 0x0;
const TB_QUERY: u32 = 0x80;
const TB_LENT: u32 = 0x3c0;

fn thrown_board(c: &mut Cpu, state: u32, buf: u32) -> R<()> {
    let hit = buf + TB_HIT;
    let query = buf + TB_QUERY;
    c.lend_at(&[state], |c| {
        crate::wipeoutmotion::call_build_board_spheres(c, state)
    })?;
    let tree = rd32(c, state + WS_TREE);
    ssx3_game_intersect::riderspheretree_3::call_coll_hull_ctor(c, query, tree, 1)?;
    copyq(c, query + Q_BOX_B, state + WS_BOX_A);
    copyq(c, query + Q_BOX_A, state + WS_BOX_B);
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, gp.wrapping_sub(GP_APP));
    let game = rd32(c, app + APP_GAME);
    let nash = c.read_object::<GameModule, _>(game, |g| g.nash);
    ssx3_game_intersect::worldsphtree_10::call_nash_find_closest_contact(c, nash, query, hit, 0)?;
    let depth = FpuF32(c.f[0]);
    if depth.lt(FpuF32::ZERO) {
        ssx3_game_intersect::riderspheretree_3::call_coll_hull_dtor(c, query, 2)?;
        return Ok(());
    }

    // The push out: `normal * 1.1 * depth`.
    let k = lit(c, LIT_PUSH);
    let normal = rdq(c, hit + HIT_INORM);
    let push = vscale(vscale(normal, vu(k)), vu(depth));
    let rider = vbase(c, state + WS_RIDER);
    with_rider(c, rider, |r| {
        r.root_pose_override_pos = floats(vadd(lanes(r.root_pose_override_pos), push));
    });
    let tree = rd32(c, state + WS_TREE);
    // The translation reads the push through a pointer; the box corners take it as it is after.
    let push = lend(c, 0x10, |c, at| {
        wrq(c, at, push);
        ssx3_game_intersect::riderspheretree_7::call_rider_sphere_tree_translate(c, tree, at)?;
        Ok::<_, Unwound>(rdq(c, at))
    })?;
    for at in [WS_BOX_A, WS_BOX_B] {
        let corner = rdq(c, state + at);
        wrq(c, state + at, vadd(corner, push));
    }

    // `v = -normal . vel`.
    let normal = rdq(c, hit + HIT_INORM);
    let against = vscale(normal, vu(FpuF32(0xbf80_0000)));
    let vel = read_wipeout_motion(c, state, |s| lanes(s.board_velocity));
    let v = fp(vdot(against, vel));
    let hard = lit(c, LIT_HARD).le(v);
    let bounce = hard || {
        let nz = rdf(c, hit + HIT_INORM + 8);
        let steep = lit(c, LIT_STEEP);
        nz.lt(steep)
    };

    if bounce {
        bounce_board(c, state, hit, v)?;
    } else {
        // Come to rest: the owner feels the velocity, both velocities become zero.
        let inst = rd32(c, hit + HIT_INST);
        if inst != 0 {
            let vel = read_wipeout_motion(c, state, |s| lanes(s.board_velocity));
            tell_owner(c, hit, inst, vel, LIT_REST_FORCE)?;
        }
        let zero = rdq(c, T4VECT_ZERO);
        with_wipeout_motion(c, state, |s| {
            s.board_velocity = floats(zero);
            s.board_ang_velocity = floats(zero);
        });
    }
    ssx3_game_intersect::riderspheretree_3::call_coll_hull_dtor(c, query, 2)?;
    Ok(())
}

/// `hit.instance->owner->force(hit, src * (timer rate * k))`: the vtable slot at `+0x158` (the
/// `this` delta) and `+0x15c` (the method), the vector lent and handed on by pointer, the owner's
/// vtable left in `a3`. Nothing happens when the instance has no owner.
fn tell_owner(c: &mut Cpu, hit: u32, inst: u32, src: V4, k_off: u32) -> R<()> {
    let owner = rd32(c, inst + 0xc);
    if owner == 0 {
        return Ok(());
    }
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, gp.wrapping_sub(GP_APP));
    let vt = rd32(c, owner + 0xc);
    let hz = FpuF32::from_i32(rd32(c, app + APP_TIMER_HZ) as i32);
    let k = lit(c, k_off);
    let delta = c.lh(vt.wrapping_add(0x158)) as u32;
    let scale = hz * k;
    let f = rd32(c, vt.wrapping_add(0x15c));
    lend(c, 0x10, |c, dst| {
        wrq(c, dst, vscale(src, vu(scale)));
        gcall(c, f, [owner.wrapping_add(delta), hit, dst, vt])
    })?;
    Ok(())
}

/// The bounce (`v` is the speed into the surface, `hit` the lent hit record).
fn bounce_board(c: &mut Cpu, state: u32, hit: u32, v: FpuF32) -> R<()> {
    // `vel += normal * (v + max(v / 2, k))`.
    let mut k = v * FpuF32(0x3f00_0000);
    let floor = lit(c, LIT_MIN_BOUNCE);
    if k.lt(floor) {
        k = floor;
    }
    let along = v + k;
    let normal = rdq(c, hit + HIT_INORM);
    let impulse = vscale(normal, vu(along));
    with_wipeout_motion(c, state, |s| {
        s.board_velocity = floats(vadd(lanes(s.board_velocity), impulse));
    });
    let inst = rd32(c, hit + HIT_INST);
    if inst != 0 {
        tell_owner(c, hit, inst, impulse, LIT_BOUNCE_FORCE)?;
    }

    // The spin is damped, and re-randomised when it is slower than the limit.
    let damp = lit(c, LIT_SPIN_DAMP);
    with_wipeout_motion(c, state, |s| {
        s.board_ang_velocity = floats(vscale(lanes(s.board_ang_velocity), vu(damp)));
    });
    let limit = lit(c, LIT_SPIN_LIMIT);
    let spin = read_wipeout_motion(c, state, |s| lanes(s.board_ang_velocity));
    let len = fp(VuF32::sqrt(vdot(spin, spin)));
    if !len.lt(limit) {
        return Ok(());
    }
    c.f[12] = lit(c, LIT_PITCH_LO).0;
    let arg4 = lit(c, LIT_PITCH_HI).0;
    ssx3_game_bx::bxrandom::call_rand_float_range(c, c.f[12], arg4)?;
    let pitch = FpuF32(c.f[0]);
    c.f[13] = lit(c, LIT_YAW_HI).0;
    let arg3 = lit(c, LIT_YAW_LO).0;
    ssx3_game_bx::bxrandom::call_rand_float_range(c, arg3, c.f[13])?;
    let yaw = FpuF32(c.f[0]);
    let sin_cos = |c: &mut Cpu, angle: FpuF32| -> R<(FpuF32, FpuF32)> {
        c.f[12] = angle.0;
        lend(c, 0x10, |c, sc| {
            gcall(c, SIN_COS, [sc, sc + 4])?;
            Ok((rdf(c, sc), rdf(c, sc + 4)))
        })
    };
    let (sin_pitch, cos_pitch) = sin_cos(c, pitch)?;
    let (sin_yaw, cos_yaw) = sin_cos(c, yaw)?;
    ssx3_game_bx::bxrandom::call_rand_float_range(c, 0x4234_0000, 0x4334_0000)?;
    let deg = FpuF32(c.f[0]);
    let x = cos_pitch * sin_yaw;
    let y = cos_pitch * cos_yaw;
    let radians = deg * lit(c, LIT_DEG_TO_RAD);
    let dir = [vu(x), vu(y), vu(sin_pitch), VuF32::ZERO];
    let add = vscale(dir, vu(radians));
    with_wipeout_motion(c, state, |s| {
        s.board_ang_velocity = floats(vadd(lanes(s.board_ang_velocity), add));
    });
    Ok(())
}

fn a_post_update_root_pose(c: &mut Cpu) {
    adapt(c, e_post_update_root_pose)
}

fn e_post_update_root_pose(c: &mut Cpu, a: &Args) -> Done {
    post_update_root_pose(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// RiderWipeoutState_SetVelocity called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_velocity(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00136de0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_velocity)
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
        let r = set_velocity(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0013_7750, a_update_air, "RiderWipeoutState_UpdateAir"),
    (0x0013_8ad8, a_save_state, "RiderWipeoutState_SaveState"),
    (0x0013_6c40, a_enter, "RiderWipeoutState_Enter"),
    (0x0013_6de0, a_set_velocity, "RiderWipeoutState_SetVelocity"),
    (
        0x0013_7138,
        a_post_update_root_pose,
        "RiderWipeoutState_PostUpdateRootPose",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::difftest::Portable as _;

    /// The wipeout part's words the fixtures write raw.
    const WS_LAUNCHED: u32 = 0x0;
    const WS_VEL: u32 = 0x10;
    const WS_ANG_VEL: u32 = 0x20;
    const WS_SPIN: u32 = 0x30;

    const R_ROOT_POS: u32 = 0x130;
    const SEEDS: u32 = 200;
    /// The gate word of the fakes (the real bodies run when it is off).
    const GATE: u32 = DATA + 0x6610;
    const MAGIC: u32 = 0x5e07_0061;

    /// The fixture area.
    const FIX: u32 = DATA + 0x1_0000;
    /// What the fakes record (arguments read through pointers): a counter and 0x60-byte entries.
    const SINK_N: u32 = FIX;
    const SINK: u32 = FIX + 0x40;
    const SINK_STRIDE: u32 = 0x60;
    /// Where the wrappers store `v0`.
    const RESULT: u32 = FIX + 0x10;
    /// The script of the fakes: the depth the world query answers.
    const CFG_DEPTH: u32 = FIX + 0x1100;
    /// The wipeout state, rider, predictor, the memory the allocator answers, an existing tree.
    const STATE: u32 = FIX + 0x2000;
    const RIDER: u32 = FIX + 0x3000;
    const PRED: u32 = FIX + 0x4000;
    /// The air predictor's clock (`total_air_time`), flight start (`cur_air_time`) and mode.
    const AP_CLOCK: u32 = 0x98;
    const AP_START: u32 = 0xa0;
    const AP_MODE: u32 = 0xac;
    const TREE_MEM: u32 = FIX + 0x4400;
    const TREE_OLD: u32 = FIX + 0x4500;
    /// The application object, its game, the hit record the world query writes, the box corners
    /// the hull constructor writes, the hit instance, its owner and the owner's vtable.
    const APP: u32 = FIX + 0x4600;
    const GAME: u32 = FIX + 0x4700;
    const HIT_SRC: u32 = FIX + 0x5000;
    const BOX_SRC: u32 = FIX + 0x5100;
    const INST: u32 = FIX + 0x5200;
    const OWNER: u32 = FIX + 0x5300;
    const VT_OWNER: u32 = FIX + 0x5400;
    /// The `SetVelocity` arguments and the replay interface.
    const VEL_ARG: u32 = FIX + 0x5800;
    const ANG_ARG: u32 = FIX + 0x5810;
    const IFACE: u32 = FIX + 0x5900;

    /// Guest functions with an override slot, used as the targets of virtual calls.
    const SLOT_FORCE: u32 = 0x0015_d050;
    const SLOT_SAVE: u32 = 0x0016_2458;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn args(c: &mut Cpu, list: &[u32]) {
        for (i, v) in list.iter().enumerate() {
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

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            pickf(
                r,
                &[
                    0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 0.25, 3.5, 300.0, 0.0078125, 127.0,
                ],
            )
        }
    }

    fn rq(c: &mut Cpu, r: &mut Rng, at: u32) {
        let v = [rf(r), rf(r), rf(r), rf(r)];
        put_vec(c, at, v);
    }

    /// A quad of moderate values: lanes within `range`.
    fn mq(c: &mut Cpu, r: &mut Rng, at: u32, range: f32) {
        let v = [r.f32(range), r.f32(range), r.f32(range), r.f32(range)];
        put_vec(c, at, v);
    }

    fn put_lit(c: &mut Cpu, off: u32, v: u32) {
        put32(c, GAME_GP - off, v);
    }

    fn delta(r: &mut Rng) -> u32 {
        (r.next_u32() as i16 as i32 & !3) as u32
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0060 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
                // Odd seeds: the state's `_vb$6cRider` word is a live typed word with wrong
                // bytes behind it (after every raw write), so a raw read of it fails the test.
                if seed % 2 == 1 {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(
                        c,
                        STATE + WS_RIDER,
                    );
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn quad(c: &mut Cpu, at: u32) -> [u32; 4] {
        let q = c.bus.read128(at);
        [
            q as u32,
            (q >> 32) as u32,
            (q >> 64) as u32,
            (q >> 96) as u32,
        ]
    }

    /// Record words in the next sink entry.
    fn sink(c: &mut Cpu, words: &[u32]) {
        let n = c.bus.read32(SINK_N);
        let at = SINK + SINK_STRIDE * n;
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(at + 4 * i as u32, *w);
        }
        c.bus.write32(SINK_N, n + 1);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// The low word of a register.
    fn reg(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// A pointer into the stack window as one token: the two sides lay their stack buffers out
    /// differently.
    fn tok(p: u32) -> u32 {
        let sp = crate::difftest::SP;
        if (sp - 0x4000..sp).contains(&p) {
            0x5ac
        } else {
            p
        }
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
            }
        };
    }

    gated_fakes! {
        fake_air_update s00 OVERRIDE_00113648 f_00113648__generated |c| {
            let (p, pos, vel) = (reg(c, A0), reg(c, A1), reg(c, A2));
            let dt = c.f[12];
            let q = quad(c, pos);
            let v = quad(c, vel);
            sink(c, &[p, pos, vel, dt, q[0], q[1], q[2], q[3], v[0], v[1], v[2], v[3]]);
            answer(c, 0)
        };
        fake_prime s00 OVERRIDE_001135B8 f_001135b8__generated |c| {
            let (p, pos, vel) = (reg(c, A0), reg(c, A1), reg(c, A2));
            let speed = c.f[12];
            let q = quad(c, pos);
            let v = quad(c, vel);
            sink(c, &[p, pos, vel, speed, q[0], q[1], q[2], q[3], v[0], v[1], v[2], v[3]]);
            answer(c, 0)
        };
        fake_orient s00 OVERRIDE_00121AA0 f_00121aa0__generated |c| {
            let regs = [reg(c, A0), reg(c, A1), reg(c, A2), c.f[12], c.f[13]];
            sink(c, &regs);
            answer(c, 0)
        };
        fake_matrix s00 OVERRIDE_0011E098 f_0011e098__generated |c| {
            let a0 = reg(c, A0);
            sink(c, &[a0]);
            answer(c, 0)
        };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let regs = [reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3)];
            sink(c, &regs);
            answer(c, TREE_MEM)
        };
        fake_tree_ctor s10 OVERRIDE_00329910 f_00329910__generated |c| {
            let a0 = reg(c, A0);
            sink(c, &[a0]);
            answer(c, a0.wrapping_add(0x10))
        };
        fake_spheres s01 OVERRIDE_00137550 f_00137550__generated |c| {
            let a0 = reg(c, A0);
            sink(c, &[a0]);
            answer(c, 0)
        };
        fake_hull_ctor s11 OVERRIDE_0032F650 f_0032f650__generated |c| {
            let (query, tree, flag) = (reg(c, A0), reg(c, A1), reg(c, A2));
            sink(c, &[tok(query), tree, flag]);
            for i in 0..8u32 {
                let w = c.bus.read32(BOX_SRC + 4 * i);
                c.bus.write32(query + Q_BOX_A + 4 * i, w);
            }
            answer(c, 0)
        };
        fake_hull_dtor s11 OVERRIDE_0032F708 f_0032f708__generated |c| {
            let (query, flags) = (reg(c, A0), reg(c, A1));
            sink(c, &[tok(query), flags]);
            answer(c, 0)
        };
        fake_nash s11 OVERRIDE_00336850 f_00336850__generated |c| {
            let regs = [reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3)];
            sink(c, &regs.map(tok));
            let hit = regs[2];
            for i in 0..0x20u32 {
                let w = c.bus.read32(HIT_SRC + 4 * i);
                c.bus.write32(hit + 4 * i, w);
            }
            let depth = c.bus.read32(CFG_DEPTH);
            answer_f(c, depth)
        };
        fake_translate s10 OVERRIDE_00329B40 f_00329b40__generated |c| {
            let (tree, off) = (reg(c, A0), reg(c, A1));
            let v = quad(c, off);
            sink(c, &[tree, tok(off), v[0], v[1], v[2], v[3]]);
            answer(c, 0)
        };
        fake_rand s10 OVERRIDE_00317830 f_00317830__generated |c| {
            let (lo, hi) = (c.f[12], c.f[13]);
            sink(c, &[lo, hi]);
            let v = f32::from_bits(lo) + 0.375 * (f32::from_bits(hi) - f32::from_bits(lo));
            answer_f(c, v.to_bits())
        };
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (ps, pc) = (reg(c, A0), reg(c, A1));
            let angle = c.f[12];
            sink(c, &[tok(ps), tok(pc), angle]);
            let a = f32::from_bits(angle);
            c.bus.write32(ps, a.psin().to_bits());
            c.bus.write32(pc, a.pcos().to_bits());
            answer(c, 0)
        };
        fake_slot_force s01 OVERRIDE_0015D050 f_0015d050__generated |c| {
            let regs = [reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3)];
            let v = quad(c, regs[2]);
            let r = regs.map(tok);
            sink(c, &[r[0], r[1], r[2], r[3], v[0], v[1], v[2], v[3]]);
            answer(c, 0)
        };
        fake_slot_save s01 OVERRIDE_00162458 f_00162458__generated |c| {
            let regs = [reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3)];
            sink(c, &regs);
            answer(c, 0x4321)
        };
    }

    fn typed_save(c: &mut Cpu) {
        a_save_state(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(RESULT, v);
    }

    /// A range for the board's velocity: slow or fast.
    fn speed_range(r: &mut Rng) -> f32 {
        if r.next_u32() % 2 == 0 { 100.0 } else { 1500.0 }
    }

    /// The world: the state, the rider, the predictor, the application chain and the literals
    /// every function here reads.
    fn world(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        put32(c, SINK_N, 0);
        fill(c, r, STATE, 0x40);
        fill(c, r, RIDER, 0x2c0);
        fill(c, r, PRED, 0x40);
        put32(c, STATE + WS_RIDER, RIDER);
        let tree = pick(r, &[0, TREE_OLD, TREE_OLD]);
        put32(c, STATE + WS_TREE, tree);
        let flag = pick(r, &[0, 1, 3]);
        put32(c, STATE + WS_LAUNCHED, flag);
        let range = speed_range(r);
        mq(c, r, STATE + WS_VEL, range);
        mq(c, r, STATE + WS_ANG_VEL, 4.0);
        mq(c, r, STATE + WS_SPIN, 4.0);

        let on = pick(r, &[0, 1, 0x1234, 1, 1]);
        put32(c, RIDER + R_ROOT_OVERRIDE, on);
        let rate = pickf(r, &[1.0, 0.5, 2.0, 0.0]);
        let rate = if r.next_u32() % 6 == 0 { rf(r) } else { rate };
        put32(c, RIDER + R_TIME_SCALE, rate);
        mq(c, r, RIDER + R_POSITION, 200.0);
        mq(c, r, RIDER + R_ROOT_POS, 200.0);
        mq(c, r, RIDER + R_VELOCITY, 100.0);
        if r.next_u32() % 3 == 0 {
            rq(c, r, RIDER + R_VELOCITY);
        }
        mq(c, r, RIDER + R_GROUND_NORMAL, 1.0);
        if r.next_u32() % 3 == 0 {
            rq(c, r, RIDER + R_GROUND_NORMAL);
        }
        put32(c, RIDER + R_AIR_PREDICTOR, PRED);

        // The predictor: the flight mode and the two clocks.
        let mode = pick(r, &[0, 1, 2, 3, 4, 1, 3]);
        put32(c, PRED + AP_MODE, mode);
        let clock = pickf(r, &[0.0, 0.01, 0.05, 1.0, 2.5]);
        let clock = if r.next_u32() % 8 == 0 { rf(r) } else { clock };
        put32(c, PRED + AP_CLOCK, clock);
        let start = pickf(r, &[0.0, 0.01, 0.04, 0.5, 2.5]);
        put32(c, PRED + AP_START, start);

        // The application chain, the owner chain.
        put32(c, GAME_GP - GP_APP, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_NASH, 0x0090_0040);
        let hz = pick(r, &[60, 30, 120, 0xffff_fff0, 1]);
        put32(c, APP + APP_TIMER_HZ, hz);
        fill(c, r, INST, 0x10);
        fill(c, r, OWNER, 0x10);
        fill(c, r, VT_OWNER, 0x80);
        let node = pick(r, &[0, OWNER, OWNER, OWNER]);
        put32(c, INST + 0xc, node);
        put32(c, OWNER + 0xc, VT_OWNER);
        let d = delta(r);
        c.bus.write16(VT_OWNER + 0x158, d as u16);
        put32(c, VT_OWNER + 0x15c, SLOT_FORCE);

        // The literals (the game's values, now and then something else).
        let tick = pickf(r, &[0.016666668, 0.5, 0.0, 1.0]);
        put_lit(c, LIT_TICK, tick);
        let one = pickf(r, &[0.016666668, 0.1, 0.0, 0.5]);
        put_lit(c, LIT_ONE_TICK, one);
        let sixty = pickf(r, &[60.0, 2.0]);
        put_lit(c, LIT_SIXTY, sixty);
        let turn = pickf(r, &[3.0, 0.5, -1.0]);
        put_lit(c, LIT_TURN_RATE, turn);
        let throw = pickf(r, &[3333.3335, 100.0, 0.0]);
        put_lit(c, LIT_THROW_SPEED, throw);
        let launch = pickf(r, &[3333.3335, 50.0, -2.0]);
        put_lit(c, LIT_LAUNCH_SPEED, launch);
        let push = pickf(r, &[1.1, 2.0, -1.0]);
        put_lit(c, LIT_PUSH, push);
        let hard = pickf(r, &[555.5555, 0.0, 100.0, 5000.0]);
        put_lit(c, LIT_HARD, hard);
        let steep = pickf(r, &[0.8, 0.0, 1.5, -0.5]);
        put_lit(c, LIT_STEEP, steep);
        let min = pickf(r, &[27.77778, 0.0, 400.0]);
        put_lit(c, LIT_MIN_BOUNCE, min);
        let force = pickf(r, &[-0.05, 0.5, 0.0]);
        put_lit(c, LIT_BOUNCE_FORCE, force);
        let damp = pickf(r, &[0.85, 0.0, 1.0, 2.0]);
        put_lit(c, LIT_SPIN_DAMP, damp);
        let limit = pickf(r, &[12.566371, 0.0, 1000.0, 3.0]);
        put_lit(c, LIT_SPIN_LIMIT, limit);
        put_lit(c, LIT_PITCH_LO, (-1.5707964f32).to_bits());
        put_lit(c, LIT_PITCH_HI, 1.5707964f32.to_bits());
        put_lit(c, LIT_YAW_LO, (-3.1415927f32).to_bits());
        put_lit(c, LIT_YAW_HI, 3.1415927f32.to_bits());
        let rad = pickf(r, &[0.017453292, 1.0, 0.0]);
        put_lit(c, LIT_DEG_TO_RAD, rad);
        let rest = pickf(r, &[0.05, 2.0, 0.0]);
        put_lit(c, LIT_REST_FORCE, rest);
        // The zero vector (the real one is zero; anything shows that the address is read).
        rq(c, r, T4VECT_ZERO);
        let depth = if r.next_u32() % 6 == 0 {
            rf(r)
        } else {
            pickf(r, &[-1.0, 0.0, 0.5, 3.0, 1.5, -0.0001])
        };
        put32(c, CFG_DEPTH, depth);
    }

    // --- Enter. ------------------------------------------------------------------------------

    /// No tree yet (the allocator and the constructor run) and an existing one; launched
    /// (the predictor is primed) and not (the velocity loses its part along the ground normal,
    /// random normals and velocities including edge values).
    #[test]
    fn enter_boundary() {
        run(a_enter, 0x0013_6c40, SEEDS, &|c, r, _| {
            world(c, r);
            let launched = pick(r, &[0, 1, 2, 0]);
            args(c, &[STATE, launched]);
        });
    }

    // --- SetVelocity. ------------------------------------------------------------------------

    /// The state word set (the predictor is primed) and clear (the thrown velocity loses its part
    /// along the ground normal); random quads, with edge values now and then.
    #[test]
    fn set_velocity_boundary() {
        run(a_set_velocity, 0x0013_6de0, SEEDS, &|c, r, _| {
            world(c, r);
            mq(c, r, VEL_ARG, 300.0);
            if r.next_u32() % 4 == 0 {
                rq(c, r, VEL_ARG);
            }
            mq(c, r, ANG_ARG, 10.0);
            args(c, &[STATE, VEL_ARG, ANG_ARG]);
        });
    }

    // --- UpdateAir. --------------------------------------------------------------------------

    /// Every flight mode (the re-aim only in 1 and 3), a time left under and over one tick
    /// (the multiply by 60 and the divide, including a zero time), zero and ordinary time scales
    /// and ticks, random spins.
    #[test]
    fn update_air_boundary() {
        run(a_update_air, 0x0013_7750, SEEDS * 2, &|c, r, _| {
            world(c, r);
            if r.next_u32() % 5 == 0 {
                rq(c, r, STATE + WS_SPIN);
            }
            args(c, &[STATE]);
        });
    }

    // --- SaveState. --------------------------------------------------------------------------

    /// The interface's vtable slot with a random `this` delta; the call's arguments and `v0`.
    #[test]
    fn save_state_boundary() {
        run(typed_save, 0x0013_8ad8, SEEDS, &|c, r, _| {
            world(c, r);
            put32(c, IFACE, VT_OWNER);
            let d = delta(r);
            c.bus.write16(VT_OWNER + 0x8, d as u16);
            put32(c, VT_OWNER + 0xc, SLOT_SAVE);
            args(c, &[STATE, IFACE]);
        });
    }

    // --- PostUpdateRootPose. -----------------------------------------------------------------

    /// The override flag off (nothing happens); no contact (depth below zero: the hull only);
    /// contacts that bounce hard (the velocity against the normal over the limit), bounce on a
    /// steep surface (normal z under the limit) and come to rest (a flat surface, a slow board);
    /// a hit with and without an instance and an owner (the owner's force, scaled by the timer
    /// rate), the bounce floor reached and not, the spin kept (fast) and re-randomised (slow,
    /// with the sine and cosine words and the three random draws); random normals and velocities.
    #[test]
    fn post_update_root_pose_boundary() {
        run(
            a_post_update_root_pose,
            0x0013_7138,
            SEEDS * 4,
            &|c, r, _| {
                world(c, r);
                // The hit record the world query writes: a normal (flat, steep, random) and an
                // instance.
                fill(c, r, HIT_SRC, 0x20);
                match r.next_u32() % 4 {
                    0 => put_vec(c, HIT_SRC + HIT_INORM, [0, 0, 0x3f80_0000, 0]),
                    1 => put_vec(c, HIT_SRC + HIT_INORM, [0x3f35_04f3, 0, 0x3f35_04f3, 0]),
                    2 => put_vec(c, HIT_SRC + HIT_INORM, [0x3e99_999a, 0, 0x3f7a_e148, 0]),
                    _ => mq(c, r, HIT_SRC + HIT_INORM, 1.0),
                }
                let inst = pick(r, &[0, INST, INST, INST]);
                put32(c, HIT_SRC + HIT_INST, inst);
                // The hull's box corners.
                mq(c, r, BOX_SRC, 100.0);
                mq(c, r, BOX_SRC + 0x10, 100.0);
                // A slower or faster angular velocity (the spin limit).
                if r.next_u32() % 2 == 0 {
                    mq(c, r, STATE + WS_ANG_VEL, 40.0);
                }
                if r.next_u32() % 4 == 0 {
                    rq(c, r, STATE + WS_VEL);
                }
                args(c, &[STATE]);
            },
        );
    }
}
