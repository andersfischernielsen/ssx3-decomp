//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-4`): `Rider_CheckRiderCollisions`,
//! `Rider_SetSlew5Target` and `Rider_UpdateTimedEventAnim`.
//!
//! The riders are read and changed through the typed `Rider` (`read_rider`, `with_rider`); the
//! other records the register-level code still reads stay in guest RAM. State only these
//! functions use (the pair's
//! push vectors, the strengths, the impulses) is Rust values. Callees that are still
//! register-level are `gcall`s by address, with every argument register the old body left set
//! for them; the floats they read (`f12`) are set where the old body set them, and `f12` is left
//! as it was everywhere else (the oracle compares it at every call). The vectors the sphere-tree
//! test fills and the translate and resolve calls read are lent guest memory (`scratch::lend`),
//! one lend per call (the two resolve calls share one); the push vector is read into Rust right
//! after the test.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] and the VU0 macro code (vector scale, add,
//! subtract, the four-lane dot product with `w`, `sqrt`, `rsqrt` and `div` into Q) through
//! [`VuF32`], lane by lane, in the old instruction order.
//!
//! Tick rate: the bump and knock-down cool-downs (the first allowed age is 4 frames, a compare
//! with `age > 3`) and the 180 frame window of the timed event are durations of 60 Hz frames:
//! they go through `tick::ticks_from_frames60` (exact at 60), as the old port did. The `.lit4`
//! constants follow the rate by themselves.
//!
//! Not reproduced on purpose: cycle charges, event delivery, the old frame's callee-saved
//! register and FPR saves, VU0 register/accumulator/Q leftovers, FCC leftovers, the scratch
//! vectors the old body parked on its stack that no callee reads, and the argument registers it
//! left stale for callees that do not read them. The jump table of `Rider_UpdateTimedEventAnim`
//! (six entries at 0x456cc0) is a `match` on the event code: its arms are fixed. Kernel
//! services: none.

