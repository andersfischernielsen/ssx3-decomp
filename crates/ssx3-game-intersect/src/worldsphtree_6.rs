//! `worldsphtree`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-6`): the sphere's diameter (`CollSphere_GetDiameter`), the
//! boost zone (`Boost_ctor_2`, `_Update`, `_v48`, `_HandleEvent`, `_Save`), the animated object
//! (`AnimObject_ctor_2`, the three steppers, `_KillRestorable`, `_v36`), the teeter
//! (`AnimTeeter_ctor_2`, `_v53`) and the boost modifier (`BoostModifier_ctor`, `_ctor_2`, `_v02`,
//! `_v08`, `_HandleEvent`, `_v06`, `_BaseSave`).
//!
//! The objects, their v-tables and the streams stay in guest RAM where the register-level code
//! still reads them, through the named offsets below. The v-table calls (`vcall`) read the
//! object's v-table, the `this` adjustment halfword and the method at every call, as the old
//! bodies do, so a method that changes the object or the table is seen by the next call. The
//! callees that are still register-level (the world object and animation base constructors and
//! savers, the kill script, `ModObj_v36`, the world's rider and tick getters) are called by
//! address (`call64`) with the whole 64-bit registers the old bodies pass them.
//!
//! The riders are walked with the world's count and getter, re-asking the count at every
//! iteration like the old loops (a count is a whole register compared signed against the
//! 32-bit index). The velocity scaling goes through `VuF32` lane by lane (the VU0 multiply by
//! a broadcast `x`), the compares and the field steppers through `FpuF32`; every field is read
//! and stored in the old order, so overlapping objects give the same result.
//!
//! Not reproduced on purpose: cycle charges, the event check at the loops' back edges, stack
//! frames (the two velocity scalers lend `applyBoost` the quad it reads, `scratch::lend`), saved
//! registers and the callee-saved `f20`, the VU0 registers and the FPU condition
//! bit, `v0` of the void functions, and the stale argument registers the old bodies leave for
//! callees that take fewer arguments (the constructors' `a3`, the `a1` of the getter and
//! `isComputer` calls, the kill script's `a1`, the base saver's `a3`): the callees read none of
//! them (the table below).
//!
//! The v-tables the bodies call through (ELF v-table entries are a halfword `this` adjustment
//! and the method; the targets are the real ones, the boundary tests' fixtures point at them):
//!
//! | interface | v-table | slot | method | target | reads |
//! |---|---|---|---|---|---|
//! | `ReplayStream` (`cBxReplayFrame`) | 0x481898 | 0x08 | `Write(this, src, size)` | 0x26e9d0 | `a0 a1 a2` |
//! | | | 0x10 | `Read(this, dst, size)` | 0x26ea20 | `a0 a1 a2` |
//! | | | 0x18 | `ReadRecord(this)`: a handle, resolved to a `tInstanceRecord*` | 0x26eb48 | `a0` |
//! | | | 0x28 | `WriteRecord(this, record)`: the record's handle | 0x26ecd8 | `a0 a1` |
//! | `cBeing` (the rider's, `cObjectInterface_getBeing`) | `cRider`, e.g. 0x458288 | 0x10 | `getVelocity(this)` | 0x140910 | `a0` |
//! | | (`this` adjusted by -0x6c0) | 0x18 | `isIntersecting(this, record)` | 0x108c28 | `a0 a1` |
//! | | | 0x20 | `applyBoost(this, const t4Vector*)` | 0x1250a8 | `a0 a1` |
//! | | | 0x48 | `isComputer(this)` | 0x140bc8 | `a0` |
//! | `cBoostNode` | 0x4914e0 | 0x110 | `cInstanceNode::expire(this, runscript)` | 0x34fd00 | `a0 a1` |
//! | | | 0x178 | `applyBoost(this, being)` | 0x341818 | `a0 a1` |
//! | | | 0x180 | `applyDrag(this, being)` (`Boost_v48`, below) | 0x341770 | `a0 a1` |
//! | | | 0x188, 0x190 | `boostStart(this)`, `boostEnd(this)`: `jr ra` | 0x360af0, 0x360af8 | nothing |
//! | `cBoostModifier` | 0x490898 | 0x38 | `applyBoost(this, being)` | 0x342a88 | `a0 a1` |
//! | | | 0x40 | `applyDrag(this, being)` (`BoostModifier_v08`, below) | 0x3429e0 | `a0 a1` |
//! | | | 0x48, 0x50 | `boostStart(this)`, `boostEnd(this)`: `jr ra` | 0x3614c0, 0x3614c8 | nothing |
//!
//! Evidence: the bodies of the targets (ELF and Ghidra; 0x108c28 is not a Ghidra function, read
//! from the bytes), the native ones among them (`rider_add_velocity`, `rider_is_computer`,
//! `rider_get_velocity`, `rider_is_intersecting`, `boost_v48`, `boost_modifier_v08` take exactly
//! these arguments) and `tools/argreads.py` on the audit of the strict run. The boost's and the
//! modifier's `applyBoost` and `applyDrag` call the being's `getVelocity` (`a0`) and
//! `applyBoost` (`a0`, `a1` = a buffer) and `0x2d1c70`; `expire` calls `0x34fcc0` (`a0`) and
//! its own v-table's delete with `a1 = 3`. The two callees by address that are not v-table
//! methods and read more than `a0`: `AnimObject_BaseCtor_2` (`a0`, `a2`, forwarded to the world
//! object constructor, which reads `a0`..`a2`) and `ModObj_v36` (`a1` the message and `f12` the
//! value, both forwarded to `tModifierBlock::signal`; its own `jalr` targets are not all known,
//! so `a3` stays unproven there: `anim_object_v36` passes the message whole and `f12`
//! explicitly).
//!
//! Whole registers: the constructors pass `this` and the stream they got whole (the base
//! constructors forward them, the constructors return `this`), the riders and the results of
//! the world getters and the rider tests are whole registers compared as such (a count with a
//! nonzero upper half is negative or huge, a test result `1 << 32` is a hit), and the message
//! and event codes are compared whole.

use crate::abi::{arg, arg64, farg, ret, set_fret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    AnimObjectPart, is_typed_node, node_flags, node_instance, node_type, read_anim_node,
    read_anim_object, set_node_flags, with_anim_node, with_anim_object,
};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `WorldObj_ctor_2(this, a1, stream)`.
const WORLD_OBJ_CTOR_2: u32 = 0x0034_fb90;
/// `WorldObj_Save(this, stream)`.
const WORLD_OBJ_SAVE: u32 = 0x0034_fe90;
/// `AnimObject_BaseCtor_2(base, a1, stream)`.
const ANIM_OBJECT_BASE_CTOR_2: u32 = 0x0034_dac8;
/// `WorldObj_RunKillScript(sub-object)`.
const WORLD_OBJ_RUN_KILL_SCRIPT: u32 = 0x0034_fcc0;
/// `ModObj_v36(sub-object, message; f12 = value)`.
const MOD_OBJ_V36: u32 = 0x0035_6b08;
/// `BoostModifier_BaseSave(this, stream)`.
const BOOST_MODIFIER_BASE_SAVE: u32 = 0x0035_84b8;
/// `World_GetRiderCount()`, `World_GetRider(index)` and `World_GetSecondsPerTick()` (`f0`).
const WORLD_GET_RIDER_COUNT: u32 = 0x002d_1af0;
const WORLD_GET_RIDER: u32 = 0x002d_1b08;
const WORLD_GET_SECONDS_PER_TICK: u32 = 0x002d_1c70;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The game's `gp`-relative words: the pointer to the tick-rate object and, in it, the integer
/// ticks per second.
const GP_RATE: u32 = 0x2a74;
const RATE_PER_SECOND: u32 = 0x10;
/// The `.lit4` factors of the stepper messages (read at `gp - off`).
const LIT_VALUE: u32 = 0x2b7c;
const LIT_SPEED: u32 = 0x2b78;
const LIT_MAX: u32 = 0x2b74;
const LIT_MIN: u32 = 0x2b70;
/// `-1.0`, the diameter of a sphere with no shape, and `100.0`.
const NEG_ONE: u32 = 0xbf80_0000;
const HUNDRED: u32 = 0x42c8_0000;

/// `cCollSphere`: the shape pointer (null: no shape) and the radius.
const SPHERE_SHAPE: u32 = 0x0;
const SPHERE_RADIUS: u32 = 0x70;

/// The being's v-table methods (at `vtable + slot`: a halfword `this` adjustment, the method at
/// `+ 4`; the rider's `cBeing` sub-object): `getVelocity(this)` (the velocity quad's address),
/// `isIntersecting(this, record)` (the world's `tInstanceRecord*`), `applyBoost(this, quad)`
/// (adds the quad at `quad` to the velocity) and `isComputer(this)`.
const BEING_GET_VELOCITY: u32 = 0x10;
const BEING_IS_INTERSECTING: u32 = 0x18;
const BEING_APPLY_BOOST: u32 = 0x20;
const BEING_IS_COMPUTER: u32 = 0x48;
/// The replay stream's: `Write(this, src, size)`, `Read(this, dst, size)`, `ReadRecord(this)`
/// (a handle read from the stream, resolved to a `tInstanceRecord*`, zero for none) and
/// `WriteRecord(this, record)` (the record's handle, -1 for none).
const STREAM_WRITE: u32 = 0x8;
const STREAM_READ: u32 = 0x10;
const STREAM_READ_RECORD: u32 = 0x18;
const STREAM_WRITE_RECORD: u32 = 0x28;

/// `cBoost`: the v-table pointer, the record the riders are tested against, the saved block, the
/// factor, the reload value, the count and the kind.
const B_VTABLE: u32 = 0xc;
const B_RECORD: u32 = 0x18;
const B_DATA: u32 = 0x20;
const B_FACTOR: u32 = 0x34;
const B_RELOAD: u32 = 0x38;
const B_COUNT: u32 = 0x3c;
const B_KIND: u32 = 0x40;
/// The saved block's size, the v-table (`cBoostNode`, `0x4914e0`) and its methods:
/// `expire(this, runscript)`, `applyBoost(this, being)`, `applyDrag(this, being)`, and the
/// start and end hooks (`boostStart(this)`, `boostEnd(this)`; empty in `cBoostNode`).
const BOOST_DATA_BYTES: u64 = 0x30;
const BOOST_VTABLE: u32 = 0x0049_14e0;
const BOOST_EXPIRE: u32 = 0x110;
const BOOST_APPLY_BOOST: u32 = 0x178;
const BOOST_APPLY_DRAG: u32 = 0x180;
const BOOST_START: u32 = 0x188;
const BOOST_END: u32 = 0x190;
/// The kinds the update tells apart (the C++ names are not known).
const KIND_1: u32 = 1;
const KIND_2: u32 = 2;
/// The event that reloads the boost's count.
const EVENT_BOOST: u64 = 1;

