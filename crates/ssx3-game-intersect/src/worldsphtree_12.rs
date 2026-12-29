//! `worldsphtree`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-12`): the animated object's constructor and destructor
//! (`AnimObject_ctor`, `AnimObject_dtor`), the teeter's constructor and saver (`AnimTeeter_ctor`,
//! `AnimTeeter_Save`) and the debounce modifier's constructor (`Debounce_ctor_2`).
//!
//! The objects, their definitions, the node's info block and the replay stream stay in guest RAM
//! where the register-level code still reads them, through the named offsets below. The
//! constructors read the definition field by field and store the object's fields in the old
//! order, so a definition that overlaps the object (or a tick-rate object that does) gives the
//! same result; everything a callee can change (the definition, the info block, the tick-rate
//! pointer, the node reference, the stream's v-table) is read after the call, as the old bodies
//! do. The callees that are still register-level (the animation base's constructor, destructor
//! and saver, the modifier's constructor and `TakeOverObject`, `IntersectInfo_GetDuration`, the
//! two random floats, `__builtin_delete`) are called by address (`call64`, `fcall`) with the
//! whole 64-bit registers the old bodies pass; the stream's `Write` goes through the stream's
//! v-table (`vcall`: the `this` adjustment halfword and the method read at the call).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (the old bodies
//! keep `this`, the definition and the node in `s0`-`s2`), `v0` of the two void functions, the
//! float registers the old bodies leave behind outside their calls, and the stale argument
//! registers the old bodies leave for callees that take fewer arguments (`a0` still holding the
//! instance word at the two random-float calls, `a3` of `BaseSave` and of `TakeOverObject`, the
//! delete's `a1`): the callees read none of them (the table below).
//!
//! The callees, from the generated bodies:
//!
//! | callee | address | reads |
//! |---|---|---|
//! | `AnimObject_BaseCtor(base, a1, a2, node; t0 = flag)` | 0x34d9b0 | `a0 a1 a2 a3 t0`: all forwarded to `ModObj_ctor` at `base + 0x14` (`s3 = t0`) |
//! | `AnimObject_BaseDtor(base, flags)` | 0x34dba8 | `a0 a1` |
//! | `AnimObject_BaseSave(base, stream)` | 0x34e3d8 | `a0 a1` (to `ModObj_Save`, `WorldObj_Save`) |
//! | `IntersectInfo_GetDuration(instance)` | 0x351508 | `a0`; answers in `f0` |
//! | `Rand_FloatRange(lo, hi)` | 0x317830 | `f12 f13`; answers in `f0` (`Rand_NextGame` takes no argument) |
//! | `Rand_FloatSpread(base, spread)` | 0x317890 | `f12 f13` (calls `Rand_FloatRange`); answers in `f0` |
//! | `__builtin_delete(p)` | 0x317e50 | `a0` |
//! | `ModObj_ctor(this, a1, a2, node)` | 0x355280 | `a0 a1 a2 a3`: `a3` is stored at `this + 0x18`, the others go through `WorldObj_ctor`, `SyncProcess_ctor` and `GameProcess_ctor` to `ProcessList_Add`; no `t` register is read |
//! | `ModObj_TakeOverObject(this, src)` | 0x355f10 | `a0 a1` |
//! | `ReplayStream::Write(this, src, size)` (v-table 0x481898, slot 0x08) | 0x26e9d0 | `a0 a1 a2` |
//!
//! Whole registers: the objects, the node, the stream and the source object are handed on whole
//! (the base constructors forward them and the constructors return `this`), `t0` of
//! `AnimObject_ctor` (the definition) and the definition of the others are used by their low
//! word only, the delete flags are tested on bit 0 of the whole register, and the node's flags
//! and the definition's fields are 32-bit words.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    AnimObjectPart, is_typed_node, node_flags, node_type, read_anim_node, read_anim_object,
    set_node_flags, with_anim_node, with_anim_object,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `AnimObject_BaseCtor(base, a1, a2, node; t0)`, `_BaseDtor(base, flags)`, `_BaseSave(base,
/// stream)`.
const ANIM_OBJECT_BASE_CTOR: u32 = 0x0034_d9b0;
const ANIM_OBJECT_BASE_DTOR: u32 = 0x0034_dba8;
const ANIM_OBJECT_BASE_SAVE: u32 = 0x0034_e3d8;
/// `IntersectInfo_GetDuration(instance)` (`f0`).
const GET_DURATION: u32 = 0x0035_1508;
/// `Rand_FloatRange(lo = f12, hi = f13)` and `Rand_FloatSpread(base = f12, spread = f13)` (`f0`).
const RAND_RANGE: u32 = 0x0031_7830;
const RAND_SPREAD: u32 = 0x0031_7890;
/// `__builtin_delete(p)`.
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `ModObj_ctor(this, a1, a2, node)` and `ModObj_TakeOverObject(this, src)`.
const MOD_OBJ_CTOR: u32 = 0x0035_5280;
const MOD_OBJ_TAKE_OVER_OBJECT: u32 = 0x0035_5f10;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The game's `gp`-relative words: the pointer to the tick-rate object and, in it, the integer
/// ticks per second.
const GP_RATE: u32 = 0x2a74;
const RATE_PER_SECOND: u32 = 0x10;

/// The node's info pointer and, in the info block, the default maximum.
const NODE_INFO: u32 = 0x80;
const INFO_LIMIT: u32 = 0x14;

/// The `ReplayStream` v-table slot of `Write(this, src, size)`.
const STREAM_WRITE: u32 = 0x8;

/// `AnimObject`: the stepper's fields are the `AnimObjectPart` at the object, the base (the
/// `cAnimNode`, an `AnimNodePart`: value and start are its time words, the instance word its
/// frame array) at `+ 0x1c`, the v-table pointer (`0x490b10`) and the node at `+ 0x30`.
const A_BASE: u32 = 0x1c;
const A_NODE: u32 = 0x30;
const A_VTABLE: u32 = 0x3c;
/// The node's flags halfword (a `NodePart` word; the tests place it).
#[cfg(test)]
const A_FLAGS: u32 = 0x42;
const ANIM_VTABLE: u32 = 0x0049_0b10;
/// The `AnimObject` definition: id halfword, direction, minimum and maximum (seconds at 60 Hz
/// per tick), speed, speed variation, value, randomize flag, scripted flag.
const D_ID: u32 = 0x4;
const D_DIRECTION: u32 = 0x8;
const D_MIN: u32 = 0xc;
const D_MAX: u32 = 0x10;
const D_SPEED: u32 = 0x14;
const D_SPEED_VAR: u32 = 0x18;
const D_VALUE: u32 = 0x1c;
const D_RANDOM: u32 = 0x20;
const D_SCRIPTED: u32 = 0x24;
/// The `.lit4` factors of `AnimObject_ctor` (read at `gp - off`).
const LIT_MIN: u32 = 0x2b94;
const LIT_MAX: u32 = 0x2b90;
const LIT_VALUE: u32 = 0x2b8c;
const LIT_SPEED_VAR: u32 = 0x2b88;
const LIT_SPEED: u32 = 0x2b84;
/// Direction 1 reverses the speed.
const DIRECTION_REVERSE: u32 = 1;
/// The loaded flag.
const FLAG_LOADED: u16 = 1;