use crate::abi::ret;
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{Ai, GameModule, read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

/// No arguments.
const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `int AI_GetFrameCounter()`.
const FRAME_COUNTER: u32 = 0x0012_98c8;
/// `BELibrary* BELibrary_GetInstance()`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
/// `BEInterface* BELibrary_GetInterface(BELibrary*, int)`.
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `float BECharInt_GetAttrib5Factor(iface, int rider_index, int attrib)` (`f0`).
const BE_ATTRIB5_FACTOR: u32 = 0x0014_9038;
/// `Audio* SSXAudioSystem_GetInstance()`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `void SSXAudioSystem_RiderSay(Audio*, Rider*, int which)`.
const AUDIO_RIDER_SAY: u32 = 0x0029_ff80;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The pair slots: `rider + 0x24 * i` is non-zero for an AI rider slot `i` (six of them), and
/// `rider + 0x24 * other_index` is the pair record against that other rider.
const RIDER_SLOTS: u32 = 6;
/// The pair record: when the last resolve ran (`+0x10`), the last bump (`+0x14`) and the last
/// knock-down (`+0x18`), in frame counter ticks.
/// The rider's position (`mPos`, a Vec4), velocity, up vector and forward vector.
/// The knock-down scale (`+0x350`), added to 0.5.
/// The rider's animation controller.
/// Non-zero while the rider is out of the race.
/// The rider's index (`mAIIndex`) and the attribute selector the knock-down factor reads.
/// The rider's sphere tree.
/// The world singleton (`gp - 0x848`), its game module (`+0x84`), whose AI (`GameModule::ai`)
/// holds the rider pointers (`Ai::riders`).
const GP_WORLD: u32 = 0x848;
const WORLD_AI_LIST: u32 = 0x84;
/// The animation controller's sequence record keeps its flag word at `+0xb0`.
const SEQ_FLAGS: u32 = 0xb0;
/// The layer the rider's animation state lives in.
const LAYER: u32 = 1;
/// The layer-1 entry the protected pose plays (13), and the tumbling one (3).
const ENTRY_PROTECTED: u32 = 0xd;
const ENTRY_TUMBLING: u32 = 3;
/// The sequence flags: bit 0 and bit 1.
const FLAG_0: u32 = 0;
const FLAG_1: u32 = 1;

/// `.lit4` words (`gp`-relative): the bump factor of this rider (`-0x7e80`) and of the other
/// (`-0x7e7c`), the distance under which no knock-down happens (`-0x7e78`), the factor of the
/// attribute (`-0x7e74`) and of the impulse (`-0x7e70`).
const LIT_BUMP_SELF: u32 = 0x7e80;
const LIT_BUMP_OTHER: u32 = 0x7e7c;
const LIT_TOO_CLOSE: u32 = 0x7e78;
const LIT_ATTRIB_FACTOR: u32 = 0x7e74;
const LIT_KNOCK_IMPULSE: u32 = 0x7e70;
/// The slew cap and multiplier of `Rider_SetSlew5Target`.
const LIT_SLEW_CAP: u32 = 0x7c28;
const LIT_SLEW_MUL: u32 = 0x7c24;

/// 150.0: farther than this is no knock-down.
const FAR: FpuF32 = FpuF32(0x4316_0000);
/// 0.5 and 0.75.
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const THREE_QUARTERS: FpuF32 = FpuF32(0x3f40_0000);
/// -1.0, the blend `PlayAnim` takes in `f12` (keep the animation's own).
const MINUS_ONE_BITS: u32 = 0xbf80_0000;
/// 7.0 and 8.0 of the slew.
const SEVEN: FpuF32 = FpuF32(0x40e0_0000);
const EIGHT: FpuF32 = FpuF32(0x4100_0000);

/// The two vectors the sphere-tree test fills (in lent memory): the push vector and the point.
const ISECT_PUSH: u32 = 0x00;
const ISECT_POINT: u32 = 0x10;
/// The cool-down of both the bump and the knock-down is 4 frames: the compare is strict with
/// the counter minus 3.
const COOLDOWN_FRAMES: u32 = 4;

/// The timed event animation: the event code (`+0x358`, 0: none), the frame it last changed
/// (`+0x354`), the doubleword handed to the animation as its blend source (`+0x8c8`), and the
/// current sub-state's blend value (`+0x1fc`).
/// The window (in 60 Hz frames) in which an event is still played: 3 s.
const EVENT_WINDOW_FRAMES: u32 = 180;
/// The layer the event waits on, and the entries it waits out.
const LAYER_BUSY: u32 = 2;
const ENTRY_LAYER2_WAIT: u32 = 5;
const ENTRY_LAYER2_BUSY: u32 = 0xa;
/// The landing animations (events 1 to 4) and the one of the landing arm (events 5, 6).
const ANIM_LAND_A: u32 = 0x13b;
const ANIM_LAND_B: u32 = 0x13a;
const ANIM_LAND_SOFT: u32 = 0x13e;
/// How many event codes the jump table has.
const EVENT_COUNT: u32 = 6;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A VU result as an FPU value (the bits move through `cfc2`/`qmfc2` and `mtc1`) and back.
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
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

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// A typed rider vector as VU lanes.
fn quad(v: [f32; 4]) -> V4 {
    v.map(VuF32::from_f32)
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw` / `vmulq`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `sqrt(dot(a, a))` through the VU's `sqrt`.
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// `vrsqrt Q, vf0w, dot` and `vmulq`: the vector times `1 / sqrt(dot(a, a))`.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    vscale(a, q)
}

/// Finish a void function that made calls: put the caller's return address back (nothing if a
/// callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_CheckRiderCollisions. -----------------------------------------------------------------

/// `FLAGS64_TEST(sequence(anim, 1) + 0xb0, flag)` for the rider's animation controller.
fn layer_flag(c: &mut Cpu, rider: u32, flag: u32) -> R<bool> {
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let seq = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, LAYER)?;
    let flags = seq.wrapping_add(SEQ_FLAGS);
    let set = c.peek_at(&[flags], |c| {
        crate::handplantcontrol_6::call_flags64_test(c, flags, flag)
    })?;
    Ok(set != 0)
}

/// One rider pair of the loop: this rider, the other, the pair record in the other's table (it
/// keeps the times for this rider), this rider's strength and the bump factors.
#[derive(Clone, Copy)]
struct Pair {
    r: u32,
    other: u32,
    /// This rider's slot in the other's pair table (the other's record keeps the times for it).
    slot: u32,
    strength_self: FpuF32,
    factor_self: FpuF32,
    factor_other: FpuF32,
}

/// `void Rider_CheckRiderCollisions(Rider* r)` (0x107888): for each of the six other rider slots
/// (`r + 0x24 * i` non-zero, the AI rider list at `world+0x84`), unless that rider is out
/// (`+0x878`): when the pair's bump timer allows, their sphere trees are intersected and the
/// riders pushed apart (bump strengths, flattened on the ground) with the relative velocity
/// resolved; then, unless this rider is protected (its layer-1 animation is not the protected
/// pose, or its flag 1 is set, or its flag 0 is clear), when the other rider's knock-down timer
/// allows, it is not tumbling and is close and in front, its attribute factor is read and the
/// other rider knocked down along the push direction.
pub fn rider_check_rider_collisions(c: &mut Cpu, r: u32) -> R<()> {
    collisions(c, r)
}

fn collisions(c: &mut Cpu, r: u32) -> R<()> {
    crate::rider_8::call_rider_get_mass(c, r)?;
    let strength_self = FpuF32(c.f[0]);

    // Protected: not in the protected pose, or flag 1 set, or flag 0 clear.
    let anim = read_rider(c, r, |x| x.rider_anim);
    let entry = ssx3_game_animation::root_rotation::call_layer_anim_entry(c, anim, LAYER)?;
    let protected = if entry != ENTRY_PROTECTED {
        true
    } else if layer_flag(c, r, FLAG_1)? {
        true
    } else {
        !layer_flag(c, r, FLAG_0)?
    };

    let factor_self = lit(c, LIT_BUMP_SELF);
    let factor_other = lit(c, LIT_BUMP_OTHER);

    for i in 0..RIDER_SLOTS {
        if read_rider(c, r, |x| x.relations[i as usize].valid) == 0 {
            continue;
        }
        let gp = c.g[GP][0] as u32;
        let world = rd32(c, gp.wrapping_sub(GP_WORLD));
        let list = rd32(c, world.wrapping_add(WORLD_AI_LIST));
        let roster = c.read_object::<GameModule, _>(list, |g| g.ai);
        let other = c.read_object::<Ai, _>(roster, |a| a.riders[i as usize]);
        if read_rider(c, other, |x| x.is_actor) != 0 {
            continue;
        }
        let slot = read_rider(c, r, |x| x.ai_index) as u32;
        let pair = Pair {
            r,
            other,
            slot,
            strength_self,
            factor_self,
            factor_other,
        };
        let now = gcall(c, FRAME_COUNTER, NO_ARGS)?;
        let bumped = read_rider(c, other, |x| x.relations[slot as usize].overlap_tick);
        if bumped < (now as i32) {
            pair_bump(c, pair)?;
        }
        if protected {
            continue;
        }
        pair_knock_down(c, pair)?;
    }
    Ok(())
}

/// The frame counter minus the cool-down (the strict compare of `age > 3` at 60 Hz, scaled).
fn cooldown_limit(c: &mut Cpu, now: u32) -> i32 {
    let cool = tick::ticks_from_frames60(c, COOLDOWN_FRAMES).wrapping_sub(1);
    now.wrapping_sub(cool) as i32
}

/// The pair's bump: timers, sphere trees, push apart and resolve.
fn pair_bump(c: &mut Cpu, p: Pair) -> R<()> {
    let Pair {
        r,
        other,
        slot,
        strength_self,
        factor_self,
        factor_other,
    } = p;
    // The pair's record in this rider's table.
    let ours = read_rider(c, other, |x| x.ai_index) as usize;
    let slot = slot as usize;
    let t = gcall(c, FRAME_COUNTER, NO_ARGS)?;
    with_rider(c, r, |x| x.relations[ours].overlap_tick = t as i32);
    let t = gcall(c, FRAME_COUNTER, NO_ARGS)?;
    with_rider(c, other, |x| x.relations[slot].overlap_tick = t as i32);

    let tree = read_rider(c, r, |x| x.sphere_tree);
    let other_tree = read_rider(c, other, |x| x.sphere_tree);
    let (hit, push) = lend(c, 0x20, |c, at| {
        let hit = ssx3_game_intersect::riderspheretree::call_rider_sphere_tree_intersect(
            c,
            tree,
            other_tree,
            at + ISECT_PUSH,
            at + ISECT_POINT,
        )?;
        Ok::<_, Unwound>((hit, rdq(c, at + ISECT_PUSH)))
    })?;
    if hit == 0 {
        return Ok(());
    }

    // The push vectors: the intersection's push scaled by the bump factors, flattened on the
    // ground.
    crate::rider_8::call_rider_get_mass(c, other)?;
    let strength_other = FpuF32(c.f[0]);
    let mut self_shift = vscale(push, vu(factor_self));
    let mut other_shift = vscale(push, vu(factor_other));
    if crate::rider_transitions::call_rider_is_on_ground(c, r)? != 0 {
        let up = quad(read_rider(c, r, |x| x.ground_normal));
        let along = fp(vdot(self_shift, up));
        self_shift = vsub(self_shift, vscale(up, vu(along)));
    }
    if crate::rider_transitions::call_rider_is_on_ground(c, other)? != 0 {
        let up = quad(read_rider(c, other, |x| x.ground_normal));
        let along = fp(vdot(other_shift, up));
        other_shift = vsub(other_shift, vscale(up, vu(along)));
    }
    lend(c, 0x10, |c, at| {
        wrq(c, at, self_shift);
        crate::rider_motion::call_translate(c, r, at)
    })?;
    lend(c, 0x10, |c, at| {
        wrq(c, at, other_shift);
        crate::rider_motion::call_translate(c, other, at)
    })?;

    // Resolve the relative velocity when the pair's resolve timer allows.
    let now = gcall(c, FRAME_COUNTER, NO_ARGS)?;
    let limit = cooldown_limit(c, now);
    if read_rider(c, r, |x| x.relations[ours].collide_tick) >= limit {
        return Ok(());
    }
    let normal = vnormalize(push);
    let total = strength_self + strength_other;
    let along_other = fp(vdot(quad(read_rider(c, other, |x| x.velocity)), normal));
    let along_self = fp(vdot(quad(read_rider(c, r, |x| x.velocity)), normal));
    let impulse = (along_other - along_self).div(total);
    // Both resolve calls read the one direction vector.
    lend(c, 0x10, |c, at| {
        wrq(c, at, normal);
        crate::rider_17::call_rider_resolve_rider_collision(
            c,
            r,
            other,
            at,
            0,
            (strength_other * impulse).0,
        )?;
        crate::rider_17::call_rider_resolve_rider_collision(
            c,
            other,
            r,
            at,
            0,
            ((-strength_self) * impulse).0,
        )
    })?;
    let t = gcall(c, FRAME_COUNTER, NO_ARGS)?;
    with_rider(c, r, |x| x.relations[ours].collide_tick = t as i32);
    let t = gcall(c, FRAME_COUNTER, NO_ARGS)?;
    with_rider(c, other, |x| x.relations[slot].collide_tick = t as i32);
    Ok(())
}

/// Knock the other rider down when its timer allows, it is not tumbling, is within range and in
/// front: its attribute factor (behaviour library) and the direction (plus the velocity when
/// fast) go to `Rider_ResolveRiderCollision` with the knock flag.
fn pair_knock_down(c: &mut Cpu, p: Pair) -> R<()> {
    let Pair { r, other, slot, .. } = p;
    let slot = slot as usize;
    let now = gcall(c, FRAME_COUNTER, NO_ARGS)?;
    let limit = cooldown_limit(c, now);
    if read_rider(c, other, |x| x.relations[slot].punch_tick) >= limit {
        return Ok(());
    }
    // Not while tumbling: layer-1 entry 3 with flag 0 set and flag 1 clear.
    let anim = read_rider(c, other, |x| x.rider_anim);
    let entry = ssx3_game_animation::root_rotation::call_layer_anim_entry(c, anim, LAYER)?;
    if entry == ENTRY_TUMBLING && layer_flag(c, other, FLAG_0)? && !layer_flag(c, other, FLAG_1)? {
        return Ok(());
    }

    // Close (farther than 150 or nearer than the `.lit4` distance is no knock-down) and in
    // front.
    let to_other = vsub(
        quad(read_rider(c, other, |x| x.position)),
        quad(read_rider(c, r, |x| x.position)),
    );
    let distance = fp(vlength(to_other));
    if FAR.lt(distance) {
        return Ok(());
    }
    let too_close = lit(c, LIT_TOO_CLOSE);
    if distance.lt(too_close) {
        return Ok(());
    }
    let dir = vscale(to_other, VuF32::div(VuF32::ONE, vu(distance)));
    let forward = quad(read_rider(c, r, |x| x.punch_vect));
    if !FpuF32::ZERO.lt(fp(vdot(dir, forward))) {
        return Ok(());
    }

    // The attribute factor of this rider, and the impulse.
    let instance = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let iface = gcall(c, BE_GET_INTERFACE, [instance, 3])?;
    let (index, attrib) = read_rider(c, r, |x| (x.ai_index as u32, x.stats_index as u32));
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, BE_ATTRIB5_FACTOR, [iface, index, attrib])?;
    let factor = FpuF32(c.f[0]);
    let attrib_scale = lit(c, LIT_ATTRIB_FACTOR);
    let velocity = quad(read_rider(c, r, |x| x.velocity));
    let speed = fp(vlength(velocity));
    let fast = too_close.lt(speed);
    let knock_scale = FpuF32::from_f32(read_rider(c, r, |x| x.punch_strength));
    let impulse_scale = lit(c, LIT_KNOCK_IMPULSE);
    let strength = (factor * attrib_scale + FpuF32::ONE) * (knock_scale + HALF);
    c.f[12] = (strength * impulse_scale).0;
    let knock_dir = if fast {
        let half_dir = vscale(dir, vu(HALF));
        let along = HALF.div(speed);
        let boost = vscale(quad(read_rider(c, r, |x| x.velocity)), vu(along));
        vadd(half_dir, boost)
    } else {
        dir
    };
    lend(c, 0x10, |c, at| {
        wrq(c, at, knock_dir);
        crate::rider_17::call_rider_resolve_rider_collision(c, other, r, at, 1, c.f[12])
    })?;
    let t = gcall(c, FRAME_COUNTER, NO_ARGS)?;
    with_rider(c, other, |x| x.relations[slot].punch_tick = t as i32);
    Ok(())
}

fn a_rider_check_rider_collisions(c: &mut Cpu) {
    adapt(c, e_rider_check_rider_collisions)
}

fn e_rider_check_rider_collisions(c: &mut Cpu, a: &Args) -> Done {
    rider_check_rider_collisions(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_SetSlew5Target. -----------------------------------------------------------------------

/// `void Rider_SetSlew5Target(Rider* rider, float target)` (0x113f38): slew the "slew 5" value
/// (`+0x22c`) toward `target` (`f12`), rate limited by the two `.lit4` constants (a per-frame
/// cap and a multiplier): `step = |target - value| * 7`; when the cap is at most the step the
/// step is limited to 8, otherwise it is the cap itself. The unscaled target goes to `+0x234`
/// and `step * multiplier` to `+0x230`.
pub fn rider_set_slew5_target(c: &mut Cpu, rider: u32, target: FpuF32) {
    let current = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[5].cur));
    let diff = target - current;
    let cap = lit(c, LIT_SLEW_CAP);
    let scaled = diff.abs() * SEVEN;
    let step = if cap.le(scaled) {
        scaled.min(EIGHT)
    } else {
        cap
    };
    let mul = lit(c, LIT_SLEW_MUL);
    with_rider(c, rider, |x| {
        x.slewed[5].target = target.to_f32();
        x.slewed[5].rate = (step * mul).to_f32();
    });
}

fn a_rider_set_slew5_target(c: &mut Cpu) {
    adapt(c, e_rider_set_slew5_target)
}

fn e_rider_set_slew5_target(c: &mut Cpu, a: &Args) -> Done {
    let target = a.f(0);
    rider_set_slew5_target(c, a.w(0), target);
    Ok(Out::VOID)
}

// --- Rider_UpdateTimedEventAnim. ------------------------------------------------------------------

/// Clear the event and remember `-1` as the frame it ended on.
fn clear_event(c: &mut Cpu, rider: u32) {
    with_rider(c, rider, |x| {
        x.reaction_event_type = 0;
        x.reaction_event_tick = -1;
    });
}

/// Start the landing animation `anim`: the controller's blend doubleword is the rider's blend
/// source while it starts (no blend change: `f12 = -1`) and `-1` afterwards.
fn play_landing(c: &mut Cpu, rider: u32, anim: u32) -> R<()> {
    let (controller, source) = read_rider(c, rider, |x| (x.rider_anim, x.graft_from_upper_spine));
    c.f[12] = MINUS_ONE_BITS;
    with_anim(c, controller, |a| a.graft_mask = source);
    let controller = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(
        c, controller, anim, 0, c.f[12],
    )?;
    let controller = read_rider(c, rider, |x| x.rider_anim);
    with_anim(c, controller, |a| a.graft_mask = u64::MAX);
    Ok(())
}

/// Events 1 and 2: the landing animation, then the audio system is told which landing it was.
fn land_sound(c: &mut Cpu, rider: u32, which: u32) -> R<()> {
    play_landing(c, rider, ANIM_LAND_A)?;
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, AUDIO_RIDER_SAY, [audio, rider, which])?;
    Ok(())
}

/// Events 5 and 6: the soft landing, only while the sub-state's blend is below 0.75 and the
/// rider's sub-state is 0.
fn land_soft(c: &mut Cpu, rider: u32) -> R<()> {
    let blend = FpuF32::from_f32(read_rider(c, rider, |x| x.slewed[1].cur)).abs();
    if !blend.lt(THREE_QUARTERS) {
        return Ok(());
    }
    if crate::rider_accessors::call_get_sub_state(c, rider)? != 0 {
        return Ok(());
    }
    let controller = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(
        c,
        controller,
        ANIM_LAND_SOFT,
        0,
        MINUS_ONE_BITS,
    )?;
    Ok(())
}

/// `void Rider_UpdateTimedEventAnim(Rider* rider)` (0x00115b58): when the rider has a pending
/// timed event and the animation controller is idle (layer 2 not waiting or busy, layer 1
/// idle), pick the event's landing animation from the event code and start it; the "landing
/// sound" events also tell the audio system which landing played. The event clears after 180
/// frames (3 s, a duration), or after the landing animation ran; an event from the future
/// stays.
pub fn rider_update_timed_event_anim(c: &mut Cpu, rider: u32) -> R<()> {
    let (event, anim) = read_rider(c, rider, |x| (x.reaction_event_type, x.rider_anim));
    if event == 0 {
        return Ok(());
    }
    if ssx3_game_animation::root_rotation::call_layer_anim_entry(c, anim, LAYER_BUSY)?
        == ENTRY_LAYER2_WAIT
    {
        return Ok(());
    }
    let anim = read_rider(c, rider, |x| x.rider_anim);
    if ssx3_game_animation::root_rotation::call_layer_anim_entry(c, anim, LAYER)? != 0 {
        return Ok(());
    }
    let anim = read_rider(c, rider, |x| x.rider_anim);
    if ssx3_game_animation::root_rotation::call_layer_anim_entry(c, anim, LAYER_BUSY)?
        == ENTRY_LAYER2_BUSY
    {
        return Ok(());
    }

    // Recent enough (under 180 frames, as a duration) and not in the future.
    let now = gcall(c, FRAME_COUNTER, NO_ARGS)?;
    let last = read_rider(c, rider, |x| x.reaction_event_tick);
    let age = now.wrapping_sub(last as u32) as i32 as i64;
    let window = tick::ticks_from_frames60(c, EVENT_WINDOW_FRAMES) as i64;
    if age >= window {
        clear_event(c, rider);
        return Ok(());
    }
    if age < 0 {
        return Ok(());
    }

    let event = (read_rider(c, rider, |x| x.reaction_event_type) as u32).wrapping_sub(1);
    if event >= EVENT_COUNT {
        clear_event(c, rider);
        return Ok(());
    }
    match event {
        0 => land_sound(c, rider, 0)?,
        1 => land_sound(c, rider, 1)?,
        2 => play_landing(c, rider, ANIM_LAND_A)?,
        3 => play_landing(c, rider, ANIM_LAND_B)?,
        _ => land_soft(c, rider)?,
    }
    clear_event(c, rider);
    Ok(())
}

fn a_rider_update_timed_event_anim(c: &mut Cpu) {
    adapt(c, e_rider_update_timed_event_anim)
}

fn e_rider_update_timed_event_anim(c: &mut Cpu, a: &Args) -> Done {
    rider_update_timed_event_anim(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_CheckRiderCollisions called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_check_rider_collisions(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00107888;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_check_rider_collisions)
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
        let r = rider_check_rider_collisions(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_UpdateTimedEventAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_timed_event_anim(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00115b58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_timed_event_anim)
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
        let r = rider_update_timed_event_anim(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_SetSlew5Target called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_set_slew5_target(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00113f38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_set_slew5_target)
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
        let target = ssx3_game_base::ps2f::FpuF32(f0);
        rider_set_slew5_target(c, x0, target);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_7888,
        a_rider_check_rider_collisions,
        "Rider_CheckRiderCollisions",
    ),
    (
        0x0011_3f38,
        a_rider_set_slew5_target,
        "Rider_SetSlew5Target",
    ),
    (
        0x0011_5b58,
        a_rider_update_timed_event_anim,
        "Rider_UpdateTimedEventAnim",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image};
    use ssx3_ee_rt::cpu::sx;

    /// The animation controller's blend doubleword (`graft_mask`, `+0x20`).
    const ANIM_BLEND: u32 = 0x20;

    /// The rider offsets the fixtures write raw.
    const PAIR_STRIDE: u32 = 0x24;
    const PAIR_RESOLVED: u32 = 0x10;
    const PAIR_BUMPED: u32 = 0x14;
    const PAIR_KNOCKED: u32 = 0x18;
    const R_POS: u32 = 0x110;
    const R_VELOCITY: u32 = 0x1e0;
    const R_UP: u32 = 0x370;
    const R_FORWARD: u32 = 0x340;
    const R_KNOCK_SCALE: u32 = 0x350;
    const R_ANIM: u32 = 0x784;
    const R_OUT: u32 = 0x878;
    const R_INDEX: u32 = 0x86c;
    const R_ATTRIB: u32 = 0xb34;
    const R_SPHERE_TREE: u32 = 0xaa0;
    const R_EVENT: u32 = 0x358;
    const R_EVENT_FRAME: u32 = 0x354;
    const R_BLEND_SOURCE: u32 = 0x8c8;
    const R_SUB_BLEND: u32 = 0x1fc;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6550;
    const MAGIC: u32 = 0x5e07_0055;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    /// The world singleton, the AI rider list, its roster, this rider, the other riders (a
    /// `0x1000` apart), the animation controllers (this rider's, the others' `0x100` apart).
    const WORLD: u32 = DATA + 0x10000;
    const LIST: u32 = DATA + 0x10100;
    const ROSTER: u32 = DATA + 0x10200;
    const THIS: u32 = DATA + 0x11000;
    const OTHERS: u32 = DATA + 0x14000;
    const ANIM_SELF: u32 = DATA + 0x1c000;
    const ANIM_OTHERS: u32 = DATA + 0x1d000;
    /// The answers and counters of the fakes.
    const FX: u32 = DATA + 0x30000;
    const FX_ENT_N: u32 = FX;
    const FX_FLAG_N: u32 = FX + 4;
    const FX_FC_N: u32 = FX + 8;
    const FX_HIT_N: u32 = FX + 0xc;
    const FX_HIT_BITS: u32 = FX + 0x10;
    const FX_GROUND_N: u32 = FX + 0x14;
    const FX_GROUND_BITS: u32 = FX + 0x18;
    const FX_FC_NOW: u32 = FX + 0x1c;
    const FX_ISECT_A: u32 = FX + 0x20;
    const FX_ISECT_B: u32 = FX + 0x30;
    const FX_SUB: u32 = FX + 0x40;
    const FX_ENT: u32 = FX + 0x100;
    const FX_FLAGS: u32 = FX + 0x200;
    /// The record the fakes write what they were handed to (and its next-free pointer).
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;
    /// The jump table of `Rider_UpdateTimedEventAnim`.
    const JUMP_TABLE: u32 = 0x0045_6cc0;
    const JUMP_WORDS: [u32; 6] = [
        0x0011_5c08,
        0x0011_5c54,
        0x0011_5ca0,
        0x0011_5cac,
        0x0011_5ce0,
        0x0011_5ce0,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn putq(c: &mut Cpu, a: u32, q: [u32; 4]) {
        for (i, w) in q.iter().enumerate() {
            c.bus.write32(a + 4 * i as u32, *w);
        }
    }

    /// Append words to the fakes' record.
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

    /// Append `len` bytes of memory to the record.
    fn rec_mem(c: &mut Cpu, a: u32, len: u32) {
        let words: Vec<u32> = (0..len / 4).map(|i| c.bus.read32(a + 4 * i)).collect();
        rec_words(c, &words);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// A positive float in `[0.5, 1)` that depends only on `x`.
    fn float_of(x: u32) -> u32 {
        0x3f00_0000 | ((x >> 9) & 0x007f_ffff)
    }

    /// Take the next index of the counter at `at`.
    fn next_index(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n + 1);
        n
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

            /// Hook the fakes into the override slots (once per process) and open the gate
            /// for this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        // Rider_GetBumpStrength: a float in f0 that depends on the rider.
        fake_bump s00 OVERRIDE_0011FF98 f_0011ff98__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[1, a0, f12]);
            c.f[0] = float_of(a0 ^ 0x1234_5678);
            0
        }
        // AI_GetFrameCounter: the fixture's "now" plus the call index.
        fake_frame_counter s00 OVERRIDE_001298C8 f_001298c8__generated |c| {
            let n = next_index(c, FX_FC_N);
            let f12 = c.f[12];
            rec_words(c, &[2, f12]);
            c.bus.read32(FX_FC_NOW).wrapping_add(n)
        }
        // AnimController_GetLayerAnimEntry: the fixture's answers in call order.
        fake_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let n = next_index(c, FX_ENT_N);
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[3, a0, a1, f12]);
            c.bus.read32(FX_ENT + 4 * n.min(23))
        }
        // AnimController_GetLayerSequence: a record 0x100 into the controller.
        fake_sequence s10 OVERRIDE_00311B20 f_00311b20__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[4, a0, a1, f12]);
            a0.wrapping_add(0x100)
        }
        // Flags64_Test: the fixture's answers in call order.
        fake_flags s01 OVERRIDE_001446A0 f_001446a0__generated |c| {
            let n = next_index(c, FX_FLAG_N);
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[5, a0, a1, f12]);
            c.bus.read32(FX_FLAGS + 4 * n.min(23))
        }
        // RiderSphereTree_Intersect: fills the push vector and the point from the fixture;
        // answers hit or miss from the fixture's bits.
        fake_sphere s10 OVERRIDE_00329F98 f_00329f98__generated |c| {
            let n = next_index(c, FX_HIT_N);
            let (a0, a1, a2, a3, f12) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), c.f[12]);
            rec_words(c, &[6, a0, a1, f12]);
            for i in 0..4 {
                let (x, y) = (c.bus.read32(FX_ISECT_A + 4 * i), c.bus.read32(FX_ISECT_B + 4 * i));
                c.bus.write32(a2 + 4 * i, x);
                c.bus.write32(a3 + 4 * i, y);
            }
            (c.bus.read32(FX_HIT_BITS) >> (n % 32)) & 1
        }
        // Rider_IsOnGround: the fixture's bits in call order.
        fake_ground s00 OVERRIDE_001231A8 f_001231a8__generated |c| {
            let n = next_index(c, FX_GROUND_N);
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[7, a0, f12]);
            (c.bus.read32(FX_GROUND_BITS) >> (n % 32)) & 1
        }
        // Rider_Translate: records the vector.
        fake_translate s00 OVERRIDE_00106538 f_00106538__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[8, a0, f12]);
            rec_mem(c, a1, 0x10);
            0
        }
        // Rider_ResolveRiderCollision: records the arguments, f12 and the direction.
        fake_resolve s00 OVERRIDE_00107E70 f_00107e70__generated |c| {
            let (a0, a1, a2, a3, f12) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), c.f[12]);
            rec_words(c, &[9, a0, a1, a3, f12]);
            rec_mem(c, a2, 0x10);
            0
        }
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let f12 = c.f[12];
            rec_words(c, &[10, f12]);
            0x0080_5000
        }
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[11, a0, a1, f12]);
            0x0080_6000
        }
        // BECharInt_GetAttrib5Factor: a float in f0 that depends on its arguments.
        fake_attrib s01 OVERRIDE_00149038 f_00149038__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[12, a0, a1, a2, f12]);
            c.f[0] = float_of(a0 ^ a1.rotate_left(7) ^ a2.rotate_left(19));
            0
        }
        // AnimController_PlayAnim: records the arguments, f12 and the blend doubleword.
        fake_play s10 OVERRIDE_003128E8 f_003128e8__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[13, a0, a1, a2, f12]);
            rec_mem(c, a0 + ANIM_BLEND, 8);
            0
        }
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            let f12 = c.f[12];
            rec_words(c, &[14, f12]);
            0x0080_7000
        }
        fake_say s08 OVERRIDE_0029FF80 f_0029ff80__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[15, a0, a1, a2, f12]);
            0
        }
        // Rider_GetSubState: the fixture's answer.
        fake_sub_state s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[16, a0, f12]);
            c.bus.read32(FX_SUB)
        }
    }

    fn new_collisions(c: &mut Cpu) {
        a_rider_check_rider_collisions(c);
    }

    fn new_slew(c: &mut Cpu) {
        a_rider_set_slew5_target(c);
    }

    fn new_timed(c: &mut Cpu) {
        a_rider_update_timed_event_anim(c);
    }

    fn run(typed: fn(&mut Cpu), salt: u64, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0055_0000 ^ salt, 0);
                elf_image(c);
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// A random float in `[-range, range)` (bits).
    fn rf(r: &mut Rng, range: f32) -> u32 {
        r.f32(range)
    }

    /// A float in `[lo, hi)` (bits).
    fn between(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        (lo + (r.next_u32() % 10_000) as f32 / 10_000.0 * (hi - lo)).to_bits()
    }

    /// A random vector whose `w` lane is zero (an edge float one time in 16).
    fn vec3(r: &mut Rng, range: f32) -> [u32; 4] {
        let w = if r.next_u32() % 16 == 0 {
            r.edge_f32()
        } else {
            0
        };
        [rf(r, range), rf(r, range), rf(r, range), w]
    }

    /// A random position whose `w` lane is zero or one.
    fn pos4(r: &mut Rng, range: f32) -> [u32; 4] {
        let w = if r.next_u32() % 2 == 0 {
            0
        } else {
            0x3f80_0000
        };
        [rf(r, range), rf(r, range), rf(r, range), w]
    }

    // --- Rider_SetSlew5Target. ---------------------------------------------------------------

    /// `Rider_SetSlew5Target`: the value, the target (`f12`) and the multiplier are edge
    /// floats; the cap alternates between small (the step is limited to 8 when the cap is at most
    /// the step) and huge (the cap itself is the step). Every branch is reached by the
    /// alternation; the compare with a NaN step takes the cap.
    #[test]
    fn rider_set_slew5_target_boundary() {
        run(new_slew, 0x113f38, 300, &|c, r, seed| {
            c.pc = 0x0011_3f38;
            c.g[GP][0] = GAME_GP as u64;
            c.g[A0][0] = sx(THIS);
            put32(c, THIS + 0x22c, r.edge_f32());
            c.f[12] = r.edge_f32();
            let cap = if seed % 2 == 0 {
                r.f32(1.0)
            } else {
                0x4f00_0000 | (r.next_u32() & 0x007f_ffff)
            };
            put32(c, GAME_GP - LIT_SLEW_CAP, cap);
            put32(c, GAME_GP - LIT_SLEW_MUL, r.edge_f32());
            put32(c, THIS + 0x230, r.next_u32());
            put32(c, THIS + 0x234, r.next_u32());
        });
    }

    // --- Rider_UpdateTimedEventAnim. ----------------------------------------------------------

    /// The rider, its controller and the fakes' answers for a pending event: the AI frame
    /// counter reads 1000 on its first call, the event changed `age` frames ago, every layer
    /// is idle, the sub-state answers 0.
    fn timed_base(c: &mut Cpu, event: u32, age: i32) {
        c.g[GP][0] = GAME_GP as u64;
        for (i, w) in JUMP_WORDS.iter().enumerate() {
            put32(c, JUMP_TABLE + 4 * i as u32, *w);
        }
        put32(c, THIS + R_ANIM, ANIM_SELF);
        put32(c, THIS + R_EVENT, event);
        put32(c, FX_FC_NOW, 1000);
        put32(c, THIS + R_EVENT_FRAME, 1000u32.wrapping_sub(age as u32));
        put32(c, THIS + R_SUB_BLEND, 0.5f32.to_bits());
        c.bus.write64(THIS + R_BLEND_SOURCE, 0x1234_5678_9abc_def0);
        c.bus.write64(ANIM_SELF + ANIM_BLEND, 0x0fed_cba9_8765_4321);
        for i in 0..24 {
            put32(c, FX_ENT + 4 * i, 0);
        }
        c.g[A0][0] = sx(THIS);
        c.pc = 0x0011_5b58;
    }

    /// `Rider_UpdateTimedEventAnim`. By seed: no event; layer 2 waiting (entry 5), layer 1 busy
    /// or layer 2 busy (entry 0xa); the event changed 100, 179, 180 or 400 frames ago, in the
    /// future or far in the future (wrapping); every event code 1 to 10 and a huge one (the
    /// jump table has six; seven and above clear); the landing arm with a blend of 0.5, -0.5,
    /// 0.75, -0.75, 1.5 or a NaN, with the sub-state 0 or 1. Not reachable: a callee unwinding.
    #[test]
    fn rider_update_timed_event_anim_boundary() {
        run(new_timed, 0x115b58, 700, &|c, r, _seed| {
            let k = r.next_u32() % 12;
            let event = match k {
                0 => 0,
                11 => 0x8000_0001,
                n => n,
            };
            let age = match r.next_u32() % 7 {
                0 | 1 => 100,
                2 => 179,
                3 => 180,
                4 => 400,
                5 => -5,
                _ => i32::MIN + 7,
            };
            timed_base(c, event, age);
            if r.next_u32() % 8 == 0 {
                put32(c, FX_ENT, 5);
            }
            if r.next_u32() % 8 == 0 {
                put32(c, FX_ENT + 4, 1 + r.next_u32() % 3);
            }
            if r.next_u32() % 8 == 0 {
                put32(c, FX_ENT + 8, 0xa);
            }
            let blend = [0.5f32, -0.5, 0.75, -0.75, 1.5, f32::NAN][(r.next_u32() % 6) as usize];
            put32(c, THIS + R_SUB_BLEND, blend.to_bits());
            put32(c, FX_SUB, r.next_u32() % 2);
            let source = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            c.bus.write64(THIS + R_BLEND_SOURCE, source);
        });
    }

    /// Typed only: the 180 frame window is 3 s at any rate. An event 200 frames old is too
    /// old at 60 Hz (the landing animation does not start) and still playable at 120 and 240.
    #[test]
    fn rider_update_timed_event_anim_window_follows_the_rate() {
        let run_at = |hz: u32| -> bool {
            let mut c = crate::difftest::fresh();
            timed_base(&mut c, 3, 200);
            arm(&mut c);
            tick::set_for_test(&mut c, hz);
            rider_update_timed_event_anim(&mut c, THIS).unwrap();
            // The landing animation ran: the blend doubleword was reset to -1 after it.
            c.bus.read64(ANIM_SELF + ANIM_BLEND) == u64::MAX
        };
        assert!(!run_at(60), "60 Hz: 200 frames is past the window");
        assert!(run_at(120), "120 Hz: 200 ticks is inside 3 s");
        assert!(run_at(240), "240 Hz: 200 ticks is inside 3 s");
    }

    // --- Rider_CheckRiderCollisions. ------------------------------------------------------------

    /// One rider's fields: the controller, not out, the index, a sphere tree, position, velocity
    /// (zero or an edge float vector sometimes), up and forward vectors, the knock-down scale,
    /// the attribute selector, and the pair records' times around "now" (1000).
    fn rider_fill(c: &mut Cpu, r: &mut Rng, base: u32, anim: u32, index: u32, edge: bool) {
        put32(c, base + R_ANIM, anim);
        put32(c, base + R_INDEX, index);
        put32(c, base + R_SPHERE_TREE, r.next_u32());
        putq(c, base + R_POS, pos4(r, 60.0));
        let vel = if edge {
            [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()]
        } else {
            vec3(r, 30.0)
        };
        putq(c, base + R_VELOCITY, vel);
        putq(c, base + R_UP, vec3(r, 1.0));
        putq(c, base + R_FORWARD, vec3(r, 1.0));
        put32(c, base + R_KNOCK_SCALE, between(r, -0.4, 1.5));
        put32(c, base + R_ATTRIB, r.next_u32());
        for k in 0..RIDER_SLOTS {
            for off in [PAIR_RESOLVED, PAIR_BUMPED, PAIR_KNOCKED] {
                put32(c, base + PAIR_STRIDE * k + off, 990 + r.next_u32() % 22);
            }
        }
    }

    /// `Rider_CheckRiderCollisions`. By seed (random): each of the six slots empty (1 in 6),
    /// the other out (1 in 6); the bump timer due or not; the sphere trees hit (3 in 4) or not;
    /// either rider on the ground or not (the push flattened); the resolve timer due or not;
    /// this rider protected (the layer-1 entry is not 13, or flag 1 set, or flag 0 clear) or
    /// not; the knock-down timer due or not; the other tumbling (entry 3 with flag 0 set and
    /// flag 1 clear, skipped; other flag combinations go on); the other farther than 150, nearer
    /// than the `.lit4` distance, behind or in front; this rider fast or slow. Velocities are
    /// edge floats one seed in 31. Not reachable: a callee unwinding.
    #[test]
    fn rider_check_rider_collisions_boundary() {
        run(new_collisions, 0x107888, 1500, &|c, r, seed| {
            c.pc = 0x0010_7888;
            c.g[GP][0] = GAME_GP as u64;
            put32(c, GAME_GP - GP_WORLD, WORLD);
            put32(c, WORLD + WORLD_AI_LIST, LIST);
            put32(c, LIST + 0xc, ROSTER);
            put32(c, FX_FC_NOW, 1000);
            // The `.lit4` constants.
            put32(c, GAME_GP - LIT_BUMP_SELF, between(r, 0.1, 3.0));
            put32(c, GAME_GP - LIT_BUMP_OTHER, between(r, 0.1, 3.0));
            put32(c, GAME_GP - LIT_TOO_CLOSE, between(r, 5.0, 40.0));
            put32(c, GAME_GP - LIT_ATTRIB_FACTOR, between(r, 0.5, 2.0));
            put32(c, GAME_GP - LIT_KNOCK_IMPULSE, between(r, 10.0, 100.0));
            // The fakes' answers: layer-1 entries (the first is the protection test), flags,
            // hits, ground bits, the sphere test's vectors.
            for i in 0..24 {
                let entry = match r.next_u32() % 5 {
                    0 | 1 => ENTRY_PROTECTED,
                    2 => ENTRY_TUMBLING,
                    3 => 0,
                    _ => 9,
                };
                let entry = if i == 0 && r.next_u32() % 10 < 7 {
                    ENTRY_PROTECTED
                } else {
                    entry
                };
                put32(c, FX_ENT + 4 * i, entry);
                put32(c, FX_FLAGS + 4 * i, r.next_u32() % 2);
            }
            let hits = r.next_u32() | r.next_u32();
            put32(c, FX_HIT_BITS, hits);
            let ground = r.next_u32();
            put32(c, FX_GROUND_BITS, ground);
            putq(c, FX_ISECT_A, vec3(r, 5.0));
            putq(c, FX_ISECT_B, vec3(r, 5.0));
            // The riders.
            let edge = seed % 31 == 0;
            let self_index = r.next_u32() % 6;
            rider_fill(c, r, THIS, ANIM_SELF, self_index, edge);
            for i in 0..RIDER_SLOTS {
                let slot = if r.next_u32() % 6 == 0 { 0 } else { 1 + i };
                put32(c, THIS + PAIR_STRIDE * i, slot);
                let other = OTHERS + 0x1000 * i;
                put32(c, ROSTER + 0x28 + 4 * i, other);
                let index = r.next_u32() % 6;
                rider_fill(c, r, other, ANIM_OTHERS + 0x100 * i, index, false);
                put32(c, other + R_OUT, (r.next_u32() % 6 == 0) as u32);
            }
            c.g[A0][0] = sx(THIS);
        });
    }
}
