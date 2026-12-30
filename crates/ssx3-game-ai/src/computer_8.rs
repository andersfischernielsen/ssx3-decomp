//! `src/ai/computer.cpp` and `src/seg/seg_1218.cpp` (`ComputerActorRider`, the rider AI), native
//! (`docs/plans/single-loop.md`, cluster n7, list `list-n7-ai-computer-8`):
//! `ComputerActorRider_PickRandomTrick`, `Rider_AddWipeoutRecoveryBoost`,
//! `ComputerActorRider_ComputeSteerFlat`, `ComputerActorRider_CruiseChaseRival`, the constructor
//! `ComputerActorRider_ctor` and `ComputerActorRider_Init`.
//!
//! The AI actor's own fields are the typed `ComputerFields`; the AI manager and the pad stay in
//! guest RAM where the register-level code reads them, through the named offsets below; the rider is the typed `Rider` (its vtable
//! words stay raw). Everything the bodies call (the random
//! generator, the BE library getters, the animation controller, the steering helpers, the jump
//! marker search, the rider constructors, ...) is still register-level and stays a
//! `gcall` / `gvcall` by address, so the call logs match the old bodies'. The old bodies leave a
//! float in `f12` only where it is the argument they were given (`PickRandomTrick`'s height,
//! which every callee sees, and `Rider_AddWipeoutRecoveryBoost`'s boost, which is the float the
//! getter answered in `f0`); nothing else touches `f12` / `f13`.
//!
//! Floats: FPU arithmetic through [`FpuF32`] in the old operation order, the VU0 macro code (dot
//! products, the normalisation, the scaling and the sum) through [`VuF32`] lane by lane, as the
//! other units of this crate. The `.lit4` constants are read from guest memory (`gp - off`) where
//! the old bodies loaded them (the tick pass patches that pool); literals the old bodies built
//! with `lui` (0.5, 1.0, 31.0, 200.0, 300.0) are plain constants.
//!
//! `ComputerActorRider_ctor` lends the old frame's 0x140 bytes (`scratch::lend`) only for the
//! case of a base subobject (`in_charge == 0`, never used by the game: every caller passes 1):
//! the rider's script-object and rider vtables are copied there (with their `this` deltas
//! adjusted) and the rider points at the copies, at the addresses the old body left it (the
//! pointers outlive the constructor, so the lend keeps the old frame's size).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the copy loops, register
//! saves, VU0 register / accumulator / `Q` leftovers, FCC leftovers, `f0`..`f3` and the other
//! scratch float registers, the stale `a1`..`a3` of calls whose callee does not take them, the
//! scratch vectors the old bodies spill into their frames (only the buffers a callee reads or
//! fills are lent guest memory), and the dead range checks of `PickRandomTrick` (the
//! trick index is `rand % 15`, so it is never -1 and always below 15). Every callee's `v0` is
//! taken as its low 32 bits. No tick-rate conversion applies: no value here is a time step.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_owner::{
    ComputerFields, OWN_FIELDS, read_computer_fields, with_computer_fields,
};
use ssx3_game_base::race::{GameModule, ai_table_word, read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ----------------------------------------------------

/// `u32 RandU()` (0x317810).
const RAND_U: u32 = 0x0031_7810;
/// `BELibrary_GetInstance()` (0x14dc80).
const GET_BE_INSTANCE: u32 = 0x0014_dc80;
/// `int ComputerActorRider_FindJumpMarker(self, dist, o0 /*a2*/, o1 /*a3*/, o2 /*t0*/, o3 /*t1*/,
/// o4 /*t2*/)` (0x10b980).
const FIND_JUMP_MARKER: u32 = 0x0010_b980;
/// `int ComputerActorRider_SelectTargetRider(self, int *out)` (0x10bd10).
const SELECT_TARGET_RIDER: u32 = 0x0010_bd10;
/// `EA_MemSet(dst, value, size)` (0x3e6448) and `ComputerActorRider_ResetTrickCounts(this)`
/// (0x10d170): the old `Init` called them by address; the typed one clears natively.
#[cfg(test)]
const MEM_SET: u32 = 0x003e_6448;
#[cfg(test)]
const RESET_TRICK_COUNTS: u32 = 0x0010_d170;

// --- Guest data and constants. -------------------------------------------------------------------

/// The AI manager pointer, at `gp - 0x848`.
const AI_MANAGER_PTR: u32 = 0x848;
/// The think-handler table (8-byte entries): `+0xf38` selects the entry copied to `+0xf44`.
const THINK_TABLE: u32 = 0x0043_cf20;
/// The zero vector the targets `+0xe50` / `+0xe60` start from.
const ZERO_VECTOR: u32 = 0x004f_f130;
/// The script-object vtable (0x48 bytes), the rider vtable (0xb0 bytes), the script-rider vtable
/// (not copied) and the AI vtable the constructor installs.
const SCRIPT_OBJECT_VTABLE: u32 = 0x0045_8618;
const RIDER_VTABLE: u32 = 0x0045_8660;
const SCRIPT_RIDER_VTABLE: u32 = 0x0045_9b90;
const AI_VTABLE: u32 = 0x0045_85f0;

/// The `.lit4` constants (offsets below `gp`): the steering scale of `ComputeSteerFlat` and, for
/// `CruiseChaseRival`, 1/2pi, 2pi and the angle thresholds 90, 50 and 15 degrees.
const LIT_FLAT_SCALE: u32 = 0x7ff0;
const LIT_INV_2PI: u32 = 0x7fbc;
const LIT_2PI: u32 = 0x7fb8;
const LIT_BEHIND: u32 = 0x7fb4;
const LIT_WIDE: u32 = 0x7fb0;
const LIT_NARROW: u32 = 0x7fac;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const THIRTY_ONE: FpuF32 = FpuF32(0x41f8_0000);
/// 200.0: the distance beyond which a slower rival makes the AI accelerate.
const FAR: FpuF32 = FpuF32(0x4348_0000);
/// 300.0: how far ahead of the rival the AI aims.
const AIM_AHEAD: VuF32 = VuF32(0x4396_0000);

// --- Field offsets. ------------------------------------------------------------------------------

/// The AI actor (`ComputerActorRider`): the rider it drives (the ground motion's `_vb$6cRider`
/// word, a typed `VbPtr` read with `vbase`), the marker
/// distance (`ComputerFields::desired_speed`, handed to `FindJumpMarker` as a pointer), the AI
/// vtable and the think handler (`cruiseLogic`, `ComputerFields` leaves it raw). The computer's
/// named fields go through `ComputerFields` at `+OWN_FIELDS`.
const AI_RIDER: u32 = 0x18;
const AI_MARKER_DIST: u32 = OWN_FIELDS;
const AI_VTABLE_PTR: u32 = 0xde8;
const AI_THINK: u32 = 0xf44;
/// The embedded rider (`this + 0xf50`) of the most-derived object.
const AI_EMBEDDED_RIDER: u32 = 0xf50;

/// The rider's motion object (its vtable pointer at the first word); the other fields are read
/// through the typed rider.
const R_IFACE: u32 = 0x6c0;
/// The rider's vtable words the constructor sets: the script-object, the script-rider and the
/// rider vtable pointers.
const R_SCRIPT_OBJECT_VT: u32 = 0x6e8;
const R_SCRIPT_RIDER_VT: u32 = 0x6d0;
const R_RIDER_VT: u32 = 0x6c0;
/// The motion object's virtual slots: the rider index (7), the velocity getter (2), the position
/// getter (5) and "is busy" (8).
const SLOT_INDEX: u32 = 7;
const SLOT_VELOCITY: u32 = 2;
const SLOT_POSITION: u32 = 5;
const SLOT_BUSY: u32 = 8;
/// The AI manager: the rider list holder (the `GameModule`; its `ai` is the array).
const AIM_HOLDER: u32 = 0x84;
/// The pad: the control flags (the steering field is six bits at bit 20) and the second word
/// (the low six bits are the speed request).
const PAD_FLAGS: u32 = 0;
const PAD_SPEED: u32 = 4;
const PAD_STEER_KEEP: u32 = 0xfc0f_ffff;
const PAD_STEER_SHIFT: u32 = 20;
const PAD_SPEED_MASK: u32 = 0x3f;
const PAD_SPEED_FULL: u32 = 0x1f;

/// The links of the most-derived object to its embedded rider (the `_vb$6cRider` words gcc
/// stores before `Rider_ctor`, `vbase::RIDER_HANDLER_VBASES`), in store order; the last one is
/// the ground motion's (`AI_RIDER`).
const RIDER_LINKS: [u32; 31] = [
    0xd20, 0xc70, 0xb40, 0xb00, 0xaf0, 0xad0, 0x9c0, 0x610, 0x520, 0x470, 0x3b0, 0x3a0, 0x398,
    0x384, 0x364, 0x358, 0x340, 0x2b8, 0x2a4, 0x288, 0x224, 0x200, 0x1f0, 0x1e4, 0x1c0, 0x1b0,
    0x100, 0xa0, 0x70, 0x24, 0x18,
];

// --- Helpers. ------------------------------------------------------------------------------------

fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// The size of the computer's own fields.
const OWN_LEN: u32 = 0x160;

/// The computer's own fields.
fn fields(this: u32) -> u32 {
    at(this, OWN_FIELDS)
}

/// The cruise logic index (`ComputerFields::cruise_logic_id`).
fn set_jump_state(c: &mut Cpu, this: u32, state: i16) {
    with_computer_fields(c, fields(this), |f| f.cruise_logic_id = state);
}

/// The computer's target rider slot (`ComputerFields::target_id`).
fn target_id(c: &mut Cpu, this: u32) -> u32 {
    read_computer_fields(c, fields(this), |f| f.target_id) as u32
}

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
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A VU result as an FPU value (the bits move through `qmfc2` / `cfc2` and `mtc1`).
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

/// `a * s` for a broadcast scalar (`vmul` with a `.x` broadcast).
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The lent buffers of `CruiseChaseRival`: the steer target at `+0`, the aim point at `+0x10`,
/// the five jump marker outputs at `+0x20..+0x34` and the selector's word at `+0x34`.
const CHASE_BYTES: u32 = 0x40;
const CHASE_AIM: u32 = 0x10;
const CHASE_MARKER: u32 = 0x20;
const CHASE_SELECTED: u32 = 0x34;

/// Copy the eight-byte think-handler table entry `entry` to the actor's handler words (the old
/// bodies' `ldl` / `ldr` and `sdl` / `sdr` pair).
fn set_think(c: &mut Cpu, this: u32, entry: u32) {
    let src = THINK_TABLE + 8 * entry;
    let lo = rd32(c, src);
    let hi = rd32(c, src + 4);
    wr32(c, at(this, AI_THINK), lo);
    wr32(c, at(this, AI_THINK + 4), hi);
}

// --- ComputerActorRider_PickRandomTrick. ---------------------------------------------------------

/// `int ComputerActorRider_PickRandomTrick(ComputerActorRider *self, float height /*f12*/)`
/// (0x10cbe0, `cComputer::chooseRandomGrab`): pick a random trick kind `rand % 15`, record the
/// height, look up its animation through the BAG trick interface and the rider's motion index, and
/// answer -1 when the animation's trigger time (in units of the rider's trick skill factor) is
/// later than the height allows. Otherwise record the wait (`+0xe2c`, trigger time minus the
/// shorter time) and the slack (`+0xe34`, height minus trigger time), count the pick in the
/// random-trick counters (`+0xe7c`) and answer the kind. The fitted / uber picked flags are
/// cleared, the height recorded, before anything is rolled.
pub fn computer_actor_rider_pick_random_trick(c: &mut Cpu, this: u32, height: FpuF32) -> R<u32> {
    with_computer_fields(c, fields(this), |f| {
        f.is_uber = 0;
        f.is_tweak = 0;
        f.grab_start_time = height.to_f32();
    });
    let kind = gcall(c, RAND_U, NO_ARGS)? % 15;
    let _be = gcall(c, GET_BE_INSTANCE, NO_ARGS)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 6)?;
    let rider = vbase(c, at(this, AI_RIDER));
    let _motion = gvcall(c, at(rider, R_IFACE), 0, SLOT_INDEX, &[])?;
    let anim = ssx3_game_be::beintbagt::call_bebagtint_get_trick_field0(c, kind)?;
    let rider = vbase(c, at(this, AI_RIDER));
    crate::rider_16::call_rider_get_trick_skill_factor(c, rider)?;
    let skill = FpuF32(c.f[0]);
    let rider = vbase(c, at(this, AI_RIDER));
    let ctl = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::rideranimbase::call_anim_controller_get_current_anim_trigger_time(
        c, ctl, anim, 2,
    )?;
    let trigger = FpuF32(c.f[0]).div(skill);
    let rider = vbase(c, at(this, AI_RIDER));
    let ctl = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::rideranimbase::call_anim_controller_get_current_anim_trigger_time(
        c, ctl, anim, 1,
    )?;
    let shorter = FpuF32(c.f[0]).div(skill);
    if height.lt(trigger) {
        return Ok(u32::MAX);
    }
    with_computer_fields(c, fields(this), |f| {
        f.hold_to_land_time = (trigger - shorter).to_f32();
        f.grab_end_time = (height - trigger).to_f32();
        // `kind` is `rand % 15`.
        let count = &mut f.grab_history_counter[kind as usize];
        *count = count.wrapping_add(1);
    });
    Ok(kind)
}

