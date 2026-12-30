//! `src/ai/motion/wipeoutmotion.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-wipeoutmotion-1`): the wiped-out rider's motion (`RiderWipeoutState`): the root
//! pose override, the tumbling root pose, the board's sphere tree, the ground ray and the
//! resolution of the rider in the air against the world.
//!
//! The wipeout state and the intersection records stay in guest RAM where the register-level
//! code still reads them, through the named offsets below (the field names of the C++ where there
//! are some). The rider's fields go through the typed rider (`read_rider`, `with_rider`). Calls into code that is still register-level (the world queries,
//! the air predictor, the rider's collision helpers, the virtual methods of the rider and of hit
//! objects) are `gcall`s by address, so the call logs match the old bodies'; the float argument
//! `f12` is set where the old body set it and left alone elsewhere. The sphere tree update is
//! `rider_sphere_tree_set_spheres_value` (the bone's position by value). The state's rider is
//! its virtual-base pointer (`vbase`). `EnableRootPoseOverride` and `CastGroundRay` have value
//! cores for typed callers (`enable_root_pose_override_value`, `cast_ground_ray_along`). The records a register-level callee fills or reads
//! (the query objects, the two intersection records, the vectors handed on by pointer) are lent
//! guest memory (`scratch::lend`); a vector handed to one call is lent for that call alone.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order, the VU0 macro code
//! (vector add, subtract, scale by a register, the four-lane dot product, the cross product and
//! the quaternion product) through [`VuF32`] lane by lane in the old instruction order. The
//! vector scratch of the old bodies (the stack copies between two VU0 operations) is a Rust value.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames and saved registers, VU0 register and accumulator leftovers, FCC leftovers, the stale
//! argument registers of the old bodies that the callees ignore and the scratch values left in
//! registers.

use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::skel_bone;
#[cfg(test)]
use ssx3_game_base::abi::arg;
#[cfg(test)]
use ssx3_game_base::abi::ret;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{
    WIPEOUT_CONTROL, read_wipeout_motion, with_wipeout_control, with_wipeout_motion,
};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;
use ssx3_game_intersect::riderspheretree::rider_sphere_tree_set_spheres_value;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
pub type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `RiderWipeoutState_CastGroundRay(state, hit, dir)`: the ground ray (this file); the float
/// result (`f0`) is the depth of the hit.
pub const CAST_GROUND_RAY: u32 = 0x0013_8960;
/// `cRiderSphereTree_Update(tree, count, points, radii, &bone->pos (t0), scale (f12))`: called
/// through its value core; the tests drop the old body's call.
#[cfg(test)]
const SPHERE_TREE_UPDATE: u32 = 0x0032_9a90;
/// `CollSegment_ctor(segment, from, to, state)`, `f12` the radius.
pub const SEGMENT_CTOR: u32 = 0x0032_e100;
/// `CollHull_ctor(query, sphere tree, !isHuman)` and `CollHull_dtor(query, flags)`.
pub const HULL_CTOR: u32 = 0x0032_f650;
pub const HULL_DTOR: u32 = 0x0032_f708;
/// `cOverlapList_terrainIntersect1(overlap list, query, hit, hint)`: the depth in `f0`.
pub const TERRAIN_INTERSECT: u32 = 0x0033_42d0;
/// `cAirPredictor_land(predictor, position, velocity)` (`AirPredictor_ClearAirTime`).
pub const AIR_LAND: u32 = 0x0011_3998;
/// `cAirPredictor_startLaunchIntoAir(predictor, position, velocity, f12 gravity)`.
pub const AIR_LAUNCH: u32 = 0x0011_35b8;
/// `cRiderHandler_recordSprayBurst(handler, hit, normal, surface type, f12 speed)`.
pub const SPRAY_BURST: u32 = 0x0011_1aa0;
/// `cRider_moveFromCollision(rider, vector)` (`Rider_Translate`).
pub const MOVE_FROM_COLLISION: u32 = 0x0010_6538;
/// `cRider_updateBoundBox(rider, flag)`, `cRider_checkObjectCollisions(rider, flag)`,
/// `cRider_checkOpponentCollisions(rider)`.
pub const UPDATE_BOUND_BOX: u32 = 0x0011_e150;
pub const CHECK_OBJECT_COLLISIONS: u32 = 0x0010_5398;
pub const CHECK_OPPONENT_COLLISIONS: u32 = 0x0010_7888;

// --- Guest data. -------------------------------------------------------------------------------

/// The four board-sphere radii (the `.rodata` quad `D_00458220`).
pub const RADII_SRC: u32 = 0x0045_8220;

/// The wipeout state (`WipeoutMotion`): the ground/air state word (`+0x0`, 0 on the ground), the
/// tumble velocity (`+0x10`) and angular velocity (`+0x20`) quads, the rider (`+0x40`) and its
/// sphere tree (`+0x44`; the last two are not named fields).
pub const WS_STATE: u32 = 0x0;
pub const WS_VEL: u32 = 0x10;
pub const WS_ANG_VEL: u32 = 0x20;
pub const WS_RIDER: u32 = 0x40;
pub const WS_TREE: u32 = 0x44;

/// The rider: position (`+0x110`), the root pose override (position `+0x130`, quaternion
/// `+0x140`, active flag `+0x150`), velocity (`+0x1e0`), the surface flags of the ground hit
/// (`+0x2d4`), the time scale (`+0x300`), the ground normal (`+0x370`), the ground velocity
/// (`+0x3d0`), the hit object's id (`+0x430`), the surface type (`+0x438`), the height over the
/// snow (`+0x454`), the ground contact point (`+0x460`), the probe whose vtable slot at `+0x40`
/// answers `isHuman` (`+0x6c0`), the handler (`+0x77c`), the animation model (`+0x780`), the air
/// predictor (`+0x788`), the overlap list (`+0x860`) with its ground and wall hints (`+0x864`,
/// `+0x868`), the board bone's index (`+0x8a4`), the sphere tree (`+0xaa0`) and the two floats
/// the ground ray copies from the hit (`+0xaac`, `+0xab0`).
pub const R_POSITION: u32 = 0x110;
pub const R_ROOT_POS: u32 = 0x130;
pub const R_ROOT_QUAT: u32 = 0x140;
pub const R_ROOT_OVERRIDE: u32 = 0x150;
pub const R_VELOCITY: u32 = 0x1e0;
pub const R_SURFACE_FLAGS: u32 = 0x2d4;
pub const R_TIME_SCALE: u32 = 0x300;
pub const R_GROUND_NORMAL: u32 = 0x370;
pub const R_GROUND_VELOCITY: u32 = 0x3d0;
pub const R_HIT_OBJECT_ID: u32 = 0x430;
pub const R_SURFACE_TYPE: u32 = 0x438;
pub const R_SNOW_OFFSET: u32 = 0x454;
pub const R_GROUND_POINT: u32 = 0x460;
pub const R_HUMAN_PROBE: u32 = 0x6c0;
pub const R_HANDLER: u32 = 0x77c;
pub const R_MODEL: u32 = 0x780;
pub const R_AIR_PREDICTOR: u32 = 0x788;
pub const R_OVERLAP_LIST: u32 = 0x860;
pub const R_GROUND_HINT: u32 = 0x864;
pub const R_WALL_HINT: u32 = 0x868;
pub const R_BOARD_BONE: u32 = 0x8a4;
pub const R_SPHERE_TREE: u32 = 0xaa0;
pub const R_HIT_FLOAT_A: u32 = 0xaac;
pub const R_HIT_FLOAT_B: u32 = 0xab0;

/// The animation model: the bone array (`+0x2c`, 0x20 bytes a bone: position quad, rotation
/// quaternion at `+0x10`) and the scale (`+0x140`).
#[cfg(test)]
pub const MODEL_BONES: u32 = ssx3_game_animation::animmodel::MODEL_BONES;
#[cfg(test)]
pub const MODEL_SCALE: u32 = 0x140;
pub const BONE_ROTATION: u32 = 0x10;

