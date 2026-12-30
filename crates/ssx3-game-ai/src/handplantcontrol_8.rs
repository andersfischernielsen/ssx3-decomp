//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-8`): the air state's `CollideWalls`, the railslide state's
//! `ComputeRailFrame`, `ComputeEntryAngle` and `CollideWalls`, and the ground state's constructor.
//!
//! The rider's named fields go through the typed `Rider` (`read_rider` / `with_rider`); the
//! railslide and ground states' own fields go through the typed handler parts (`RailslideMotion`,
//! `GroundMotion`), and the rider pointers and vtable links (virtual-base pointers) stay in guest
//! RAM at their offsets. Calls into code that is still register-level (the
//! sub-state query, the controller's "is human" method, the collision hull constructor and
//! destructor, the overlap query, the rider's translate / world matrix / impact handlers, the
//! sine/cosine and arctangent helpers, the `cRider` base constructor) are `gcall`s by address, so
//! the call logs match the old bodies'; `ComputeEntryAngle` calls `ComputeRailFrame` by address
//! too (its own table entry).
//!
//! Floats: FPU arithmetic and compares go through [`FpuF32`] (the old operation order, the PS2
//! compare order), the VU0 macro code (vector scale, add, subtract, cross product, the four-lane
//! dot, `vsqrt`, `vrsqrt` normalise) through [`VuF32`] lane by lane in the old instruction order.
//! `f12` is set exactly where the old bodies set it (`ComputeRailFrame`: the rail angle for the
//! sine/cosine helper, `ComputeEntryAngle`: the quotient for the arctangent) and never touched
//! elsewhere; the result of a float helper is read from `f0`.
//!
//! Buffers a register-level callee reads or fills are lent guest memory
//! ([`ssx3_game_base::scratch::lend`]) for the time of their calls: `CollideWalls`' contact record
//! (0x80 bytes: `+0` the hit position, `+0x10` the normal, `+0x4c` the material, `+0x50` the hit
//! object) with the hull after it (`+8` a flag word, `+0x10` the sweep direction, air state only)
//! for the whole sweep, the push vector for `Rider_Translate` and the impact record (position,
//! direction, normal and at `+0x30` the into-wall speed (air) or the push (railslide)) for
//! `Rider_HandleImpact`; `ComputeRailFrame`'s sine and cosine words (read right after the helper)
//! and `ComputeEntryAngle`'s rail frame (read right after `ComputeRailFrame`). The constructor,
//! when it is not constructing the most-derived object, copies the class' two vtables into lent
//! memory (0x130 bytes, the old frame, so the copies sit where they did: `+0`, 0x48 bytes;
//! `+0x50`, 0xb0 bytes), adjusts their `this` deltas and leaves the rider's vtable links pointing
//! at them, exactly as the old body does (the links dangle into dead stack memory; their values
//! are observable guest state, so they stay).
//!
//! Tick rate: nothing here converts. The off-rail timer's step in `CollideWalls` is a `.lit4`
//! constant (it follows the rate with the pool), the 0.5 s limit is an immediate of the original.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`-`s4`/`f20`/`f21`/`f22`, the
//! stack scratch copies of the old frame (the vector temporaries), VU0 register / accumulator /
//! Q / FCC leftovers, FPU register leftovers (`f0`-`f3`, and `f12` after `ComputeEntryAngle`), and
//! stale argument registers the callees do not read (`GetSubState`'s `a1`, ...). Kernel
//! services: none.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{
    read_railslide_motion, with_ground_motion, with_railslide_motion,
};
use ssx3_game_base::race::{Rider, read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. --------------------------------------------------

const RIDER_HANDLE_IMPACT: u32 = 0x0010_5d98;
/// `SinCos(&sin, &cos)` with the angle in `f12`.
const SINCOS: u32 = 0x0031_be50;
/// `Math_Atan(x)` (`x` in `f12`, the result in `f0`).
const MATH_ATAN: u32 = 0x0031_c228;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;

/// `.lit4` constants at `gp - off`.
/// Air `CollideWalls`: the push-out factor, the bounce scale and the minimal push.
const LIT_AIR_PUSH_OUT: u32 = 0x7190;
const LIT_AIR_BOUNCE_SCALE: u32 = 0x718c;
const LIT_AIR_MIN_BOUNCE: u32 = 0x7188;
/// Railslide `CollideWalls`: the head-on threshold, the push-out factor, the off-rail time step,
/// the along-rail threshold, the along-rail factor and the minimal bounce.
const LIT_RS_HEAD_ON: u32 = 0x7110;
const LIT_RS_PUSH_OUT: u32 = 0x710c;
const LIT_RS_TIME_STEP: u32 = 0x7108;
const LIT_RS_ALONG_MIN: u32 = 0x7104;
const LIT_RS_ALONG_SCALE: u32 = 0x7100;
const LIT_RS_MIN_BOUNCE: u32 = 0x70fc;
/// `ComputeRailFrame`: the steepness threshold on `|normal.z|`.
const LIT_STEEP: u32 = 0x7118;
/// `ComputeEntryAngle`: the angle for a zero denominator (negative and positive numerator), the
/// quadrant shifts and the angle limit.
const LIT_ANGLE_NEG: u32 = 0x7180;
const LIT_ANGLE_POS: u32 = 0x717c;
const LIT_SHIFT_ADD: u32 = 0x7178;
const LIT_SHIFT_SUB: u32 = 0x7174;
const LIT_ANGLE_LIMIT: u32 = 0x7170;

/// The constant "up" quad `ComputeRailFrame` subtracts the scaled normal from (`0x500000 - 0xea0`).
const UP_CONST: u32 = 0x004f_f160;

/// The air state: its `_vb$6cRider` word (`+4`).
const AS_RIDER: u32 = 0x4;
/// The railslide state is the typed `RailslideMotion` part (`rail_lean_angle`,
/// `crooked_slide_angle`, `prev_pos`, `stuck_sec`); its rider (`+0x50`) is its `_vb$6cRider` word.
const RS_RIDER: u32 = 0x50;
/// The ground state is the typed `GroundMotion` part (the two focus words); its `_vb$6cRider`
/// word (`+0x18`, the rider link) and the embedded `cRider` (`+0x20`, a base the most-derived
/// constructor builds). The `_vb$` words are read with `vbase` and written with `set_vbase`
/// (typed words once the handler adopts them).
const GS_RIDER_LINK: u32 = 0x18;
const GS_RIDER_AT: u32 = 0x20;

/// The controller (vtable pointer, slot `+0x40`: delta, `+0x44`: "is human"): the rider's vtable
/// word, not a named field.
const R_CONTROLLER: u32 = 0x6c0;
const CTL_METHOD_DELTA: u32 = 0x40;
const CTL_METHOD_FN: u32 = 0x44;
/// The `cRider` vtable links the constructor sets: the script object (`+0x6e8`), the script
/// rider (`+0x6d0`) and the rider itself (`+0x6c0`, the controller word above).
const R_SCRIPT_VT: u32 = 0x6e8;
const R_SKELETON_VT: u32 = 0x6d0;

/// The class' vtables the ground state's constructor links (`0x460000 - x`): the script object's
/// (0x48 bytes), the rider's (0xb0 bytes) and the script rider's, which is only linked.
const SCRIPT_VT: u32 = 0x0046_0000 - 0x6568;
const RIDER_VT: u32 = 0x0046_0000 - 0x6520;
const SKELETON_VT: u32 = 0x0046_0000 - 0x6470;
const SCRIPT_VT_SIZE: u32 = 0x48;
const RIDER_VT_SIZE: u32 = 0xb0;
/// Where the rider vtable copy sits in the constructor's frame (the script copy is at `sp`).
const RIDER_VT_COPY: u32 = 0x50;
/// The `this` delta halfword of a vtable (`+8`).
const VT_DELTA: u32 = 0x8;

/// The constructor's lent vtable copies: the old frame's size, so the dangling links keep their
/// values.
const CTOR_FRAME: u32 = 0x130;
/// `CollideWalls`' lent block: the contact record, then the hull (up to `0x3a0`).
const WALL_BLOCK: u32 = 0x3a0;
/// The impact record handed to `Rider_HandleImpact`.
const IMPACT_RECORD: u32 = 0x40;
/// `CollideWalls`' buffers: the contact record (position `+0`, normal `+0x10`, material `+0x4c`),
/// the hull, the push vector and the impact records.
const F_HIT: u32 = 0x00;
const F_HIT_NORMAL: u32 = 0x10;
const F_HIT_MATERIAL: u32 = 0x4c;
const F_HULL: u32 = 0x80;
const HULL_FLAG: u32 = 0x8;
const HULL_DIR: u32 = 0x10;
const IMPACT_DIR: u32 = 0x10;
const IMPACT_NORMAL: u32 = 0x20;
const IMPACT_LAST: u32 = 0x30;
/// The sub state in which the wall collisions are skipped.
const SUB_STATE_SKIP: u32 = 9;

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

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// A signed halfword, sign-extended to 32 bits.
fn rd16s(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

/// A VU result as an FPU value (the bits move through `qmfc2` / `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// An FPU value as a VU lane (`mfc1` / `qmtc2`).
fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// A vector field of the rider as VU lanes.
fn rider_v(c: &mut Cpu, rider: u32, f: impl FnOnce(&Rider) -> [f32; 4]) -> V4 {
    lanes(read_rider(c, rider, f))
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

/// `lq` then `sq`: a quadword moved bit for bit.
fn copy_q(c: &mut Cpu, from: u32, to: u32) {
    let q = c.bus.read128(from);
    c.bus.write128(to, q);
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

/// The four-lane dot product the old code builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `a / |a|` through `vrsqrt` (Q = 1 / sqrt(dot)) and a scale by Q.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    [a[0] * q, a[1] * q, a[2] * q, a[3] * q]
}

/// `opmula` then `opmsub` and `w = w - w` (`vf4 = a`, `vf5 = b`): the cross product `a x b`.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// `rider->controller->vt[0x40]()` ("is human"): the call leaves the controller address in `a1`.
fn controller_is_human(c: &mut Cpu, rider: u32) -> R<u32> {
    let ctl = rider.wrapping_add(R_CONTROLLER);
    let vt = rd32(c, ctl);
    let delta = rd16s(c, vt.wrapping_add(CTL_METHOD_DELTA));
    let method = rd32(c, vt.wrapping_add(CTL_METHOD_FN));
    gcall(c, method, [ctl.wrapping_add(delta), ctl])
}

/// `CollHull_dtor(&hull, 2)`.
fn destroy_hull(c: &mut Cpu, hull: u32) -> R<()> {
    ssx3_game_intersect::riderspheretree_3::call_coll_hull_dtor(c, hull, 2)?;
    Ok(())
}

/// `Rider_HandleImpact(rider, &record, material, lane)`: the record (lent) is `[position,
/// direction, normal]` and, at `+0x30`, `last`; the old body leaves the first lane of a vector
/// in `a3`.
fn handle_impact(
    c: &mut Cpu,
    rider: u32,
    material: u32,
    vectors: [V4; 3],
    last: FpuF32,
    lane: u32,
) -> R<()> {
    lend(c, IMPACT_RECORD, |c, record| {
        wrq(c, record, vectors[0]);
        wrq(c, record + IMPACT_DIR, vectors[1]);
        wrq(c, record + IMPACT_NORMAL, vectors[2]);
        wrf(c, record + IMPACT_LAST, last);
        gcall(c, RIDER_HANDLE_IMPACT, [rider, record, material, lane])
    })?;
    Ok(())
}

/// `Rider_Translate(rider, &push)` with the push vector lent.
fn translate(c: &mut Cpu, rider: u32, push: V4) -> R<()> {
    lend(c, 0x10, |c, at| {
        wrq(c, at, push);
        crate::rider_motion::call_translate(c, rider, at)
    })?;
    Ok(())
}

// --- RiderAirState_CollideWalls. ---------------------------------------------------------------

/// `int RiderAirState_CollideWalls(RiderAirState* this, Vec4* normal_out)` (0x13aa48): unless the
/// rider is in sub state 9, sweep his hull (centre `rider+0x180`) through the overlap list. On a
/// contact at depth `d >= 0`: translate the rider out along the hit normal by `d * k`; if he is
/// moving into the wall (`-n . vel >= 0`), push his velocity back along the normal by `into +
/// max(k2 * into, k3)`, rebuild his world matrix, report the impact (hit position, the unit
/// velocity direction, the normal, the speed into the wall, the material word) and store the
/// normal in `*normal_out`, answering 1. Otherwise 0. The hull is destroyed on every path past
/// its construction.
pub fn rider_air_state_collide_walls(c: &mut Cpu, this: u32, normal_out: u32) -> R<u32> {
    let rider = vbase(c, this + AS_RIDER);
    let sub = crate::rider_accessors::call_get_sub_state(c, rider)?;
    if sub == SUB_STATE_SKIP {
        return Ok(0);
    }
    lend(c, WALL_BLOCK, |c, buf| air_hit(c, rider, normal_out, buf))
}

/// The hull sweep and the response (`buf` is the lent contact record, the hull after it) for the
/// air state's `rider`.
fn air_hit(c: &mut Cpu, rider: u32, normal_out: u32, buf: u32) -> R<u32> {
    let zero = FpuF32::ZERO;
    let hull = buf.wrapping_add(F_HULL);

    // CollHull(hull, rider->walls, !rider->controller->IsHuman()), centre and sweep flag.
    let human = controller_is_human(c, rider)?;
    let walls = read_rider(c, rider, |x| x.sphere_tree);
    ssx3_game_intersect::riderspheretree_3::call_coll_hull_ctor(c, hull, walls, human ^ 1)?;
    wr32(c, hull + HULL_FLAG, 1);
    let centre = rider_v(c, rider, |x| x.rider_root[2]);
    wrq(c, hull + HULL_DIR, centre);
    let (hint, list) = read_rider(c, rider, |x| (x.wall_hint, x.overlap_list));
    ssx3_game_intersect::worldsphtree_8::call_overlap_list_find_closest_contact(
        c, list, hull, buf, hint,
    )?;
    let depth = FpuF32(c.f[0]);
    if depth.lt(zero) {
        destroy_hull(c, hull)?;
        return Ok(0);
    }

    // Rider_Translate(rider, normal * k * depth)
    let push_out = lit(c, LIT_AIR_PUSH_OUT);
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let out = vscale(vscale(normal, vu(push_out)), vu(depth));
    translate(c, rider, out)?;

    // into = -normal . vel; moving away from the wall: nothing more.
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let inward = vscale(normal, VuF32(0xbf80_0000));
    let vel = rider_v(c, rider, |x| x.velocity);
    let into = fp(vdot(inward, vel));
    if into.lt(zero) {
        destroy_hull(c, hull)?;
        return Ok(0);
    }

    // dir = normalise(vel); push = max(into * k2, k3)
    let scale = lit(c, LIT_AIR_BOUNCE_SCALE);
    let dir = vnormalize(vel);
    let min_push = lit(c, LIT_AIR_MIN_BOUNCE);
    let mut push = into * scale;
    if push.lt(min_push) {
        push = min_push;
    }

    // rider->vel += normal * (into + push); Rider_BuildWorldMatrix(rider)
    let total = into + push;
    let impulse = vscale(normal, vu(total));
    let vel = rider_v(c, rider, |x| x.velocity);
    with_rider(c, rider, |x| x.velocity = floats(vadd(vel, impulse)));
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;

    // Rider_HandleImpact(rider, { pos, dir, normal, into }, material); *normal_out = normal
    let pos = rdq(c, buf + F_HIT);
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let material = rd32(c, buf + F_HIT_MATERIAL);
    handle_impact(c, rider, material, [pos, dir, normal], into, pos[0].0)?;
    copy_q(c, buf + F_HIT_NORMAL, normal_out);
    destroy_hull(c, hull)?;
    Ok(1)
}

// --- RiderRailslideState_CollideWalls. ---------------------------------------------------------

/// `void RiderRailslideState_CollideWalls(RiderRailslideState* this)` (0x13c140): the rail
/// slide's wall collision. Skipped in sub state 9. The rider's hull is swept against its overlap
/// list; on a hit (depth >= 0) that is not head-on, the normal is flattened against the forward
/// direction when the rider faces the wall, the rider is pushed out by `k * depth` along it and
/// its matrix rebuilt, and it is pulled back to the rail position: within 2 units of it the
/// off-rail timer resets, else the timer grows and after 0.5 s the velocity is turned along the
/// rail (set along the rail direction when the normal is nearly across it, else rebuilt from the
/// rail direction without the part along the normal). Then a rider still moving into the wall is
/// bounced off (by `into` plus half of it, at least the minimum) and the impact handled. The hull
/// is destroyed on every path after its construction.
pub fn rider_railslide_state_collide_walls(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + RS_RIDER);
    let sub = crate::rider_accessors::call_get_sub_state(c, rider)?;
    if sub == SUB_STATE_SKIP {
        return Ok(());
    }
    lend(c, WALL_BLOCK, |c, buf| rs_hit(c, this, rider, buf))
}

/// The hull sweep and the response (`buf` is the lent contact record, the hull after it) for the
/// railslide state `this` and its `rider`.
fn rs_hit(c: &mut Cpu, this: u32, rider: u32, buf: u32) -> R<()> {
    let zero = FpuF32::ZERO;
    let hull = buf.wrapping_add(F_HULL);

    // CollHull(hull, rider->walls, !rider->controller->IsHuman()); depth = FindClosestContact
    let human = controller_is_human(c, rider)?;
    let walls = read_rider(c, rider, |x| x.sphere_tree);
    ssx3_game_intersect::riderspheretree_3::call_coll_hull_ctor(c, hull, walls, human ^ 1)?;
    let (hint, list) = read_rider(c, rider, |x| (x.wall_hint, x.overlap_list));
    ssx3_game_intersect::worldsphtree_8::call_overlap_list_find_closest_contact(
        c, list, hull, buf, hint,
    )?;
    let depth = FpuF32(c.f[0]);
    if depth.lt(zero) {
        return destroy_hull(c, hull);
    }

    // dot = forward . normal; head-on: give up.
    let head_on = lit(c, LIT_RS_HEAD_ON);
    let forward = rider_v(c, rider, |x| x.ground_normal);
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let dot = fp(vdot(forward, normal));
    if dot.lt(head_on) {
        return destroy_hull(c, hull);
    }
    if dot.lt(zero) {
        // Facing the wall: normal = normalise(normal - forward * dot).
        let scaled = vscale(forward, vu(dot));
        let flat = vnormalize(vsub(normal, scaled));
        wrq(c, buf + F_HIT_NORMAL, flat);
    }

    // Rider_Translate(rider, normal * k * depth); Rider_BuildWorldMatrix(rider)
    let push_out = lit(c, LIT_RS_PUSH_OUT);
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let out = vscale(vscale(normal, vu(push_out)), vu(depth));
    translate(c, rider, out)?;
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;

    // Back to the rail: how far did the push move the rider?
    let pos = rider_v(c, rider, |x| x.position);
    let rail_pos = lanes(read_railslide_motion(c, this, |r| r.prev_pos));
    let off = vsub(rail_pos, pos);
    let dist = fp(VuF32::sqrt(vdot(off, off)));
    let two = FpuF32(0x4000_0000);
    let far = two.lt(dist);
    with_railslide_motion(c, this, |r| r.prev_pos = floats(pos));
    if far {
        with_railslide_motion(c, this, |r| r.stuck_sec = zero.to_f32());
    } else {
        let step = lit(c, LIT_RS_TIME_STEP);
        let timer = FpuF32::from_f32(read_railslide_motion(c, this, |r| r.stuck_sec)) + step;
        let limit = FpuF32(0x3f00_0000);
        let expired = limit.lt(timer);
        with_railslide_motion(c, this, |r| r.stuck_sec = timer.to_f32());
        if expired {
            // Turn the velocity along the rail direction.
            let rail_dir = rider_v(c, rider, |x| x.matrix[1]);
            let along_min = lit(c, LIT_RS_ALONG_MIN);
            let normal = rdq(c, buf + F_HIT_NORMAL);
            let along = fp(vdot(rail_dir, normal));
            let along_scale = lit(c, LIT_RS_ALONG_SCALE);
            if along.lt(along_min) {
                let vel = floats(vscale(rail_dir, vu(along_scale)));
                with_rider(c, rider, |x| x.velocity = vel);
            } else {
                let scaled = vscale(normal, vu(along));
                let flat = vnormalize(vsub(rail_dir, scaled));
                let vel = floats(vscale(flat, vu(along_scale)));
                with_rider(c, rider, |x| x.velocity = vel);
            }
        }
    }

    // Still moving into the wall? into = -normal . vel
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let inward = vscale(normal, VuF32(0xbf80_0000));
    let vel = rider_v(c, rider, |x| x.velocity);
    let into = fp(vdot(inward, vel));
    if into.lt(zero) {
        return destroy_hull(c, hull);
    }

    // Bounce: push = max(into * 0.5, min); vel += normal * (into + push).
    let half = FpuF32(0x3f00_0000);
    let dir = vnormalize(vel);
    let min_bounce = lit(c, LIT_RS_MIN_BOUNCE);
    let mut push = into * half;
    if push.lt(min_bounce) {
        push = min_bounce;
    }
    let total = into + push;
    let impulse = vscale(normal, vu(total));
    let vel = rider_v(c, rider, |x| x.velocity);
    with_rider(c, rider, |x| x.velocity = floats(vadd(vel, impulse)));

    // Rider_HandleImpact(rider, { pos, dir, normal, push }, material)
    let pos = rdq(c, buf + F_HIT);
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let material = rd32(c, buf + F_HIT_MATERIAL);
    handle_impact(c, rider, material, [pos, dir, normal], push, normal[0].0)?;
    destroy_hull(c, hull)
}

// --- RiderRailslideState_ComputeRailFrame. -----------------------------------------------------

/// `Vec4 RiderRailslideState_ComputeRailFrame(Rail* this, const Vec4* n)` (0x13bd80, the result
/// is written through `out` and returned in `v0`): the rider's forward direction on a rail with
/// normal `n`. For a shallow normal (`|n.z|` not above the threshold): the up constant minus `n *
/// n.z`, normalised and flipped to agree with the rider's up row; for a steep one: `b * cos - a *
/// sin` of the rail angle, with `a = normalize(up x n)` and `b = n x a`.
pub fn rider_railslide_state_compute_rail_frame(
    c: &mut Cpu,
    out: u32,
    this: u32,
    n: u32,
) -> R<u32> {
    let frame = rail_frame(c, this, n)?;
    wrq(c, out, frame);
    Ok(out)
}

fn rail_frame(c: &mut Cpu, this: u32, n: u32) -> R<V4> {
    // SinCos(angle, &sin, &cos), the two words lent and read back at once.
    c.f[12] = read_railslide_motion(c, this, |r| r.rail_lean_angle).to_bits();
    let (sin, cos) = lend(c, 0x10, |c, at| {
        gcall(c, SINCOS, [at, at + 4])?;
        Ok((rdf(c, at), rdf(c, at + 4)))
    })?;
    let nz = rdf(c, n + 8);
    let threshold = lit(c, LIT_STEEP);
    let normal = rdq(c, n);
    let rider = vbase(c, this + RS_RIDER);
    if !threshold.lt(nz.abs()) {
        // Shallow: dir = normalise(up - n * n.z), flipped when it points against the rider's up.
        let scaled = vscale(normal, vu(nz));
        let up = rdq(c, UP_CONST);
        let dir = vnormalize(vsub(up, scaled));
        let rider_up = rider_v(c, rider, |x| x.matrix[2]);
        let along = fp(vdot(dir, rider_up));
        if along.lt(FpuF32::ZERO) {
            Ok(vscale(dir, VuF32(0xbf80_0000)))
        } else {
            Ok(dir)
        }
    } else {
        // Steep: b * cos - a * sin.
        let rider_up = rider_v(c, rider, |x| x.matrix[2]);
        let a = vnormalize(vcross(rider_up, normal));
        let b = vcross(normal, a);
        Ok(vsub(vscale(b, vu(cos)), vscale(a, vu(sin))))
    }
}

// --- RiderRailslideState_ComputeEntryAngle. ----------------------------------------------------

/// `void RiderRailslideState_ComputeEntryAngle(RiderRailslideState* this, const Vec4* n)`
/// (0x13adc0): the angle between the rider's facing row and the rail frame, as an arctangent of
/// `facing . (frame x n) / facing . n` (a zero denominator gives zero or minus/plus a quarter
/// turn by the numerator's sign, a negative one shifts the quadrant by a half turn), clamped to
/// the limit and stored at `this + 0x1c`.
pub fn rider_railslide_state_compute_entry_angle(c: &mut Cpu, this: u32, n: u32) -> R<()> {
    let zero = FpuF32::ZERO;
    // The rail frame answered through lent memory, read back at once.
    let frame = lend(c, 0x10, |c, buf| {
        c.peek_at(&[this], |c| {
            call_rider_railslide_state_compute_rail_frame(c, buf, this, n)
        })?;
        Ok(rdq(c, buf))
    })?;
    let normal = rdq(c, n);
    let side = vcross(frame, normal);
    let rider = vbase(c, this + RS_RIDER);
    let facing = rider_v(c, rider, |x| x.matrix[1]);
    let numerator = fp(vdot(facing, side));
    let denominator = fp(vdot(facing, normal));
    let angle = if denominator.eq_s(zero) {
        // Zero denominator: 0 for a zero numerator, else minus or plus a quarter turn.
        if numerator.eq_s(zero) {
            numerator
        } else if zero.le(numerator) {
            lit(c, LIT_ANGLE_POS)
        } else {
            lit(c, LIT_ANGLE_NEG)
        }
    } else {
        let ratio = numerator.div(denominator);
        c.f[12] = ratio.0;
        gcall(c, MATH_ATAN, NO_ARGS)?;
        let atan = FpuF32(c.f[0]);
        if denominator.lt(zero) {
            // Negative denominator: shift the quadrant by a half turn.
            if zero.lt(numerator) {
                atan + lit(c, LIT_SHIFT_ADD)
            } else {
                atan - lit(c, LIT_SHIFT_SUB)
            }
        } else {
            atan
        }
    };
    // Clamp to [-limit, limit] and store.
    let limit = lit(c, LIT_ANGLE_LIMIT);
    let lower = -limit;
    let clamped = if lower.le(angle) {
        angle.min(limit)
    } else {
        lower
    };
    with_railslide_motion(c, this, |r| r.crooked_slide_angle = clamped.to_f32());
    Ok(())
}

// --- RiderGroundState_ctor. --------------------------------------------------------------------

/// Copy `bytes` bytes (a multiple of 8) with doubleword loads and stores.
fn copy_dwords(c: &mut Cpu, from: u32, to: u32, bytes: u32) {
    for i in (0..bytes).step_by(8) {
        let v = c.ld(from.wrapping_add(i));
        c.sd(to.wrapping_add(i), v);
    }
}

/// `RiderGroundState* RiderGroundState_ctor(this, bool inChrg)` (0x13c650,
/// `cGroundMotion::cGroundMotion`): the `cRider` base (`this+0x20`, linked at `this+0x18`) when
/// constructing the most-derived object, its three vtables (`+0x6e8` script object, `+0x6d0`
/// script rider, `+0x6c0` rider) set to the class' own, then `AITickOnLoseFocus` /
/// `AITickOnGainFocus` (`+0x10` / `+0x14`) cleared and the rider's `+0x31c` cleared; returns
/// `this`. As a base subobject the class' script-object and rider vtables are copied into the
/// frame and the links point at the copies (with `this` deltas adjusted by the subobject offset,
/// gcc 2.9x thunks).
pub fn rider_ground_state_ctor(c: &mut Cpu, this: u32, in_charge: u32) -> R<u32> {
    if in_charge != 0 {
        let rider = this.wrapping_add(GS_RIDER_AT);
        set_vbase(c, this + GS_RIDER_LINK, rider);
        crate::rider_24::call_rider_ctor(c, rider)?;
    }
    let rider = vbase(c, this + GS_RIDER_LINK);
    wr32(c, rider.wrapping_add(R_SCRIPT_VT), SCRIPT_VT);
    wr32(c, rider.wrapping_add(R_SKELETON_VT), SKELETON_VT);
    wr32(c, rider.wrapping_add(R_CONTROLLER), RIDER_VT);
    if in_charge == 0 {
        // A base subobject: the vtables with their deltas moved by the subobject offset, copied
        // into lent memory the rider's links keep pointing at.
        let skew = this.wrapping_sub(rider.wrapping_sub(GS_RIDER_AT));
        lend(c, CTOR_FRAME, |c, buf| {
            copy_dwords(c, SCRIPT_VT, buf, SCRIPT_VT_SIZE);
            wr32(c, rider.wrapping_add(R_SCRIPT_VT), buf);
            let delta = (c.lhu(SCRIPT_VT.wrapping_add(VT_DELTA)) as u32).wrapping_add(skew);
            c.sh(buf.wrapping_add(VT_DELTA), delta as u64);
            let copy = buf.wrapping_add(RIDER_VT_COPY);
            copy_dwords(c, RIDER_VT, copy, RIDER_VT_SIZE);
            let delta = (c.lhu(RIDER_VT.wrapping_add(VT_DELTA)) as u32).wrapping_add(skew);
            c.sh(copy.wrapping_add(VT_DELTA), delta as u64);
            wr32(c, rider.wrapping_add(R_CONTROLLER), copy);
        });
    }
    with_ground_motion(c, this, |g| {
        g.ai_tick_on_lose_focus = 0;
        g.ai_tick_on_gain_focus = 0;
    });
    with_rider(c, rider, |x| x.chatter_mag = 0.0);
    Ok(this)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The same with a result in `v0`.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_air_state_collide_walls(c: &mut Cpu) {
    adapt(c, e_rider_air_state_collide_walls)
}

fn e_rider_air_state_collide_walls(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_air_state_collide_walls(c, a.w(0), a.w(1))?))
}

fn a_rider_railslide_state_compute_rail_frame(c: &mut Cpu) {
    adapt(c, e_rider_railslide_state_compute_rail_frame)
}

fn e_rider_railslide_state_compute_rail_frame(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_railslide_state_compute_rail_frame(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_rider_railslide_state_collide_walls(c: &mut Cpu) {
    adapt(c, e_rider_railslide_state_collide_walls)
}

fn e_rider_railslide_state_collide_walls(c: &mut Cpu, a: &Args) -> Done {
    rider_railslide_state_collide_walls(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_railslide_state_compute_entry_angle(c: &mut Cpu) {
    adapt(c, e_rider_railslide_state_compute_entry_angle)
}

fn e_rider_railslide_state_compute_entry_angle(c: &mut Cpu, a: &Args) -> Done {
    rider_railslide_state_compute_entry_angle(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_ground_state_ctor(c: &mut Cpu) {
    adapt(c, e_rider_ground_state_ctor)
}

fn e_rider_ground_state_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_ground_state_ctor(c, a.w(0), a.w(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// RiderRailslideState_ComputeRailFrame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_railslide_state_compute_rail_frame(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013bd80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_railslide_state_compute_rail_frame)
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
        let r = rider_railslide_state_compute_rail_frame(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderAirState_CollideWalls called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_air_state_collide_walls(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013aa48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_air_state_collide_walls)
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
        let r = rider_air_state_collide_walls(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderRailslideState_ComputeEntryAngle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_railslide_state_compute_entry_angle(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013adc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_railslide_state_compute_entry_angle)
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
        let r = rider_railslide_state_compute_entry_angle(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderRailslideState_CollideWalls called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_railslide_state_collide_walls(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013c140;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_railslide_state_collide_walls)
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
        let r = rider_railslide_state_collide_walls(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_aa48,
        a_rider_air_state_collide_walls,
        "RiderAirState_CollideWalls",
    ),
    (
        0x0013_bd80,
        a_rider_railslide_state_compute_rail_frame,
        "RiderRailslideState_ComputeRailFrame",
    ),
    (
        0x0013_c140,
        a_rider_railslide_state_collide_walls,
        "RiderRailslideState_CollideWalls",
    ),
    (
        0x0013_adc0,
        a_rider_railslide_state_compute_entry_angle,
        "RiderRailslideState_ComputeEntryAngle",
    ),
    (
        0x0013_c650,
        a_rider_ground_state_ctor,
        "RiderGroundState_ctor",
    ),
];

#[cfg(test)]
mod tests {
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::difftest::Portable as _;
    // The raw layouts of the typed parts the fixtures write.
    const RS_ANGLE: u32 = 0x10;
    const RS_ENTRY_ANGLE: u32 = 0x1c;
    const RS_RAIL_POS: u32 = 0x30;
    const RS_OFF_RAIL_TIME: u32 = 0x40;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, put_vec};
    use ssx3_game_base::vbase::VbPtr;
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE: u32 = DATA + 0x63d0;
    const MAGIC: u32 = 0x5e07_003d;
    /// The rider's raw offsets the fixtures write.
    const R_POS: u32 = 0x110;
    const R_CENTRE: u32 = 0x180;
    const R_FACING: u32 = 0x1b0;
    const R_UP_ROW: u32 = 0x1c0;
    const R_VEL: u32 = 0x1e0;
    const R_FORWARD: u32 = 0x370;
    const R_CLEARED: u32 = 0x31c;
    const R_LIST: u32 = 0x860;
    const R_HINT: u32 = 0x868;
    const R_WALLS: u32 = 0xaa0;

    /// The state, the rider, the wall record, the logs the fakes write.
    const THIS: u32 = DATA + 0x1_0000;
    const RIDER: u32 = DATA + 0x1_1000;
    const WALLS: u32 = DATA + 0x1_2000;
    /// Scripts of the fakes: one answer per kind, 0x40 bytes apart (the first word after the
    /// count).
    const SCRIPT: u32 = DATA + 0x1_0100;
    /// Words the fakes log (the controller call's registers, the helper's `f12`).
    const LOGW: u32 = DATA + 0x1_3000;
    /// Snapshots of the buffers the callees were handed, 0x100 bytes per slot.
    const SNAP: u32 = DATA + 0x1_3800;
    /// The controller vtable, the normal-out quad, the result cell, the scripted rail frame, the
    /// normal vector `ComputeEntryAngle` / `ComputeRailFrame` read, the rail-frame out quad.
    const VT: u32 = DATA + 0x1_5000;
    const NORMAL_OUT: u32 = DATA + 0x1_5400;
    const OUT: u32 = DATA + 0x1_5500;
    const FRAMEQ: u32 = DATA + 0x1_5600;
    const NVEC: u32 = DATA + 0x1_5700;
    const OUTQ: u32 = DATA + 0x1_5800;
    /// The contact record the fake overlap query copies (0x54 bytes).
    const HITREC: u32 = DATA + 0x1_6000;
    /// The ground state constructor's objects: the state and, for a base subobject, the rider
    /// it is linked to.
    const CTHIS: u32 = DATA + 0x2_0000;
    const CRIDER: u32 = DATA + 0x2_2000;

    /// A real function whose slot stands in for the controller's "is human" method
    /// (`RiderAirState_Exit`).
    const HUMAN_METHOD: u32 = 0x0013_9a18;

    const K_SUB: u32 = 0;
    const K_HUMAN: u32 = 1;
    const K_DEPTH: u32 = 2;
    const K_SIN: u32 = 3;
    const K_COS: u32 = 4;

    const SEEDS: u32 = 600;

    thread_local! {
        /// (callee, key) of every gated fake call made in this test thread.
        static HITS: RefCell<BTreeSet<(u32, u32)>> = const { RefCell::new(BTreeSet::new()) };
    }

    fn record(target: u32, key: u32) {
        HITS.with(|h| {
            h.borrow_mut().insert((target, key));
        });
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The scripted answer of kind `kind`.
    fn next(c: &mut Cpu, kind: u32) -> u32 {
        c.bus.read32(SCRIPT + kind * 0x40 + 4)
    }

    /// Copy `words` words at `ptr` (a buffer the callee was handed) into snapshot slot `slot`,
    /// so the oracle sees what the typed side laid out in its frame.
    fn snap(c: &mut Cpu, ptr: u32, words: u32, slot: u32) {
        for i in 0..words {
            let w = c.bus.read32(ptr + 4 * i);
            c.bus.write32(SNAP + 0x100 * slot + 4 * i, w);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:literal |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    record($addr, 0);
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
        fake_sub s00 OVERRIDE_0011FEE8 f_0011fee8__generated 0x0011_fee8 |c| {
            let v = next(c, K_SUB);
            answer(c, v)
        };
        fake_human s01 OVERRIDE_00139A18 f_00139a18__generated 0x0013_9a18 |c| {
            // The delta-adjusted controller and the controller address.
            let a0 = c.g[A0][0] as u32;
            let a1 = c.g[A1][0] as u32;
            c.bus.write32(LOGW + 0x40, a0);
            c.bus.write32(LOGW + 0x44, a1);
            let v = next(c, K_HUMAN);
            answer(c, v)
        };
        fake_ctor s11 OVERRIDE_0032F650 f_0032f650__generated 0x0032_f650 |c| answer(c, 0);
        fake_find s11 OVERRIDE_003342D0 f_003342d0__generated 0x0033_42d0 |c| {
            let hull = c.g[A1][0] as u32;
            snap(c, hull, 0x10, 1);
            // The contact record: copied from the fixture into the caller's buffer.
            let rec = c.g[A2][0] as u32;
            for i in 0..0x15 {
                let w = c.bus.read32(HITREC + 4 * i);
                c.bus.write32(rec + 4 * i, w);
            }
            c.f[0] = next(c, K_DEPTH);
            answer(c, 0)
        };
        fake_translate s00 OVERRIDE_00106538 f_00106538__generated 0x0010_6538 |c| {
            let v = c.g[A1][0] as u32;
            snap(c, v, 4, 2);
            answer(c, 0)
        };
        fake_world s00 OVERRIDE_0011E098 f_0011e098__generated 0x0011_e098 |c| answer(c, 0);
        fake_impact s00 OVERRIDE_00105D98 f_00105d98__generated 0x0010_5d98 |c| {
            let v = c.g[A1][0] as u32;
            snap(c, v, 0xd, 3);
            answer(c, 0)
        };
        fake_dtor s11 OVERRIDE_0032F708 f_0032f708__generated 0x0032_f708 |c| answer(c, 0);
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated 0x0031_be50 |c| {
            // The angle in f12, the two words the helper fills.
            let f12 = c.f[12];
            c.bus.write32(LOGW + 0x30, f12);
            let sin = c.g[A0][0] as u32;
            let cos = c.g[A1][0] as u32;
            let (s, k) = (next(c, K_SIN), next(c, K_COS));
            c.bus.write32(sin, s);
            c.bus.write32(cos, k);
            answer(c, 0)
        };
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated 0x0031_c228 |c| {
            let x = f32::from_bits(c.f[12]);
            c.f[0] = x.patan().to_bits();
            c.pc = c.g[RA][0] as u32;
        };
        fake_rail_frame s01 OVERRIDE_0013BD80 f_0013bd80__generated 0x0013_bd80 |c| {
            // Answer the scripted frame through the out pointer.
            let out = c.g[A0][0] as u32;
            let q = c.bus.read128(FRAMEQ);
            c.bus.write128(out, q);
            answer(c, out)
        };
        fake_rider_ctor s00 OVERRIDE_0011B698 f_0011b698__generated 0x0011_b698 |c| answer(c, 0);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_lit(c: &mut Cpu, off: u32, x: f32) {
        put32(c, GAME_GP - off, x.to_bits());
    }

    fn put_script(c: &mut Cpu, kind: u32, v: u32) {
        put32(c, SCRIPT + kind * 0x40 + 4, v);
    }

    /// Half the seeds: the state's `_vb$6cRider` word at `at` is a live typed word with wrong
    /// bytes behind it (after every raw write), so a raw access of it fails the test.
    fn stale_vbase(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 1 {
            adopt_stale::<VbPtr>(c, at);
        }
    }

    /// Whether the run uses every seed (the coverage checks need them).
    fn full_run() -> bool {
        matches!(
            std::env::var("SSX3_DIFF_SEEDS").as_deref(),
            Err(_) | Ok("all")
        )
    }

    fn clear_logs(c: &mut Cpu) {
        for i in 0..0x20 {
            put32(c, LOGW + 4 * i, 0);
        }
        for i in 0..0x200 {
            put32(c, SNAP + 4 * i, 0);
        }
        put32(c, OUT, 0);
    }

    fn lane(r: &mut Rng) -> u32 {
        pick(r, &[0.0f32, 0.5, -3.0, 200.0, -50.0, 1.0, 0.25, 3.0]).to_bits()
    }

    fn rand_vec(r: &mut Rng) -> [u32; 4] {
        let w = pick(r, &[0.0f32, 1.0]).to_bits();
        [lane(r), lane(r), lane(r), w]
    }

    /// A vector with a random w lane (the dot products take all four lanes).
    fn vec3w(r: &mut Rng, v: [f32; 3]) -> [u32; 4] {
        let w = pick(r, &[0.0f32, 1.0, 0.5]).to_bits();
        [v[0].to_bits(), v[1].to_bits(), v[2].to_bits(), w]
    }

    /// The result cell the wrappers store `v0` in once the function has returned.
    fn store_v0(c: &mut Cpu, ra: u32) {
        if c.pc == ra {
            c.bus.write32(OUT, c.g[V0][0] as u32);
        }
    }

    /// The controller's "is human" method, the hull record, the list and hint, shared by the two
    /// wall collisions.
    fn wall_rider(c: &mut Cpu, r: &mut Rng) {
        put_script(c, K_SUB, pick(r, &[9u32, 1, 12, 12, 3, 12]));
        put32(c, RIDER + R_CONTROLLER, VT);
        let delta = pick(r, &[0u32, 8, 0x10]);
        c.bus.write16(VT + CTL_METHOD_DELTA, delta as u16);
        put32(c, VT + CTL_METHOD_FN, HUMAN_METHOD);
        put_script(c, K_HUMAN, pick(r, &[0u32, 1, 0, 5]));
        put32(c, RIDER + R_WALLS, WALLS);
        put32(c, RIDER + R_LIST, 0x6000 + (r.next_u32() & 0xff0));
        put32(c, RIDER + R_HINT, 0x7000 + (r.next_u32() & 0xff0));
        // The depth the fake overlap query reports: a miss, zero (and minus zero), and hits.
        let depth = pick(r, &[-1.0f32, 0.0, -0.0, 0.5, 2.0, 0.25, 1.0, 0.5]);
        put_script(c, K_DEPTH, depth.to_bits());
    }

    // --- RiderAirState_CollideWalls. -------------------------------------------------------

    fn typed_air(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_rider_air_state_collide_walls(c);
        store_v0(c, ra);
    }

    fn air_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003d_0000_0000 ^ 0x13_aa48, 0);
        c.pc = 0x0013_aa48;
        arm(c);
        clear_logs(c);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(NORMAL_OUT);
        put32(c, THIS + AS_RIDER, RIDER);
        wall_rider(c, &mut r);
        let centre = rand_vec(&mut r);
        put_vec(c, RIDER + R_CENTRE, centre);
        put_lit(c, LIT_AIR_PUSH_OUT, 1.1);
        put_lit(c, LIT_AIR_BOUNCE_SCALE, 0.5);
        put_lit(c, LIT_AIR_MIN_BOUNCE, 8.0);
        let normal = pick(
            &mut r,
            &[
                [0.0f32, 1.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.6, 0.8, 0.0],
                [0.0, 0.0, 1.0],
                [-1.0, 0.0, 0.0],
                [0.0, 0.6, -0.8],
            ],
        );
        let vel = pick(
            &mut r,
            &[
                [0.0f32, 0.0, 0.0],
                [1.0, -10.0, 5.0],
                [0.0, -30.0, 0.0],
                [0.0, 10.0, 0.0],
                [5.0, 5.0, 5.0],
                [-100.0, 0.0, 0.0],
                [0.0, -500.0, 0.0],
                [0.0, -2.0, 0.0],
                [0.0, 0.0, -800.0],
            ],
        );
        let vel = vec3w(&mut r, vel);
        put_vec(c, RIDER + R_VEL, vel);
        // The contact record the fake overlap query copies into the caller's buffer.
        let rec = HITREC;
        let pos = rand_vec(&mut r);
        put_vec(c, rec + F_HIT, pos);
        let n = vec3w(&mut r, normal);
        put_vec(c, rec + F_HIT_NORMAL, n);
        put32(c, rec + F_HIT_MATERIAL, r.next_u32());
        put_vec(
            c,
            NORMAL_OUT,
            [0xdead_0001, 0xdead_0002, 0xdead_0003, 0xdead_0004],
        );
        stale_vbase(c, &mut r, THIS + AS_RIDER);
    }

    /// `CollideWalls` (air): sub state 9 (answer 0 at once), the hull built from the controller's
    /// answer (zero, one and another nonzero), the hull's flag and sweep direction (snapshot at
    /// the overlap query), a miss (depth below zero) and hits at zero, minus zero and above, the
    /// push-out vector, the velocity moving away from the wall (answer 0, hull destroyed), into
    /// it with the minimal push and with the scaled push (the new velocity through the rider's
    /// RAM), the impact record (snapshot, with `a3` the position's first lane through the trace
    /// log) and `*normal_out`; the result is stored by the wrappers. The call log, the hull
    /// destruction on every path and the RAM are compared.
    #[test]
    fn rider_air_state_collide_walls_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(typed_air, SEEDS, &air_setup, fakes::kernel_map, &[]);
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [
                0x0011_fee8u32,
                0x0013_9a18,
                0x0032_f650,
                0x0033_42d0,
                0x0010_6538,
                0x0011_e098,
                0x0010_5d98,
                0x0032_f708,
            ] {
                assert!(h.contains(&(target, 0)), "{target:#x} not reached");
            }
        });
    }

    // --- RiderRailslideState_CollideWalls. -------------------------------------------------

    fn rs_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003d_0000_0000 ^ 0x13_c140, 0);
        c.pc = 0x0013_c140;
        arm(c);
        clear_logs(c);
        c.g[A0][0] = sx(THIS);
        put32(c, THIS + RS_RIDER, RIDER);
        wall_rider(c, &mut r);
        put_lit(c, LIT_RS_HEAD_ON, -0.9999);
        put_lit(c, LIT_RS_PUSH_OUT, 1.1);
        put_lit(c, LIT_RS_TIME_STEP, 0.1);
        put_lit(c, LIT_RS_ALONG_MIN, 0.3);
        put_lit(c, LIT_RS_ALONG_SCALE, 10.0);
        put_lit(c, LIT_RS_MIN_BOUNCE, 5.0);
        // The rider's forward direction, rail direction, velocity and position.
        let forward = pick(
            &mut r,
            &[[0.0f32, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
        );
        let forward = vec3w(&mut r, forward);
        put_vec(c, RIDER + R_FORWARD, forward);
        let rail_dir = pick(
            &mut r,
            &[
                [1.0f32, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.6, 0.0, 0.8],
                [0.0, 1.0, 0.0],
                [0.0, -0.6, 0.8],
            ],
        );
        let rail_dir = vec3w(&mut r, rail_dir);
        put_vec(c, RIDER + R_FACING, rail_dir);
        let vel = pick(
            &mut r,
            &[
                [0.0f32, 0.0, 0.0],
                [1.0, -10.0, 5.0],
                [0.0, -30.0, 0.0],
                [0.0, 10.0, 0.0],
                [5.0, 5.0, 5.0],
                [-100.0, 0.0, 0.0],
                [0.0, -500.0, 0.0],
                [0.0, -2.0, 0.0],
                [0.0, 0.0, -800.0],
                [3.0, 0.0, -4.0],
            ],
        );
        let vel = vec3w(&mut r, vel);
        put_vec(c, RIDER + R_VEL, vel);
        let pos = pick(
            &mut r,
            &[[10.0f32, 20.0, 30.0], [0.0, 0.0, 0.0], [-5.0, 1.0, 2.0]],
        );
        let pos = vec3w(&mut r, pos);
        put_vec(c, RIDER + R_POS, pos);
        // The rail position: on the rider, close to it, and far from it.
        let off = pick(
            &mut r,
            &[
                [0.0f32, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [5.0, 0.0, 0.0],
                [0.5, 1.0, 1.0],
                [0.0, 3.0, 0.0],
                [1.0, 1.0, 1.0],
            ],
        );
        let p = |i: usize| f32::from_bits(pos[i]);
        let rail = [
            (p(0) + off[0]).to_bits(),
            (p(1) + off[1]).to_bits(),
            (p(2) + off[2]).to_bits(),
            pick(&mut r, &[0u32, 0x3f80_0000]),
        ];
        put_vec(c, THIS + RS_RAIL_POS, rail);
        let timer = pick(&mut r, &[0.0f32, 0.45, 0.6, 1.0, 0.41, 0.3]);
        put32(c, THIS + RS_OFF_RAIL_TIME, timer.to_bits());
        // The contact record the fake overlap query leaves in the old frame: normals head-on,
        // facing, perpendicular and away from the forward direction.
        let normal = pick(
            &mut r,
            &[
                [0.0f32, 1.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, -0.6, 0.8],
                [0.0, 0.6, -0.8],
                [0.6, -0.8, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, -1.0],
                [-0.6, 0.0, 0.8],
            ],
        );
        let rec = HITREC;
        let hit = rand_vec(&mut r);
        put_vec(c, rec + F_HIT, hit);
        let n = vec3w(&mut r, normal);
        put_vec(c, rec + F_HIT_NORMAL, n);
        put32(c, rec + F_HIT_MATERIAL, r.next_u32());
        stale_vbase(c, &mut r, THIS + RS_RIDER);
    }

    /// `CollideWalls` (railslide): sub state 9 (nothing), the hull built from the controller's
    /// answer, a miss, the head-on exit (dot under the threshold), the facing normal flattened
    /// against the forward direction, the push-out vector (snapshot), the rider close to the rail
    /// (the timer grows, over and under 0.5) and far from it (the timer cleared), the rail
    /// position refreshed, the velocity turned along the rail (the normal across the rail: set
    /// along it, otherwise rebuilt), the exit when moving away from the wall, the bounce with the
    /// minimal and the scaled push, the impact record (snapshot; `a3` is the normal's first lane,
    /// compared through the trace log) and the hull's destruction on every path.
    #[test]
    fn rider_railslide_state_collide_walls_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            a_rider_railslide_state_collide_walls,
            SEEDS,
            &rs_setup,
            fakes::kernel_map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [
                0x0011_fee8u32,
                0x0013_9a18,
                0x0032_f650,
                0x0033_42d0,
                0x0010_6538,
                0x0011_e098,
                0x0010_5d98,
                0x0032_f708,
            ] {
                assert!(h.contains(&(target, 0)), "{target:#x} not reached");
            }
        });
    }

    // --- RiderRailslideState_ComputeRailFrame. ---------------------------------------------

    fn typed_rail_frame(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_rider_railslide_state_compute_rail_frame(c);
        store_v0(c, ra);
    }

    fn rail_frame_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003d_0000_0000 ^ 0x13_bd80, 0);
        c.pc = 0x0013_bd80;
        arm(c);
        clear_logs(c);
        c.g[A0][0] = sx(OUTQ);
        c.g[A1][0] = sx(THIS);
        c.g[A2][0] = sx(NVEC);
        put32(c, THIS + RS_RIDER, RIDER);
        let angle = pick(&mut r, &[0.0f32, 0.5, -1.0, 2.0, 3.0]);
        put32(c, THIS + RS_ANGLE, angle.to_bits());
        put_lit(c, LIT_STEEP, 0.92);
        // The sine and cosine the helper answers.
        let sin = pick(&mut r, &[0.0f32, 0.5, -0.8, 1.0]);
        put_script(c, K_SIN, sin.to_bits());
        let cos = pick(&mut r, &[1.0f32, 0.8, -0.6, 0.0]);
        put_script(c, K_COS, cos.to_bits());
        // The normal: shallow, at the threshold (not steep), steep either way.
        let nz = pick(
            &mut r,
            &[0.0f32, 0.5, 0.92, -0.92, 0.95, -0.95, 1.0, 0.3, -0.5],
        );
        let nx = pick(&mut r, &[0.0f32, 0.3, -0.6, 1.0]);
        let ny = pick(&mut r, &[0.0f32, 0.4, -0.8, 1.0]);
        let n = vec3w(&mut r, [nx, ny, nz]);
        put_vec(c, NVEC, n);
        let up_const = pick(
            &mut r,
            &[[0.0f32, 1.0, 0.0], [0.0, 0.8, 0.6], [0.1, 1.0, 0.0]],
        );
        let up_const = vec3w(&mut r, up_const);
        put_vec(c, UP_CONST, up_const);
        // The rider's up row: along and against the shallow direction.
        let up = pick(
            &mut r,
            &[
                [0.0f32, 1.0, 0.0],
                [0.0, -1.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.6, -0.8],
                [0.3, 0.3, 0.9],
            ],
        );
        let up = vec3w(&mut r, up);
        put_vec(c, RIDER + R_UP_ROW, up);
        put_vec(
            c,
            OUTQ,
            [0xbeef_0001, 0xbeef_0002, 0xbeef_0003, 0xbeef_0004],
        );
        stale_vbase(c, &mut r, THIS + RS_RIDER);
    }

    /// `ComputeRailFrame`: the shallow branch (several normals, the up constant, the direction
    /// flipped and not), the threshold boundary (`|nz|` equal to it is shallow), the steep branch
    /// (the cross products, the helper's sine and cosine, both signs of `nz`), the angle in `f12`
    /// at the helper call (logged by the fake and by the trace) and the out quad and result.
    #[test]
    fn rider_railslide_state_compute_rail_frame_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            typed_rail_frame,
            SEEDS,
            &rail_frame_setup,
            fakes::kernel_map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            assert!(h.borrow().contains(&(0x0031_be50, 0)), "sincos not reached");
        });
    }

    // --- RiderRailslideState_ComputeEntryAngle. --------------------------------------------

    fn entry_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003d_0000_0000 ^ 0x13_adc0, 0);
        c.pc = 0x0013_adc0;
        arm(c);
        clear_logs(c);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(NVEC);
        put32(c, THIS + RS_RIDER, RIDER);
        put32(c, THIS + RS_ENTRY_ANGLE, 0xcafe_0001);
        put_lit(c, LIT_ANGLE_NEG, -1.5707964);
        put_lit(c, LIT_ANGLE_POS, 1.5707964);
        put_lit(c, LIT_SHIFT_ADD, 3.1415927);
        put_lit(c, LIT_SHIFT_SUB, 3.1415927);
        let limit = pick(&mut r, &[1.0f32, 0.5, 3.0, 1.6]);
        put_lit(c, LIT_ANGLE_LIMIT, limit);
        // The facing row, the normal and the scripted rail frame: axes and mixtures, so the
        // denominator is zero, positive and negative and the numerator takes every sign.
        let axes = [
            [1.0f32, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [-1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.6, 0.8, 0.0],
            [0.0, 0.6, -0.8],
            [0.5, -0.5, 0.7],
        ];
        let v = pick(&mut r, &axes);
        let facing = vec3w(&mut r, v);
        put_vec(c, RIDER + R_FACING, facing);
        let v = pick(&mut r, &axes);
        let n = vec3w(&mut r, v);
        put_vec(c, NVEC, n);
        let v = pick(&mut r, &axes);
        let frame = vec3w(&mut r, v);
        put_vec(c, FRAMEQ, frame);
        stale_vbase(c, &mut r, THIS + RS_RIDER);
    }

    /// `ComputeEntryAngle`: the rail frame answered through the out buffer at `sp` (called by
    /// address), a zero denominator with a zero, positive and negative numerator, a nonzero
    /// denominator of both signs (the arctangent's argument in `f12`, the quadrant shift added
    /// and subtracted), and the clamp (inside, above the limit, below minus the limit).
    #[test]
    fn rider_railslide_state_compute_entry_angle_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            a_rider_railslide_state_compute_entry_angle,
            SEEDS,
            &entry_setup,
            fakes::kernel_map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [0x0013_bd80u32, 0x0031_c228] {
                assert!(h.contains(&(target, 0)), "{target:#x} not reached");
            }
        });
    }

    // --- RiderGroundState_ctor. ------------------------------------------------------------

    fn typed_ctor(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_rider_ground_state_ctor(c);
        store_v0(c, ra);
    }

    fn ctor_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003d_0000_0000 ^ 0x13_c650, 0);
        c.pc = 0x0013_c650;
        arm(c);
        clear_logs(c);
        let in_charge = pick(&mut r, &[1u32, 0, 1, 0, 5]);
        c.g[A0][0] = sx(CTHIS);
        c.g[A1][0] = sx(in_charge);
        // Old contents the function overwrites (so every store shows).
        for off in (0..0x40).step_by(4) {
            let v = r.next_u32() | 1;
            put32(c, CTHIS + off, v);
        }
        // The rider the state links to: its own embedded one, or (as a base subobject) another
        // at an offset that makes the vtable deltas move.
        let other = CRIDER + 0x10 * (r.next_u32() & 7);
        put32(c, CTHIS + GS_RIDER_LINK, other);
        for base in [CTHIS + GS_RIDER_AT, other] {
            for off in (0x6c0..0x6f0).step_by(4) {
                let v = r.next_u32() | 1;
                put32(c, base + off, v);
            }
            let v = r.next_u32() | 1;
            put32(c, base + R_CLEARED, v);
        }
        // The class' vtables (data in the executable, random words here; the deltas are the
        // halfwords at `+8`).
        for i in 0..(SCRIPT_VT_SIZE / 4) {
            let v = r.next_u32();
            put32(c, SCRIPT_VT + 4 * i, v);
        }
        for i in 0..(RIDER_VT_SIZE / 4) {
            let v = r.next_u32();
            put32(c, RIDER_VT + 4 * i, v);
        }
        stale_vbase(c, &mut r, CTHIS + GS_RIDER_LINK);
    }

    /// `ctor`: constructing the most-derived object (the `cRider` base constructor called with
    /// `inChrg`, the link set; zero and several nonzero flags) and as a base subobject (the
    /// link kept, the vtable copies in the frame with the deltas moved by the subobject offset,
    /// the rider's vtable words pointing into the frame), the focus words and the rider word
    /// cleared, and the result (`this`) stored by the wrappers.
    #[test]
    fn rider_ground_state_ctor_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(typed_ctor, SEEDS, &ctor_setup, fakes::kernel_map, &[]);
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            assert!(
                h.borrow().contains(&(0x0011_b698, 0)),
                "cRider ctor not reached"
            );
        });
    }
}