// --- Rider_AddWipeoutRecoveryBoost. --------------------------------------------------------------

/// `void Rider_AddWipeoutRecoveryBoost(Rider *rider)` (0x10f280, `cRider::flagEventWipeoutRecover`):
/// add the boost the rider's metrics earned for recovering from a wipeout (kind 1; the amount
/// travels in `f12`).
/// `flag` is the caller's `a1`, passed on untouched to `GetRecoveryBoost`, which reads it.
pub fn rider_add_wipeout_recovery_boost(c: &mut Cpu, rider: u32, flag: u32) -> R<()> {
    let metrix = read_rider(c, rider, |r| r.metrix);
    crate::ridermetrix_5::call_get_recovery_boost(c, metrix, flag)?;
    crate::computer_3::call_rider_add_boost(c, rider, 1, c.f[0])?;
    Ok(())
}

// --- ComputerActorRider_ComputeSteerFlat. --------------------------------------------------------

/// `float ComputerActorRider_ComputeSteerFlat(ComputerActorRider *self, const Vec4 *dir)`
/// (0x100250, `cComputer::calcTilt`): the steering for direction `dir` on flat ground. With the
/// rider's forward axis `a` (`+0x1a0`) and side axis `b` (`+0x1c0`): `u = normalize(dir - a *
/// dot(dir, a))`, steer `r = -dot(u, b)`; answered as is when the flatness factor (`self +
/// 0xdf4`) is 1, else `r * scale * factor` (`scale` the `.lit4` at `gp - 0x7ff0`).
pub fn computer_actor_rider_compute_steer_flat(c: &mut Cpu, this: u32, dir: u32) -> FpuF32 {
    let rider = vbase(c, at(this, AI_RIDER));
    let (forward, side) = read_rider(c, rider, |r| (lanes(r.matrix[0]), lanes(r.matrix[2])));
    let v = rdq(c, dir);
    let along = vdot(v, forward);
    let rest = vsub(v, vscale(forward, along));
    let inv = VuF32::rsqrt(VuF32::ONE, vdot(rest, rest));
    let unit = vscale(rest, inv);
    let factor = FpuF32::from_f32(read_computer_fields(c, fields(this), |f| f.accuracy));
    let steer = -fp(vdot(unit, side));
    if factor.eq_s(FpuF32::ONE) {
        steer
    } else {
        let scale = lit(c, LIT_FLAT_SCALE);
        (steer * scale) * factor
    }
}