/// The intersection record (`tIntersectInfo`): contact point, normal, velocity (quads), the
/// surface type (`+0x4c`), the hit instance (`+0x50`), the hit surface record (`+0x54`) and the
/// two floats at `+0x6c`, `+0x70`.
pub const HIT_IPOS: u32 = 0x0;
pub const HIT_INORM: u32 = 0x10;
pub const HIT_IVEL: u32 = 0x20;
pub const HIT_STYPE: u32 = 0x4c;
pub const HIT_INST: u32 = 0x50;
pub const HIT_SURFACE: u32 = 0x54;
pub const HIT_FLOAT_A: u32 = 0x6c;
pub const HIT_FLOAT_B: u32 = 0x70;

/// `.lit4` constants at `gp - off`.
pub const LIT_TICK: u32 = 0x72b8;
pub const LIT_DRAG: u32 = 0x72b4;
pub const LIT_MAX_SPEED: u32 = 0x72b0;
pub const LIT_GROUND_MIN: u32 = 0x7268;
pub const LIT_PUSH: u32 = 0x7264;
pub const LIT_NORMAL_DOT: u32 = 0x7260;
pub const LIT_LAUNCH_GRAVITY: u32 = 0x725c;
pub const LIT_RAY_RADIUS: u32 = 0x721c;
/// The global the application object is at (`gp - 0x848`); its timer rate is at `+0x10`.
pub const GP_APP: u32 = 0x848;
pub const APP_TIMER_HZ: u32 = 0x10;

/// The tumble's gravity: `0xc4e10000` (-1804.0).
pub const TUMBLE_GRAVITY: u32 = 0xc4e1_0000;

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

pub fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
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

/// The state's tumble velocity quad.
fn tumble_vel(c: &mut Cpu, state: u32) -> V4 {
    lanes(read_wipeout_motion(c, state, |m| m.board_velocity))
}

fn set_tumble_vel(c: &mut Cpu, state: u32, v: V4) {
    with_wipeout_motion(c, state, |m| m.board_velocity = floats(v));
}

/// The state's tumble angular velocity quad.
fn tumble_ang(c: &mut Cpu, state: u32) -> V4 {
    lanes(read_wipeout_motion(c, state, |m| m.board_ang_velocity))
}