/// `AnimTeeter`: the base (`cAnimNode`) at `+ 0x30` (its size), the node at `+ 0x44`, the v-table
/// pointer (`0x4908f8`); the fields the constructor sets.
const T_STATE: u32 = 0x0;
const T_STATE_4: u32 = 0x4;
const T_TIME: u32 = 0x8;
const T_RATE: u32 = 0xc;
const T_LO: u32 = 0x10;
const T_HI: u32 = 0x14;
const T_SPEED: u32 = 0x18;
const T_LEAN: u32 = 0x1c;
const T_STRENGTH: u32 = 0x20;
const T_SCALE: u32 = 0x24;
const T_LAST: u32 = 0x28;
const T_COUNT: u32 = 0x2c;
const T_BASE: u32 = 0x30;
const T_NODE: u32 = 0x44;
const T_VTABLE: u32 = 0x50;
/// The node's flags halfword (the tests place it).
#[cfg(test)]
const T_FLAGS: u32 = 0x56;
const TEETER_VTABLE: u32 = 0x0049_08f8;
/// The bytes of the teeter's saved block (the stream's write).
const TEETER_DATA_BYTES: u64 = 0x30;
/// The `a2` of the teeter's base constructor.
const TEETER_BASE_KIND: u64 = 4;
/// The teeter definition: time, rate, speed, three more fields, count, limits.
const TD_TIME: u32 = 0x4;
const TD_RATE: u32 = 0x8;
const TD_SPEED: u32 = 0xc;
const TD_STRENGTH: u32 = 0x10;
const TD_SCALE: u32 = 0x14;
const TD_LEAN: u32 = 0x18;
const TD_COUNT: u32 = 0x1c;
const TD_LO: u32 = 0x20;
const TD_HI: u32 = 0x24;
/// The `.lit4` factors of `AnimTeeter_ctor`.
const LIT_T_LO: u32 = 0x2b6c;
const LIT_T_HI: u32 = 0x2b68;
const LIT_T_TIME: u32 = 0x2b64;
const LIT_T_SPEED: u32 = 0x2b60;

/// `Debounce` (a modifier): the v-table pointer (`0x4906f0`), the node reference, the tick count
/// and a word of the definition; the definition's time, word and mode; the node's flags.
const DB_VTABLE: u32 = 0xc;
const DB_NODE: u32 = 0x18;
const DB_TICKS: u32 = 0x2c;
const DB_WORD: u32 = 0x30;
const DEBOUNCE_VTABLE: u32 = 0x0049_06f0;
const DBD_TIME: u32 = 0x4;
const DBD_WORD: u32 = 0x8;
const DBD_MODE: u32 = 0xc;
const NODE_FLAGS: u32 = 0x8;
/// The node flag bits: the low four, bit 0, bit 1, bit 2 and the pair that triggers the swap.
const NODE_LOW_FLAGS: u32 = 0xf;
const NODE_BIT_0: u32 = 0x1;
const NODE_BIT_1: u32 = 0x2;
const NODE_BIT_2: u32 = 0x4;
const NODE_PAIR: u32 = 0x3;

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

/// A call that takes two floats (`f12`, `f13`) and answers in `f0`.
fn fcall(c: &mut Cpu, f: u32, f12: FpuF32, f13: FpuF32) -> R<FpuF32> {
    c.f[12] = f12.0;
    c.f[13] = f13.0;
    call64(c, f, [0; 4])?;
    Ok(FpuF32(c.f[0]))
}

/// The method at `slot` of the v-table the word at `obj + vtable_at` points to, called with
/// `this = obj + adjustment` and the rest of the arguments; its whole `v0`.
fn vcall(c: &mut Cpu, obj: u32, vtable_at: u32, slot: u32, rest: [u64; 3]) -> R<u64> {
    let vtable = rd32(c, at(obj, vtable_at));
    let adjust = c.lh(at(vtable, slot)) as u32;
    let method = rd32(c, at(vtable, slot + 4));
    call64(c, method, [sx(at(obj, adjust)), rest[0], rest[1], rest[2]])
}

/// The `anim_frames` word of the `cAnimNode` at `anim` (the node's info block).
fn anim_frames(c: &mut Cpu, anim: u32) -> u32 {
    read_anim_node(c, anim, |a| a.anim_frames)
}

/// A float word of the stepper at `object` (typed when live, else the guest word).
fn obj_f32(c: &mut Cpu, object: u32, f: impl FnOnce(&AnimObjectPart) -> f32) -> FpuF32 {
    FpuF32(read_anim_object(c, object, f).to_bits())
}

/// The animation's duration for an instance word (`IntersectInfo_GetDuration`), zero for none.
fn instance_duration(c: &mut Cpu, instance: u32) -> R<FpuF32> {
    if instance == 0 {
        return Ok(FpuF32::ZERO);
    }
    call64(c, GET_DURATION, [sx(instance), 0, 0, 0])?;
    Ok(FpuF32(c.f[0]))
}

/// The lower limit of a stepper: the definition's seconds at 60 Hz per tick scaled by `lit`
/// when it is not negative, else the duration.
fn lower_limit(c: &mut Cpu, def_min: u32, lit_off: u32, duration: FpuF32) -> FpuF32 {
    let m = rdf(c, def_min);
    if FpuF32::ZERO.le(m) {
        m * lit(c, lit_off)
    } else {
        duration
    }
}

/// The upper limit of a stepper: the info block's default when the definition's is negative,
/// else the definition's scaled by `lit`.
fn upper_limit(c: &mut Cpu, def_max: u32, lit_off: u32, info: u32) -> FpuF32 {
    let d = rdf(c, def_max);
    if d.lt(FpuF32::ZERO) {
        rdf(c, at(info, INFO_LIMIT))
    } else {
        d * lit(c, lit_off)
    }
}

// --- AnimObject. -------------------------------------------------------------------------------