// --- ComputerActorRider_CruiseChaseRival. --------------------------------------------------------

/// Set the pad's speed request (the low six bits of its second word) to 0x1f.
fn request_full_speed(c: &mut Cpu, pad: u32) {
    let word = rd32(c, at(pad, PAD_SPEED));
    wr32(
        c,
        at(pad, PAD_SPEED),
        (word & !PAD_SPEED_MASK) | PAD_SPEED_FULL,
    );
}

/// `void ComputerActorRider_CruiseChaseRival(ComputerActorRider *self, ControlInput *pad)`
/// (0x100b90, `cComputer::attackTargetCruise`): the "chase the rival" cruise step. The rival is AI
/// rider slot `self + 0xe70`; its record in the rider (`slot * 0x24`: distance `+8`, heading
/// `+0xc`) gives the heading difference, wrapped to [-pi, pi]; own speed is the length of the
/// rider's velocity, the rival's that of the velocity its motion object answers (slot 2).
///
/// - behind (|angle| above 90 degrees): steer at the path (`GetSteerTarget`, `ComputeSteer`); when
///   the rival is farther than 200 and slower than the rider, set the pad's speed request to
///   0x1f;
/// - otherwise aim 300 units ahead of the rival (its position, slot 5, plus its normalised
///   velocity times 300): within 15 degrees crouch and boost, within 50 degrees or slower than
///   the rival cruise-crouch, else (the rival slower) set the speed request; then steer at that
///   point (`ComputeSteer` on the aim point, which is left in the lent memory at `+0x10`);
/// - pack the steering (`* 31`, six bits at bit 20) into the pad flags, then resolve the jump
///   state: a jump marker (think entry 0, rival slot -1), no target rider (entry 1, state 1), or
///   a target the rival is not busy with (slot 8; entry 2, state 2).
///
/// The callees read and fill lent buffers ([`CHASE_BYTES`]); the selector's word is set to 1
/// first.
pub fn computer_actor_rider_cruise_chase_rival(c: &mut Cpu, this: u32, pad: u32) -> R<()> {
    lend(c, CHASE_BYTES, |c, buf| {
        let gp = c.g[GP][0] as u32;
        let ai = rd32(c, gp.wrapping_sub(AI_MANAGER_PTR));
        let target = target_id(c, this);
        let model = vbase(c, at(this, AI_RIDER));
        let holder = rd32(c, at(ai, AIM_HOLDER));
        let array = c.read_object::<GameModule, _>(holder, |g| g.ai);
        // The target is an AI index (below the six relations).
        let (angle_to, heading) = read_rider(c, model, |r| {
            let angle = r
                .relations
                .get(target as usize)
                .map_or(0, |p| p.angle.to_bits());
            (FpuF32(angle), FpuF32::from_f32(r.path_heading))
        });
        let diff = angle_to - heading;

        // floor(diff / 2pi + 0.5): the wrapped angle is diff - floor * 2pi.
        let t = diff * lit(c, LIT_INV_2PI) + HALF;
        let mut whole = FpuF32::from_i32(t.to_i32());
        if t.lt(whole) {
            whole = whole - FpuF32::ONE;
        }
        let velocity = lanes(read_rider(c, model, |r| r.velocity));
        let own_speed = fp(VuF32::sqrt(vdot(velocity, velocity)));
        let rival = ai_table_word(c, array, target);
        let iface = at(rival, R_IFACE);
        let wrapped = diff - whole * lit(c, LIT_2PI);
        let behind_limit = lit(c, LIT_BEHIND);
        let angle = wrapped.abs();
        let vel = gvcall(c, iface, 0, SLOT_VELOCITY, &[])?;
        let rival_velocity = c.peek_at(&[vel], |c| rdq(c, vel));
        let rival_speed = fp(VuF32::sqrt(vdot(rival_velocity, rival_velocity)));

        let steer = if behind_limit.lt(angle) {
            // Behind the rival: steer at the path.
            crate::computer_think::call_steer_target(c, buf, this)?;
            crate::computer::call_computer_actor_rider_compute_steer(c, this, buf)?;
            let steer = FpuF32(c.f[0]);
            let target = target_id(c, this);
            let model = vbase(c, at(this, AI_RIDER));
            let dist = read_rider(c, model, |r| {
                FpuF32(
                    r.relations
                        .get(target as usize)
                        .map_or(0, |p| p.distance.to_bits()),
                )
            });
            if FAR.lt(dist) && rival_speed.lt(own_speed) {
                request_full_speed(c, pad);
            }
            steer
        } else {
            // Ahead: aim 300 units in front of the rival.
            let vel = gvcall(c, iface, 0, SLOT_VELOCITY, &[])?;
            let v = c.peek_at(&[vel], |c| rdq(c, vel));
            let inv = VuF32::rsqrt(VuF32::ONE, vdot(v, v));
            let direction = vscale(v, inv);
            let pos = gvcall(c, iface, 0, SLOT_POSITION, &[])?;
            let ahead = vscale(direction, AIM_AHEAD);
            let aim = vadd(c.peek_at(&[pos], |c| rdq(c, pos)), ahead);
            wrq(c, at(buf, CHASE_AIM), aim);
            let wide = lit(c, LIT_WIDE);
            if angle.lt(wide) {
                let narrow = lit(c, LIT_NARROW);
                if angle.lt(narrow) {
                    crate::computer_6::call_computer_actor_rider_crouch_and_boost(c, this, pad)?;
                } else {
                    crate::race_state::call_computer_actor_rider_set_cruise_crouch(c, this, pad)?;
                }
            } else if own_speed.lt(rival_speed) {
                crate::race_state::call_computer_actor_rider_set_cruise_crouch(c, this, pad)?;
            } else if rival_speed.lt(own_speed) {
                request_full_speed(c, pad);
            }
            crate::computer::call_computer_actor_rider_compute_steer(c, this, at(buf, CHASE_AIM))?;
            FpuF32(c.f[0])
        };

        // Pack the steering into the pad flags.
        let flags = rd32(c, at(pad, PAD_FLAGS)) & PAD_STEER_KEEP;
        let level = ((steer * THIRTY_ONE).to_i32() as u32) & 0x3f;
        wr32(c, at(buf, CHASE_SELECTED), 1);
        wr32(c, at(pad, PAD_FLAGS), flags | (level << PAD_STEER_SHIFT));

        // The jump state: a marker, no target rider, or a target the rival is not busy with.
        let outs = at(buf, CHASE_MARKER);
        c.g[T0][0] = sx(at(outs, 8));
        c.g[T1][0] = sx(at(outs, 0xc));
        c.g[T2][0] = sx(at(outs, 0x10));
        let marker = at(this, AI_MARKER_DIST);
        let found = gcall(c, FIND_JUMP_MARKER, [this, marker, outs, at(outs, 4)])?;
        if found != 0 {
            with_computer_fields(c, fields(this), |f| f.target_id = -1);
            set_think(c, this, 0);
            set_jump_state(c, this, 0);
            return Ok(());
        }
        let selected = gcall(c, SELECT_TARGET_RIDER, [this, at(buf, CHASE_SELECTED)])?;
        let out = rd32(c, at(buf, CHASE_SELECTED));
        if selected == 0 {
            set_think(c, this, 1);
            set_jump_state(c, this, 1);
            return Ok(());
        }
        if out != 0 {
            return Ok(());
        }
        let target = target_id(c, this);
        let other = ai_table_word(c, array, target);
        if gvcall(c, at(other, R_IFACE), 0, SLOT_BUSY, &[])? != 0 {
            return Ok(());
        }
        set_think(c, this, 2);
        set_jump_state(c, this, 2);
        Ok(())
    })
}