fn set_tumble_ang(c: &mut Cpu, state: u32, v: V4) {
    with_wipeout_motion(c, state, |m| m.board_ang_velocity = floats(v));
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

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`; `w` is left out): the cross product `a x b`.
pub fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// Finish a function that made calls: the caller's return address back (nothing if a callee
/// unwound). `v0` is left as the last callee set it, as the old bodies leave it.
pub fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done_void`], for a float result (`f0`).
pub fn done_float(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EnableRootPoseOverride. ---------------------------------------------------------------------

/// `void RiderWipeoutState_EnableRootPoseOverride(state, pose, offset, root)` (0x136d40): the
/// rider's root pose override is set from `root` (position at `+0`, rotation at `+0x10`) and
/// marked active; `offset` goes to the state at `+0x20` and `pose` (the tumble velocity) at
/// `+0x10`. While the state word is 0 (on the ground) the part of the new velocity along the
/// rider's ground normal is taken off it: `vel -= normal * dot(normal, pose)`.
pub fn enable_root_pose_override(c: &mut Cpu, state: u32, pose: u32, offset: u32, root: u32) {
    // `pose` is usually the rider's own velocity, and the callee sets the rider's override
    // fields itself: the whole rider is lent.
    c.lend_whole(&[pose, offset, root], |c| {
        enable_override(c, state, Override::At { pose, offset, root })
    })
}

/// The value core of [`enable_root_pose_override`] for typed callers: the tumble velocity
/// `vel`, the angular velocity `ang` and the root pose (`root_pos`, `root_rot`) by value (no
/// lent words, no exposed bone).
pub fn enable_root_pose_override_value(
    c: &mut Cpu,
    state: u32,
    vel: V4,
    ang: V4,
    root_pos: V4,
    root_rot: V4,
) {
    enable_override(
        c,
        state,
        Override::Value {
            vel,
            ang,
            root_pos,
            root_rot,
        },
    )
}

/// Where the override's quads come from: the entry's pointers (read in the old order, `pose`
/// twice), or values.
#[derive(Clone, Copy)]
enum Override {
    At {
        pose: u32,
        offset: u32,
        root: u32,
    },
    Value {
        vel: V4,
        ang: V4,
        root_pos: V4,
        root_rot: V4,
    },
}

impl Override {
    fn root_pos(self, c: &mut Cpu) -> V4 {
        match self {
            Self::At { root, .. } => rdq(c, root),
            Self::Value { root_pos, .. } => root_pos,
        }
    }

    fn root_rot(self, c: &mut Cpu) -> V4 {
        match self {
            Self::At { root, .. } => rdq(c, root + 0x10),
            Self::Value { root_rot, .. } => root_rot,
        }
    }

    fn ang(self, c: &mut Cpu) -> V4 {
        match self {
            Self::At { offset, .. } => rdq(c, offset),
            Self::Value { ang, .. } => ang,
        }
    }

    fn vel(self, c: &mut Cpu) -> V4 {
        match self {
            Self::At { pose, .. } => rdq(c, pose),
            Self::Value { vel, .. } => vel,
        }
    }
}

fn enable_override(c: &mut Cpu, state: u32, src: Override) {
    let rider = vbase(c, state + WS_RIDER);
    let pos = src.root_pos(c);
    with_rider(c, rider, |r| r.root_pose_override_pos = floats(pos));
    let quat = src.root_rot(c);
    with_rider(c, rider, |r| r.root_pose_override_rot = floats(quat));
    with_rider(c, rider, |r| r.use_root_pose_override = 1);
    let ground = read_wipeout_motion(c, state, |m| m.wipeout_motion_state);
    let ang = src.ang(c);
    set_tumble_ang(c, state, ang);
    let vel = src.vel(c);
    set_tumble_vel(c, state, vel);
    if ground == 0 {
        let normal = lanes(read_rider(c, rider, |r| r.ground_normal));
        let pose_q = src.vel(c);
        let along = vdot(normal, pose_q);
        let normal = lanes(read_rider(c, rider, |r| r.ground_normal));
        let part = vscale(normal, along);
        let vel = tumble_vel(c, state);
        set_tumble_vel(c, state, vsub(vel, part));
    }
}

fn a_enable_root_pose_override(c: &mut Cpu) {
    adapt(c, e_enable_root_pose_override)
}

fn e_enable_root_pose_override(c: &mut Cpu, a: &Args) -> Done {
    enable_root_pose_override(c, a.w(0), a.w(1), a.w(2), a.w(3));
    Ok(Out::VOID)
}

// --- Exit. ---------------------------------------------------------------------------------------

/// `void RiderWipeoutState_Exit(state)` (0x136f28): nothing to tear down.
pub fn exit(_c: &mut Cpu, _state: u32) {}

fn a_exit(c: &mut Cpu) {
    adapt(c, e_exit)
}

fn e_exit(c: &mut Cpu, a: &Args) -> Done {
    exit(c, a.w(0));
    Ok(Out::VOID)
}

// --- LoadState. ----------------------------------------------------------------------------------

/// `void RiderWipeoutState_LoadState(this, iface)` (0x138b10): `iface->v02(this, 0x40)`: slot 2
/// (at `+0x10`) of the interface's vtable, `{ short delta; short; fn }`, called with the
/// interface moved by the delta, the state and the size of its saved record. `iface` is also
/// left in `a3`, as the old body leaves it.
pub fn load_state(c: &mut Cpu, this: u32, iface: u32) -> R<()> {
    let vt = rd32(c, iface);
    let delta = c.lh(vt.wrapping_add(0x10)) as u32;
    let f = rd32(c, vt.wrapping_add(0x14));
    gcall(c, f, [iface.wrapping_add(delta), this, 0x40, iface])?;
    Ok(())
}

fn a_load_state(c: &mut Cpu) {
    adapt(c, e_load_state)
}

fn e_load_state(c: &mut Cpu, a: &Args) -> Done {
    load_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- UpdateRootPose. -----------------------------------------------------------------------------

/// `void RiderWipeoutState_UpdateRootPose(state)` (0x136f30): integrates the tumbling rider's
/// root while the override is active (`dt = rate * tick`): the root position moves by
/// `vel * dt`; the velocity gains `(vx * drag, vy * drag, gravity, 0) * dt` and is scaled back
/// to the top speed when it is faster; the angular velocity is scaled by `1 - dt / 2`; the root
/// quaternion gains its derivative from the angular velocity (`dq = (w * q.w + w x q, -w . q) *
/// 1/2`, times `dt`) and is normalised with the VU's `rsqrt`.
pub fn update_root_pose(c: &mut Cpu, state: u32) {
    let rider = vbase(c, state + WS_RIDER);
    if read_rider(c, rider, |r| r.use_root_pose_override) == 0 {
        return;
    }
    let rate = FpuF32::from_f32(read_rider(c, rider, |r| r.time_scale));
    let tick = lit(c, LIT_TICK);
    let drag = lit(c, LIT_DRAG);
    let dt = rate * tick;
    let vel = tumble_vel(c, state);
    let step = vscale(vel, vu(dt));
    let max_speed = lit(c, LIT_MAX_SPEED);
    let rider = vbase(c, state + WS_RIDER);
    let pos = lanes(read_rider(c, rider, |r| r.root_pose_override_pos));
    let moved = floats(vadd(pos, step));
    with_rider(c, rider, |r| r.root_pose_override_pos = moved);

    // The velocity: drag on the horizontal lanes, gravity, then the top speed.
    let (vx, vy) = read_wipeout_motion(c, state, |m| {
        (
            FpuF32::from_f32(m.board_velocity[0]) * drag,
            FpuF32::from_f32(m.board_velocity[1]) * drag,
        )
    });
    let accel = [vu(vx), vu(vy), VuF32(TUMBLE_GRAVITY), VuF32::ZERO];
    let gain = vscale(accel, vu(dt));
    let vel = tumble_vel(c, state);
    set_tumble_vel(c, state, vadd(vel, gain));
    let vel = tumble_vel(c, state);
    let speed = fp(VuF32::sqrt(vdot(vel, vel)));
    if max_speed.lt(speed) {
        let k = max_speed.div(speed);
        let vel = tumble_vel(c, state);
        set_tumble_vel(c, state, vscale(vel, vu(k)));
    }

    // The angular velocity decays by `1 - dt / 2`.
    let half = FpuF32(0x3f00_0000);
    let decay = FpuF32::ONE - dt * half;
    let ang = tumble_ang(c, state);
    set_tumble_ang(c, state, vscale(ang, vu(decay)));

    // The quaternion derivative.
    let rider = vbase(c, state + WS_RIDER);
    let q = lanes(read_rider(c, rider, |r| r.root_pose_override_rot));
    let w = tumble_ang(c, state);
    let h = VuF32(0x3f00_0000);
    let minus_half = VuF32::msub(VuF32::ZERO, VuF32::ONE, h);
    let prod = [q[0] * w[0], q[1] * w[1], q[2] * w[2]];
    let scaled = [w[0] * q[3], w[1] * q[3], w[2] * q[3]];
    let cross = vcross(w, q);
    let acc = minus_half * prod[0];
    let acc = VuF32::madd(acc, minus_half, prod[1]);
    let dw = VuF32::madd(acc, minus_half, prod[2]);
    let lane = |i: usize| VuF32::madd(scaled[i] * h, cross[i], h);
    let dq = vscale([lane(0), lane(1), lane(2), dw], vu(dt));
    let rider = vbase(c, state + WS_RIDER);
    with_rider(c, rider, |r| {
        for (i, d) in dq.iter().enumerate() {
            r.root_pose_override_rot[i] =
                (FpuF32::from_f32(r.root_pose_override_rot[i]) + fp(*d)).to_f32();
        }
    });

    // Renormalise.
    let rider = vbase(c, state + WS_RIDER);
    let q = lanes(read_rider(c, rider, |r| r.root_pose_override_rot));
    let inv = VuF32::rsqrt(VuF32::ONE, vdot(q, q));
    let unit = floats(vscale(q, inv));
    with_rider(c, rider, |r| r.root_pose_override_rot = unit);
}

fn a_update_root_pose(c: &mut Cpu) {
    adapt(c, e_update_root_pose)
}

fn e_update_root_pose(c: &mut Cpu, a: &Args) -> Done {
    update_root_pose(c, a.w(0));
    Ok(Out::VOID)
}

// --- BuildBoardSpheres. --------------------------------------------------------------------------

/// `void RiderWipeoutState_BuildBoardSpheres(state)` (0x137550): four collision spheres along
/// the board bone's long axis (`+70`, `+30`, `-30`, `-70` times the model scale from the bone's
/// position), handed to `SetSpheres`' value core with the four radii (`D_00458220`), the bone's
/// position as the tree's centre (by value) and the model scale times `90` as its radius.
///
/// The axis is the first column of the bone's rotation quaternion `(q0, q1, q2, q3)`: `(1 - 2
/// (q1^2 + q2^2), 2 (q0 q1 + q3 q2), 2 (q0 q2 - q3 q1), 0)`, FPU arithmetic in the old order.
/// The points and the radii the value core reads through pointers are lent guest memory (points
/// at `+0`, radii at `+0x40`).
pub fn build_board_spheres(c: &mut Cpu, state: u32) -> R<()> {
    const POINTS: u32 = 0;
    const RADII: u32 = 0x40;
    let rider = vbase(c, state + WS_RIDER);
    // The radii: two unaligned doubleword copies in the old body (the source is aligned).
    let lo = c.ld(RADII_SRC);
    let hi = c.ld(RADII_SRC + 8);
    let (model, index) = read_rider(c, rider, |r| (r.anim_model, r.bone_board_child as u32));
    let scale = FpuF32::from_f32(read_model(c, model, |m| m.scale[0]));

    let Some(rec) = skel_bone(c, model, index) else {
        (c.hooks.fatal)(
            c,
            0x0013_7550,
            "RiderWipeoutState_BuildBoardSpheres: skeleton array missing or bone past its block",
        );
        return Ok(());
    };
    let q0 = FpuF32(rec[4]);
    let q1 = FpuF32(rec[5]);
    let q2 = FpuF32(rec[6]);
    let q3 = FpuF32(rec[7]);
    let s11 = q1 * q1;
    let s22 = q2 * q2;
    let s02 = q0 * q2;
    let s31 = q3 * q1;
    let sum = s11 + s22;
    let s01 = q0 * q1;
    let s32 = q3 * q2;
    let z = s02 - s31;
    let sum = sum + sum;
    let y = s01 + s32;
    let z = z + z;
    let x = FpuF32::ONE - sum;
    let y = y + y;
    let axis = [vu(x), vu(y), vu(z), VuF32::ZERO];
    let scaled = vscale(axis, vu(scale));

    // +70, +30, -30, -70 along the scaled axis.
    let far = VuF32(0x428c_0000);
    let near = VuF32(0x41f0_0000);
    let points = [(far, false), (near, false), (near, true), (far, true)].map(|(len, minus)| {
        let offset = vscale(scaled, len);
        let at = [VuF32(rec[0]), VuF32(rec[1]), VuF32(rec[2]), VuF32(rec[3])];
        if minus {
            vsub(at, offset)
        } else {
            vadd(at, offset)
        }
    });

    let rider = vbase(c, state + WS_RIDER);
    let model = read_rider(c, rider, |r| r.anim_model);
    let ninety = FpuF32(0x42b4_0000);
    let radius_scale = FpuF32::from_f32(read_model(c, model, |m| m.scale[0])) * ninety;
    let tree = rd32(c, state + WS_TREE);
    // The tree's centre is the bone's position, by value (no exposed bone, no `t0`).
    let center = [0, 1, 2, 3].map(|i| f32::from_bits(rec[i]));
    lend(c, 0x50, |c, buf| {
        c.sd(buf + RADII, lo);
        c.sd(buf + RADII + 8, hi);
        for (i, p) in points.into_iter().enumerate() {
            wrq(c, buf + POINTS + 0x10 * i as u32, p);
        }
        rider_sphere_tree_set_spheres_value(
            c,
            tree,
            4,
            buf + POINTS,
            buf + RADII,
            center,
            radius_scale,
        );
    });
    Ok(())
}

fn a_build_board_spheres(c: &mut Cpu) {
    adapt(c, e_build_board_spheres)
}

fn e_build_board_spheres(c: &mut Cpu, a: &Args) -> Done {
    build_board_spheres(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- CastGroundRay. ------------------------------------------------------------------------------

/// `float RiderWipeoutState_CastGroundRay(state, hit, dir)` (0x138960; `cWipeoutMotion::
/// intersectGround`): casts a segment from `200 * dir` behind the rider's position to `200 *
/// dir` ahead of it (`CollSegment_ctor`, radius `gp - 0x721c`, state 2) against the rider's
/// overlap list and ground hint, filling `hit`. When something was hit (the depth is not
/// negative) the rider keeps the hit surface's id (`+0x430`; -1 if there is none), the two
/// floats of the hit (`+0xaac`, `+0xab0`) and the surface's flags (`+0x2d4`); when the hit has
/// an instance whose owner has a vtable slot at `+0x150`, that is called with the hit. The
/// result is the depth either way (`f0`).
///
/// The segment object and its two end points are lent guest memory (object at `+0`, from
/// `+0xb0`, to `+0xd0`) for the segment's constructor and the terrain query.
pub fn cast_ground_ray(c: &mut Cpu, state: u32, hit: u32, dir: u32) -> R<FpuF32> {
    ground_ray(c, state, hit, Dir::At(dir))
}

/// The value core of [`cast_ground_ray`] for typed callers: the direction by value (the rider's
/// ground normal read typed, no window into the rider).
pub fn cast_ground_ray_along(c: &mut Cpu, state: u32, hit: u32, dir: V4) -> R<FpuF32> {
    ground_ray(c, state, hit, Dir::Value(dir))
}

/// The ray's direction: a caller's pointer (read twice, as the old body does), or a value.
#[derive(Clone, Copy)]
enum Dir {
    At(u32),
    Value(V4),
}

impl Dir {
    fn read(self, c: &mut Cpu) -> V4 {
        match self {
            Self::At(dir) => c.peek_at(&[dir], |c| rdq(c, dir)),
            Self::Value(v) => v,
        }
    }
}

fn ground_ray(c: &mut Cpu, state: u32, hit: u32, dir: Dir) -> R<FpuF32> {
    const FROM: u32 = 0xb0;
    const TO: u32 = 0xd0;
    let rider = vbase(c, state + WS_RIDER);
    let reach = vu(FpuF32(0x4348_0000));
    let d = dir.read(c);
    let pos = lanes(read_rider(c, rider, |r| r.position));
    let from = vsub(pos, vscale(d, reach));
    let d = dir.read(c);
    let pos = lanes(read_rider(c, rider, |r| r.position));
    let to = vadd(pos, vscale(d, reach));
    lend(c, 0xe0, |c, buf| {
        wrq(c, buf + FROM, from);
        wrq(c, buf + TO, to);
        let arg2 = lit(c, LIT_RAY_RADIUS).0;
        ssx3_game_intersect::riderspheretree_3::call_coll_segment_ctor(
            c,
            buf,
            buf + FROM,
            buf + TO,
            2,
            arg2,
        )?;
        let rider = vbase(c, state + WS_RIDER);
        let (world, hint) = read_rider(c, rider, |r| (r.overlap_list, r.line_hint));
        ssx3_game_intersect::worldsphtree_8::call_overlap_list_find_closest_contact(
            c, world, buf, hit, hint,
        )?;
        Ok::<_, Unwound>(rider)
    })?;
    let depth = FpuF32(c.f[0]);
    if !FpuF32::ZERO.le(depth) {
        return Ok(depth);
    }

    // The hit's surface (the rider's writes cannot reach the hit or the state's rider word).
    let surface = rd32(c, hit + HIT_SURFACE);
    if surface != 0 {
        let id = rd32(c, surface + 0x150);
        with_rider(c, rider, |r| r.ground_poly_id = id);
        let v = rd32(c, hit + HIT_FLOAT_A);
        with_rider(c, rider, |r| r.patch_uv[0] = f32::from_bits(v));
        let v = rd32(c, hit + HIT_FLOAT_B);
        with_rider(c, rider, |r| r.patch_uv[1] = f32::from_bits(v));
        let surface = rd32(c, hit + HIT_SURFACE);
        let flags = c.lhu(surface + 0xa) as u16;
        with_rider(c, rider, |r| r.surface_flags = flags);
    } else {
        with_rider(c, rider, |r| r.ground_poly_id = 0xffff_ffff);
    }

    let inst = rd32(c, hit + HIT_INST);
    if inst == 0 {
        return Ok(depth);
    }
    let owner = rd32(c, inst + 0xc);
    if owner == 0 {
        return Ok(depth);
    }
    let vt = rd32(c, owner + 0xc);
    let delta = c.lh(vt.wrapping_add(0x150)) as u32;
    let f = rd32(c, vt.wrapping_add(0x154));
    gcall(c, f, [owner.wrapping_add(delta), hit, owner])?;
    Ok(depth)
}

fn a_cast_ground_ray(c: &mut Cpu) {
    adapt(c, e_cast_ground_ray)
}

fn e_cast_ground_ray(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(cast_ground_ray(c, a.w(0), a.w(1), a.w(2))?))
}

// --- PostUpdateAir. ------------------------------------------------------------------------------

/// `void RiderWipeoutState_PostUpdateAir(state)` (0x137860; `cWipeoutMotion::resolveAirMotion`):
/// resolves the wiped-out rider in the air against the world. A `CollHull` query is built from
/// the rider's sphere tree (low detail for a computer rider) and intersected with the rider's
/// overlap list; on a hit (depth >= 0) the ground below is cast for (`CastGroundRay`, along the
/// hit normal). When the ground is solid enough (`>= gp - 0x7268`), the rider is not moving away
/// from it and is within 10 of it, the rider lands: the air predictor lands, the impact effect
/// is recorded, the handler's impact flag and velocity, the ground velocity, normal, surface
/// type, contact point and the height over the snow are set, the velocity loses its part into
/// the ground (the force on the hit object, scaled by the timer rate, goes to its vtable slot at
/// `+0x158`/`+0x15c`), any penetration is pushed out and the state word becomes 0 (ground).
/// Otherwise the rider is pushed out by `1.1 * depth` along the hit normal, loses its velocity
/// into the wall unless the ground normal is almost the wall's, and the air predictor launches
/// it again. Always ends with the bound box, object and opponent collision checks and the
/// query's destructor.
///
/// Lent guest memory holds the wall hit (`+0x0`, its normal at `+0x10`), the query object
/// (`+0x80`) and the ground hit (`+0x3a0`); each vector handed on by pointer is lent for its call.
pub fn post_update_air(c: &mut Cpu, state: u32) -> R<()> {
    lend(c, PA_LENT, |c, buf| air_resolve(c, state, buf))
}

const PA_HIT_WALL: u32 = 0x0;
const PA_QUERY: u32 = 0x80;
const PA_HIT_GROUND: u32 = 0x3a0;
const PA_LENT: u32 = 0x420;

fn air_resolve(c: &mut Cpu, state: u32, buf: u32) -> R<()> {
    let wall = buf + PA_HIT_WALL;
    let query = buf + PA_QUERY;
    let rider = vbase(c, state + WS_RIDER);
    // `rider->isHuman()`: slot 0 of the probe's vtable at +0x40 (`{ delta; ; fn }`).
    let probe = rider + R_HUMAN_PROBE;
    let vt = rd32(c, probe);
    let delta = c.lh(vt.wrapping_add(0x40)) as u32;
    let f = rd32(c, vt.wrapping_add(0x44));
    let human = gcall(c, f, [probe.wrapping_add(delta), probe])?;
    let tree = read_rider(c, rider, |r| r.sphere_tree);
    ssx3_game_intersect::riderspheretree_3::call_coll_hull_ctor(c, query, tree, human ^ 1)?;

    let rider = vbase(c, state + WS_RIDER);
    let (world, hint) = read_rider(c, rider, |r| (r.overlap_list, r.wall_hint));
    ssx3_game_intersect::worldsphtree_8::call_overlap_list_find_closest_contact(
        c, world, query, wall, hint,
    )?;
    let depth = FpuF32(c.f[0]);
    if FpuF32::ZERO.le(depth) {
        air_contact(c, state, buf, depth)?;
    }

    let rider = vbase(c, state + WS_RIDER);
    gcall(c, UPDATE_BOUND_BOX, [rider, 0])?;
    let rider = vbase(c, state + WS_RIDER);
    crate::rider_3::call_rider_handle_wall_collision(c, rider, 0)?;
    let rider = vbase(c, state + WS_RIDER);
    crate::rider_4::call_rider_check_rider_collisions(c, rider)?;
    ssx3_game_intersect::riderspheretree_3::call_coll_hull_dtor(c, query, 2)?;
    Ok(())
}

/// The rider touched the world at `depth`: land it or push it out and launch it again.
fn air_contact(c: &mut Cpu, state: u32, buf: u32, depth: FpuF32) -> R<()> {
    let wall_normal = buf + PA_HIT_WALL + HIT_INORM;
    let ground = buf + PA_HIT_GROUND;
    let ground_normal = ground + HIT_INORM;
    call_cast_ground_ray(c, state, ground, wall_normal)?;
    let found = FpuF32(c.f[0]);
    let limit = lit(c, LIT_GROUND_MIN);
    let mut vn = FpuF32::ZERO;
    let mut height = FpuF32::ZERO;
    if limit.le(found) {
        let rider = vbase(c, state + WS_RIDER);
        let vel = lanes(read_rider(c, rider, |r| r.velocity));
        let n = rdq(c, ground_normal);
        vn = fp(vdot(vel, n));
        let pos = lanes(read_rider(c, rider, |r| r.position));
        let at = rdq(c, ground + HIT_IPOS);
        let diff = vsub(pos, at);
        let n = rdq(c, ground_normal);
        height = fp(vdot(diff, n));
    }
    let lands = limit.le(found) && vn.le(FpuF32::ZERO) && height.le(FpuF32(0x4120_0000));

    if lands {
        air_land(c, state, buf, vn)
    } else {
        air_relaunch(c, state, buf, depth, found)
    }
}

/// The landing: see [`post_update_air`].
fn air_land(c: &mut Cpu, state: u32, buf: u32, vn: FpuF32) -> R<()> {
    let ground = buf + PA_HIT_GROUND;
    let ground_normal = ground + HIT_INORM;
    let rider = vbase(c, state + WS_RIDER);
    let predictor = read_rider(c, rider, |r| r.air_predictor);
    crate::airpredictor::call_air_predictor_clear_air_time(c, predictor)?;
    let rider = vbase(c, state + WS_RIDER);
    let stype = rd32(c, ground + HIT_STYPE);
    let handler = read_rider(c, rider, |r| r.rider_handler);
    c.f[12] = vn.0;
    crate::computer_6::call_rider_base_trigger_dynamic_spray(
        c,
        handler,
        ground,
        ground_normal,
        stype,
    )?;

    let rider = vbase(c, state + WS_RIDER);
    let handler = read_rider(c, rider, |r| r.rider_handler);
    let vel = read_rider(c, rider, |r| r.velocity);
    with_wipeout_control(c, handler + WIPEOUT_CONTROL, |w| {
        w.is_new_impact = 1;
        w.latest_impact = vel;
    });
    let rider = vbase(c, state + WS_RIDER);
    let ivel = floats(rdq(c, ground + HIT_IVEL));
    with_rider(c, rider, |r| r.ground_velocity = ivel);
    let rider = vbase(c, state + WS_RIDER);
    let normal = floats(rdq(c, ground_normal));
    with_rider(c, rider, |r| r.ground_normal = normal);
    let rider = vbase(c, state + WS_RIDER);
    let stype = rd32(c, ground + HIT_STYPE);
    with_rider(c, rider, |r| r.surface_type = stype as i32);
    let rider = vbase(c, state + WS_RIDER);
    let ipos = floats(rdq(c, ground + HIT_IPOS));
    with_rider(c, rider, |r| r.ground_contact_point = ipos);
    let rider = vbase(c, state + WS_RIDER);
    let pos = lanes(read_rider(c, rider, |r| r.position));
    let at = rdq(c, ground + HIT_IPOS);
    let diff = vsub(pos, at);
    let rider = vbase(c, state + WS_RIDER);
    let n = lanes(read_rider(c, rider, |r| r.ground_normal));
    let snow = fp(vdot(diff, n)).to_f32();
    with_rider(c, rider, |r| r.snow_offset = snow);

    // The impulse: the ground normal times `-vn`, added to the velocity.
    let rider = vbase(c, state + WS_RIDER);
    let n = lanes(read_rider(c, rider, |r| r.ground_normal));
    let impulse = vscale(n, vu(-vn));
    let rider = vbase(c, state + WS_RIDER);
    let vel = lanes(read_rider(c, rider, |r| r.velocity));
    let sum = floats(vadd(vel, impulse));
    with_rider(c, rider, |r| r.velocity = sum);

    // The force on the hit object, scaled by the timer rate.
    let inst = rd32(c, ground + HIT_INST);
    if inst != 0 {
        let owner = rd32(c, inst + 0xc);
        if owner != 0 {
            let vt = rd32(c, owner + 0xc);
            let delta = c.lh(vt.wrapping_add(0x158)) as u32;
            let backwards = vscale(impulse, VuF32(0xbf80_0000));
            let gp = c.g[GP][0] as u32;
            let app = rd32(c, gp.wrapping_sub(GP_APP));
            let hz = FpuF32::from_i32(rd32(c, app + APP_TIMER_HZ) as i32);
            let force = vscale(backwards, vu(hz));
            let f = rd32(c, vt.wrapping_add(0x15c));
            lend(c, 0x10, |c, at| {
                wrq(c, at, force);
                gcall(c, f, [owner.wrapping_add(delta), ground, at, vt])
            })?;
        }
    }

    // Any penetration is pushed out.
    let rider = vbase(c, state + WS_RIDER);
    let pos = lanes(read_rider(c, rider, |r| r.position));
    let at = rdq(c, ground + HIT_IPOS);
    let diff = vsub(pos, at);
    let n = rdq(c, ground_normal);
    let pen = fp(vdot(diff, n));
    if pen.lt(FpuF32::ZERO) {
        let n = rdq(c, ground_normal);
        let out = vscale(n, vu(-pen));
        let rider = vbase(c, state + WS_RIDER);
        lend(c, 0x10, |c, at| {
            wrq(c, at, out);
            crate::rider_motion::call_translate(c, rider, at)
        })?;
    }
    with_wipeout_motion(c, state, |m| m.wipeout_motion_state = 0);
    Ok(())
}

/// No landing: push the rider out of the wall and launch it again.
fn air_relaunch(c: &mut Cpu, state: u32, buf: u32, depth: FpuF32, found: FpuF32) -> R<()> {
    let wall_normal = buf + PA_HIT_WALL + HIT_INORM;
    let ground_normal = buf + PA_HIT_GROUND + HIT_INORM;
    let k = lit(c, LIT_PUSH);
    let n = rdq(c, wall_normal);
    let push = vscale(vscale(n, vu(k)), vu(depth));
    let rider = vbase(c, state + WS_RIDER);
    lend(c, 0x10, |c, at| {
        wrq(c, at, push);
        crate::rider_motion::call_translate(c, rider, at)
    })?;

    // Lose the velocity into the wall unless the ground normal is almost the wall's.
    let zero = FpuF32::ZERO;
    let strip = if found.lt(zero) {
        true
    } else {
        let limit = lit(c, LIT_NORMAL_DOT);
        let nb = rdq(c, ground_normal);
        let na = rdq(c, wall_normal);
        fp(vdot(nb, na)).lt(limit)
    };
    if strip {
        let rider = vbase(c, state + WS_RIDER);
        let na = rdq(c, wall_normal);
        let vel = lanes(read_rider(c, rider, |r| r.velocity));
        let speed = fp(vdot(na, vel));
        if speed.lt(zero) {
            let part = vscale(na, vu(speed));
            let rider = vbase(c, state + WS_RIDER);
            let vel = lanes(read_rider(c, rider, |r| r.velocity));
            let rest = floats(vsub(vel, part));
            with_rider(c, rider, |r| r.velocity = rest);
        }
    }

    let rider = vbase(c, state + WS_RIDER);
    let predictor = read_rider(c, rider, |r| r.air_predictor);
    let arg1 = lit(c, LIT_LAUNCH_GRAVITY).0;
    crate::airpredictor::call_air_predictor_prime(
        c,
        predictor,
        rider + R_POSITION,
        rider + R_VELOCITY,
        arg1,
    )?;
    Ok(())
}

fn a_post_update_air(c: &mut Cpu) {
    adapt(c, e_post_update_air)
}

fn e_post_update_air(c: &mut Cpu, a: &Args) -> Done {
    post_update_air(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// RiderWipeoutState_CastGroundRay called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cast_ground_ray(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00138960;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cast_ground_ray)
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
        let r = cast_ground_ray(c, x0, x1, x2);
        done_float(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderWipeoutState_BuildBoardSpheres called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_build_board_spheres(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00137550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_build_board_spheres)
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
        let r = build_board_spheres(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_6d40,
        a_enable_root_pose_override,
        "RiderWipeoutState_EnableRootPoseOverride",
    ),
    (0x0013_6f28, a_exit, "RiderWipeoutState_Exit"),
    (0x0013_8b10, a_load_state, "RiderWipeoutState_LoadState"),
    (
        0x0013_6f30,
        a_update_root_pose,
        "RiderWipeoutState_UpdateRootPose",
    ),
    (
        0x0013_8960,
        a_cast_ground_ray,
        "RiderWipeoutState_CastGroundRay",
    ),
    (
        0x0013_7860,
        a_post_update_air,
        "RiderWipeoutState_PostUpdateAir",
    ),
    (
        0x0013_7550,
        a_build_board_spheres,
        "RiderWipeoutState_BuildBoardSpheres",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, fall_back_from, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_animation::animmodel::SkelPoses;

    const SEEDS: u32 = 200;
    /// The gate word of the fakes (the real bodies run when it is off).
    const GATE: u32 = DATA + 0x6050;
    const MAGIC: u32 = 0x5e07_0005;

    /// The fixture area.
    const FIX: u32 = DATA + 0x1_0000;
    /// What the fakes record (arguments read through pointers): a counter and 0x60-byte entries.
    const SINK_N: u32 = FIX;
    const SINK: u32 = FIX + 0x40;
    const SINK_STRIDE: u32 = 0x60;
    /// Where the wrappers store a result (`f0` or `v0`).
    const RESULT: u32 = FIX + 0x10;
    /// The script of the fakes: the answer of `isHuman`, the depth `terrainIntersect1` answers,
    /// the ground ray's answer, whether the terrain fake writes the wall hit's normal and
    /// whether the ground ray is faked.
    const CFG: u32 = FIX + 0x1100;
    const CFG_HUMAN: u32 = CFG;
    const CFG_DEPTH: u32 = CFG + 4;
    const CFG_GROUND: u32 = CFG + 8;
    const CFG_WRITE_WALL: u32 = CFG + 0x10;
    const CFG_FAKE_CAST: u32 = CFG + 0x14;
    /// The wipeout state, rider, model, bones, handler, air predictor.
    const STATE: u32 = FIX + 0x2000;
    const RIDER: u32 = FIX + 0x3000;
    const MODEL: u32 = FIX + 0x4000;
    const BONES: u32 = FIX + 0x4400;
    const HANDLER: u32 = FIX + 0x5000;
    const PREDICTOR: u32 = FIX + 0x5800;
    /// The probe's vtable, the application object, the landing hit's instance, its owner and the
    /// owner's vtable.
    const VT_PROBE: u32 = FIX + 0x6000;
    const APP: u32 = FIX + 0x6200;
    const INST: u32 = FIX + 0x6300;
    const OWNER: u32 = FIX + 0x6400;
    const VT_OWNER: u32 = FIX + 0x6500;
    /// The ground ray's hit and what hangs off it.
    const HIT: u32 = FIX + 0x7000;
    const SURFACE: u32 = FIX + 0x7100;
    const RAY_INST: u32 = FIX + 0x7400;
    const RAY_OWNER: u32 = FIX + 0x7480;
    const VT_RAY: u32 = FIX + 0x7500;
    /// The ground hit the faked ground ray writes, the wall normal the faked terrain query
    /// writes.
    const GROUND_SRC: u32 = FIX + 0x7800;
    const WALL_SRC: u32 = FIX + 0x7900;
    /// The `EnableRootPoseOverride` arguments, the ground ray's direction, a tree pointer.
    const POSE: u32 = FIX + 0x7a00;
    const OFFSET: u32 = FIX + 0x7a10;
    const ROOT: u32 = FIX + 0x7a20;
    const DIR: u32 = FIX + 0x7a60;
    const TREE: u32 = FIX + 0x7c00;

    /// Guest functions with an override slot, used as the targets of virtual calls.
    const SLOT_HUMAN: u32 = 0x0015_f680;
    const SLOT_FORCE: u32 = 0x0015_d050;
    const SLOT_LOAD: u32 = 0x0016_2458;
    const SLOT_RAY: u32 = 0x0015_e2a8;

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

    /// A quad of moderate values (a direction, a position): lanes within `range`.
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

    /// The old body's `SetSpheres` runs the real port (the tree it fills is compared); the typed
    /// body calls its value core, so the call itself is not compared.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == SPHERE_TREE_UPDATE {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`;
    /// on odd seeds the state's `_vb$6cRider` word is a live typed word with wrong bytes behind
    /// it (after every raw write).
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
                if seed % 2 == 1 {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(
                        c,
                        STATE + WS_RIDER,
                    );
                }
            },
            map,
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
        fake_segment s11 OVERRIDE_0032E100 f_0032e100__generated |c| {
            let (p1, p2, p3) = (reg(c, A1), reg(c, A2), reg(c, A3));
            let from = quad(c, p1);
            let to = quad(c, p2);
            let radius = c.f[12];
            sink(c, &[from[0], from[1], from[2], from[3], to[0], to[1], to[2], to[3], radius, p3]);
            answer(c, 0)
        };
        fake_terrain s11 OVERRIDE_003342D0 f_003342d0__generated |c| {
            if c.bus.read32(CFG_WRITE_WALL) != 0 {
                let q = c.bus.read128(WALL_SRC);
                let hit = reg(c, A2);
                c.bus.write128(hit + HIT_INORM, q);
            }
            let depth = c.bus.read32(CFG_DEPTH);
            answer_f(c, depth)
        };
        fake_cast s01 OVERRIDE_00138960 f_00138960__generated |c| {
            if c.bus.read32(CFG_FAKE_CAST) == 0 {
                return fall_back_from(c, fake_cast);
            }
            let hit = reg(c, A1);
            for i in 0..0x20u32 {
                let w = c.bus.read32(GROUND_SRC + 4 * i);
                c.bus.write32(hit + 4 * i, w);
            }
            let found = c.bus.read32(CFG_GROUND);
            answer_f(c, found)
        };
        fake_hull_ctor s11 OVERRIDE_0032F650 f_0032f650__generated |c| answer(c, 0);
        fake_hull_dtor s11 OVERRIDE_0032F708 f_0032f708__generated |c| answer(c, 0);
        fake_land s00 OVERRIDE_00113998 f_00113998__generated |c| answer(c, 0);
        fake_launch s00 OVERRIDE_001135B8 f_001135b8__generated |c| answer(c, 0);
        fake_spray s00 OVERRIDE_00111AA0 f_00111aa0__generated |c| answer(c, 0);
        fake_move s00 OVERRIDE_00106538 f_00106538__generated |c| {
            let at = reg(c, A1);
            let v = quad(c, at);
            sink(c, &v);
            answer(c, 0)
        };
        fake_bounds s00 OVERRIDE_0011E150 f_0011e150__generated |c| answer(c, 0);
        fake_walls s00 OVERRIDE_00105398 f_00105398__generated |c| answer(c, 0);
        fake_riders s00 OVERRIDE_00107888 f_00107888__generated |c| answer(c, 0);
        fake_slot_human s01 OVERRIDE_0015F680 f_0015f680__generated |c| {
            let v = c.bus.read32(CFG_HUMAN);
            answer(c, v)
        };
        fake_slot_force s01 OVERRIDE_0015D050 f_0015d050__generated |c| {
            let (this, force) = (reg(c, A0), reg(c, A2));
            let v = quad(c, force);
            sink(c, &[v[0], v[1], v[2], v[3], this]);
            answer(c, 0)
        };
        fake_slot_load s01 OVERRIDE_00162458 f_00162458__generated |c| {
            let regs = [reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3)];
            sink(c, &regs);
            answer(c, 0x4321)
        };
        fake_slot_ray s01 OVERRIDE_0015E2A8 f_0015e2a8__generated |c| {
            let regs = [reg(c, A0), tok(reg(c, A1)), reg(c, A2)];
            sink(c, &regs);
            answer(c, 0)
        };
    }

    fn typed_cast(c: &mut Cpu) {
        a_cast_ground_ray(c);
        let f = c.f[0];
        c.bus.write32(RESULT, f);
    }

    fn typed_load(c: &mut Cpu) {
        a_load_state(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(RESULT, v);
    }

    /// The world: the state, the rider, its model and bones, the handler, the predictor, the
    /// virtual-call fixtures and the literals every function here reads.
    fn world(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        put32(c, SINK_N, 0);
        fill(c, r, STATE, 0x40);
        fill(c, r, RIDER, 0x300);
        fill(c, r, MODEL, 0x80);
        fill(c, r, BONES, 0x40);
        c.note_block(BONES, 0x100);
        fill(c, r, HANDLER, 0x100);
        fill(c, r, PREDICTOR, 0x40);
        put32(c, STATE + WS_RIDER, RIDER);
        put32(c, STATE + WS_TREE, TREE);
        let st = pick(r, &[0, 1, 5]);
        put32(c, STATE + WS_STATE, st);
        mq(c, r, STATE + WS_VEL, 40.0);
        mq(c, r, STATE + WS_ANG_VEL, 4.0);

        let on = pick(r, &[0, 1, 0x1234]);
        put32(c, RIDER + R_ROOT_OVERRIDE, on);
        let rate = pickf(r, &[1.0, 0.5, 2.0, 0.0]);
        let rate = if r.next_u32() % 6 == 0 { rf(r) } else { rate };
        put32(c, RIDER + R_TIME_SCALE, rate);
        mq(c, r, RIDER + R_POSITION, 200.0);
        mq(c, r, RIDER + R_ROOT_POS, 200.0);
        mq(c, r, RIDER + R_ROOT_QUAT, 1.0);
        mq(c, r, RIDER + R_VELOCITY, 100.0);
        mq(c, r, RIDER + R_GROUND_NORMAL, 1.0);
        put32(c, RIDER + R_HUMAN_PROBE, VT_PROBE);
        put32(c, RIDER + R_HANDLER, HANDLER);
        put32(c, RIDER + R_MODEL, MODEL);
        put32(c, RIDER + R_AIR_PREDICTOR, PREDICTOR);
        let world = fakes::ptr(r) & !3;
        let hint_a = fakes::ptr(r) & !3;
        let hint_b = fakes::ptr(r) & !3;
        put32(c, RIDER + R_OVERLAP_LIST, world);
        put32(c, RIDER + R_GROUND_HINT, hint_a);
        put32(c, RIDER + R_WALL_HINT, hint_b);
        let bone = r.next_u32() % 8;
        put32(c, RIDER + R_BOARD_BONE, bone);
        put32(c, RIDER + R_SPHERE_TREE, TREE + 0x40);

        put32(c, MODEL + MODEL_BONES, BONES);
        let scale = pickf(r, &[1.0, 0.5, 2.0, 0.1]);
        let scale = if r.next_u32() % 6 == 0 { rf(r) } else { scale };
        put32(c, MODEL + MODEL_SCALE, scale);
        for i in 0..8u32 {
            mq(c, r, BONES + 0x20 * i, 100.0);
            if r.next_u32() % 5 == 0 {
                rq(c, r, BONES + 0x20 * i + BONE_ROTATION);
            } else {
                mq(c, r, BONES + 0x20 * i + BONE_ROTATION, 1.0);
            }
        }

        // The probe's `isHuman` slot, the application object, the landing hit's instance chain.
        put32(c, VT_PROBE + 0x44, SLOT_HUMAN);
        let d = delta(r);
        c.bus.write16(VT_PROBE + 0x40, d as u16);
        put32(c, GAME_GP - GP_APP, APP);
        let hz = pick(r, &[60, 30, 120, 0xffff_fff0, 1]);
        put32(c, APP + APP_TIMER_HZ, hz);
        fill(c, r, INST, 0x10);
        fill(c, r, OWNER, 0x10);
        fill(c, r, VT_OWNER, 0x80);
        let node = pick(r, &[0, OWNER, OWNER]);
        put32(c, INST + 0xc, node);
        put32(c, OWNER + 0xc, VT_OWNER);
        let d = delta(r);
        c.bus.write16(VT_OWNER + 0x158, d as u16);
        put32(c, VT_OWNER + 0x15c, SLOT_FORCE);

        // The literals.
        let tick = pickf(r, &[0.016666668, 0.5, 0.0, 1.0]);
        put_lit(c, LIT_TICK, tick);
        let drag = pickf(r, &[-0.2, 0.5, -3.0]);
        put_lit(c, LIT_DRAG, drag);
        let max = pickf(r, &[3333.33, 0.0, 10.0, 50000.0, 100.0]);
        put_lit(c, LIT_MAX_SPEED, max);
        let g = pickf(r, &[0.4, 0.0, 0.5, 1.0]);
        put_lit(c, LIT_GROUND_MIN, g);
        let push = pickf(r, &[1.1, 2.0, -1.0]);
        put_lit(c, LIT_PUSH, push);
        let nd = pickf(r, &[0.9, 0.0, 0.5, -0.5]);
        put_lit(c, LIT_NORMAL_DOT, nd);
        let launch = pickf(r, &[3333.3335, 100.0, 0.0]);
        put_lit(c, LIT_LAUNCH_GRAVITY, launch);
        let radius = pickf(r, &[5.0, 0.0, 12.5]);
        put_lit(c, LIT_RAY_RADIUS, radius);

        // The four radii.
        for i in 0..4u32 {
            let v = pickf(r, &[10.0, 25.0, 1.0, 0.5]);
            put32(c, RADII_SRC + 4 * i, v);
        }

        // The script of the fakes.
        let human = pick(r, &[0, 1, 2, 0x80]);
        put32(c, CFG_HUMAN, human);
        let depth = if r.next_u32() % 6 == 0 {
            rf(r)
        } else {
            pickf(r, &[-1.0, 0.0, 0.5, 3.0, 1.5, -0.0001])
        };
        put32(c, CFG_DEPTH, depth);
        let ground = pickf(r, &[-0.5, 0.0, 0.2, 0.39, 0.4, 0.7, 1.0]);
        put32(c, CFG_GROUND, ground);
        put32(c, CFG_WRITE_WALL, 0);
        put32(c, CFG_FAKE_CAST, 0);
    }

    // --- EnableRootPoseOverride. -------------------------------------------------------------

    fn override_fixture(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        world(c, r);
        rq(c, r, POSE);
        rq(c, r, OFFSET);
        rq(c, r, ROOT);
        rq(c, r, ROOT + 0x10);
        if r.next_u32() % 3 == 0 {
            rq(c, r, RIDER + R_GROUND_NORMAL);
        }
        args(c, &[STATE, POSE, OFFSET, ROOT]);
    }

    /// The state word zero (the ground normal is taken off the velocity) and not; random poses
    /// and ground normals (the lanes of the four-lane dot product).
    #[test]
    fn enable_root_pose_override_boundary() {
        run(
            a_enable_root_pose_override,
            0x0013_6d40,
            SEEDS,
            &override_fixture,
        );
    }

    /// The typed side of the value core's boundary: the four quads read here (nothing the core
    /// writes is one of them in the fixture) and handed to `enable_root_pose_override_value`.
    fn override_value(c: &mut Cpu) {
        let (state, pose, offset, root) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
        let (vel, ang) = (rdq(c, pose), rdq(c, offset));
        let (pos, rot) = (rdq(c, root), rdq(c, root + 0x10));
        enable_root_pose_override_value(c, state, vel, ang, pos, rot);
        ret(c);
    }

    /// The value core against the entry it was cut from, on the entry's scenes.
    #[test]
    fn enable_root_pose_override_value_boundary() {
        run(override_value, 0x0013_6d40, SEEDS, &override_fixture);
    }

    // --- Exit. -------------------------------------------------------------------------------

    /// Nothing to compare but the empty effect.
    #[test]
    fn exit_boundary() {
        run(a_exit, 0x0013_6f28, SEEDS / 4, &|c, r, _| {
            world(c, r);
            args(c, &[STATE]);
        });
    }

    // --- LoadState. --------------------------------------------------------------------------

    /// The interface's vtable slot with a random `this` delta; the call's arguments and `v0`.
    #[test]
    fn load_state_boundary() {
        run(typed_load, 0x0013_8b10, SEEDS, &|c, r, _| {
            world(c, r);
            let iface = INST;
            put32(c, iface, VT_OWNER);
            let d = delta(r);
            c.bus.write16(VT_OWNER + 0x10, d as u16);
            put32(c, VT_OWNER + 0x14, SLOT_LOAD);
            args(c, &[STATE, iface]);
        });
    }

    // --- UpdateRootPose. ---------------------------------------------------------------------

    /// The override flag off (nothing moves) and on; velocities under and over the top speed
    /// (the divide and the rescale), a zero tick and a zero rate (zero speed), random angular
    /// velocities and quaternions (including edge values, so the `rsqrt` of zero or a denormal
    /// is reached).
    #[test]
    fn update_root_pose_boundary() {
        run(a_update_root_pose, 0x0013_6f30, SEEDS, &|c, r, _| {
            world(c, r);
            if r.next_u32() % 2 == 0 {
                let big = [r.f32(5000.0), r.f32(5000.0), r.f32(5000.0), r.f32(5.0)];
                put_vec(c, STATE + WS_VEL, big);
            }
            if r.next_u32() % 5 == 0 {
                rq(c, r, STATE + WS_ANG_VEL);
            }
            if r.next_u32() % 5 == 0 {
                rq(c, r, RIDER + R_ROOT_QUAT);
            }
            if r.next_u32() % 9 == 0 {
                put_vec(c, RIDER + R_ROOT_QUAT, [0, 0, 0, 0]);
            }
            args(c, &[STATE]);
        });
    }

    // --- BuildBoardSpheres. ------------------------------------------------------------------

    /// The adapter as in the game: the skeleton is typed, and its guest bytes are out of date.
    fn build_with_typed_skeleton(c: &mut Cpu) {
        c.array::<SkelPoses>(BONES)
            .expect("the fixture's skeleton block");
        for at in (BONES..BONES + 0x100).step_by(4) {
            c.bus.write32(at, 0xdead_beef);
        }
        a_build_board_spheres(c);
    }

    /// All eight bones, random rotations (and now and then edge values), scales; the old body's
    /// `SetSpheres` is the real port, so the tree it fills (the points, radii, the bone's
    /// position as the centre and the radius) is compared.
    #[test]
    fn build_board_spheres_boundary() {
        run(build_with_typed_skeleton, 0x0013_7550, SEEDS, &|c, r, _| {
            world(c, r);
            args(c, &[STATE]);
        });
    }

    // --- CastGroundRay. ----------------------------------------------------------------------

    /// The depth negative (nothing else happens), zero and positive; the hit with and without a
    /// surface record, with and without an instance, with an owner or none and with an owner
    /// whose vtable slot is called; random directions.
    #[test]
    fn cast_ground_ray_boundary() {
        run(typed_cast, 0x0013_8960, SEEDS, &cast_fixture);
    }

    /// The typed side of the value core's boundary: the direction read here (a quadword, as the
    /// entry reads it; nothing the ray writes is the direction in the fixture) and handed to
    /// `cast_ground_ray_along` by value.
    fn cast_along(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let dir = rdq(c, arg(c, 2));
        let r = cast_ground_ray_along(c, arg(c, 0), arg(c, 1), dir);
        done_float(c, ra, r);
        let f = c.f[0];
        c.bus.write32(RESULT, f);
    }

    /// The value core against the entry it was cut from, on the entry's scenes.
    #[test]
    fn cast_ground_ray_along_boundary() {
        run(cast_along, 0x0013_8960, SEEDS, &cast_fixture);
    }

    fn cast_fixture(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        world(c, r);
        fill(c, r, HIT, 0x20);
        fill(c, r, SURFACE, 0x80);
        fill(c, r, RAY_INST, 0x10);
        fill(c, r, RAY_OWNER, 0x10);
        fill(c, r, VT_RAY, 0x80);
        let surface = pick(r, &[0, SURFACE, SURFACE]);
        put32(c, HIT + HIT_SURFACE, surface);
        let inst = pick(r, &[0, RAY_INST, RAY_INST, RAY_INST]);
        put32(c, HIT + HIT_INST, inst);
        let owner = pick(r, &[0, RAY_OWNER, RAY_OWNER]);
        put32(c, RAY_INST + 0xc, owner);
        put32(c, RAY_OWNER + 0xc, VT_RAY);
        let d = delta(r);
        c.bus.write16(VT_RAY + 0x150, d as u16);
        put32(c, VT_RAY + 0x154, SLOT_RAY);
        mq(c, r, DIR, 1.0);
        args(c, &[STATE, HIT, DIR]);
    }

    // --- PostUpdateAir. ----------------------------------------------------------------------

    /// The hull query: a human and a computer rider; no hit (depth below zero: only the tail
    /// calls), hits that land (ground solid enough, moving into it, near it; with and without a
    /// hit instance, with and without an owner, penetrating or not) and hits that do not (the
    /// ground too soft, moving away, too high), the push-out with the velocity into the wall
    /// stripped and kept (a soft ground, a ground normal away from the wall's, an almost equal
    /// one). The ground ray and the world query are fakes that fill the two hit records.
    #[test]
    fn post_update_air_boundary() {
        run(a_post_update_air, 0x0013_7860, SEEDS * 3, &|c, r, _| {
            world(c, r);
            put32(c, CFG_WRITE_WALL, 1);
            put32(c, CFG_FAKE_CAST, 1);
            // The ground hit the faked ground ray writes.
            fill(c, r, GROUND_SRC, 0x20);
            mq(c, r, GROUND_SRC + HIT_IPOS, 100.0);
            if r.next_u32() % 2 == 0 {
                // A normal that points against the rider's velocity.
                let vel = quad(c, RIDER + R_VELOCITY);
                let n = [
                    (-f32::from_bits(vel[0]).signum() * 0.5f32).to_bits(),
                    (-f32::from_bits(vel[1]).signum() * 0.5f32).to_bits(),
                    0,
                    0,
                ];
                put_vec(c, GROUND_SRC + HIT_INORM, n);
            } else {
                mq(c, r, GROUND_SRC + HIT_INORM, 1.0);
            }
            mq(c, r, GROUND_SRC + HIT_IVEL, 50.0);
            let stype = pick(r, &[0, 1, 3, 7]);
            put32(c, GROUND_SRC + HIT_STYPE, stype);
            let inst = pick(r, &[0, INST, INST]);
            put32(c, GROUND_SRC + HIT_INST, inst);
            // The wall normal the faked world query writes.
            if r.next_u32() % 3 == 0 {
                let q = quad(c, GROUND_SRC + HIT_INORM);
                put_vec(c, WALL_SRC, q);
            } else {
                mq(c, r, WALL_SRC, 1.0);
            }
            // The rider's position near the contact so the height test goes both ways.
            if r.next_u32() % 2 == 0 {
                let q = quad(c, GROUND_SRC + HIT_IPOS);
                let lift = f32::from_bits(r.f32(15.0));
                let z = (f32::from_bits(q[2]) + lift).to_bits();
                put_vec(c, RIDER + R_POSITION, [q[0], q[1], z, q[3]]);
            }
            args(c, &[STATE]);
        });
    }
}