/// `AnimObject_ctor(this, a1, a2, node; t0 = def)`: the base (`flag` set for a scripted
/// definition), the v-table, the limits from the definition and the info block, the start value
/// (clamped, or random when asked), the speed per tick (with the random variation), the
/// direction, the loaded flag; `this`.
pub fn anim_object_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, node: u64, def: u32) -> R<u64> {
    let t = this as u32;
    let scripted = rd32(c, at(def, D_SCRIPTED)) != 0;
    c.g[T0][0] = scripted as u64;
    call64(c, ANIM_OBJECT_BASE_CTOR, [sx(at(t, A_BASE)), a1, a2, node])?;
    // The base constructor has written the node's type: the stepper's words are typed from here
    // for every gated class.
    if is_typed_node(node_type(c, at(t, A_NODE))) {
        c.object::<AnimObjectPart>(t);
    }
    let instance = anim_frames(c, at(t, A_BASE));
    wr32(c, at(t, A_VTABLE), ANIM_VTABLE);
    let info = rd32(c, at(node as u32, NODE_INFO));
    let duration = instance_duration(c, instance)?;
    let id = c.lhu(at(def, D_ID));
    with_anim_object(c, t, |o| o.anim_type = id as i16);
    let min = lower_limit(c, at(def, D_MIN), LIT_MIN, duration);
    with_anim_object(c, t, |o| o.from_time = f32::from_bits(min.0));
    let max = upper_limit(c, at(def, D_MAX), LIT_MAX, info);
    with_anim_object(c, t, |o| o.to_time = f32::from_bits(max.0));

    let v = rdf(c, at(def, D_VALUE));
    let lo = obj_f32(c, t, |o| o.from_time);
    let mut value = if v.lt(FpuF32::ZERO) {
        lo
    } else {
        v * lit(c, LIT_VALUE)
    };
    if value.lt(lo) {
        value = lo;
    }
    let hi = obj_f32(c, t, |o| o.to_time);
    if hi.lt(value) {
        value = hi;
    }
    if rd32(c, at(def, D_RANDOM)) != 0 {
        value = fcall(c, RAND_RANGE, lo, hi)?;
    }
    with_anim_node(c, at(t, A_BASE), |a| a.curr_time = f32::from_bits(value.0));

    let spread = rdf(c, at(def, D_SPEED_VAR));
    let speed = if spread.eq_s(FpuF32::ZERO) {
        let base = rdf(c, at(def, D_SPEED));
        let rate = rate_object(c);
        let k = lit(c, LIT_SPEED);
        let per_second = ticks_per_second(c, rate);
        (base * k).div(per_second)
    } else {
        let k = lit(c, LIT_SPEED_VAR);
        let base = rdf(c, at(def, D_SPEED));
        let varied = fcall(c, RAND_SPREAD, base * k, spread * k)?;
        let rate = rate_object(c);
        varied.div(ticks_per_second(c, rate))
    };
    with_anim_object(c, t, |o| o.speed = f32::from_bits(speed.0));
    if rd32(c, at(def, D_DIRECTION)) == DIRECTION_REVERSE {
        let s = obj_f32(c, t, |o| o.speed);
        with_anim_object(c, t, |o| o.speed = f32::from_bits((-s).0));
    }
    let flags = node_flags(c, at(t, A_NODE));
    let start = read_anim_node(c, at(t, A_BASE), |a| FpuF32(a.curr_time.to_bits()));
    with_anim_object(c, t, |o| {
        o.active = 1;
        o.delay = 0;
        o.complete = 0;
    });
    with_anim_node(c, at(t, A_BASE), |a| a.cache_time = f32::from_bits(start.0));
    set_node_flags(c, at(t, A_NODE), flags | FLAG_LOADED);
    Ok(this)
}

/// `AnimObject_dtor(this, flags)`: the v-table, the base destructor, and the delete when bit 0
/// of the flags is set.
pub fn anim_object_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let t = this as u32;
    wr32(c, at(t, A_VTABLE), ANIM_VTABLE);
    call64(c, ANIM_OBJECT_BASE_DTOR, [sx(at(t, A_BASE)), 0, 0, 0])?;
    if flags & 1 != 0 {
        call64(c, BUILTIN_DELETE, [this, 0, 0, 0])?;
    }
    Ok(())
}

// --- AnimTeeter. -------------------------------------------------------------------------------

/// `AnimTeeter_ctor(this, a1, obj, def)`: the base, the v-table, the limits from the definition
/// and the info block, the rates and the loaded flag; `this`.
pub fn anim_teeter_ctor(c: &mut Cpu, this: u64, a1: u64, obj: u64, def: u32) -> R<u64> {
    let t = this as u32;
    c.g[T0][0] = 0;
    call64(
        c,
        ANIM_OBJECT_BASE_CTOR,
        [sx(at(t, T_BASE)), a1, TEETER_BASE_KIND, obj],
    )?;
    let instance = anim_frames(c, at(t, T_BASE));
    wr32(c, at(t, T_VTABLE), TEETER_VTABLE);
    let info = rd32(c, at(obj as u32, NODE_INFO));
    let duration = instance_duration(c, instance)?;
    let lo = lower_limit(c, at(def, TD_LO), LIT_T_LO, duration);
    wrf(c, at(t, T_LO), lo);
    let hi = upper_limit(c, at(def, TD_HI), LIT_T_HI, info);
    wrf(c, at(t, T_HI), hi);

    let rate = rate_object(c);
    let rate_word = rdf(c, at(def, TD_RATE));
    let k_time = lit(c, LIT_T_TIME);
    wrf(c, at(t, T_RATE), rate_word);
    let k_speed = lit(c, LIT_T_SPEED);
    let time = rdf(c, at(def, TD_TIME));
    let flags = node_flags(c, at(t, T_NODE));
    wrf(c, at(t, T_TIME), time * k_time);
    let speed = rdf(c, at(def, TD_SPEED));
    let per_second = ticks_per_second(c, rate);
    wrf(c, at(t, T_SPEED), (speed * k_speed).div(per_second));
    let count = rd32(c, at(def, TD_COUNT));
    wr32(c, at(t, T_COUNT), count);
    let scale = rdf(c, at(def, TD_SCALE));
    wrf(c, at(t, T_SCALE), scale * k_speed);
    let lean = rdf(c, at(def, TD_LEAN));
    wrf(c, at(t, T_LEAN), lean);
    let strength = rdf(c, at(def, TD_STRENGTH));
    set_node_flags(c, at(t, T_NODE), flags | FLAG_LOADED);
    wrf(c, at(t, T_STRENGTH), strength);
    wr32(c, at(t, T_STATE), 0);
    wr32(c, at(t, T_STATE_4), 0);
    wr32(c, at(t, T_LAST), 0);
    Ok(this)
}

/// `AnimTeeter_Save(this, stream)`: the base, then the saved block to the stream.
pub fn anim_teeter_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    let t = this as u32;
    call64(c, ANIM_OBJECT_BASE_SAVE, [sx(at(t, T_BASE)), stream, 0, 0])?;
    vcall(
        c,
        stream as u32,
        0,
        STREAM_WRITE,
        [this, TEETER_DATA_BYTES, 0],
    )?;
    Ok(())
}

// --- Debounce. ---------------------------------------------------------------------------------