// --- ComputerActorRider_ctor. --------------------------------------------------------------------

/// Copy `bytes` bytes (a multiple of four) from `from` to `to`, word by word.
fn copy_words(c: &mut Cpu, from: u32, to: u32, bytes: u32) {
    for k in 0..bytes / 4 {
        let w = rd32(c, at(from, 4 * k));
        wr32(c, at(to, 4 * k), w);
    }
}

/// `cComputer *ComputerActorRider_ctor(cComputer *this, bool in_charge, bool is_actor)` (0x108c80,
/// `cComputer::cComputer`): as the most-derived object (`in_charge`) point every virtual-base link
/// at the embedded rider (`this + 0xf50`) and construct it; then the `cRiderHandler` base
/// (`RiderBase_ctor(this, 0)`) and the rider's three vtables (script object 0x458618, script
/// rider 0x459b90, rider 0x458660). As a base subobject copy the script-object and rider vtables
/// into lent memory, adjust their `this` deltas by the subobject offset (gcc 2.9x thunks) and
/// point the rider at the copies. Then the AI vtable (`+0xde8`), the rider's actor flag (`+0x878`, when
/// `is_actor`) and `ComputerActorRider_Init(this)`; answers `this`.
pub fn computer_actor_rider_ctor(
    c: &mut Cpu,
    this: u32,
    in_charge: bool,
    is_actor: bool,
) -> R<u32> {
    if in_charge {
        construct(c, this, None, is_actor)
    } else {
        // The copies' addresses stay in the rider after the constructor (as the old body left
        // them): the lend is the old frame's size, so they are the old addresses.
        lend(c, 0x140, |c, buf| construct(c, this, Some(buf), is_actor))
    }
}

/// The constructor's body; `copies` is the lent memory of the vtable copies of a base subobject
/// (`None`: the most-derived object).
fn construct(c: &mut Cpu, this: u32, copies: Option<u32>, is_actor: bool) -> R<u32> {
    if copies.is_none() {
        let rider = at(this, AI_EMBEDDED_RIDER);
        // The `_vb$6cRider` words (typed `VbPtr`s once `RiderBase_ctor` adopts them).
        for off in RIDER_LINKS {
            set_vbase(c, at(this, off), rider);
        }
        crate::rider_24::call_rider_ctor(c, rider)?;
    }
    crate::computer_12::call_rider_base_ctor(c, this, 0)?;
    // The computer's own fields after the handler are a typed object from here on.
    c.object::<ComputerFields>(fields(this));
    let rider = vbase(c, at(this, AI_RIDER));
    wr32(c, at(rider, R_SCRIPT_OBJECT_VT), SCRIPT_OBJECT_VTABLE);
    wr32(c, at(rider, R_SCRIPT_RIDER_VT), SCRIPT_RIDER_VTABLE);
    wr32(c, at(rider, R_RIDER_VT), RIDER_VTABLE);
    if let Some(buf) = copies {
        // A base subobject: the vtables are copied into lent memory and their `this` deltas
        // (the halfwords at +8 of the script-object vtable, +8 and +0xa0 of the rider
        // vtable) moved by the subobject's offset from the embedded rider's owner.
        let delta = this.wrapping_sub(rider.wrapping_sub(AI_EMBEDDED_RIDER));
        copy_words(c, SCRIPT_OBJECT_VTABLE, buf, 0x48);
        wr32(c, at(rider, R_SCRIPT_OBJECT_VT), buf);
        let d0 = (c.lhu(at(SCRIPT_OBJECT_VTABLE, 8)) as u32).wrapping_add(delta);
        c.sh(at(buf, 8), d0 as u64);
        copy_words(c, RIDER_VTABLE, at(buf, 0x50), 0xb0);
        let d1 = (c.lhu(at(RIDER_VTABLE, 8)) as u32).wrapping_add(delta);
        let d2 = (c.lhu(at(RIDER_VTABLE, 0xa0)) as u32).wrapping_add(delta);
        wr32(c, at(rider, R_RIDER_VT), at(buf, 0x50));
        c.sh(at(buf, 0x58), d1 as u64);
        c.sh(at(buf, 0xf0), d2 as u64);
    }
    wr32(c, at(this, AI_VTABLE_PTR), AI_VTABLE);
    if is_actor {
        let rider = vbase(c, at(this, AI_RIDER));
        with_rider(c, rider, |r| r.is_actor = 1);
    }
    call_computer_actor_rider_init(c, this)?;
    Ok(this)
}

// --- ComputerActorRider_Init. --------------------------------------------------------------------

/// `void ComputerActorRider_Init(cComputer *this)` (0x108e88, `cComputer::Init`): reset the AI
/// state (`+0xe0c` and `+0xe70` to -1, the counters at `0xdf0..0xe78` and the jump state to 0, the
/// two targets at `+0xe50` / `+0xe60` from the zero vector at 0x4ff130), set the difficulty
/// (`InitDifficulty_2`), the flatness factor `+0xdf4` to 1.0, the think handler (entry 1 of the
/// table at 0x43cf20 into `+0xf44`, index `+0xf38` = 1), clear the three 0x3c-byte pick plans
/// (`+0xe7c`, `+0xeb8`, `+0xef4`) and reset the trick counts.
pub fn computer_actor_rider_init(c: &mut Cpu, this: u32) -> R<()> {
    let zero = floats(rdq(c, ZERO_VECTOR));
    with_computer_fields(c, fields(this), |f| {
        f.grab_id = -1;
        f.is_spin_trick = 0;
        f.is_gonna_mess_up = 0;
        f.is_natural_air = 0;
        f.to_rail = 0;
        f.is_uber = 0;
        f.is_tweak = 0;
        f.to_pipe = 0;
        f.hold_to_land_time = 0.0;
        f.spin_axis = 0.0;
        f.flip_axis = 0.0;
        f.grab_start_time = 0.0;
        f.grab_end_time = 0.0;
        f.desired_speed = 0.0;
        f.wander_time = 0;
        f.bad_heading_time = 0;
        f.cruise_logic_id = 0;
        f.block_timer = 0.0;
        f.should_i_block = 0;
        f.start_jump_pos = zero;
        f.board_press_timer = 0;
        f.end_jump_pos = zero;
    });
    c.lend_span(fields(this), OWN_LEN, |c| {
        crate::computer_2::call_computer_actor_rider_init_difficulty_2(c, this)
    })?;
    with_computer_fields(c, fields(this), |f| {
        f.target_id = -1;
        f.accuracy = 1.0;
    });
    set_think(c, this, 1);
    set_jump_state(c, this, 1);
    // The three pick plans (`grab_history_counter`, `uber_history_counter`,
    // `tweak_history_counter`, 0x3c bytes each), which the old body cleared with `EA_MemSet`
    // through the pointer, then `ResetTrickCounts` (typed in this crate), which clears them again.
    with_computer_fields(c, fields(this), |f| {
        f.grab_history_counter = [0; 15];
        f.uber_history_counter = [0; 15];
        f.tweak_history_counter = [0; 15];
    });
    crate::computer_2::computer_actor_rider_reset_trick_counts(c, this);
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
fn done_ret(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_computer_actor_rider_pick_random_trick(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_pick_random_trick)
}

fn e_computer_actor_rider_pick_random_trick(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_pick_random_trick(
        c,
        a.w(0),
        a.f(0),
    )?))
}