/// `cBoostModifier`: the active flag, the v-table pointer, the position quad, the scale, the
/// factor, the time and count in ticks, the mode and the record the riders are tested against.
const M_ACTIVE: u32 = 0x0;
const M_VTABLE: u32 = 0x4;
const M_POS: u32 = 0x10;
const M_SCALE: u32 = 0x20;
const M_FACTOR: u32 = 0x24;
const M_TIME: u32 = 0x28;
const M_COUNT: u32 = 0x2c;
const M_MODE: u32 = 0x30;
const M_RECORD: u32 = 0x40;
/// The saved block's size, the v-table (`cBoostModifier`, `0x490898`) and its methods:
/// `applyBoost(this, being)`, `applyDrag(this, being)` and the start and end hooks.
const MODIFIER_DATA_BYTES: u64 = 0x30;
const MODIFIER_VTABLE: u32 = 0x0049_0898;
const MOD_APPLY_BOOST: u32 = 0x38;
const MOD_APPLY_DRAG: u32 = 0x40;
const MOD_START: u32 = 0x48;
const MOD_END: u32 = 0x50;
/// The mode that counts down once, the event that reloads the count, the size of the base
/// saver's block.
const MODE_ONCE: u32 = 1;
const EVENT_MODIFIER: u64 = 0x258;
const BASE_SAVE_BYTES: u64 = 4;
/// The constructor's parameter block: the mode halfword, the time (seconds), the factor, the
/// scale and the position.
const P_MODE: u32 = 0x4;
const P_TIME: u32 = 0x8;
const P_FACTOR: u32 = 0xc;
const P_SCALE: u32 = 0x10;
const P_POS: u32 = 0x14;

/// The stepper state of an animated object: the done flag, the time in ticks, the speed, the
/// limits, the value and the value of the last step.
#[cfg(test)]
const S_SPEED: u32 = 0x10;
#[cfg(test)]
const S_MIN: u32 = 0x14;
#[cfg(test)]
const S_MAX: u32 = 0x18;
#[cfg(test)]
const S_VALUE: u32 = 0x1c;

/// `AnimObject`: the base at `+ 0x1c` (its size), the sub-object at `+ 0x30`, the v-table
/// pointer (`0x490b10`), the flags halfword and the owner (whose block holds the value limit).
const A_BASE: u32 = 0x1c;
const A_SUB: u32 = 0x30;
const A_VTABLE: u32 = 0x3c;
#[cfg(test)]
const A_OWNER: u32 = 0x48;
const ANIM_DATA_BYTES: u64 = 0x1c;
const ANIM_VTABLE: u32 = 0x0049_0b10;
const OWNER_BLOCK: u32 = 0x80;
const BLOCK_LIMIT: u32 = 0x14;
/// The flag the constructors set.
const FLAG_LOADED: u64 = 1;
/// `AnimObject_v36`'s messages: the time, the value, the speed, the maximum, the minimum and the
/// reset of the head halfword.
const MSG_TIME: u64 = 0x64;
const MSG_VALUE: u64 = 0x65;
const MSG_SPEED: u64 = 0x66;
const MSG_MAX: u64 = 0x67;
const MSG_MIN: u64 = 0x68;
const MSG_RESET: u64 = 0x69;

/// `AnimTeeter`: the base at `+ 0x30` (its size), the v-table pointer (`0x4908f8`), the flags
/// halfword, and the lean, limits and value the lean getter reads.
const T_LEAN: u32 = 0x4;
const T_LO: u32 = 0x10;
const T_HI: u32 = 0x14;
const T_BASE: u32 = 0x30;
#[cfg(test)]
const T_VALUE: u32 = 0x30;
const T_VTABLE: u32 = 0x50;
const T_NODE: u32 = 0x44;
const TEETER_DATA_BYTES: u64 = 0x30;
const TEETER_VTABLE: u32 = 0x0049_08f8;