/// `Debounce_ctor_2(this, a1, node, def, src)`: the modifier (with `a2 = 0`), the v-table, the
/// tick count and the word from the definition, taking over `src`, then the node's flags by the
/// definition's mode (0 clears the low four, 1 sets bit 0 and swaps bit 1 for bit 2, others swap
/// when bits 0 and 1 are both set); `this`.
pub fn debounce_ctor_2(c: &mut Cpu, this: u64, a1: u64, node: u64, def: u32, src: u64) -> R<u64> {
    let t = this as u32;
    call64(c, MOD_OBJ_CTOR, [this, a1, 0, node])?;
    let rate = rate_object(c);
    wr32(c, at(t, DB_VTABLE), DEBOUNCE_VTABLE);
    let per_second = ticks_per_second(c, rate);
    let time = rdf(c, at(def, DBD_TIME));
    wr32(c, at(t, DB_TICKS), (time * per_second).to_i32() as u32);
    let word = rd32(c, at(def, DBD_WORD));
    wr32(c, at(t, DB_WORD), word);
    call64(c, MOD_OBJ_TAKE_OVER_OBJECT, [this, src, 0, 0])?;
    match rd32(c, at(def, DBD_MODE)) {
        0 => {
            let node = rd32(c, at(t, DB_NODE));
            let flags = rd32(c, at(node, NODE_FLAGS));
            wr32(c, at(node, NODE_FLAGS), flags & !NODE_LOW_FLAGS);
        }
        1 => {
            let node = rd32(c, at(t, DB_NODE));
            let flags = rd32(c, at(node, NODE_FLAGS));
            wr32(c, at(node, NODE_FLAGS), flags | NODE_BIT_0);
            let node = rd32(c, at(t, DB_NODE));
            let flags = rd32(c, at(node, NODE_FLAGS));
            wr32(c, at(node, NODE_FLAGS), (flags & !NODE_BIT_1) | NODE_BIT_2);
        }
        _ => {
            let node = rd32(c, at(t, DB_NODE));
            let flags = rd32(c, at(node, NODE_FLAGS));
            if flags & NODE_PAIR == NODE_PAIR {
                wr32(c, at(node, NODE_FLAGS), (flags & !NODE_BIT_1) | NODE_BIT_2);
            }
        }
    }
    Ok(this)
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

fn a_anim_object_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_ctor(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg(c, 4),
    );
    done64(c, ra, r);
}

fn a_anim_object_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_anim_teeter_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_teeter_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_debounce_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debounce_ctor_2(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg(c, 3),
        arg64(c, 4),
    );
    done64(c, ra, r);
}