fn a_rider_add_wipeout_recovery_boost(c: &mut Cpu) {
    adapt(c, e_rider_add_wipeout_recovery_boost)
}

fn e_rider_add_wipeout_recovery_boost(c: &mut Cpu, a: &Args) -> Done {
    rider_add_wipeout_recovery_boost(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_compute_steer_flat(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_compute_steer_flat)
}

fn e_computer_actor_rider_compute_steer_flat(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(computer_actor_rider_compute_steer_flat(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_computer_actor_rider_cruise_chase_rival(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_cruise_chase_rival)
}

fn e_computer_actor_rider_cruise_chase_rival(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_cruise_chase_rival(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (in_charge, is_actor) = (arg64(c, 1) != 0, arg64(c, 2) != 0);
    let r = computer_actor_rider_ctor(c, arg(c, 0), in_charge, is_actor);
    done_ret(c, ra, r);
}

fn a_computer_actor_rider_init(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_init)
}

fn e_computer_actor_rider_init(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_init(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ComputerActorRider_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_init(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00108e88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_init)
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
        let r = computer_actor_rider_init(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00108c80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let (in_charge, is_actor) = (ssx3_ee_rt::cpu::sx(x1) != 0, ssx3_ee_rt::cpu::sx(x2) != 0);
        let r = computer_actor_rider_ctor(c, x0, in_charge, is_actor);
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_AddWipeoutRecoveryBoost called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_add_wipeout_recovery_boost(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010f280;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_add_wipeout_recovery_boost)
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
        let r = rider_add_wipeout_recovery_boost(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_PickRandomTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_pick_random_trick(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010cbe0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_pick_random_trick)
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
        let r = computer_actor_rider_pick_random_trick(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_cbe0,
        a_computer_actor_rider_pick_random_trick,
        "ComputerActorRider_PickRandomTrick",
    ),
    (
        0x0010_f280,
        a_rider_add_wipeout_recovery_boost,
        "Rider_AddWipeoutRecoveryBoost",
    ),
    (
        0x0010_0250,
        a_computer_actor_rider_compute_steer_flat,
        "ComputerActorRider_ComputeSteerFlat",
    ),
    (
        0x0010_0b90,
        a_computer_actor_rider_cruise_chase_rival,
        "ComputerActorRider_CruiseChaseRival",
    ),
    (
        0x0010_8c80,
        a_computer_actor_rider_ctor,
        "ComputerActorRider_ctor",
    ),
    (
        0x0010_8e88,
        a_computer_actor_rider_init,
        "ComputerActorRider_Init",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, LiveQuads, Rng, SP as STACK, fill, hold_live};
    use ssx3_game_base::race::Ai;

    /// The computer's flatness factor (`ComputerFields::accuracy`) and target slot (`target_id`).
    const AI_FLAT_FACTOR: u32 = 0xdf4;
    const AI_TARGET: u32 = 0xe70;

    const HOLDER_ARRAY: u32 = 0xc;
    const ARRAY_RIDERS: u32 = 0x28;

    /// The gate word of this unit's fakes (the real bodies run when it is off) and the call
    /// counters of the fakes.
    const GATE: u32 = DATA + 0x6710;
    const MAGIC: u32 = 0x5e07_0071;
    const C_RAND: u32 = 0;
    const C_FIELD: u32 = 1;
    const C_SKILL: u32 = 2;
    const C_TRIGGER: u32 = 3;
    const C_BOOST: u32 = 4;
    const C_STEER: u32 = 5;
    const C_FIND: u32 = 6;
    const C_SELECT: u32 = 7;
    const C_VEL: u32 = 8;
    const C_POS: u32 = 9;
    const C_BUSY: u32 = 10;
    const C_INDEX: u32 = 11;
    const C_TOUCH: u32 = 12;

    /// Fixture data (`DATA + 0x10000..0x40000`).
    const F: u32 = DATA + 0x10000;
    /// The answers the fakes give: words and tables.
    const ANS: u32 = DATA + 0x30000;
    /// The result word the wrappers store `v0` / `f0` in.
    const RET: u32 = ANS + 0x60;
    /// The fakes' call counters.
    const CNT: u32 = ANS + 0x80;
    const T_RAND: u32 = ANS + 0x100;
    const T_FIELD: u32 = ANS + 0x140;
    const T_SKILL: u32 = ANS + 0x160;
    const T_TRIGGER: u32 = ANS + 0x180;
    const T_BOOST: u32 = ANS + 0x1a0;
    const T_STEER: u32 = ANS + 0x1c0;
    const T_FIND: u32 = ANS + 0x1e0;
    const T_SELECT_OUT: u32 = ANS + 0x200;
    const T_SELECT_RET: u32 = ANS + 0x220;
    const T_BUSY: u32 = ANS + 0x240;
    const T_INDEX: u32 = ANS + 0x260;
    const T_VEL: u32 = ANS + 0x300;
    const T_POS: u32 = ANS + 0x380;
    /// What the fakes record: the quads `ComputeSteer` was given and the registers
    /// `FindJumpMarker` was called with.
    const REC_QUAD: u32 = ANS + 0x1000;
    const REC_MARKER: u32 = ANS + 0x1200;

    // The rider's fields as the fixtures write them raw.
    const R_ANIM_CTL: u32 = 0x784;
    const R_METRIX: u32 = 0x790;
    const R_AXIS_FORWARD: u32 = 0x1a0;
    const R_AXIS_SIDE: u32 = 0x1c0;
    const R_HEADING: u32 = 0x4cc;
    const R_VELOCITY: u32 = 0x1e0;
    /// The relations: 0x24 bytes each, the distance and the angle.
    const REC_SIZE: u32 = 0x24;
    const REC_DIST: u32 = 0x8;
    const REC_HEADING: u32 = 0xc;

    // The objects.
    const THIS: u32 = F;
    const RIDER: u32 = F + 0x2000;
    const ANIMCTL: u32 = F + 0x3000;
    const VT: u32 = F + 0x3400;
    const AIMGR: u32 = F + 0x3800;
    const HOLDER: u32 = F + 0x3840;
    const ARRAY: u32 = F + 0x3880;
    const MODEL: u32 = F + 0x4000;
    const RIVALS: u32 = F + 0x6000;
    const RIVAL_SIZE: u32 = 0x800;
    const PAD: u32 = F + 0x5000;
    const THIS2: u32 = F + 0xa000;
    const RIDER2: u32 = F + 0xc000;

    /// Guest functions the fixtures' vtables point at (all faked here): the motion object's
    /// rider index, velocity, position and "is busy".
    const FN_INDEX: u32 = 0x0014_06f0;
    const FN_VELOCITY: u32 = 0x0014_06b0;
    const FN_POSITION: u32 = 0x0014_06d0;
    const FN_BUSY: u32 = 0x0014_0700;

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

    /// A float from `pool`, now and then arbitrary edge bits.
    fn rp(r: &mut Rng, pool: &[f32]) -> u32 {
        if r.next_u32() % 16 == 0 {
            return r.edge_f32();
        }
        pool[r.next_u32() as usize % pool.len()].to_bits()
    }

    fn rq(c: &mut Cpu, r: &mut Rng, a: u32) {
        for k in 0..4 {
            let v = rf(r);
            put32(c, a + 4 * k, v);
        }
    }

    /// The old body's result word, stored where the typed side's wrapper stores it.
    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RET, v);
    }

    fn store_f0(c: &mut Cpu) {
        let v = c.f[0];
        c.bus.write32(RET, v);
    }

    fn new_pick(c: &mut Cpu) {
        a_computer_actor_rider_pick_random_trick(c);
        store_v0(c);
    }

    fn new_flat(c: &mut Cpu) {
        a_computer_actor_rider_compute_steer_flat(c);
        store_f0(c);
    }

    fn new_ctor(c: &mut Cpu) {
        a_computer_actor_rider_ctor(c);
        store_v0(c);
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed (words the old body reads but never writes), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0071_0000 ^ entry as u64, 0);
                c.pc = entry;
                for a in (STACK - 0x400..STACK).step_by(4) {
                    c.bus.write32(a, 0);
                }
                fix(c, &mut r);
                maybe_adopt_vbase(c, seed);
            },
            map,
            &[],
        );
    }

    /// The typed `Init` clears the pick plans and the trick counts natively: the old body's
    /// `EA_MemSet` (the fake does the real clear) and `ResetTrickCounts` (the real port) run, but
    /// their calls are not compared.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if matches!(r[0] as u32, MEM_SET | RESET_TRICK_COUNTS) {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    /// About half of the runs (a hash of the seed, so it does not follow the fixtures' cases),
    /// after every raw write of the fixture: the actor's `_vb$6cRider` word is a live typed word
    /// with wrong bytes behind it (`THIS` when it names one of the fixture's riders, always for
    /// the constructor's `THIS2`).
    fn maybe_adopt_vbase(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 0 {
            return;
        }
        if matches!(c.bus.read32(THIS + AI_RIDER), RIDER | MODEL) {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, THIS + AI_RIDER);
        }
        crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, THIS2 + AI_RIDER);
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

    /// Table word `n % 8` of `table`, `n` the call index of `counter`.
    fn from_table(c: &mut Cpu, counter: u32, table: u32) -> u32 {
        let n = next_call(c, counter);
        c.bus.read32(table + 4 * (n % 8))
    }

    fn fake_rand(c: &mut Cpu) {
        let n = next_call(c, C_RAND);
        let v = c.bus.read32(T_RAND + 4 * (n % 16));
        answer(c, v);
    }

    fn fake_field(c: &mut Cpu) {
        let v = from_table(c, C_FIELD, T_FIELD);
        answer(c, v);
    }

    fn fake_skill(c: &mut Cpu) {
        let v = from_table(c, C_SKILL, T_SKILL);
        answer_f(c, v);
    }

    fn fake_trigger(c: &mut Cpu) {
        let v = from_table(c, C_TRIGGER, T_TRIGGER);
        answer_f(c, v);
    }

    fn fake_boost(c: &mut Cpu) {
        let v = from_table(c, C_BOOST, T_BOOST);
        answer_f(c, v);
    }

    fn fake_index(c: &mut Cpu) {
        let v = from_table(c, C_INDEX, T_INDEX);
        answer(c, v);
    }

    /// `ComputeSteer(self, target)`: records the target quad, answers a float.
    fn fake_steer(c: &mut Cpu) {
        let n = c.bus.read32(CNT + 4 * C_STEER);
        let q = c.bus.read128(a1(c));
        c.bus.write128(REC_QUAD + 16 * (n % 16), q);
        let v = from_table(c, C_STEER, T_STEER);
        answer_f(c, v);
    }

    /// `CrouchAndBoost` / `SetCruiseCrouch`: change the pad's two words (a function of the call),
    /// so the order of the typed body's own pad updates matters.
    fn fake_touch(c: &mut Cpu) {
        let n = next_call(c, C_TOUCH);
        let pad = a1(c);
        let (w0, w1) = (c.bus.read32(pad), c.bus.read32(pad + 4));
        c.bus.write32(pad, w0 ^ 0x1234_5000 ^ n);
        c.bus.write32(pad + 4, w1 ^ 0x0000_0c40 ^ (n << 8));
        answer(c, 0);
    }

    /// `FindJumpMarker`: records `a0`..`a3` and `t0`..`t2`, answers a word from a table.
    fn fake_find(c: &mut Cpu) {
        let n = c.bus.read32(CNT + 4 * C_FIND);
        let base = REC_MARKER + 0x20 * (n % 8);
        let regs = [A0, A1, A2, A3, T0, T1, T2];
        for (k, r) in regs.into_iter().enumerate() {
            // A pointer into the stack window as one token: the two sides lay their stack
            // buffers out differently.
            let v = c.g[r][0] as u32;
            let v = if (STACK - 0x4000..STACK).contains(&v) {
                0x5ac
            } else {
                v
            };
            c.bus.write32(base + 4 * k as u32, v);
        }
        let v = from_table(c, C_FIND, T_FIND);
        answer(c, v);
    }

    /// `SelectTargetRider(self, &out)`: writes the out word, answers a word.
    fn fake_select(c: &mut Cpu) {
        let n = c.bus.read32(CNT + 4 * C_SELECT);
        let out = a1(c);
        let v = c.bus.read32(T_SELECT_OUT + 4 * (n % 8));
        c.bus.write32(out, v);
        let v = from_table(c, C_SELECT, T_SELECT_RET);
        answer(c, v);
    }

    /// The motion object's velocity / position getters: one of the table's quads by call index.
    fn fake_velocity(c: &mut Cpu) {
        let n = next_call(c, C_VEL);
        // A window of `peek_at` apart: the first read does not refresh the second's bytes.
        answer(c, T_VEL + 0x40 * (n % 2));
    }

    fn fake_position(c: &mut Cpu) {
        let n = next_call(c, C_POS);
        answer(c, T_POS + 16 * (n % 8));
    }

    fn fake_busy(c: &mut Cpu) {
        let v = from_table(c, C_BUSY, T_BUSY);
        answer(c, v);
    }

    /// `ComputerActorRider_InitDifficulty_2(this)`: writes words `Init` writes itself (before
    /// and after this call), so the order of the typed body's stores shows in the RAM.
    fn fake_init_difficulty(c: &mut Cpu) {
        let this = a0(c);
        c.bus.write32(this + 0xe70, 0x1111);
        c.bus.write32(this + 0xdf4, 0x2222);
        c.bus.write32(this + 0xf44, 0x3333);
        c.bus.write16(this + 0xf38, 0x44);
        c.bus.write32(this + 0xe10, 0xabcd);
        c.bus.write32(this + 0xe0c, 0x5555);
        answer(c, 0);
    }

    /// `EA_MemSet(dst, value, size)`.
    fn fake_mem_set(c: &mut Cpu) {
        let (dst, v, n) = (a0(c), a1(c), a2(c));
        for k in 0..n {
            c.bus.write8(dst + k, v as u8);
        }
        answer(c, dst);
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
        fake_rand_slot s10 OVERRIDE_00317810 f_00317810__generated |c| fake_rand(c);
        fake_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| answer(c, F + 0x3c00);
        fake_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| answer(c, F + 0x3c40);
        fake_field_slot s01 OVERRIDE_001500D8 f_001500d8__generated |c| fake_field(c);
        fake_skill_slot s00 OVERRIDE_00120038 f_00120038__generated |c| fake_skill(c);
        fake_trigger_slot s10 OVERRIDE_00312820 f_00312820__generated |c| fake_trigger(c);
        fake_index_slot s01 OVERRIDE_001406F0 f_001406f0__generated |c| fake_index(c);
        fake_recovery s00 OVERRIDE_00119BB0 f_00119bb0__generated |c| fake_boost(c);
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated |c| answer(c, 0);
        fake_steer_target s00 OVERRIDE_00100610 f_00100610__generated |c| answer(c, 0);
        fake_steer_slot s00 OVERRIDE_00100348 f_00100348__generated |c| fake_steer(c);
        fake_crouch_boost s00 OVERRIDE_0010C140 f_0010c140__generated |c| fake_touch(c);
        fake_cruise_crouch s00 OVERRIDE_0010C0A8 f_0010c0a8__generated |c| fake_touch(c);
        fake_find_slot s00 OVERRIDE_0010B980 f_0010b980__generated |c| fake_find(c);
        fake_select_slot s00 OVERRIDE_0010BD10 f_0010bd10__generated |c| fake_select(c);
        fake_velocity_slot s01 OVERRIDE_001406B0 f_001406b0__generated |c| fake_velocity(c);
        fake_position_slot s01 OVERRIDE_001406D0 f_001406d0__generated |c| fake_position(c);
        fake_busy_slot s01 OVERRIDE_00140700 f_00140700__generated |c| fake_busy(c);
        fake_rider_ctor s00 OVERRIDE_0011B698 f_0011b698__generated |c| answer(c, 0);
        fake_base_ctor s00 OVERRIDE_0010FCD8 f_0010fcd8__generated |c| answer(c, 0);
        fake_init s00 OVERRIDE_00108E88 f_00108e88__generated |c| answer(c, 0);
        fake_difficulty s00 OVERRIDE_0010CAB8 f_0010cab8__generated |c| fake_init_difficulty(c);
        fake_mem_set_slot s14 OVERRIDE_003E6448 f_003e6448__generated |c| fake_mem_set(c);
    }

    /// The `.lit4` floats the old bodies load through `gp` (zero in the test machine otherwise):
    /// the flat steering scale, 1/2pi, 2pi, 90, 50 and 15 degrees.
    fn consts(c: &mut Cpu) {
        for (off, v) in [
            (LIT_FLAT_SCALE, 0x3e01_b776u32),
            (LIT_INV_2PI, 0x3e22_f983),
            (LIT_2PI, 0x40c9_0fdb),
            (LIT_BEHIND, 0x3fc9_0fdb),
            (LIT_WIDE, 0x3f5f_66f3),
            (LIT_NARROW, 0x3e86_0a92),
        ] {
            put32(c, GAME_GP - off, v);
        }
    }

    /// The answer tables the fakes read, from the seed's random stream.
    fn tables(c: &mut Cpu, r: &mut Rng) {
        consts(c);
        for k in 0..16 {
            let v = r.next_u32();
            put32(c, T_RAND + 4 * k, v);
        }
        for k in 0..8 {
            let v = r.next_u32();
            put32(c, T_FIELD + 4 * k, v);
            let v = rp(r, &[0.0, 1.0, -1.0, 2.0, 0.5, 4.0]);
            put32(c, T_SKILL + 4 * k, v);
            let v = rp(r, &[0.0, 1.0, 2.0, 4.0, 8.0, -1.0, 0.5]);
            put32(c, T_TRIGGER + 4 * k, v);
            let v = rf(r);
            put32(c, T_BOOST + 4 * k, v);
            let v = rp(r, &[0.0, 0.5, -0.5, 1.0, -1.0, 2.0, -2.0, 0.03, 100.0]);
            put32(c, T_STEER + 4 * k, v);
            let v = pick(r, &[0, 0, 0, 1, 7]);
            put32(c, T_FIND + 4 * k, v);
            let v = pick(r, &[0, 1, 5, 0, 2]);
            put32(c, T_SELECT_OUT + 4 * k, v);
            let v = pick(r, &[0, 1, 1, 3]);
            put32(c, T_SELECT_RET + 4 * k, v);
            let v = pick(r, &[0, 1, 0, 9]);
            put32(c, T_BUSY + 4 * k, v);
            let v = r.next_u32();
            put32(c, T_INDEX + 4 * k, v);
            rq(c, r, T_VEL + 16 * k);
            rq(c, r, T_POS + 16 * k);
        }
    }

    // --- PickRandomTrick. --------------------------------------------------------------------------

    /// Every branch: the height below the trigger time (answer -1, nothing recorded past the
    /// height), at or above it (the wait, the slack and the count recorded); skill factors of
    /// zero, one and others, trigger times from a table (the two reads differ), every kind from
    /// the random answers (`rand % 15`, including the wrap of a random word).
    #[test]
    fn computer_actor_rider_pick_random_trick_boundary() {
        run(new_pick, 0x0010_cbe0, 800, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, THIS, 0x400);
            fill(c, r, RIDER, 0x400);
            put32(c, THIS + AI_RIDER, RIDER);
            put32(c, RIDER + R_IFACE, VT);
            put32(c, RIDER + R_ANIM_CTL, ANIMCTL);
            let delta = pick(r, &[0, 0, 4, 8]);
            put32(c, VT + 8 * SLOT_INDEX, delta);
            put32(c, VT + 8 * SLOT_INDEX + 4, FN_INDEX);
            c.f[12] = rp(r, &[0.0, 0.5, 1.0, 2.0, 3.0, 5.0, 10.0, -1.0, 100.0]);
            args(c, &[THIS]);
        });
    }

    // --- Rider_AddWipeoutRecoveryBoost. ------------------------------------------------------------

    /// The boost the metrics answer (any float) goes to `f12` of the `Rider_AddBoost` call; the
    /// recorded call log checks the arguments and `f12`.
    #[test]
    fn rider_add_wipeout_recovery_boost_boundary() {
        run(
            a_rider_add_wipeout_recovery_boost,
            0x0010_f280,
            200,
            &|c, r| {
                arm(c);
                tables(c, r);
                fill(c, r, RIDER, 0x400);
                let m = pick(r, &[ANIMCTL, 0x1234_5670, ANIMCTL + 0x40]);
                put32(c, RIDER + R_METRIX, m);
                c.f[12] = rf(r);
                c.f[13] = rf(r);
                args(c, &[RIDER]);
            },
        );
    }

    // --- ComputeSteerFlat. -------------------------------------------------------------------------

    /// Every branch: the flatness factor exactly 1 (the steer as is) and not 1 (scaled by the
    /// `.lit4` and the factor); zero vectors (the reciprocal square root of zero), aligned axes
    /// (the remainder is zero), arbitrary pool vectors.
    #[test]
    fn computer_actor_rider_compute_steer_flat_boundary() {
        run(new_flat, 0x0010_0250, 1500, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, THIS, 0x400);
            fill(c, r, RIDER, 0x400);
            put32(c, THIS + AI_RIDER, RIDER);
            let factor = pick(r, &[0x3f80_0000, 0x3f80_0000, 0x3f00_0000, 0, 0x4000_0000]);
            put32(c, THIS + AI_FLAT_FACTOR, factor);
            rq(c, r, RIDER + R_AXIS_FORWARD);
            rq(c, r, RIDER + R_AXIS_SIDE);
            if r.next_u32() % 5 == 0 {
                for k in 0..4 {
                    put32(c, RIDER + R_AXIS_FORWARD + 4 * k, 0);
                }
            }
            let dir = F + 0x1000;
            rq(c, r, dir);
            if r.next_u32() % 6 == 0 {
                for k in 0..4 {
                    let v = c.bus.read32(RIDER + R_AXIS_FORWARD + 4 * k);
                    put32(c, dir + 4 * k, v);
                }
            }
            args(c, &[THIS, dir]);
        });
    }

    // --- CruiseChaseRival. -------------------------------------------------------------------------

    /// Headings from a pool, so the wrapped heading difference lands behind (above 90 degrees),
    /// beyond 50 degrees, between 15 and 50 and within 15 (and wraps by one turn both ways).
    const HEADINGS: [f32; 16] = [
        0.0, 0.1, 0.3, 0.5, 0.9, 1.2, 1.6, 2.5, 3.0, -0.5, -1.0, -2.0, 6.0, 7.5, -7.0, 0.05,
    ];

    /// Every branch: behind the rival (the rival far and slower, far and not slower, near), ahead
    /// of it within 15 degrees (crouch and boost), between 15 and 50 and outside 50 degrees with
    /// the rival faster (cruise-crouch), slower (speed request) and equally fast (nothing), the
    /// velocity vectors zero and nonzero (the reciprocal square root of zero); then a jump marker
    /// found (target slot -1, think entry 0), none and no target rider (entry 1), a target
    /// rider with the out word nonzero (nothing), with the rival busy (nothing) and not busy
    /// (entry 2). The fake pad touches flip pad bits, so the order of the packing matters. Not
    /// reached: the target slot -1 on entry (the old body would index the array before it).
    /// The rider array is live, and its block names other rivals.
    #[test]
    fn computer_actor_rider_cruise_chase_rival_boundary() {
        run(
            a_computer_actor_rider_cruise_chase_rival,
            0x0010_0b90,
            2500,
            &|c, r| {
                arm(c);
                tables(c, r);
                fill(c, r, THIS, 0x400);
                fill(c, r, MODEL, 0x400);
                fill(c, r, PAD, 4);
                put32(c, THIS + AI_RIDER, MODEL);
                let target = pick(r, &[0, 1, 2, 3]);
                put32(c, THIS + AI_TARGET, target);
                put32(c, GAME_GP - AI_MANAGER_PTR, AIMGR);
                put32(c, AIMGR + AIM_HOLDER, HOLDER);
                put32(c, HOLDER + HOLDER_ARRAY, ARRAY);
                for i in 0..4 {
                    let rival = RIVALS + RIVAL_SIZE * i;
                    put32(c, ARRAY + ARRAY_RIDERS + 4 * i, rival);
                    put32(c, rival + R_IFACE, VT);
                    let rec = MODEL + REC_SIZE * i;
                    let h = rp(r, &HEADINGS);
                    put32(c, rec + REC_HEADING, h);
                    let d = rp(r, &[0.0, 100.0, 200.0, 250.0, 500.0, -5.0, 199.0, 201.0]);
                    put32(c, rec + REC_DIST, d);
                }
                let h = rp(r, &HEADINGS);
                put32(c, MODEL + R_HEADING, h);
                rq(c, r, MODEL + R_VELOCITY);
                if r.next_u32() % 6 == 0 {
                    for k in 0..4 {
                        put32(c, MODEL + R_VELOCITY + 4 * k, 0);
                    }
                }
                for (slot, f) in [
                    (SLOT_VELOCITY, FN_VELOCITY),
                    (SLOT_POSITION, FN_POSITION),
                    (SLOT_BUSY, FN_BUSY),
                ] {
                    let delta = pick(r, &[0, 0, 4, 8]);
                    put32(c, VT + 8 * slot, delta);
                    put32(c, VT + 8 * slot + 4, f);
                }
                fill(c, r, THINK_TABLE, 6);
                c.object::<Ai>(ARRAY);
                for i in 0..4 {
                    let other = RIVALS + RIVAL_SIZE * ((i + 1) % 4);
                    put32(c, ARRAY + ARRAY_RIDERS + 4 * i, other);
                }
                hold_live::<LiveQuads>(c, T_VEL);
                hold_live::<LiveQuads>(c, T_POS);
                args(c, &[THIS, PAD]);
            },
        );
    }

    // --- ComputerActorRider_ctor. ------------------------------------------------------------------

    /// Both constructor shapes: the most-derived object (the 31 links, `Rider_ctor` on the
    /// embedded rider, the three vtable pointers) and a base subobject (the vtables copied into
    /// the frame, their deltas moved by the subobject offset, the rider pointing at the copies,
    /// the stack address compared as a pointer); the actor flag set and clear. The vtable
    /// sources are random words, so the copies and the adjusted halfwords are checked.
    #[test]
    fn computer_actor_rider_ctor_boundary() {
        run(new_ctor, 0x0010_8c80, 600, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, THIS2, 0x600);
            fill(c, r, RIDER2, 0x400);
            fill(c, r, SCRIPT_OBJECT_VTABLE, 62);
            let in_charge = pick(r, &[0, 1, 1, 0]);
            if in_charge == 0 {
                let rider = pick(r, &[RIDER2, RIDER2 + 0x40, THIS2 + 0x1000]);
                put32(c, THIS2 + AI_RIDER, rider);
            }
            let actor = pick(r, &[0, 1, 1]);
            args(c, &[THIS2, in_charge, actor]);
        });
    }

    // --- ComputerActorRider_Init. ------------------------------------------------------------------

    /// The state words zeroed and set (the fake difficulty setter writes words before and after
    /// the stores it must not reorder around), the zero vector copied twice, the think entry
    /// copied, the three pick plans cleared (a real `memset` fake on the old side, a typed clear on
    /// the typed side) and the trick counts reset (the real port on the old side).
    #[test]
    fn computer_actor_rider_init_boundary() {
        run(a_computer_actor_rider_init, 0x0010_8e88, 400, &|c, r| {
            arm(c);
            tables(c, r);
            fill(c, r, THIS2, 0x500);
            fill(c, r, THINK_TABLE, 6);
            fill(c, r, ZERO_VECTOR, 4);
            args(c, &[THIS2]);
        });
    }
}