// --- Helpers. ----------------------------------------------------------------------------------

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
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

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A `.lit4` float at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A quadword load (`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The VU0 multiply of all four lanes by the broadcast `k`.
fn scale(v: V4, k: VuF32) -> V4 {
    std::array::from_fn(|l| v[l] * k)
}

/// The pointer to the tick-rate object.
fn rate_object(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, at(gp, GP_RATE))
}

/// The ticks per second of the rate object, as a float.
fn ticks_per_second(c: &mut Cpu, rate: u32) -> FpuF32 {
    FpuF32::from_i32(rd32(c, at(rate, RATE_PER_SECOND)) as i32)
}

/// Call the guest function at `f` with the whole 64-bit registers `a0`..`a3`; its whole `v0`.
fn call64(c: &mut Cpu, f: u32, args: [u64; 4]) -> R<u64> {
    for (reg, v) in [A0, A1, A2, A3].into_iter().zip(args) {
        c.g[reg][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The method at `slot` of the v-table the word at `obj + vtable_at` points to, called with
/// `this = obj + adjustment` and the rest of the arguments; its whole `v0`.
fn vcall(c: &mut Cpu, obj: u32, vtable_at: u32, slot: u32, rest: [u64; 3]) -> R<u64> {
    let vtable = rd32(c, at(obj, vtable_at));
    let adjust = c.lh(at(vtable, slot)) as u32;
    let method = rd32(c, at(vtable, slot + 4));
    call64(c, method, [sx(at(obj, adjust)), rest[0], rest[1], rest[2]])
}

/// The number of riders, a whole register compared signed.
fn rider_count(c: &mut Cpu) -> R<i64> {
    Ok(call64(c, WORLD_GET_RIDER_COUNT, [0; 4])? as i64)
}

/// The rider at `index`, a whole register.
fn rider(c: &mut Cpu, index: i32) -> R<u64> {
    call64(c, WORLD_GET_RIDER, [sx(index as u32), 0, 0, 0])
}

/// Run `body` for every rider; the count is asked again at every iteration.
fn each_rider(c: &mut Cpu, mut body: impl FnMut(&mut Cpu, u64) -> R<()>) -> R<()> {
    let mut index = 0i32;
    while i64::from(index) < rider_count(c)? {
        let obj = rider(c, index)?;
        index = index.wrapping_add(1);
        body(c, obj)?;
    }
    Ok(())
}

// --- CollSphere. -------------------------------------------------------------------------------

/// `CollSphere_GetDiameter(this)`: twice the radius, `-1.0` for a sphere with no shape.
pub fn coll_sphere_get_diameter(c: &mut Cpu, this: u32) -> FpuF32 {
    if rd32(c, at(this, SPHERE_SHAPE)) == 0 {
        return FpuF32(NEG_ONE);
    }
    let radius = rdf(c, at(this, SPHERE_RADIUS));
    radius + radius
}

// --- Boost. ------------------------------------------------------------------------------------

/// `Boost_ctor_2(this, a1, stream)`: the world object, the v-table, the saved block read from
/// the stream; `this`.
pub fn boost_ctor_2(c: &mut Cpu, this: u64, a1: u64, stream: u64) -> R<u64> {
    let t = this as u32;
    call64(c, WORLD_OBJ_CTOR_2, [this, a1, stream, 0])?;
    wr32(c, at(t, B_VTABLE), BOOST_VTABLE);
    vcall(
        c,
        stream as u32,
        0,
        STREAM_READ,
        [sx(at(t, B_DATA)), BOOST_DATA_BYTES, 0],
    )?;
    Ok(this)
}

/// `Boost_Update(this)`: count the delay down (in 60 Hz frames); once it is over, or always for
/// kind 1, test every rider (kind 2 skips the computer-controlled ones) and apply the boost to it
/// through the v-table (`applyDrag` for a negative factor), bracketed by the start and end hooks,
/// and expire the node (running its script) when nothing was hit.
pub fn boost_update(c: &mut Cpu, this: u32) -> R<()> {
    let mut hit = rd32(c, at(this, B_KIND)) != KIND_1;
    let count = rd32(c, at(this, B_COUNT)) as i32;
    if count > 0 {
        let count_at = at(this, B_COUNT);
        let left = if ssx3_game_base::tick::frame60_due(c, count_at, count as u32) {
            count - 1
        } else {
            count
        };
        ssx3_game_base::tick::frame60_ran(c, count_at, left as u32);
        wr32(c, count_at, left as u32);
        if left > 0 {
            hit = true;
        }
    }
    vcall(c, this, B_VTABLE, BOOST_START, [0; 3])?;
    if rd32(c, at(this, B_KIND)) == KIND_1 || (rd32(c, at(this, B_COUNT)) as i32) <= 0 {
        each_rider(c, |c, obj| {
            if rd32(c, at(this, B_KIND)) == KIND_2
                && vcall(c, obj as u32, 0, BEING_IS_COMPUTER, [0; 3])? != 0
            {
                return Ok(());
            }
            let record = sx(rd32(c, at(this, B_RECORD)));
            if vcall(c, obj as u32, 0, BEING_IS_INTERSECTING, [record, 0, 0])? == 0 {
                return Ok(());
            }
            hit = true;
            let factor = rdf(c, at(this, B_FACTOR));
            let slot = if factor.lt(FpuF32::ZERO) {
                BOOST_APPLY_DRAG
            } else {
                BOOST_APPLY_BOOST
            };
            vcall(c, this, B_VTABLE, slot, [obj, 0, 0])?;
            Ok(())
        })?;
    }
    vcall(c, this, B_VTABLE, BOOST_END, [0; 3])?;
    if !hit {
        vcall(c, this, B_VTABLE, BOOST_EXPIRE, [1, 0, 0])?;
    }
    Ok(())
}

/// The velocity of `obj`, scaled by one plus the float at `this + factor_at` and by the
/// seconds per tick, applied back through a quad lent to `applyBoost` (`Boost_v48`,
/// `BoostModifier_v08`: `applyDrag`).
fn scale_velocity(c: &mut Cpu, this: u32, obj: u64, factor_at: u32) -> R<()> {
    let velocity = vcall(c, obj as u32, 0, BEING_GET_VELOCITY, [0; 3])? as u32;
    let gain = rdf(c, at(this, factor_at)) + FpuF32::ONE;
    // The velocity lies in the rider; `lqc2` drops the pointer's low four bits.
    let velocity = c.peek_at(&[velocity & !0xf], |c| rdq(c, velocity));
    let scaled = scale(velocity, VuF32(gain.0));
    call64(c, WORLD_GET_SECONDS_PER_TICK, [0; 4])?;
    let per_tick = VuF32(c.f[0]);
    let push = scale(scaled, per_tick);
    lend(c, 0x10, |c, buf| {
        wrq(c, buf, push);
        vcall(c, obj as u32, 0, BEING_APPLY_BOOST, [sx(buf), 0, 0])?;
        Ok(())
    })
}

/// `Boost_v48(this, obj)`.
pub fn boost_v48(c: &mut Cpu, this: u32, obj: u64) -> R<()> {
    scale_velocity(c, this, obj, B_FACTOR)
}

/// `Boost_HandleEvent(this, event)`: event 1 reloads the count.
pub fn boost_handle_event(c: &mut Cpu, this: u32, event: u64) {
    if event == EVENT_BOOST {
        let reload = rd32(c, at(this, B_RELOAD));
        wr32(c, at(this, B_COUNT), reload);
    }
}

/// `Boost_Save(this, stream)`: the world object, then the saved block to the stream.
pub fn boost_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    call64(c, WORLD_OBJ_SAVE, [this, stream, 0, 0])?;
    vcall(
        c,
        stream as u32,
        0,
        STREAM_WRITE,
        [sx(at(this as u32, B_DATA)), BOOST_DATA_BYTES, 0],
    )?;
    Ok(())
}

// --- AnimObject. -------------------------------------------------------------------------------

fn f32_of(v: f32) -> FpuF32 {
    FpuF32(v.to_bits())
}

/// The stepper's speed, limits and done flag are the `AnimObjectPart` at `this`; the value and
/// the value of the last step are the `AnimNodePart` at `this + A_BASE`.
fn o_speed(c: &mut Cpu, this: u32) -> FpuF32 {
    read_anim_object(c, this, |o| f32_of(o.speed))
}

fn set_speed(c: &mut Cpu, this: u32, v: FpuF32) {
    with_anim_object(c, this, |o| o.speed = f32::from_bits(v.0));
}

fn o_min(c: &mut Cpu, this: u32) -> FpuF32 {
    read_anim_object(c, this, |o| f32_of(o.from_time))
}

fn set_min(c: &mut Cpu, this: u32, v: FpuF32) {
    with_anim_object(c, this, |o| o.from_time = f32::from_bits(v.0));
}

fn o_max(c: &mut Cpu, this: u32) -> FpuF32 {
    read_anim_object(c, this, |o| f32_of(o.to_time))
}

fn set_max(c: &mut Cpu, this: u32, v: FpuF32) {
    with_anim_object(c, this, |o| o.to_time = f32::from_bits(v.0));
}

/// The value of the anim node at `anim`.
fn o_value(c: &mut Cpu, anim: u32) -> FpuF32 {
    read_anim_node(c, anim, |a| f32_of(a.curr_time))
}

fn set_value(c: &mut Cpu, anim: u32, v: FpuF32) {
    with_anim_node(c, anim, |a| a.curr_time = f32::from_bits(v.0));
}

/// The value is moved to `next` by a step: it and the value of the last step.
fn set_stepped(c: &mut Cpu, anim: u32, next: FpuF32) {
    set_value(c, anim, next);
    with_anim_node(c, anim, |a| a.frame_end = f32::from_bits(next.0));
}

/// `AnimObject_ctor_2(this, a1, stream)`: the base, the v-table, the block read from the stream,
/// the loaded flag; `this`.
pub fn anim_object_ctor_2(c: &mut Cpu, this: u64, a1: u64, stream: u64) -> R<u64> {
    let t = this as u32;
    call64(
        c,
        ANIM_OBJECT_BASE_CTOR_2,
        [sx(at(t, A_BASE)), a1, stream, 0],
    )?;
    wr32(c, at(t, A_VTABLE), ANIM_VTABLE);
    c.lend_span(t, ANIM_DATA_BYTES as u32, |c| {
        vcall(c, stream as u32, 0, STREAM_READ, [this, ANIM_DATA_BYTES, 0])
    })?;
    let node = at(t, A_SUB);
    if is_typed_node(node_type(c, node)) {
        c.object::<AnimObjectPart>(t);
    }
    let flags = node_flags(c, node) as u64;
    set_node_flags(c, node, (flags | FLAG_LOADED) as u16);
    Ok(this)
}

/// `AnimObject_StepLoop(this)`: the value moves by the speed and wraps into `[min, max]`.
pub fn anim_object_step_loop(c: &mut Cpu, this: u32) {
    let anim = at(this, A_BASE);
    let speed = o_speed(c, this);
    let negative = !FpuF32::ZERO.le(speed);
    let val = o_value(c, anim);
    if negative {
        let min = o_min(c, this);
        let next = val + speed;
        set_stepped(c, anim, next);
        if next.lt(min) {
            let under = min - next;
            let max = o_max(c, this);
            set_value(c, anim, max - under);
        }
    } else {
        let max = o_max(c, this);
        let next = val + speed;
        set_stepped(c, anim, next);
        if max.lt(next) {
            let over = next - max;
            let min = o_min(c, this);
            set_value(c, anim, min + over);
        }
    }
}

/// `AnimObject_StepPingPong(this)`: the value moves by the speed and is reflected at the limit
/// it crosses, the speed turning around.
pub fn anim_object_step_ping_pong(c: &mut Cpu, this: u32) {
    let anim = at(this, A_BASE);
    let speed = o_speed(c, this);
    let val = o_value(c, anim);
    let reflected = if FpuF32::ZERO.le(speed) {
        let max = o_max(c, this);
        let next = val + speed;
        set_stepped(c, anim, next);
        max.lt(next).then(|| max - (next - max))
    } else {
        let min = o_min(c, this);
        let next = val + speed;
        set_stepped(c, anim, next);
        next.lt(min).then(|| min + (min - next))
    };
    if let Some(val) = reflected {
        set_speed(c, this, -speed);
        set_value(c, anim, val);
    }
}

/// `AnimObject_StepClamp(this)`: the done flag is set when the value is at the limit it moves
/// toward; the value moves by the speed and is clamped to that limit.
pub fn anim_object_step_clamp(c: &mut Cpu, this: u32) {
    let anim = at(this, A_BASE);
    let negative = !FpuF32::ZERO.le(o_speed(c, this));
    let limit_of = |c: &mut Cpu| {
        if negative {
            o_min(c, this)
        } else {
            o_max(c, this)
        }
    };
    let val = o_value(c, anim);
    let limit = limit_of(c);
    if val.eq_s(limit) {
        with_anim_object(c, this, |o| o.complete = 1);
    }
    let val = o_value(c, anim);
    let speed = o_speed(c, this);
    let limit = limit_of(c);
    let next = val + speed;
    let clamp = if negative {
        next.lt(limit)
    } else {
        limit.lt(next)
    };
    set_stepped(c, anim, next);
    if clamp {
        set_value(c, anim, limit);
    }
}

/// `AnimObject_KillRestorable(this, kill)`: runs the sub-object's kill script when asked to.
pub fn anim_object_kill_restorable(c: &mut Cpu, this: u32, kill: u64) -> R<()> {
    if kill != 0 {
        call64(c, WORLD_OBJ_RUN_KILL_SCRIPT, [sx(at(this, A_SUB)), 0, 0, 0])?;
    }
    Ok(())
}

/// `AnimObject_v36(this, message; f12 = value)`: the stepper's setters (the owner's block
/// limits the maximum and the minimum), the reset of the head halfword, and every other message
/// to the sub-object (`ModObj_v36` reads the message and `f12`, the value: set again for it).
pub fn anim_object_v36(c: &mut Cpu, this: u32, message: u64, val: FpuF32) -> R<()> {
    let anim = at(this, A_BASE);
    match message {
        MSG_TIME => {
            let rate = rate_object(c);
            let per_second = ticks_per_second(c, rate);
            let ticks = (val * per_second).to_i32();
            with_anim_object(c, this, |o| o.delay = ticks);
        }
        MSG_VALUE => {
            let factor = lit(c, LIT_VALUE);
            let min = o_min(c, this);
            let next = val * factor;
            if min.le(next) {
                let max = o_max(c, this);
                if next.le(max) {
                    set_value(c, anim, next);
                }
            }
        }
        MSG_SPEED => {
            let rate = rate_object(c);
            let factor = lit(c, LIT_SPEED);
            let per_second = ticks_per_second(c, rate);
            set_speed(c, this, (val * factor).div(per_second));
        }
        MSG_MAX => {
            let next = limited(c, this, val, LIT_MAX);
            let current = o_value(c, anim);
            set_max(c, this, next);
            if next.lt(current) {
                set_value(c, anim, next);
            }
        }
        MSG_MIN => {
            let next = limited(c, this, val, LIT_MIN);
            let current = o_value(c, anim);
            set_min(c, this, next);
            if current.lt(next) {
                set_value(c, anim, next);
            }
        }
        MSG_RESET => with_anim_object(c, this, |o| o.anim_type = 0),
        _ => {
            c.f[12] = val.0;
            call64(c, MOD_OBJ_V36, [sx(at(this, A_SUB)), message, 0, 0])?;
        }
    }
    Ok(())
}

/// `value * factor` clamped to `[0, limit]`, the limit being in the owner's block.
fn limited(c: &mut Cpu, this: u32, val: FpuF32, factor_off: u32) -> FpuF32 {
    let owner = node_instance(c, at(this, A_SUB));
    let factor = lit(c, factor_off);
    let block = rd32(c, at(owner, OWNER_BLOCK));
    let mut next = val * factor;
    let limit = rdf(c, at(block, BLOCK_LIMIT));
    if limit.lt(next) {
        next = limit;
    }
    if next.lt(FpuF32::ZERO) {
        next = FpuF32::ZERO;
    }
    next
}

// --- AnimTeeter. -------------------------------------------------------------------------------

/// `AnimTeeter_ctor_2(this, a1, stream)`: as `AnimObject_ctor_2` with the teeter's base,
/// v-table, block and flags; `this`.
pub fn anim_teeter_ctor_2(c: &mut Cpu, this: u64, a1: u64, stream: u64) -> R<u64> {
    let t = this as u32;
    call64(
        c,
        ANIM_OBJECT_BASE_CTOR_2,
        [sx(at(t, T_BASE)), a1, stream, 0],
    )?;
    wr32(c, at(t, T_VTABLE), TEETER_VTABLE);
    vcall(
        c,
        stream as u32,
        0,
        STREAM_READ,
        [this, TEETER_DATA_BYTES, 0],
    )?;
    let node = at(t, T_NODE);
    let flags = node_flags(c, node) as u64;
    set_node_flags(c, node, (flags | FLAG_LOADED) as u16);
    Ok(this)
}

/// `AnimTeeter_v53(this)`: the lean, zero when it pushes the value past a limit it is at.
pub fn anim_teeter_v53(c: &mut Cpu, this: u32) -> FpuF32 {
    let val = o_value(c, at(this, T_BASE));
    let lo = rdf(c, at(this, T_LO));
    if val.le(lo) {
        let lean = rdf(c, at(this, T_LEAN));
        if lean.lt(FpuF32::ZERO) {
            return FpuF32::ZERO;
        }
    }
    let hi = rdf(c, at(this, T_HI));
    if hi.le(val) {
        let lean = rdf(c, at(this, T_LEAN));
        if FpuF32::ZERO.lt(lean) {
            return FpuF32::ZERO;
        }
    }
    rdf(c, at(this, T_LEAN))
}

// --- BoostModifier. ----------------------------------------------------------------------------

/// `BoostModifier_ctor(this, params, record)`: the fields from the parameter block (the time in
/// ticks, the count of a mode-1 modifier, the position quad, the scale times 100); `this`.
pub fn boost_modifier_ctor(c: &mut Cpu, this: u64, params: u64, record: u32) -> u64 {
    let (t, p) = (this as u32, params as u32);
    wr32(c, at(t, M_RECORD), record);
    wr32(c, at(t, M_VTABLE), MODIFIER_VTABLE);
    wr32(c, at(t, M_ACTIVE), 1);
    let rate = rate_object(c);
    let mode = c.lh(at(p, P_MODE)) as u32;
    wr32(c, at(t, M_MODE), mode);
    let per_second = ticks_per_second(c, rate);
    let time = rdf(c, at(p, P_TIME));
    let ticks = (time * per_second).to_i32() as u32;
    wr32(c, at(t, M_TIME), ticks);
    let count = if mode == MODE_ONCE { ticks } else { 0 };
    let pos = [
        rd32(c, at(p, P_POS)),
        rd32(c, at(p, P_POS + 4)),
        rd32(c, at(p, P_POS + 8)),
    ];
    c.bus.write128(
        at(t, M_POS),
        (pos[0] as u128) | (pos[1] as u128) << 32 | (pos[2] as u128) << 64,
    );
    let scaled = rdf(c, at(p, P_SCALE)) * FpuF32(HUNDRED);
    wrf(c, at(t, M_SCALE), scaled);
    let factor = rdf(c, at(p, P_FACTOR));
    wr32(c, at(t, M_COUNT), count);
    wrf(c, at(t, M_FACTOR), factor);
    this
}

/// `BoostModifier_ctor_2(this, stream)`: the v-table, the block and the record read from the
/// stream; `this`.
pub fn boost_modifier_ctor_2(c: &mut Cpu, this: u64, stream: u64) -> R<u64> {
    let t = this as u32;
    wr32(c, at(t, M_VTABLE), MODIFIER_VTABLE);
    wr32(c, at(t, M_ACTIVE), 1);
    vcall(
        c,
        stream as u32,
        0,
        STREAM_READ,
        [sx(at(t, M_POS)), MODIFIER_DATA_BYTES, 0],
    )?;
    let record = vcall(c, stream as u32, 0, STREAM_READ_RECORD, [0; 3])?;
    wr32(c, at(t, M_RECORD), record as u32);
    Ok(this)
}

/// `BoostModifier_v02(this)`: as `Boost_Update` for the modifier (the active flag says whether
/// anything was hit; mode 1 or an exhausted count tests the riders).
pub fn boost_modifier_v02(c: &mut Cpu, this: u32) -> R<()> {
    wr32(c, at(this, M_ACTIVE), 0);
    if rd32(c, at(this, M_MODE)) == 0 {
        wr32(c, at(this, M_ACTIVE), 1);
    }
    let count = rd32(c, at(this, M_COUNT)) as i32;
    if count > 0 {
        let left = count - 1;
        wr32(c, at(this, M_COUNT), left as u32);
        if left > 0 {
            wr32(c, at(this, M_ACTIVE), 1);
        }
    }
    vcall(c, this, M_VTABLE, MOD_START, [0; 3])?;
    if rd32(c, at(this, M_MODE)) == MODE_ONCE || (rd32(c, at(this, M_COUNT)) as i32) <= 0 {
        each_rider(c, |c, obj| {
            let record = sx(rd32(c, at(this, M_RECORD)));
            if vcall(c, obj as u32, 0, BEING_IS_INTERSECTING, [record, 0, 0])? == 0 {
                return Ok(());
            }
            let factor = rdf(c, at(this, M_FACTOR));
            wr32(c, at(this, M_ACTIVE), 1);
            let slot = if factor.lt(FpuF32::ZERO) {
                MOD_APPLY_DRAG
            } else {
                MOD_APPLY_BOOST
            };
            vcall(c, this, M_VTABLE, slot, [obj, 0, 0])?;
            Ok(())
        })?;
    }
    vcall(c, this, M_VTABLE, MOD_END, [0; 3])?;
    Ok(())
}

/// `BoostModifier_v08(this, obj)`.
pub fn boost_modifier_v08(c: &mut Cpu, this: u32, obj: u64) -> R<()> {
    scale_velocity(c, this, obj, M_FACTOR)
}

/// `BoostModifier_HandleEvent(this, event)`: event 0x258 reloads the count.
pub fn boost_modifier_handle_event(c: &mut Cpu, this: u32, event: u64) {
    if event == EVENT_MODIFIER {
        let time = rd32(c, at(this, M_TIME));
        wr32(c, at(this, M_COUNT), time);
    }
}

/// `BoostModifier_v06(this, stream)`: the base, the block and the record to the stream.
pub fn boost_modifier_v06(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    let t = this as u32;
    call64(c, BOOST_MODIFIER_BASE_SAVE, [this, stream, 0, 0])?;
    vcall(
        c,
        stream as u32,
        0,
        STREAM_WRITE,
        [sx(at(t, M_POS)), MODIFIER_DATA_BYTES, 0],
    )?;
    let record = sx(rd32(c, at(t, M_RECORD)));
    vcall(c, stream as u32, 0, STREAM_WRITE_RECORD, [record, 0, 0])?;
    Ok(())
}

/// `BoostModifier_BaseSave(this, stream)`: `this`'s first word to the stream.
pub fn boost_modifier_base_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    vcall(
        c,
        stream as u32,
        0,
        STREAM_WRITE,
        [this, BASE_SAVE_BYTES, 0],
    )?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the whole 64-bit result and the caller's return address
/// back (nothing if a callee unwound).
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_coll_sphere_get_diameter(c: &mut Cpu) {
    let v = coll_sphere_get_diameter(c, arg(c, 0));
    set_fret(c, v);
    ret(c);
}

fn a_boost_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done64(c, ra, r);
}

fn a_boost_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_boost_v48(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_v48(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_boost_handle_event(c: &mut Cpu) {
    boost_handle_event(c, arg(c, 0), arg64(c, 1));
    ret(c);
}

fn a_boost_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_anim_object_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done64(c, ra, r);
}

fn a_anim_object_step_loop(c: &mut Cpu) {
    anim_object_step_loop(c, arg(c, 0));
    ret(c);
}

fn a_anim_object_step_ping_pong(c: &mut Cpu) {
    anim_object_step_ping_pong(c, arg(c, 0));
    ret(c);
}

fn a_anim_object_step_clamp(c: &mut Cpu) {
    anim_object_step_clamp(c, arg(c, 0));
    ret(c);
}

fn a_anim_object_kill_restorable(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_kill_restorable(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_anim_object_v36(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_v36(c, arg(c, 0), arg64(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_anim_teeter_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_teeter_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done64(c, ra, r);
}

fn a_anim_teeter_v53(c: &mut Cpu) {
    let v = anim_teeter_v53(c, arg(c, 0));
    set_fret(c, v);
    ret(c);
}

fn a_boost_modifier_ctor(c: &mut Cpu) {
    let this = boost_modifier_ctor(c, arg64(c, 0), arg64(c, 1), arg(c, 2));
    c.g[V0][0] = this;
    ret(c);
}

fn a_boost_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done64(c, ra, r);
}

fn a_boost_modifier_v02(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_modifier_v02(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_boost_modifier_v08(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_modifier_v08(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_boost_modifier_handle_event(c: &mut Cpu) {
    boost_modifier_handle_event(c, arg(c, 0), arg64(c, 1));
    ret(c);
}

fn a_boost_modifier_v06(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_modifier_v06(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_boost_modifier_base_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_modifier_base_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_0a18,
        a_coll_sphere_get_diameter,
        "CollSphere_GetDiameter",
    ),
    (0x0034_1548, a_boost_ctor_2, "Boost_ctor_2"),
    (0x0034_15d0, a_boost_update, "Boost_Update"),
    (0x0034_1770, a_boost_v48, "Boost_v48"),
    (0x0034_1a30, a_boost_handle_event, "Boost_HandleEvent"),
    (0x0034_1a50, a_boost_save, "Boost_Save"),
    (0x0034_1c80, a_anim_object_ctor_2, "AnimObject_ctor_2"),
    (0x0034_1e48, a_anim_object_step_loop, "AnimObject_StepLoop"),
    (
        0x0034_1ec0,
        a_anim_object_step_ping_pong,
        "AnimObject_StepPingPong",
    ),
    (
        0x0034_1f38,
        a_anim_object_step_clamp,
        "AnimObject_StepClamp",
    ),
    (
        0x0034_1fc8,
        a_anim_object_kill_restorable,
        "AnimObject_KillRestorable",
    ),
    (0x0034_1fe8, a_anim_object_v36, "AnimObject_v36"),
    (0x0034_22e8, a_anim_teeter_ctor_2, "AnimTeeter_ctor_2"),
    (0x0034_24d0, a_anim_teeter_v53, "AnimTeeter_v53"),
    (0x0034_2768, a_boost_modifier_ctor, "BoostModifier_ctor"),
    (0x0034_2808, a_boost_modifier_ctor_2, "BoostModifier_ctor_2"),
    (0x0034_2880, a_boost_modifier_v02, "BoostModifier_v02"),
    (0x0034_29e0, a_boost_modifier_v08, "BoostModifier_v08"),
    (
        0x0034_2b80,
        a_boost_modifier_handle_event,
        "BoostModifier_HandleEvent",
    ),
    (0x0034_2ba0, a_boost_modifier_v06, "BoostModifier_v06"),
    (
        0x0035_84b8,
        a_boost_modifier_base_save,
        "BoostModifier_BaseSave",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, LiveQuads, Rng, elf_image, fill, hold_live, put_vec};

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8250;
    const MAGIC: u32 = 0x5e0a_0025;
    const STACK: u32 = crate::difftest::SP;
    /// The quads the `applyBoost` calls of the beings were given (16), the riders (4 whole
    /// registers) and their count, the call counter, the mutation switch (a flag and the two
    /// words a derived class's start hook stores), the script of answers (16 whole registers),
    /// the word the wrappers store the result in, and the journal: one 0x40-byte slot per call (a
    /// tag, the registers the callee takes whole at +0x08, `f12` at +0x30).
    const CAPTURE: u32 = DATA + 0x10d00;
    const RIDERS: u32 = DATA + 0x10e00;
    const COUNT_WORD: u32 = DATA + 0x10e40;
    const COUNTER: u32 = DATA + 0x10f00;
    const MUTATE: u32 = DATA + 0x10f20;
    const SCRIPT: u32 = DATA + 0x10f40;
    const RESULT: u32 = DATA + 0x10ff0;
    const JOURNAL: u32 = DATA + 0x11000;
    /// The real-consumer tests: the velocity pointers the beings answer (16 whole registers)
    /// and the registers the original caller hands back (`snapshot`).
    const VELOCITIES: u32 = DATA + 0x10e80;
    const SNAPSHOT: u32 = DATA + 0x10c00;
    /// Fixture data (all 16-aligned): the riders, the v-tables (the stream's, the riders', the
    /// boost's and the modifier's), the stream, the object under test, the constructor's
    /// parameters, the world, the tick-rate object, the owner and its block, the quads.
    const RIDER_OBJ: u32 = DATA + 0x20400;
    const OBJECT_VT: u32 = DATA + 0x20800;
    const STREAM_VT: u32 = DATA + 0x20900;
    const STREAM: u32 = DATA + 0x20a00;
    const BOOST_VT: u32 = DATA + 0x20b00;
    const MODIFIER_VT: u32 = DATA + 0x20d00;
    const THIS: u32 = DATA + 0x21000;
    const PARAMS: u32 = DATA + 0x21400;
    const WORLD: u32 = DATA + 0x21800;
    const RATE: u32 = DATA + 0x21c00;
    const OWNER: u32 = DATA + 0x21d00;
    const BLOCK: u32 = DATA + 0x21e00;
    const QUADS: u32 = DATA + 0x22000;
    /// The real v-table methods the fixtures point at (the module doc has the interfaces and
    /// the registers each reads): the replay stream's, the rider's (`cBeing`), the boost node's
    /// and the boost modifier's.
    const REPLAY_WRITE: u32 = 0x0026_e9d0;
    const REPLAY_READ: u32 = 0x0026_ea20;
    const REPLAY_READ_RECORD: u32 = 0x0026_eb48;
    const REPLAY_WRITE_RECORD: u32 = 0x0026_ecd8;
    const RIDER_GET_VELOCITY: u32 = 0x0014_0910;
    const RIDER_IS_INTERSECTING: u32 = 0x0010_8c28;
    const RIDER_APPLY_BOOST: u32 = 0x0012_50a8;
    const RIDER_IS_COMPUTER: u32 = 0x0014_0bc8;
    const NODE_EXPIRE: u32 = 0x0034_fd00;
    const NODE_APPLY_BOOST: u32 = 0x0034_1818;
    const NODE_APPLY_DRAG: u32 = 0x0034_1770;
    const NODE_START: u32 = 0x0036_0af0;
    const NODE_END: u32 = 0x0036_0af8;
    const MODIFIER_APPLY_BOOST: u32 = 0x0034_2a88;
    const MODIFIER_APPLY_DRAG: u32 = 0x0034_29e0;
    const MODIFIER_START: u32 = 0x0036_14c0;
    const MODIFIER_END: u32 = 0x0036_14c8;
    /// The `this` adjustments the fixtures' v-table entries take: the real ones (none; the
    /// rider's -0x6c0) and others, as halfwords.
    const ADJUSTMENTS: [u32; 7] = [0, 4, 0x10, 0xfff8, 0x7ffc, 0x8000, 0xf940];
    /// The world pointer's distance below `gp`.
    const GP_WORLD: u32 = 0x848;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A 64-bit word in guest RAM (little endian).
    fn put64(c: &mut Cpu, at: u32, v: u64) {
        put32(c, at, v as u32);
        put32(c, at + 4, (v >> 32) as u32);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    fn word64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// An argument register for the low word `v`: sign-extended, one time in four with a random
    /// upper half (the old bodies hand such registers on whole or use their low word only).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    /// The integer argument registers `a0`.., whole 64-bit.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *v;
        }
    }

    // --- The journal and the fake callees. -------------------------------------------------------

    /// A whole register for the journal. The bodies pass buffers of their own frames, which sit
    /// at other stack addresses in the old and the typed body: a low word in the stack window is
    /// logged as 1 (the upper half is kept).
    fn win(v: u64) -> u64 {
        if (STACK - 0x1000..STACK).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    /// Open the journal slot of this call: the call number and the slot's address.
    fn journal(c: &mut Cpu, tag: u64, regs: &[u64]) -> (u32, u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        if c.state::<ChildMode>().ran {
            reached(1);
        }
        let at = JOURNAL + 0x40 * (n % 32);
        put64(c, at, tag);
        for (i, v) in regs.iter().enumerate() {
            put64(c, at + 8 + 8 * i as u32, win(*v));
        }
        (n, at)
    }

    fn journal_regs(c: &mut Cpu, tag: u64, regs: &[usize]) -> (u32, u32) {
        let v: Vec<u64> = regs.iter().map(|r| c.g[*r][0]).collect();
        journal(c, tag, &v)
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    /// What the `applyBoost` call of a boost caller (`Boost_Update`, `BoostModifier_v02`) runs in
    /// the real-consumer tests: the scripted fake (every other test), the original child, or
    /// world23's native one. Kept in the machine's typed state: no guest word differs between
    /// the two runs.
    #[derive(Default, Clone, Copy, PartialEq)]
    enum Child {
        #[default]
        Scripted,
        Original,
        Native,
    }

    #[derive(Default)]
    struct ChildMode {
        child: Child,
        /// The word whose sign every `applyBoost` a being gets flips (the caller's factor: the
        /// next rider takes the other of `applyBoost` and `applyDrag`); zero for none.
        flip_at: u32,
        /// A child or a real `applyDrag` has returned: the calls after it are the tail.
        ran: bool,
    }

    thread_local! {
        /// Native children run, journaled calls made after a child or drag returned, real
        /// `applyDrag` runs (of this thread's test).
        static REACHED: std::cell::Cell<[u32; 3]> = const { std::cell::Cell::new([0; 3]) };
    }

    fn reached(which: usize) {
        REACHED.with(|r| {
            let mut v = r.get();
            v[which] += 1;
            r.set(v);
        });
    }

    /// The native replacement world23 installed at `address`, from its public table.
    fn world23_child(address: u32) -> GuestFn {
        crate::worldsphtree_23::TYPED
            .iter()
            .find(|entry| entry.0 == address)
            .map(|entry| entry.1)
            .expect("world23 replaces the child")
    }

    /// The `applyBoost` child of a boost caller: the scripted answer of call `n`, or the body the
    /// mode selects (`original`, or world23's at `native`) with the caller-saved registers it
    /// left replaced by what any callee may leave (the same for both: `clobber`), `v0` the
    /// scripted answer. The callee-saved registers, the FPU, the vector unit and RAM are the
    /// child's own.
    fn child_body(c: &mut Cpu, n: u32, original: fn(&mut Cpu), native: u32) -> u64 {
        let mode = c.state::<ChildMode>().child;
        let body: fn(&mut Cpu) = match mode {
            Child::Scripted => return scripted(c, n),
            Child::Original => original,
            Child::Native => {
                reached(0);
                world23_child(native)
            }
        };
        body(c);
        c.state::<ChildMode>().ran = true;
        clobber(c, n);
        scripted(c, n)
    }

    /// The caller-saved integer registers (but `v0`) after a call: a function of the call number
    /// alone. A child's own leftovers (stale arguments, temporaries) are not a contract; the
    /// callee-saved ones are.
    fn clobber(c: &mut Cpu, n: u32) {
        let h = fakes::mix(n as u64 ^ 0xc10b_be40_0000_0000);
        let regs = [
            AT, V1, A0, A1, A2, A3, T0, T1, T2, T3, T4, T5, T6, T7, T8, T9,
        ];
        for (i, reg) in regs.into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(h + i as u64);
        }
    }

    /// The `applyDrag` method of a boost caller: scripted, or (when a child runs for real) a real
    /// consumer of the vector state the child left: the original body beside the original child,
    /// its port (the slot's previous occupant, `prev`) beside the native one.
    fn drag_body(
        c: &mut Cpu,
        n: u32,
        original: fn(&mut Cpu),
        prev: &std::sync::atomic::AtomicUsize,
    ) -> u64 {
        let mode = c.state::<ChildMode>().child;
        if mode == Child::Scripted {
            return scripted(c, n);
        }
        reached(2);
        match mode {
            Child::Native => fall_back(c, prev, original),
            _ => original(c),
        }
        c.state::<ChildMode>().ran = true;
        c.g[V0][0]
    }

    /// The velocity a being answers in the real-consumer tests, a whole register.
    fn velocity_answer(c: &mut Cpu, n: u32) -> u64 {
        if c.state::<ChildMode>().child == Child::Scripted {
            return scripted(c, n);
        }
        c.bus.read64(VELOCITIES + 8 * (n % 16))
    }

    fn flip_factor(c: &mut Cpu) {
        let at = c.state::<ChildMode>().flip_at;
        if at != 0 {
            let v = c.bus.read32(at);
            c.bus.write32(at, v ^ 0x8000_0000);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) -> u64 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_world_obj_ctor s11 OVERRIDE_0034FB90 f_0034fb90__generated |c| {
            journal_regs(c, 1, &[A0, A1, A2]);
            0xa551_0000_0000_0001
        };
        fake_world_obj_save s11 OVERRIDE_0034FE90 f_0034fe90__generated |c| {
            journal_regs(c, 2, &[A0, A1]);
            0xa552_0000_0000_0002
        };
        fake_anim_base_ctor s11 OVERRIDE_0034DAC8 f_0034dac8__generated |c| {
            journal_regs(c, 3, &[A0, A1, A2]);
            0xa553_0000_0000_0003
        };
        fake_kill_script s11 OVERRIDE_0034FCC0 f_0034fcc0__generated |c| {
            journal_regs(c, 4, &[A0]);
            0xa554_0000_0000_0004
        };
        fake_mod_obj_v36 s11 OVERRIDE_00356B08 f_00356b08__generated |c| {
            let (_, at) = journal_regs(c, 5, &[A0, A1]);
            let f12 = c.f[12];
            put32(c, at + 0x30, f12);
            0xa555_0000_0000_0005
        };
        fake_base_save s11 OVERRIDE_003584B8 f_003584b8__generated |c| {
            journal_regs(c, 6, &[A0, A1]);
            0xa556_0000_0000_0006
        };
        fake_rider_count s09 OVERRIDE_002D1AF0 f_002d1af0__generated |c| {
            c.bus.read64(COUNT_WORD)
        };
        fake_rider s09 OVERRIDE_002D1B08 f_002d1b08__generated |c| {
            journal_regs(c, 7, &[A0]);
            let index = c.g[A0][0] as u32;
            c.bus.read64(RIDERS + 8 * (index % 4))
        };
        fake_replay_write s07 OVERRIDE_0026E9D0 f_0026e9d0__generated |c| {
            let n = method(c, REPLAY_WRITE, &[A0, A1, A2]);
            scripted(c, n)
        };
        fake_replay_read s07 OVERRIDE_0026EA20 f_0026ea20__generated |c| {
            let n = method(c, REPLAY_READ, &[A0, A1, A2]);
            scripted(c, n)
        };
        fake_replay_read_record s07 OVERRIDE_0026EB48 f_0026eb48__generated |c| {
            let n = method(c, REPLAY_READ_RECORD, &[A0]);
            scripted(c, n)
        };
        fake_replay_write_record s07 OVERRIDE_0026ECD8 f_0026ecd8__generated |c| {
            let n = method(c, REPLAY_WRITE_RECORD, &[A0, A1]);
            scripted(c, n)
        };
        fake_rider_get_velocity s01 OVERRIDE_00140910 f_00140910__generated |c| {
            let n = method(c, RIDER_GET_VELOCITY, &[A0]);
            velocity_answer(c, n)
        };
        fake_rider_is_intersecting s00 OVERRIDE_00108C28 f_00108c28__generated |c| {
            let n = method(c, RIDER_IS_INTERSECTING, &[A0, A1]);
            scripted(c, n)
        };
        fake_rider_apply_boost s00 OVERRIDE_001250A8 f_001250a8__generated |c| {
            let n = method(c, RIDER_APPLY_BOOST, &[A0, A1]);
            let buffer = c.g[A1][0] as u32;
            let quad = c.bus.read128(buffer);
            c.bus.write128(CAPTURE + 0x10 * (n % 16), quad);
            flip_factor(c);
            scripted(c, n)
        };
        fake_rider_is_computer s01 OVERRIDE_00140BC8 f_00140bc8__generated |c| {
            let n = method(c, RIDER_IS_COMPUTER, &[A0]);
            scripted(c, n)
        };
        fake_node_expire s11 OVERRIDE_0034FD00 f_0034fd00__generated |c| {
            let n = method(c, NODE_EXPIRE, &[A0, A1]);
            scripted(c, n)
        };
        fake_node_apply_boost s11 OVERRIDE_00341818 f_00341818__generated |c| {
            let n = method(c, NODE_APPLY_BOOST, &[A0, A1]);
            child_body(c, n, ssx3_ee::s11::f_00341818__generated, NODE_APPLY_BOOST)
        };
        fake_node_apply_drag s11 OVERRIDE_00341770 f_00341770__generated |c| {
            let n = method(c, NODE_APPLY_DRAG, &[A0, A1]);
            drag_body(
                c,
                n,
                ssx3_ee::s11::f_00341770__generated,
                prev_cell(fake_node_apply_drag),
            )
        };
        fake_node_start s12 OVERRIDE_00360AF0 f_00360af0__generated |c| {
            let n = method(c, NODE_START, &[A0]);
            start_override(c, B_KIND, B_COUNT);
            scripted(c, n)
        };
        fake_node_end s12 OVERRIDE_00360AF8 f_00360af8__generated |c| {
            let n = method(c, NODE_END, &[A0]);
            scripted(c, n)
        };
        fake_modifier_apply_boost s11 OVERRIDE_00342A88 f_00342a88__generated |c| {
            let n = method(c, MODIFIER_APPLY_BOOST, &[A0, A1]);
            child_body(c, n, ssx3_ee::s11::f_00342a88__generated, MODIFIER_APPLY_BOOST)
        };
        fake_modifier_apply_drag s11 OVERRIDE_003429E0 f_003429e0__generated |c| {
            let n = method(c, MODIFIER_APPLY_DRAG, &[A0, A1]);
            drag_body(
                c,
                n,
                ssx3_ee::s11::f_003429e0__generated,
                prev_cell(fake_modifier_apply_drag),
            )
        };
        fake_modifier_start s12 OVERRIDE_003614C0 f_003614c0__generated |c| {
            let n = method(c, MODIFIER_START, &[A0]);
            start_override(c, M_MODE, M_COUNT);
            scripted(c, n)
        };
        fake_modifier_end s12 OVERRIDE_003614C8 f_003614c8__generated |c| {
            let n = method(c, MODIFIER_END, &[A0]);
            scripted(c, n)
        };
    }

    /// A v-table method called: its registers (the ones it takes, whole) in the journal under
    /// its address, `v1` scrambled like a callee's leftovers; the call's number.
    fn method(c: &mut Cpu, target: u32, takes: &[usize]) -> u32 {
        let (n, _) = journal_regs(c, target as u64, takes);
        c.g[V1][0] = fakes::mix(n as u64 ^ ((target as u64) << 32));
        n
    }

    /// The scripted answer (a whole `v0`) of call `n`.
    fn scripted(c: &mut Cpu, n: u32) -> u64 {
        c.bus.read64(SCRIPT + 8 * (n % 16))
    }

    /// What a derived class's start hook may do (`cBoostNode`'s and `cBoostModifier`'s are
    /// empty, and the callers read the object again after it): with the mutation switch on,
    /// store a mode (kind) and a count in the object.
    fn start_override(c: &mut Cpu, mode_at: u32, count_at: u32) {
        if c.bus.read32(MUTATE) != 0 {
            let (value, count) = (c.bus.read32(MUTATE + 4), c.bus.read32(MUTATE + 8));
            put32(c, THIS + mode_at, value);
            put32(c, THIS + count_at, count);
        }
    }

    // --- The machine. ---------------------------------------------------------------------------

    /// A v-table: every method a halfword `this` adjustment (and a random padding halfword) and
    /// the address of its real target.
    fn methods(c: &mut Cpu, r: &mut Rng, vt: u32, table: &[(u32, u32)]) {
        for &(slot, target) in table {
            let adjustment = pick(r, &ADJUSTMENTS);
            let padding = r.next_u32() << 16;
            put32(c, vt + slot, adjustment | padding);
            put32(c, vt + slot + 4, target);
        }
    }

    fn vtables(c: &mut Cpu, r: &mut Rng) {
        let stream = [
            (STREAM_WRITE, REPLAY_WRITE),
            (STREAM_READ, REPLAY_READ),
            (STREAM_READ_RECORD, REPLAY_READ_RECORD),
            (STREAM_WRITE_RECORD, REPLAY_WRITE_RECORD),
        ];
        methods(c, r, STREAM_VT, &stream);
        let being = [
            (BEING_GET_VELOCITY, RIDER_GET_VELOCITY),
            (BEING_IS_INTERSECTING, RIDER_IS_INTERSECTING),
            (BEING_APPLY_BOOST, RIDER_APPLY_BOOST),
            (BEING_IS_COMPUTER, RIDER_IS_COMPUTER),
        ];
        methods(c, r, OBJECT_VT, &being);
        let boost = [
            (BOOST_EXPIRE, NODE_EXPIRE),
            (BOOST_APPLY_BOOST, NODE_APPLY_BOOST),
            (BOOST_APPLY_DRAG, NODE_APPLY_DRAG),
            (BOOST_START, NODE_START),
            (BOOST_END, NODE_END),
        ];
        methods(c, r, BOOST_VT, &boost);
        let modifier = [
            (MOD_APPLY_BOOST, MODIFIER_APPLY_BOOST),
            (MOD_APPLY_DRAG, MODIFIER_APPLY_DRAG),
            (MOD_START, MODIFIER_START),
            (MOD_END, MODIFIER_END),
        ];
        methods(c, r, MODIFIER_VT, &modifier);
    }

    /// The world the bodies run in: the tick and the ticks-per-second words, the v-tables, the
    /// riders and their count, the scripted answers (zero, one, two, and registers whose low
    /// words are zero or whose upper halves are all ones), the stream. The count is never
    /// positive with an upper half (the loop would not end).
    fn world(c: &mut Cpu, r: &mut Rng) {
        put32(c, COUNTER, 0);
        for k in 0..3 {
            put32(c, MUTATE + 4 * k, 0);
        }
        put32(c, GAME_GP - GP_WORLD, WORLD);
        put32(c, GAME_GP + GP_RATE, RATE);
        let tick = fpick(r, &[1.0 / 60.0, 1.0 / 30.0, 0.0, 1.0, -0.5, 0.25]);
        put32(c, WORLD + 0x14, tick);
        let per_second = pick(r, &[60, 30, 120, 0, 1, 0xffff_ffff, 0x8000_0000]);
        put32(c, RATE + RATE_PER_SECOND, per_second);
        vtables(c, r);
        for k in 0..4 {
            put32(c, RIDER_OBJ + 0x40 * k, OBJECT_VT);
            let rider = junk(r, RIDER_OBJ + 0x40 * k);
            put64(c, RIDERS + 8 * k, rider);
        }
        let counts = [
            0,
            1,
            2,
            3,
            3,
            !0,
            0xffff_ffff_0000_0003,
            0x8000_0000_0000_0000,
        ];
        let count = pick64(r, &counts);
        put64(c, COUNT_WORD, count);
        for k in 0..16 {
            let v = pick64(r, &[0, 1, 1, 2, 1 << 32, !0, 0xffff_ffff << 32]);
            put64(c, SCRIPT + 8 * k, v);
        }
        fill(c, r, STREAM, 0x10);
        put32(c, STREAM, STREAM_VT);
    }

    /// A scrambled machine at `entry`, the image loaded (the `.lit4` pool), the fakes armed, the
    /// stack window zeroed, the world set up, then `fix`.
    fn run(old: fn(&mut Cpu), typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                elf_image(c);
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK - 0x400 + off, 0);
                }
                world(c, &mut r);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Wrappers that store the whole `v0` / the float result the oracle compares.
    macro_rules! wrapped64 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    macro_rules! wrapped_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                put32(c, RESULT, v);
            }
        };
    }

    /// The mutation switch: on one run in three, the start hook stores a mode (kind) and a count
    /// in the object (what a derived class's override may do).
    fn mutation(c: &mut Cpu, r: &mut Rng, modes: &[u32]) {
        let on = pick(r, &[0, 0, 1]);
        put32(c, MUTATE, on);
        let mode = pick(r, modes);
        put32(c, MUTATE + 4, mode);
        let count = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
        put32(c, MUTATE + 8, count);
    }

    /// The object, the velocity quads and their scripted pointers, the factor at `factor_at`;
    /// a rider as the object whose velocity is scaled.
    fn velocity(c: &mut Cpu, r: &mut Rng, factor_at: u32) -> u64 {
        fill(c, r, THIS, 0x40);
        let vals = [0.0f32, 1.0, -1.0, 0.5, 2.0, -0.25, 3.0];
        for k in 0..16 {
            let q: [u32; 4] = std::array::from_fn(|_| fpick(r, &vals));
            put_vec(c, QUADS + 0x10 * k, q);
            let lane = 4 * (r.next_u32() % 4);
            let pointer = junk(r, QUADS + 0x10 * k + lane);
            put64(c, SCRIPT + 8 * k, pointer);
        }
        hold_live::<LiveQuads>(c, QUADS);
        hold_live::<LiveQuads>(c, QUADS + LiveQuads::SIZE);
        let factor = fpick(r, &[-1.0, 0.0, 1.0, -0.5, 0.25]);
        put32(c, THIS + factor_at, factor);
        let k = r.next_u32() % 4;
        junk(r, RIDER_OBJ + 0x40 * k)
    }

    /// A stepper object: limits, value (often at a limit) and speed.
    fn stepper(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, THIS, 0x40);
        let vals = [-2.0f32, -1.0, -0.5, -0.0, 0.0, 0.5, 1.0, 2.0, 4.0];
        let min = fpick(r, &vals);
        let max = fpick(r, &vals);
        let value = match r.next_u32() % 4 {
            0 => min,
            1 => max,
            _ => fpick(r, &vals),
        };
        let speed = fpick(r, &[-1.0, -0.25, -0.0, 0.0, 0.25, 1.0]);
        put32(c, THIS + S_MIN, min);
        put32(c, THIS + S_MAX, max);
        put32(c, THIS + S_VALUE, value);
        put32(c, THIS + S_SPEED, speed);
        args64(c, &[sx(THIS)]);
    }

    // --- CollSphere. ---------------------------------------------------------------------------

    wrapped_f0!(old_diameter, ssx3_ee::s11::f_00340a18__generated);
    wrapped_f0!(typed_diameter, a_coll_sphere_get_diameter);

    // Branches: no shape (the shape word zero): -1.0; a shape: the radius doubled (edge floats,
    // zero and the largest float included).
    #[test]
    fn coll_sphere_get_diameter_boundary() {
        run(old_diameter, typed_diameter, 0x0034_0a18, &|c, r| {
            fill(c, r, THIS, 0x40);
            let shape = pick(r, &[0, 0, THIS, 0xffff_ffff, 0x8000_0000]);
            put32(c, THIS + SPHERE_SHAPE, shape);
            let radius = fpick(r, &[1.0, 0.5, -2.0, 0.0, 3.5, f32::MAX]);
            put32(c, THIS + SPHERE_RADIUS, radius);
            args64(c, &[sx(THIS)]);
        });
    }

    // --- Boost. --------------------------------------------------------------------------------

    wrapped64!(old_boost_ctor_2, ssx3_ee::s11::f_00341548__generated);
    wrapped64!(typed_boost_ctor_2, a_boost_ctor_2);

    // Branches: the world constructor with `this`, `a1` and the stream whole (random upper
    // halves stay); the v-table store; the stream's read of `this + 0x20` for 0x30 bytes; `this`
    // as the whole result.
    #[test]
    fn boost_ctor_2_boundary() {
        run(
            old_boost_ctor_2,
            typed_boost_ctor_2,
            0x0034_1548,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                let (this, a1, stream) = (junk(r, THIS), word64(r), junk(r, STREAM));
                args64(c, &[this, a1, stream]);
            },
        );
    }

    // Branches: kind 0, 1, 2 and others; the count negative, zero, one, two (the count-down
    // that stays positive or ends) and large; the riders none, some, and a negative or huge
    // whole-register count (the loop skipped); `isComputer` of kind 2 (zero, nonzero, a result
    // with a zero low word); `isIntersecting` with the record; the hit through either of the two
    // v-table methods (the factor negative, zero, positive); the expire call when nothing was
    // hit; the kind and the count read again after the start hook (the mutation switch changes
    // both there).
    #[test]
    fn boost_update_boundary() {
        run(
            ssx3_ee::s11::f_003415d0__generated,
            a_boost_update,
            0x0034_15d0,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                // The original counts ticks, so the two sides agree at 60.
                put32(c, RATE + RATE_PER_SECOND, 60);
                put32(c, THIS + B_VTABLE, BOOST_VT);
                let kind = pick(r, &[0, 1, 1, 2, 2, 3, 0xffff_ffff]);
                put32(c, THIS + B_KIND, kind);
                let count = pick(r, &[0xffff_ffff, 0, 1, 1, 2, 3, 0x8000_0000]);
                put32(c, THIS + B_COUNT, count);
                let record = pick(r, &[0, 1, 0xffff_ffff, 0x8000_0000]);
                put32(c, THIS + B_RECORD, record);
                let factor = fpick(r, &[-1.0, 0.0, 1.0, -0.5]);
                put32(c, THIS + B_FACTOR, factor);
                mutation(c, r, &[0, 1, 2, 3]);
                args64(c, &[sx(THIS)]);
            },
        );
    }

    /// Typed only: a delay of 90 frames of 60 Hz lasts 1.5 s at any rate.
    #[test]
    fn boost_update_delay_follows_the_rate() {
        let ticks = |hz: u32| {
            let mut c = crate::difftest::fresh();
            let mut r = fakes::machine(&mut c, 0, MAGIC as u64, 0);
            elf_image(&mut c);
            arm(&mut c);
            world(&mut c, &mut r);
            put64(&mut c, COUNT_WORD, 0);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            put32(&mut c, THIS + B_VTABLE, BOOST_VT);
            put32(&mut c, THIS + B_KIND, 0);
            put32(&mut c, THIS + B_COUNT, 90);
            for n in 1..1000 {
                put32(&mut c, COUNTER, 0);
                boost_update(&mut c, THIS).unwrap();
                if c.bus.read32(THIS + B_COUNT) == 0 {
                    return n;
                }
            }
            panic!("{hz} Hz: the delay never ends");
        };
        assert_eq!(ticks(60), 90);
        for hz in [120, 240] {
            let (n, k) = (ticks(hz), hz / 60);
            assert!(n > 89 * k - k && n <= 90 * k, "{hz} Hz: {n} ticks");
        }
    }

    // Branches: the object's velocity quad (a pointer with the low four bits set and a random
    // upper half), scaled by one plus the factor and by the seconds per tick (zero, negative,
    // edge floats), set back through a buffer: the whole quad compared.
    #[test]
    fn boost_v48_boundary() {
        run(
            ssx3_ee::s11::f_00341770__generated,
            a_boost_v48,
            0x0034_1770,
            &|c, r| {
                let obj = velocity(c, r, B_FACTOR);
                args64(c, &[sx(THIS), obj]);
            },
        );
    }

    // Branches: event 1 reloads the count; other events (also with a nonzero upper half) do not.
    #[test]
    fn boost_handle_event_boundary() {
        run(
            ssx3_ee::s11::f_00341a30__generated,
            a_boost_handle_event,
            0x0034_1a30,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                let event = pick64(r, &[1, 1, 0, 2, 1 << 32 | 1, !0, 0x8000_0001]);
                args64(c, &[sx(THIS), event]);
            },
        );
    }

    // Branches: the world object's save with `this` and the stream whole; the stream's write of
    // `this + 0x20` for 0x30 bytes.
    #[test]
    fn boost_save_boundary() {
        run(
            ssx3_ee::s11::f_00341a50__generated,
            a_boost_save,
            0x0034_1a50,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                let (this, stream) = (junk(r, THIS), junk(r, STREAM));
                args64(c, &[this, stream]);
            },
        );
    }

    // --- AnimObject. ---------------------------------------------------------------------------

    wrapped64!(old_anim_ctor_2, ssx3_ee::s11::f_00341c80__generated);
    wrapped64!(typed_anim_ctor_2, a_anim_object_ctor_2);

    // Branches: the base constructor with `this + 0x1c`, `a1` and the stream whole; the v-table
    // store; the stream's read of `this` for 0x1c bytes; the loaded bit or-ed into the flags
    // halfword (random before, so set and clear); `this` as the whole result.
    #[test]
    fn anim_object_ctor_2_boundary() {
        run(old_anim_ctor_2, typed_anim_ctor_2, 0x0034_1c80, &|c, r| {
            fill(c, r, THIS, 0x40);
            let (this, a1, stream) = (junk(r, THIS), word64(r), junk(r, STREAM));
            args64(c, &[this, a1, stream]);
        });
    }

    // Branches: the speed positive, zero (either sign) and negative; the value wrapped past
    // either limit or not (limits in either order); both stores of the value and the last-step
    // copy.
    #[test]
    fn anim_object_step_loop_boundary() {
        run(
            ssx3_ee::s11::f_00341e48__generated,
            a_anim_object_step_loop,
            0x0034_1e48,
            &|c, r| stepper(c, r),
        );
    }

    // Branches: the value reflected at the maximum (speed not negative) or the minimum (speed
    // negative) with the speed turned around, or kept inside.
    #[test]
    fn anim_object_step_ping_pong_boundary() {
        run(
            ssx3_ee::s11::f_00341ec0__generated,
            a_anim_object_step_ping_pong,
            0x0034_1ec0,
            &|c, r| stepper(c, r),
        );
    }

    // Branches: the done flag set when the value is at the limit it moves toward (the maximum
    // for a speed not negative, else the minimum) and left alone; the value clamped to that
    // limit or kept; every field reloaded after the flag store.
    #[test]
    fn anim_object_step_clamp_boundary() {
        run(
            ssx3_ee::s11::f_00341f38__generated,
            a_anim_object_step_clamp,
            0x0034_1f38,
            &|c, r| stepper(c, r),
        );
    }

    // Branches: no kill (zero); a kill (one, a register with a zero low word and a nonzero
    // upper half: the register is compared whole) runs the kill script of `this + 0x30`.
    #[test]
    fn anim_object_kill_restorable_boundary() {
        run(
            ssx3_ee::s11::f_00341fc8__generated,
            a_anim_object_kill_restorable,
            0x0034_1fc8,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                let kill = pick64(r, &[0, 0, 1, 1 << 32, !0, 0x8000_0000]);
                args64(c, &[sx(THIS), kill]);
            },
        );
    }

    // Branches: every message 0x64..0x69 (time: float to int with the ticks per second, also
    // zero and negative; value: stored only inside the limits; speed; maximum and minimum:
    // clamped to the owner's limit and to zero, the value pulled along; reset of the head
    // halfword); other messages (below, above, with an upper half) to the sub-object whole,
    // `f12` unchanged; the `.lit4` factors random.
    #[test]
    fn anim_object_v36_boundary() {
        run(
            ssx3_ee::s11::f_00341fe8__generated,
            a_anim_object_v36,
            0x0034_1fe8,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                let vals = [-2.0f32, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 4.0];
                for off in [S_MIN, S_MAX, S_VALUE] {
                    let v = fpick(r, &vals);
                    put32(c, THIS + off, v);
                }
                put32(c, THIS + A_OWNER, OWNER);
                put32(c, OWNER + OWNER_BLOCK, BLOCK);
                let limit = fpick(r, &vals);
                put32(c, BLOCK + BLOCK_LIMIT, limit);
                for off in [LIT_VALUE, LIT_SPEED, LIT_MAX, LIT_MIN] {
                    let v = fpick(r, &[1.0, 0.5, 2.0, 0.1, -1.0, 100.0]);
                    put32(c, GAME_GP - off, v);
                }
                c.f[12] = fpick(r, &[-1.0, 0.0, 0.5, 1.0, 3.0, 10.0]);
                let messages = [
                    0x64,
                    0x64,
                    0x65,
                    0x65,
                    0x66,
                    0x66,
                    0x67,
                    0x67,
                    0x68,
                    0x68,
                    0x69,
                    0x69,
                    0x6a,
                    0,
                    0x63,
                    1 << 32 | 0x64,
                    0xffff_ffff_0000_0065,
                    !0,
                ];
                let message = pick64(r, &messages);
                args64(c, &[sx(THIS), message]);
            },
        );
    }

    // --- AnimTeeter. ---------------------------------------------------------------------------

    wrapped64!(old_teeter_ctor_2, ssx3_ee::s11::f_003422e8__generated);
    wrapped64!(typed_teeter_ctor_2, a_anim_teeter_ctor_2);

    // Branches: as the animated object's constructor with the teeter's base (`this + 0x30`),
    // v-table, 0x30-byte block and flags halfword (`this + 0x56`).
    #[test]
    fn anim_teeter_ctor_2_boundary() {
        run(
            old_teeter_ctor_2,
            typed_teeter_ctor_2,
            0x0034_22e8,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                let (this, a1, stream) = (junk(r, THIS), word64(r), junk(r, STREAM));
                args64(c, &[this, a1, stream]);
            },
        );
    }

    wrapped_f0!(old_teeter_v53, ssx3_ee::s11::f_003424d0__generated);
    wrapped_f0!(typed_teeter_v53, a_anim_teeter_v53);

    // Branches: the value at or below the lower limit with a negative lean (zero), at or above
    // the upper limit with a positive lean (zero), else the lean (zero and negative zero leans,
    // the value equal to either limit).
    #[test]
    fn anim_teeter_v53_boundary() {
        run(old_teeter_v53, typed_teeter_v53, 0x0034_24d0, &|c, r| {
            fill(c, r, THIS, 0x40);
            let vals = [-1.0f32, -0.0, 0.0, 1.0, 2.0];
            let lo = fpick(r, &vals);
            let hi = fpick(r, &vals);
            let value = match r.next_u32() % 3 {
                0 => lo,
                1 => hi,
                _ => fpick(r, &vals),
            };
            let lean = fpick(r, &[-1.0, -0.0, 0.0, 1.0, 0.5]);
            put32(c, THIS + T_LO, lo);
            put32(c, THIS + T_HI, hi);
            put32(c, THIS + T_VALUE, value);
            put32(c, THIS + T_LEAN, lean);
            args64(c, &[sx(THIS)]);
        });
    }

    // --- BoostModifier. ------------------------------------------------------------------------

    wrapped64!(old_modifier_ctor, ssx3_ee::s11::f_00342768__generated);
    wrapped64!(typed_modifier_ctor, a_boost_modifier_ctor);

    // Branches: the mode halfword (1, 0, 2, negative, sign bit; the mode-1 count taken from the
    // time in ticks, others zero); the time times the ticks per second (zero, negative, huge:
    // float to int saturates); the position quad's w zero; the scale times 100; the count after
    // the quad stores. The parameters overlap the object on one run in four (every field is
    // read right before it is stored, in the old order) and the tick-rate object does on one in
    // three (its ticks-per-second word is the mode just stored).
    #[test]
    fn boost_modifier_ctor_boundary() {
        run(
            old_modifier_ctor,
            typed_modifier_ctor,
            0x0034_2768,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                fill(c, r, PARAMS, 0x10);
                let params = match r.next_u32() % 4 {
                    0 => THIS + pick(r, &[0, 4, 8, 0xc, 0x10, 0x14, 0x20, 0x28, 0x30, 0x38]),
                    _ => PARAMS,
                };
                let mode = pick(r, &[1, 1, 0, 2, 0xffff, 0x8000]);
                let padding = r.next_u32() << 16;
                put32(c, params + P_MODE, mode | padding);
                let vals = [0.0f32, 0.5, 1.0, 2.0, -1.0, 100.0, 1.0e10];
                for off in [P_TIME, P_FACTOR, P_SCALE, P_POS, P_POS + 4, P_POS + 8] {
                    let v = fpick(r, &vals);
                    put32(c, params + off, v);
                }
                if r.next_u32() % 3 == 0 {
                    put32(c, GAME_GP + GP_RATE, THIS + 0x20);
                }
                let record = pick(r, &[0, 1, 0xffff_ffff, 0x8000_0000]);
                let (this, params, record) = (junk(r, THIS), junk(r, params), junk(r, record));
                args64(c, &[this, params, record]);
            },
        );
    }

    wrapped64!(old_modifier_ctor_2, ssx3_ee::s11::f_00342808__generated);
    wrapped64!(typed_modifier_ctor_2, a_boost_modifier_ctor_2);

    // Branches: the v-table and active flag stored; the stream's read of `this + 0x10` for 0x30
    // bytes; the record from the stream's `ReadRecord` stored (the low word of a whole answer, also
    // with a zero low word); `this` as the whole result.
    #[test]
    fn boost_modifier_ctor_2_boundary() {
        run(
            old_modifier_ctor_2,
            typed_modifier_ctor_2,
            0x0034_2808,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                let (this, stream) = (junk(r, THIS), junk(r, STREAM));
                args64(c, &[this, stream]);
            },
        );
    }

    // Branches: mode 0, 1, 2 and negative; the count negative, zero, one, two, three and large
    // (the count-down that stays positive or ends); the riders none, some, a negative or huge
    // count; `isIntersecting` of each rider with the record (zero, nonzero, a result with a zero low
    // word); the hit through either method (the factor negative, zero, positive) and the active
    // flag it sets; the mode and the count read again after the start hook (the mutation switch).
    #[test]
    fn boost_modifier_v02_boundary() {
        run(
            ssx3_ee::s11::f_00342880__generated,
            a_boost_modifier_v02,
            0x0034_2880,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                put32(c, THIS + M_VTABLE, MODIFIER_VT);
                let mode = pick(r, &[0, 1, 1, 2, 0xffff_ffff]);
                put32(c, THIS + M_MODE, mode);
                let count = pick(r, &[0xffff_ffff, 0, 1, 1, 2, 3, 0x8000_0000]);
                put32(c, THIS + M_COUNT, count);
                let record = pick(r, &[0, 1, 0xffff_ffff, 0x8000_0000]);
                put32(c, THIS + M_RECORD, record);
                let factor = fpick(r, &[-1.0, 0.0, 1.0, -0.5]);
                put32(c, THIS + M_FACTOR, factor);
                mutation(c, r, &[0, 1, 2]);
                args64(c, &[sx(THIS)]);
            },
        );
    }

    // Branches: as `Boost_v48` with the factor at `this + 0x24`.
    #[test]
    fn boost_modifier_v08_boundary() {
        run(
            ssx3_ee::s11::f_003429e0__generated,
            a_boost_modifier_v08,
            0x0034_29e0,
            &|c, r| {
                let obj = velocity(c, r, M_FACTOR);
                args64(c, &[sx(THIS), obj]);
            },
        );
    }

    // Branches: event 0x258 reloads the count from the time; other events (also with a nonzero
    // upper half) do not.
    #[test]
    fn boost_modifier_handle_event_boundary() {
        run(
            ssx3_ee::s11::f_00342b80__generated,
            a_boost_modifier_handle_event,
            0x0034_2b80,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                let events = [0x258, 0x258, 0, 0x259, 1 << 32 | 0x258, !0, 0x1_0000_0258];
                let event = pick64(r, &events);
                args64(c, &[sx(THIS), event]);
            },
        );
    }

    // Branches: the base save with `this` and the stream whole; the stream's writes of `this +
    // 0x10` for 0x30 bytes and of the record (sign-extended) through `WriteRecord`.
    #[test]
    fn boost_modifier_v06_boundary() {
        run(
            ssx3_ee::s11::f_00342ba0__generated,
            a_boost_modifier_v06,
            0x0034_2ba0,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                let (this, stream) = (junk(r, THIS), junk(r, STREAM));
                args64(c, &[this, stream]);
            },
        );
    }

    // Branches: the stream's write of `this` (the whole register) for 4 bytes.
    #[test]
    fn boost_modifier_base_save_boundary() {
        run(
            ssx3_ee::s11::f_003584b8__generated,
            a_boost_modifier_base_save,
            0x0035_84b8,
            &|c, r| {
                let (this, stream) = (junk(r, THIS), junk(r, STREAM));
                args64(c, &[this, stream]);
            },
        );
    }

    // --- The real consumers of the `applyBoost` children (world23). ----------------------------

    /// The node's max speed (`cBoostNode`; the modifier keeps its mode there).
    const B_MAX_SPEED: u32 = 0x30;

    /// A float of the list, as bits (no edge cases: the fixtures' data are physical values).
    fn plain(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// A direction quad at `at`, with no direction (x, y, z all zero) one time in four.
    fn direction(c: &mut Cpu, r: &mut Rng, at: u32) {
        let vals = [0.0f32, 1.0, -1.0, 0.5, 2.0, -0.25];
        let mut q: [u32; 4] = std::array::from_fn(|_| plain(r, &vals));
        if r.next_u32() % 4 == 0 {
            q[..3].fill(0);
        }
        put_vec(c, at, q);
    }

    /// What both real-consumer fixtures share: the beings answer "intersecting" mostly, the
    /// riders (none to four), the 16 velocity quads and the whole-register pointers the beings'
    /// `getVelocity` returns, the `Q` register (the scramble leaves it), the factor at `this +
    /// factor_at` flipping at every `applyBoost` a being gets, and the `applyBoost` and
    /// `applyDrag` entries of the v-table `vt` without a `this` adjustment (the real ones have
    /// none; the children read the object's fields).
    fn consumer_world(c: &mut Cpu, r: &mut Rng, factor_at: u32, vt: u32, slots: [u32; 2]) {
        let vals = [0.0f32, 1.0, -1.0, 0.5, 2.0, -0.25, 3.0];
        for k in 0..16 {
            let value = pick64(r, &[0, 1, 1, 1, 1, 2, !0]);
            put64(c, SCRIPT + 8 * k, value);
            let q: [u32; 4] = std::array::from_fn(|_| fpick(r, &vals));
            put_vec(c, QUADS + 0x10 * k, q);
            let lane = 4 * (r.next_u32() % 4);
            let pointer = junk(r, QUADS + 0x10 * k + lane);
            put64(c, VELOCITIES + 8 * k, pointer);
        }
        let riders = pick64(r, &[0, 1, 2, 2, 3, 4]);
        put64(c, COUNT_WORD, riders);
        for slot in slots {
            put32(c, vt + slot, r.next_u32() << 16);
        }
        let q = r.next_u32();
        c.bus.plat.write_ctrl(22, q);
        c.state::<ChildMode>().flip_at = THIS + factor_at;
    }

    /// Run the caller `caller` (the original with the original child, the typed one with the
    /// native child) with its `applyBoost` child `child`, then store what it must hand back
    /// whatever the child was: `v0`, the callee-saved registers and `sp`.
    fn with_child(c: &mut Cpu, child: Child, caller: fn(&mut Cpu)) {
        c.state::<ChildMode>().child = child;
        caller(c);
        let regs = [V0, S0, S1, S2, S3, S4, S5, S6, S7, FP, GP, SP, RA];
        for (i, reg) in regs.iter().enumerate() {
            let v = c.g[*reg][0];
            put64(c, SNAPSHOT + 8 * i as u32, v);
        }
        for k in 0..12 {
            let v = c.f[20 + k as usize];
            put32(c, SNAPSHOT + 0x70 + 4 * k, v);
        }
    }

    // The original caller runs the original child and `applyDrag`; the typed caller runs
    // world23's native child and the typed `applyDrag`. (A replay has no original caller: the
    // typed side is the whole typed chain, and the live run compares it with the original one.)
    macro_rules! consumer_pair {
        ($original:ident, $native:ident, $caller:expr, $typed:expr) => {
            fn $original(c: &mut Cpu) {
                with_child(c, Child::Original, $caller)
            }

            fn $native(c: &mut Cpu) {
                with_child(c, Child::Native, $typed)
            }
        };
    }

    consumer_pair!(
        update_original_child,
        update_native_child,
        ssx3_ee::s11::f_003415d0__generated,
        a_boost_update
    );
    consumer_pair!(
        modifier_original_child,
        modifier_native_child,
        ssx3_ee::s11::f_00342880__generated,
        a_boost_modifier_v02
    );

    fn reset_reached() {
        REACHED.with(|r| r.set([0; 3]));
    }

    /// The fixtures reached what the tests claim (with all seeds): native children ran, the
    /// caller made calls after them, the real `applyDrag` ran between them.
    fn assert_reached() {
        // Counted over both sides: only the live run has the original one.
        if crate::difftest::seed_count(SEEDS) < SEEDS || crate::difftest::vectors::replay() {
            return;
        }
        let [native, tail, drag] = REACHED.with(|r| r.get());
        assert!(native >= 30, "native children run: {native}");
        assert!(tail >= native, "calls after a child: {tail}");
        assert!(drag >= 5, "real applyDrag runs: {drag}");
    }

    // `Boost_Update` as the consumer of its `applyBoost` child 0x341818: the original caller
    // with the original child against the typed caller with world23's native one, the rest of
    // the caller (the next riders, the real `applyDrag` 0x341770, original or typed, when the
    // factor turns negative between them, `getRiderCount`, the end hook, expire) running from
    // the same seeded machine: random `VF`/`ACC`/`Q`/FPU/FCC,
    // the factor flipped by every rider's `applyBoost`, beings answering with velocity quads
    // (direction none or not, kinds 0..3 so type 2 too). Compared: every call and its arguments
    // (the child's calls to the being included), the quads the beings were given, the caller's
    // object, the journal, and the registers the caller hands back (`snapshot`). The callers
    // above `Boost_Update` (`ProcessList_UpdatePriority`) are not run.
    #[test]
    fn boost_update_real_child_tail() {
        reset_reached();
        run(
            update_original_child,
            update_native_child,
            0x0034_15d0,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                // The original counts ticks, so the two callers agree at 60.
                put32(c, RATE + RATE_PER_SECOND, 60);
                put32(c, THIS + B_VTABLE, BOOST_VT);
                let kind = pick(r, &[0, 0, 1, 2, 2, 3, 0xffff_ffff]);
                put32(c, THIS + B_KIND, kind);
                let count = pick(r, &[0xffff_ffff, 0, 0, 1, 1, 2, 3]);
                put32(c, THIS + B_COUNT, count);
                let record = pick(r, &[0, 1, 0xffff_ffff, 0x8000_0000]);
                put32(c, THIS + B_RECORD, record);
                direction(c, r, THIS + B_DATA);
                let speed = plain(r, &[0.0, 1.0, 2.0, 5.0, -1.0, 0.5]);
                put32(c, THIS + B_MAX_SPEED, speed);
                let factor = plain(r, &[-1.0, -0.5, 0.0, 0.25, 0.5, 1.0, 1.0, 2.0]);
                put32(c, THIS + B_FACTOR, factor);
                mutation(c, r, &[0, 1, 2, 3]);
                let slots = [BOOST_APPLY_BOOST, BOOST_APPLY_DRAG];
                consumer_world(c, r, B_FACTOR, BOOST_VT, slots);
                args64(c, &[sx(THIS)]);
            },
        );
        assert_reached();
    }

    // `BoostModifier_v02` as the consumer of its `applyBoost` child 0x342a88, as above (the
    // direction at `this + 0x10`, the limit at `+ 0x20`, the gain, whose sign picks the method,
    // at `+ 0x24`; the real `applyDrag` is 0x3429e0). The callers above it are not run.
    #[test]
    fn boost_modifier_v02_real_child_tail() {
        reset_reached();
        run(
            modifier_original_child,
            modifier_native_child,
            0x0034_2880,
            &|c, r| {
                fill(c, r, THIS, 0x40);
                put32(c, THIS + M_VTABLE, MODIFIER_VT);
                let mode = pick(r, &[0, 1, 1, 1, 2, 0xffff_ffff]);
                put32(c, THIS + M_MODE, mode);
                let count = pick(r, &[0xffff_ffff, 0, 0, 1, 1, 2, 3]);
                put32(c, THIS + M_COUNT, count);
                let record = pick(r, &[0, 1, 0xffff_ffff, 0x8000_0000]);
                put32(c, THIS + M_RECORD, record);
                direction(c, r, THIS + M_POS);
                let limit = plain(r, &[0.0, 1.0, 2.0, 5.0, -1.0, 0.5]);
                put32(c, THIS + M_SCALE, limit);
                let gain = plain(r, &[-1.0, -0.5, 0.0, 0.25, 0.5, 1.0, 1.0, 2.0]);
                put32(c, THIS + M_FACTOR, gain);
                mutation(c, r, &[0, 1, 2]);
                let slots = [MOD_APPLY_BOOST, MOD_APPLY_DRAG];
                consumer_world(c, r, M_FACTOR, MODIFIER_VT, slots);
                args64(c, &[sx(THIS)]);
            },
        );
        assert_reached();
    }
}