fn a_anim_teeter_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_teeter_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg(c, 3));
    done64(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_1aa0, a_anim_object_ctor, "AnimObject_ctor"),
    (0x0034_1cf0, a_anim_object_dtor, "AnimObject_dtor"),
    (0x0034_2718, a_anim_teeter_save, "AnimTeeter_Save"),
    (0x0034_2c08, a_debounce_ctor_2, "Debounce_ctor_2"),
    (0x0034_21a0, a_anim_teeter_ctor, "AnimTeeter_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, mix, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};

    const SEEDS: u32 = 300;
    // The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8130;
    const MAGIC: u32 = 0x5e0a_0013;
    const STACK: u32 = crate::difftest::SP;
    // The call counter, the call index the fakes unwind at (none: all ones), the instance word
    // and the flags word the base constructor's fake leaves in the object, the two mutations
    // (a call index, an address and a word each: the call stores the word there, as a callee
    // that changes what the caller reads afterwards), the word the wrappers store the result and
    // the outcome in, and the journal: one 0x80-byte slot per fake call (a tag, the whole
    // registers the callee reads at +0x08, `f12` and `f13` at +0x30, and three words the
    // effect saw at +0x38).
    const COUNTER: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const SCRIPT_INSTANCE: u32 = DATA + 0x1_0008;
    const SCRIPT_FLAGS: u32 = DATA + 0x1_000c;
    const MUTATIONS: u32 = DATA + 0x1_0020;
    const RESULT: u32 = DATA + 0x1_0100;
    const JOURNAL: u32 = DATA + 0x1_1000;

    // The fixtures (all 16-aligned, disjoint from the bookkeeping above): the object (with room
    // below it for the aliasing rate objects), the nodes, their info blocks, the definition, an
    // instance word, the two tick-rate objects, the stream and its two v-tables, the source.
    const THIS: u32 = DATA + 0x2_0000;
    const NODES: [u32; 2] = [DATA + 0x2_0400, DATA + 0x2_0500];
    const INFOS: [u32; 2] = [DATA + 0x2_0800, DATA + 0x2_0900];
    const DEF: u32 = DATA + 0x2_0c00;
    const INSTANCE: u32 = DATA + 0x2_1000;
    const RATES: [u32; 2] = [DATA + 0x2_1100, DATA + 0x2_1200];
    const STREAM: u32 = DATA + 0x2_1400;
    const STREAM_VTS: [u32; 2] = [DATA + 0x2_1500, DATA + 0x2_1600];
    const SRC: u32 = DATA + 0x2_1800;
    // The replay stream's `Write` (0x26e9d0, slot 0x08 of the v-table 0x481898): the only method
    // the fixtures' v-tables put in the slot `AnimTeeter_Save` calls (`this`, buffer, size). `Read`
    // is another slot of the interface, so it is never put there; a stale method pointer (the
    // slot's word changed after the base saver) therefore cannot be told apart from the right one
    // with the one known `Write` implementation: that case is not covered here, only the
    // v-table pointer and the adjustment halfword (both read after the call) are.
    const REPLAY_WRITE: u32 = 0x0026_e9d0;

    // Floats the fixtures use: zeros, small and large values, a denormal, negatives, 1/60.
    const FLOATS: [f32; 12] = [
        0.0,
        -0.0,
        0.5,
        1.0,
        -1.0,
        2.5,
        100.0,
        -3.0,
        1e-40,
        3.0e38,
        1.0 / 60.0,
        0.25,
    ];
    // Ticks per second: the game's, zero (the divisions), one, and words with the sign bit set.
    const PER_SECOND: [u32; 7] = [60, 30, 120, 0, 1, 0xffff_ffff, 0x8000_0000];
    // The `this` adjustments the stream's v-table slot takes, as halfwords.
    const ADJUSTMENTS: [u32; 6] = [0, 4, 0x10, 0xfff8, 0x7ffc, 0x8000];
    // The delete flags: bit 0 set and clear, with the other bits and the upper half set.
    const FLAGS: [u64; 10] = [
        0,
        1,
        2,
        3,
        0x1_0000_0001,
        0x1_0000_0000,
        !0,
        0xffff_ffff_0000_0000,
        0x8000_0001,
        0x1234_5678_9abc_def0,
    ];
    // The node's flags words: both low bits, one of them, none, and the high bits.
    const NODE_FLAG_WORDS: [u32; 10] = [
        0,
        1,
        2,
        3,
        7,
        0xffff_ffff,
        0xffff_fff3,
        0x8000_0003,
        0x8000_0000,
        0x1234_5678,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn get32(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    // A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    fn float_bits() -> Vec<u32> {
        FLOATS.iter().map(|f| f.to_bits()).collect()
    }

    fn word64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    // An argument register for the low word `v`: sign-extended, one time in four with a random
    // upper half (the bodies use the low word of a pointer argument or hand it on whole).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // The flags: mostly one of the list, sometimes a random whole register.
    fn pick_flags(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => word64(r),
            _ => pick64(r, &FLAGS),
        }
    }

    // The integer argument registers `a0`.., whole 64-bit.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *v;
        }
    }

    // --- The fake callees. -----------------------------------------------------------------------

    // Open the journal slot of this call (the tag, the whole registers the callee reads, `f12`
    // and `f13`, which the old bodies leave as they were except at the two random-float calls);
    // the call number.
    fn journal(c: &mut Cpu, tag: u64, regs: &[usize]) -> u32 {
        let n = get32(c, COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + 0x80 * (n % 8);
        put64(c, slot, tag);
        for (i, r) in regs.iter().enumerate() {
            let v = c.g[*r][0];
            put64(c, slot + 8 + 8 * i as u32, v);
        }
        let (f12, f13) = (c.f[12], c.f[13]);
        put32(c, slot + 0x30, f12);
        put32(c, slot + 0x34, f13);
        n
    }

    // Word `i` (0..3) the effect of call `n` saw.
    fn extra(c: &mut Cpu, n: u32, i: u32, v: u32) {
        put64(c, JOURNAL + 0x80 * (n % 8) + 0x38 + 8 * i, v as u64);
    }

    // What a callee that changes memory does: the call numbered like a mutation stores its word.
    fn mutate(c: &mut Cpu, n: u32) {
        for k in 0..2 {
            let m = MUTATIONS + 12 * k;
            if get32(c, m) == n {
                let (addr, v) = (get32(c, m + 4), get32(c, m + 8));
                put32(c, addr, v);
            }
        }
    }

    // Answer (scrambled results), return, or unwind when this is the call the fixture picked.
    fn finish(c: &mut Cpu, n: u32) {
        c.g[V0][0] = mix(n as u64 ^ 0x70);
        c.g[V1][0] = mix(n as u64 ^ 0x71);
        c.pc = if n == get32(c, UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    fn effect_none(_: &mut Cpu, _: u32) {}

    // `AnimObject_BaseCtor(base, ...)`: the base's own v-table at `base + 0x20` (the callers
    // store theirs afterwards), the flags halfword at `base + 0x26` (the callers read it
    // afterwards), the instance word at `base + 0x48` (scripted: none, a pointer, one with the
    // sign bit set).
    fn effect_base_ctor(c: &mut Cpu, n: u32) {
        let base = c.g[A0][0] as u32;
        put32(c, at(base, 0x20), 0xbad0_0000 | n);
        let flags = get32(c, SCRIPT_FLAGS);
        put32(c, at(base, 0x24), flags);
        let instance = get32(c, SCRIPT_INSTANCE);
        put32(c, at(base, 0x48), instance);
    }

    // A float answer from a hash: mostly the fixtures' floats, sometimes random bits.
    fn float_answer(h: u64) -> u32 {
        match h % 4 {
            0 => (h >> 8) as u32,
            _ => FLOATS[(h >> 8) as usize % FLOATS.len()].to_bits(),
        }
    }

    // `IntersectInfo_GetDuration(instance)`: a function of the instance word.
    fn effect_duration(c: &mut Cpu, n: u32) {
        let a0 = c.g[A0][0];
        c.f[0] = float_answer(mix(a0 ^ (n as u64) << 40 ^ 0xd));
    }

    // `Rand_FloatRange` and `Rand_FloatSpread`: a function of `f12` and `f13`.
    fn effect_range(c: &mut Cpu, _: u32) {
        let h = mix(((c.f[12] as u64) << 32) | (c.f[13] as u64 ^ 1));
        c.f[0] = float_answer(h);
    }

    fn effect_spread(c: &mut Cpu, _: u32) {
        let h = mix(((c.f[12] as u64) << 32) | (c.f[13] as u64 ^ 2));
        c.f[0] = float_answer(h);
    }

    // `AnimObject_BaseDtor(base, ...)`: the v-table word the object has at the call (`base +
    // 0x20`: the destructor stores its own first).
    fn effect_base_dtor(c: &mut Cpu, n: u32) {
        let base = c.g[A0][0] as u32;
        let vtable = get32(c, at(base, 0x20));
        extra(c, n, 0, vtable);
    }

    // `__builtin_delete(this)`: the v-table word at the call.
    fn effect_delete(c: &mut Cpu, n: u32) {
        let this = c.g[A0][0] as u32;
        let vtable = get32(c, at(this, A_VTABLE));
        extra(c, n, 0, vtable);
    }

    // `ModObj_ctor(this, a1, a2, node)`: the node reference at `this + 0x18`, and words the
    // debounce constructor stores afterwards.
    fn effect_mod_obj_ctor(c: &mut Cpu, _: u32) {
        let this = c.g[A0][0] as u32;
        let node = c.g[A3][0] as u32;
        put32(c, at(this, DB_VTABLE), 0xbad0_0001);
        put32(c, at(this, DB_NODE), node);
        put32(c, at(this, DB_TICKS), 0xbad0_0002);
        put32(c, at(this, DB_WORD), 0xbad0_0003);
    }

    // `ModObj_TakeOverObject(this, src)`: the v-table word, the tick count and the word the
    // constructor has stored by the time of the call.
    fn effect_take_over(c: &mut Cpu, n: u32) {
        let this = c.g[A0][0] as u32;
        for (i, off) in [DB_VTABLE, DB_TICKS, DB_WORD].into_iter().enumerate() {
            let v = get32(c, at(this, off));
            extra(c, n, i as u32, v);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $tag:literal [$($reg:expr),*] $effect:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let n = journal(c, $tag, &[$($reg),*]);
                    let effect: fn(&mut Cpu, u32) = $effect;
                    effect(c, n);
                    mutate(c, n);
                    finish(c, n);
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

    // Each fake journals the registers its real callee reads (the proof is in the module doc;
    // the two random floats read `f12` and `f13` only, which every fake journals).
    gated_fakes! {
        fake_base_ctor s11 OVERRIDE_0034D9B0 f_0034d9b0__generated 1 [A0, A1, A2, A3, T0] effect_base_ctor;
        fake_get_duration s11 OVERRIDE_00351508 f_00351508__generated 2 [A0] effect_duration;
        fake_rand_range s10 OVERRIDE_00317830 f_00317830__generated 3 [] effect_range;
        fake_rand_spread s10 OVERRIDE_00317890 f_00317890__generated 4 [] effect_spread;
        fake_base_dtor s11 OVERRIDE_0034DBA8 f_0034dba8__generated 5 [A0, A1] effect_base_dtor;
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated 6 [A0] effect_delete;
        fake_base_save s11 OVERRIDE_0034E3D8 f_0034e3d8__generated 7 [A0, A1] effect_none;
        fake_mod_obj_ctor s11 OVERRIDE_00355280 f_00355280__generated 8 [A0, A1, A2, A3] effect_mod_obj_ctor;
        fake_take_over s11 OVERRIDE_00355F10 f_00355f10__generated 9 [A0, A1] effect_take_over;
        fake_stream_write s07 OVERRIDE_0026E9D0 f_0026e9d0__generated 10 [A0, A1, A2] effect_none;
    }

    // --- The machine. ----------------------------------------------------------------------------

    // The world the bodies run in: the counters, no mutation, the journal and the stack window
    // zeroed; on one seed in seven the call numbered `(seed / 7) % calls` unwinds (`calls`: the
    // most calls the function makes); the tick-rate objects (the first the game's pointer
    // names) with ticks per second from the list.
    fn world(c: &mut Cpu, r: &mut Rng, seed: u32, calls: u32) {
        put32(c, COUNTER, 0);
        let unwind = if seed % 7 == 6 {
            (seed / 7) % calls
        } else {
            !0
        };
        put32(c, UNWIND_AT, unwind);
        for k in 0..2 {
            put32(c, MUTATIONS + 12 * k, !0);
        }
        for off in (0..0x400).step_by(4) {
            put32(c, JOURNAL + off, 0);
            put32(c, STACK - 0x400 + off, 0);
        }
        put32(c, GAME_GP + GP_RATE, RATES[0]);
        for rate in RATES {
            let per_second = pick(r, &PER_SECOND);
            put32(c, rate + RATE_PER_SECOND, per_second);
        }
    }

    // A scrambled machine at `entry`, the game's image loaded (the `.lit4` pool), the fakes
    // armed, the world set up, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        calls: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                elf_image(c);
                arm(c);
                world(c, &mut r, seed, calls);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Store the outcome the oracle compares (it compares RAM, not registers): where the function
    // went and, once it returned, the stack and return registers.
    fn outcome(c: &mut Cpu, ra: u32) {
        let (pc, sp, ra_now) = (c.pc, c.g[SP][0], c.g[RA][0]);
        put64(c, RESULT + 8, pc as u64);
        if pc == ra {
            put64(c, RESULT + 0x10, sp);
            put64(c, RESULT + 0x18, ra_now);
        }
    }

    // Wrappers: the outcome, and for the constructors the whole `v0` once they returned.
    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                outcome(c, ra);
            }
        };
    }

    macro_rules! wrapped64 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                outcome(c, ra);
                if c.pc == ra {
                    let v = c.g[V0][0];
                    put64(c, RESULT, v);
                }
            }
        };
    }

    // On one run in two, up to two of the words the function reads again after a call are
    // changed by a call picked at random (a callee that changes the definition, the info block,
    // the tick-rate pointer, the node reference, ...): each candidate is an address and the words
    // it may take.
    fn plan(c: &mut Cpu, r: &mut Rng, calls: u32, cands: &[(u32, &[u32])]) {
        for k in 0..2 {
            if r.next_u32() % 2 == 0 {
                continue;
            }
            let call = r.next_u32() % calls;
            let (addr, vals) = cands[r.next_u32() as usize % cands.len()];
            let v = pick(r, vals);
            let m = MUTATIONS + 12 * k;
            put32(c, m, call);
            put32(c, m + 4, addr);
            put32(c, m + 8, v);
        }
    }

    // The `.lit4` factors at `gp - off`: the game's own (the image) on one run in two, else
    // distinct random floats (a mistyped offset is caught).
    fn lits(c: &mut Cpu, r: &mut Rng, offs: &[u32]) {
        if r.next_u32() % 2 == 0 {
            return;
        }
        for off in offs {
            let v = r.f32(50.0);
            put32(c, GAME_GP - off, v);
        }
    }

    // The tick-rate pointer, one run in six an alias: `rate + 0x10` is a word of the object.
    fn rate_alias(c: &mut Cpu, r: &mut Rng, aliases: &[u32]) {
        if r.next_u32() % 6 == 0 {
            let rate = pick(r, aliases);
            put32(c, GAME_GP + GP_RATE, rate);
        }
    }

    // The scripted words of the base constructor's fake: the instance word (none, a pointer,
    // sign bits) and the flags word (the halfword in its upper half: clear, set, sign bit, all
    // ones, random).
    fn script_base(c: &mut Cpu, r: &mut Rng) {
        let instance = pick(r, &[0, 0, INSTANCE, 0x8000_1000, 0xffff_ff00]);
        put32(c, SCRIPT_INSTANCE, instance);
        let random = r.next_u32();
        let flags = pick(r, &[0, 0x1_0000, 0x8000_0000, 0xffff_0000, random]);
        put32(c, SCRIPT_FLAGS, flags);
    }

    // The object (with room for the aliasing definitions and rate objects below it), the nodes
    // with their flags, the info blocks with their default limits, the node's info pointer.
    fn ctor_world(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, THIS - 0x40, 0x50);
        for node in NODES {
            fill(c, r, node, 0x40);
            let flags = pick(r, &NODE_FLAG_WORDS);
            put32(c, node + NODE_FLAGS, flags);
        }
        for info in INFOS {
            fill(c, r, info, 0x10);
            let limit = fpick(r, &FLOATS);
            put32(c, info + INFO_LIMIT, limit);
        }
        let info = pick(r, &[INFOS[0], INFOS[0], INFOS[1]]);
        put32(c, NODES[0] + NODE_INFO, info);
        script_base(c, r);
    }

    // --- AnimObject_ctor. ------------------------------------------------------------------------

    wrapped64!(old_anim_object_ctor, ssx3_ee::s11::f_00341aa0__generated);
    wrapped64!(typed_anim_object_ctor, a_anim_object_ctor);

    // Branches: the scripted flag zero or not (the base constructor's `t0`: 0 or 1, journaled);
    // the instance word none (duration 0), a pointer or one with the sign bit set (the duration
    // call gets it sign-extended); the minimum negative (the duration), zero or positive (scaled);
    // the maximum negative (the info block's) or not (scaled); the value negative (the minimum),
    // below the minimum, above the maximum, or inside (the clamps read the stored limits afresh);
    // the randomize flag (the random float call gets the limits in `f12`/`f13`); the speed
    // variation zero or negative zero (the plain division) or not (the random spread call gets
    // `speed * k` and `variation * k`, and the tick-rate pointer is read after it); ticks per
    // second zero, one, or with the sign bit set; the direction 1 (the speed negated), others;
    // the flags halfword read after the base constructor (set by it); the `.lit4` factors the
    // game's or random; `this`, `a1`, `a2` and the node whole (random upper halves), `t0` low
    // word only. Aliases: the definition at a word of the object (`this + 4` .. `this + 0x28`:
    // the fields stored before the later reads are read back) and the tick-rate object at one
    // (`rate + 0x10` the speed, the maximum or the value). Callee changes after a call: the
    // definition's fields, the node's info pointer, the info block's limit, the tick-rate
    // pointer and its ticks, the flags word (re-read after every call). One seed in seven
    // unwinds at one of the calls.
    #[test]
    fn anim_object_ctor_boundary() {
        run(
            old_anim_object_ctor,
            typed_anim_object_ctor,
            0x0034_1aa0,
            4,
            &|c, r| {
                ctor_world(c, r);
                let def = match r.next_u32() % 6 {
                    0 => THIS + pick(r, &[4, 8, 0x10, 0x14, 0x1c, 0x20, 0x28]),
                    _ => DEF,
                };
                fill(c, r, DEF, 0x10);
                let id = r.next_u32();
                put32(c, DEF + D_ID, id);
                let direction = pick(r, &[0, 1, 1, 2, 0xffff_ffff, 0x8000_0001]);
                put32(c, DEF + D_DIRECTION, direction);
                for off in [D_MIN, D_MAX, D_SPEED, D_VALUE] {
                    let v = fpick(r, &FLOATS);
                    put32(c, DEF + off, v);
                }
                let spread = fpick(r, &[0.0, 0.0, -0.0, 1.0, 5.0, -2.0]);
                put32(c, DEF + D_SPEED_VAR, spread);
                let random = pick(r, &[0, 0, 1, 0x8000_0000, 0xffff_ffff]);
                put32(c, DEF + D_RANDOM, random);
                let scripted = pick(r, &[0, 1, 1, 0xffff_ffff, 0x8000_0000, 0x10]);
                put32(c, DEF + D_SCRIPTED, scripted);
                rate_alias(c, r, &[THIS, THIS + 8, THIS + 0xc]);
                lits(
                    c,
                    r,
                    &[LIT_MIN, LIT_MAX, LIT_VALUE, LIT_SPEED_VAR, LIT_SPEED],
                );
                let fv = float_bits();
                plan(
                    c,
                    r,
                    4,
                    &[
                        (def + D_MIN, fv.as_slice()),
                        (def + D_MAX, fv.as_slice()),
                        (def + D_SPEED, fv.as_slice()),
                        (def + D_SPEED_VAR, fv.as_slice()),
                        (def + D_VALUE, fv.as_slice()),
                        (def + D_DIRECTION, &[0, 1, 2]),
                        (def + D_RANDOM, &[0, 1]),
                        (def + D_ID, &[0x1234, 0xffff_8001]),
                        (NODES[0] + NODE_INFO, &[INFOS[1], INFOS[0]]),
                        (INFOS[0] + INFO_LIMIT, fv.as_slice()),
                        (INFOS[1] + INFO_LIMIT, fv.as_slice()),
                        (GAME_GP + GP_RATE, &[RATES[1], RATES[0]]),
                        (RATES[0] + RATE_PER_SECOND, &PER_SECOND),
                        (RATES[1] + RATE_PER_SECOND, &PER_SECOND),
                        (
                            THIS + A_FLAGS - 2,
                            &[0, 0x0000_ffff, 0x8000_0000, 0xffff_0000],
                        ),
                    ],
                );
                let (this, a1, a2) = (junk(r, THIS), word64(r), word64(r));
                let node = junk(r, NODES[0]);
                args64(c, &[this, a1, a2, node]);
                c.g[T0][0] = junk(r, def);
            },
        );
    }

    // --- AnimObject_dtor. ------------------------------------------------------------------------

    wrapped!(old_anim_object_dtor, ssx3_ee::s11::f_00341cf0__generated);
    wrapped!(typed_anim_object_dtor, a_anim_object_dtor);

    // Branches: the delete flags with bit 0 set (the delete gets `this` whole) and clear, other
    // bits and the upper half set (only bit 0 of the whole register counts); the v-table stored
    // before the base destructor (its journal has the v-table word the object has at the call,
    // and the delete's the same); `this` with a random upper half (the base gets the low word
    // plus 0x1c, the delete the whole register); one seed in seven unwinds in the base
    // destructor or the delete.
    #[test]
    fn anim_object_dtor_boundary() {
        run(
            old_anim_object_dtor,
            typed_anim_object_dtor,
            0x0034_1cf0,
            2,
            &|c, r| {
                fill(c, r, THIS - 0x40, 0x50);
                let this = junk(r, THIS);
                let flags = pick_flags(r);
                args64(c, &[this, flags]);
            },
        );
    }

    // --- AnimTeeter_Save. ------------------------------------------------------------------------

    wrapped!(old_anim_teeter_save, ssx3_ee::s11::f_00342718__generated);
    wrapped!(typed_anim_teeter_save, a_anim_teeter_save);

    // Branches: the base saver with `this + 0x30` and the stream whole (a pointer with a random
    // upper half), then the stream's `Write` through its v-table: the adjustment halfword (with
    // a random upper halfword, sign-extended: negative and large ones) added to the stream's low
    // word, `this` whole in `a1`, the size 0x30; the base saver rewriting the stream's v-table
    // pointer or the slot's adjustment, each read after the call (the slot's method is always
    // the real `Write`, so a stale method pointer is not covered: see `REPLAY_WRITE`); one seed
    // in seven unwinds in the base saver or the write.
    #[test]
    fn anim_teeter_save_boundary() {
        run(
            old_anim_teeter_save,
            typed_anim_teeter_save,
            0x0034_2718,
            2,
            &|c, r| {
                fill(c, r, THIS - 0x40, 0x50);
                fill(c, r, STREAM, 0x10);
                put32(c, STREAM, STREAM_VTS[0]);
                for vt in STREAM_VTS {
                    fill(c, r, vt, 0x10);
                    let adjustment = pick(r, &ADJUSTMENTS) | r.next_u32() << 16;
                    put32(c, vt + STREAM_WRITE, adjustment);
                    put32(c, vt + STREAM_WRITE + 4, REPLAY_WRITE);
                }
                plan(
                    c,
                    r,
                    2,
                    &[
                        (STREAM, &[STREAM_VTS[1], STREAM_VTS[0]]),
                        (
                            STREAM_VTS[0] + STREAM_WRITE,
                            &[0x10, 0xfff8, 0x7ffc, 0x1_8000, 0xffff_0004],
                        ),
                    ],
                );
                let (this, stream) = (junk(r, THIS), junk(r, STREAM));
                args64(c, &[this, stream]);
            },
        );
    }

    // --- Debounce_ctor_2. ------------------------------------------------------------------------

    wrapped64!(old_debounce_ctor_2, ssx3_ee::s11::f_00342c08__generated);
    wrapped64!(typed_debounce_ctor_2, a_debounce_ctor_2);

    // Branches: the modifier constructor with `this`, `a1` and the node whole, `a2 = 0`; the
    // v-table stored before the tick-rate object's ticks are read (the tick-rate object at
    // `this - 4` is the v-table word: the product uses it); the tick count (time times ticks per
    // second, truncated and saturating) and the word stored before the take-over call (journaled
    // with the v-table word; the definition at `this + 8` or `this + 0x24` overlaps them: the
    // word and the mode are the stored ones); the source whole in `a1` of the take-over; the
    // mode 0 (the node's low four flag bits cleared), 1 (bit 0 set, the node read again, bit 1
    // cleared and bit 2 set) and the others including 3, `0x8000_0000` and all ones (the swap
    // only for flags with both low bits set, no store otherwise); the mode, the node reference,
    // the node's flags, the tick-rate pointer and its ticks, and the definition's time and word
    // changed by a call (read after it). One seed in seven unwinds in the constructor or the
    // take-over.
    #[test]
    fn debounce_ctor_2_boundary() {
        run(
            old_debounce_ctor_2,
            typed_debounce_ctor_2,
            0x0034_2c08,
            2,
            &|c, r| {
                ctor_world(c, r);
                let def = match r.next_u32() % 5 {
                    0 => THIS + pick(r, &[8, 0x24]),
                    _ => DEF,
                };
                fill(c, r, DEF, 0x10);
                let time = fpick(r, &FLOATS);
                put32(c, DEF + DBD_TIME, time);
                let word = r.next_u32();
                put32(c, DEF + DBD_WORD, word);
                let mode = pick(r, &[0, 0, 1, 1, 2, 3, 0x8000_0000, 0xffff_ffff]);
                put32(c, DEF + DBD_MODE, mode);
                rate_alias(c, r, &[THIS - 4, THIS + 0x1c]);
                let fv = float_bits();
                plan(
                    c,
                    r,
                    2,
                    &[
                        (def + DBD_TIME, fv.as_slice()),
                        (def + DBD_WORD, &[0, 0x1234_5678]),
                        (def + DBD_MODE, &[0, 1, 2, 3]),
                        (THIS + DB_NODE, &[NODES[1], NODES[0]]),
                        (NODES[0] + NODE_FLAGS, &NODE_FLAG_WORDS),
                        (NODES[1] + NODE_FLAGS, &NODE_FLAG_WORDS),
                        (GAME_GP + GP_RATE, &[RATES[1], RATES[0]]),
                        (RATES[0] + RATE_PER_SECOND, &PER_SECOND),
                        (RATES[1] + RATE_PER_SECOND, &PER_SECOND),
                    ],
                );
                let (this, a1) = (junk(r, THIS), word64(r));
                let node = junk(r, NODES[0]);
                args64(c, &[this, a1, node, junk(r, def)]);
                c.g[T0][0] = junk(r, SRC);
            },
        );
    }

    // --- AnimTeeter_ctor. ------------------------------------------------------------------------

    wrapped64!(old_anim_teeter_ctor, ssx3_ee::s11::f_003421a0__generated);
    wrapped64!(typed_anim_teeter_ctor, a_anim_teeter_ctor);

    // Branches: the base constructor with `this + 0x30`, `a1`, 4 and the object whole and `t0 =
    // 0` (journaled); the instance word none, a pointer or with the sign bit set (the duration);
    // the lower limit negative (the duration) or scaled, the upper negative (the info block's) or
    // scaled; the rate, time, speed, scale, lean, strength and count words stored in the old
    // order (the definition at a word of the object, `this + 4` .. `this + 0x24`, overlaps the
    // fields stored earlier; the tick-rate object at `this - 8` or `this - 4` has its `+ 0x10` word
    // at `this + 8` or `this + 0xc`, stored before it is read); ticks per second zero, one, or with
    // the sign bit set; the flags halfword read before the stores (set by the base constructor's
    // fake); the `.lit4` factors the game's or random; the definition's fields, the object's info
    // pointer, the info block's limit, the tick-rate pointer and its ticks, and the flags word
    // changed by a call (read after it). One seed in seven unwinds in the base constructor or the
    // duration call.
    #[test]
    fn anim_teeter_ctor_boundary() {
        run(
            old_anim_teeter_ctor,
            typed_anim_teeter_ctor,
            0x0034_21a0,
            2,
            &|c, r| {
                ctor_world(c, r);
                let def = match r.next_u32() % 6 {
                    0 => THIS + pick(r, &[4, 8, 0xc, 0x10, 0x14, 0x18, 0x1c, 0x24]),
                    _ => DEF,
                };
                fill(c, r, DEF, 0x10);
                for off in [
                    TD_TIME,
                    TD_RATE,
                    TD_SPEED,
                    TD_STRENGTH,
                    TD_SCALE,
                    TD_LEAN,
                    TD_LO,
                    TD_HI,
                ] {
                    let v = fpick(r, &FLOATS);
                    put32(c, DEF + off, v);
                }
                rate_alias(c, r, &[THIS - 8, THIS - 4, THIS + 8]);
                lits(c, r, &[LIT_T_LO, LIT_T_HI, LIT_T_TIME, LIT_T_SPEED]);
                let fv = float_bits();
                plan(
                    c,
                    r,
                    2,
                    &[
                        (def + TD_TIME, fv.as_slice()),
                        (def + TD_RATE, fv.as_slice()),
                        (def + TD_SPEED, fv.as_slice()),
                        (def + TD_STRENGTH, fv.as_slice()),
                        (def + TD_SCALE, fv.as_slice()),
                        (def + TD_LEAN, fv.as_slice()),
                        (def + TD_COUNT, &[0, 0x1234_5678, 0xffff_ffff]),
                        (def + TD_LO, fv.as_slice()),
                        (def + TD_HI, fv.as_slice()),
                        (NODES[0] + NODE_INFO, &[INFOS[1], INFOS[0]]),
                        (INFOS[0] + INFO_LIMIT, fv.as_slice()),
                        (INFOS[1] + INFO_LIMIT, fv.as_slice()),
                        (GAME_GP + GP_RATE, &[RATES[1], RATES[0]]),
                        (RATES[0] + RATE_PER_SECOND, &PER_SECOND),
                        (RATES[1] + RATE_PER_SECOND, &PER_SECOND),
                        (
                            THIS + T_FLAGS - 2,
                            &[0, 0x0000_ffff, 0x8000_0000, 0xffff_0000],
                        ),
                    ],
                );
                let (this, a1) = (junk(r, THIS), word64(r));
                let obj = junk(r, NODES[0]);
                args64(c, &[this, a1, obj, junk(r, def)]);
            },
        );
    }
}
