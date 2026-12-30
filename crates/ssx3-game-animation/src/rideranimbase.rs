//! `src/animation/rideranimbase.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-animation-rideranimbase-1`): the animation controller (`cRiderAnimBase`: six
//! sequence lists), the sequence trigger functions (`cAnimSequence`), the channel decoder and
//! curve evaluator, and the sequence replace / play entry points.
//!
//! The controller (`cRiderAnim`), its six sequencers, its sequences (`cAnimSequence`), the
//! animation database and its banks, and the game animation map are typed structs
//! (`ssx3_game_base::anim`): the fields are read and written through `read_*` / `with_*`. The
//! constructors adopt their objects (`AnimController_ctor`, `AnimSequence_ctor`). What stays
//! guest: the controller's method table at `+0x58`, a sequence's trigger chain (`tTrigger`: bit,
//! kind, time, next), the clip headers and event keys of a loaded bank, the channel caches and
//! their decoder state.
//!
//! Calls into code that is still register-level (the sequence list functions,
//! `AnimTable_GetEntry`, `AnimController_PlayAnim`, the sequence setters, `operator new`, the
//! flag helpers, the controller's method table) stay `gcall`s / `gvcall`s by address, the
//! functions of this file that call each other included, so the call logs match the old
//! bodies'. Float arguments of those calls (`f12`, `f13`) are set where the old body set them.
//!
//! Floats: FPU arithmetic that reaches RAM or a branch goes through [`FpuF32`] in the old
//! operation order; the quaternion arithmetic of `AnimController_TransformRoots` (VU0 macro code
//! in the old body) goes through [`VuF32`] lane by lane in the old instruction order.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops (and with it the
//! resume entries of the two dispatchers `AnimDataBase_EvalChanCurves` and
//! `AnimDataBase_DecodeChanCache`), stack frames, VU0 register and accumulator leftovers, and
//! the scratch values the old bodies left in registers. The 32-slot stack array of
//! `AnimController_DispatchEndEvents` is a Rust vector. The old bodies copy 16-byte blocks with
//! `lq`/`sq` (which ignore the low address bits): the typed copies use words, so unaligned
//! structures behave differently (the game's objects are 16-byte aligned).

use crate::abi::{arg, farg, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{
    AnimSequence, NUM_GAME_ANIMS, Pose, RiderAnim, read_anim, read_database, read_game_anim_map,
    read_sequence, read_sequencer, read_source, with_anim, with_sequence,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `AnimController_PlayAnimImpl(this, list, anim, clip, keep, user)` with the blend in `f12`.
const PLAY_ANIM_IMPL: u32 = 0x0031_1f00;
/// `AnimTable_GetEntry(anim)`: the table entry of an animation.
const TABLE_GET_ENTRY: u32 = 0x0031_15c8;
/// `Flags64_Test(flags, bit)` / `Flags64_MoveToSecond(flags, bit)`.
const FLAGS64_TEST: u32 = 0x0014_46a0;
const FLAGS64_MOVE_TO_SECOND: u32 = 0x0014_4670;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP: u32 = 0x004a_30f0;
/// `u32**` (`gp + 0xd8c`): per layer a table whose word at `+0x1030 + 4 * anim` packs an
/// animation's clip (`>> 8`) and bank (`& 0xff`).
const LAYER_TABLES: u32 = GP + 0xd8c;
/// `bank**` (`gp + 0xd08`): the animation banks (`+0x8` clips of 0x14 bytes, `+0x10` event keys).
const BANKS: u32 = GP + 0xd08;
/// Seconds per frame for an animation's length (`gp - 0x3230`) and its event keys
/// (`gp - 0x322c`); the epsilon below which a key fraction counts as on the key (`gp - 0x3228`);
/// seconds per frame of the clip event keys `PlayAnimImpl` turns into triggers (`gp - 0x3234`).
const LENGTH_SCALE: u32 = GP - 0x3230;
const TRIGGER_SCALE: u32 = GP - 0x322c;
const KEY_EPSILON: u32 = GP - 0x3228;
const EVENT_SCALE: u32 = GP - 0x3234;
/// The key `AnimController_SampleAnimPose` replaces by the layer's own (`gp + 0x2860`).
const SAMPLE_KEY: u32 = GP + 0x2860;
/// `char*[]`: the layer names, by the layer index of an animation's table entry.
const LAYER_NAMES: u32 = 0x0044_af80;
/// The controller's method table (a static) and the allocation tag of its six lists.
const CONTROLLER_VTABLE: u32 = 0x0048_d7d8;
const CONTROLLER_TAG: u32 = 0x0048_a4e0;
/// The zero translation (`Vec4`) a root is rotated about.
const ROOT_PIVOT: u32 = 0x004f_f130;
/// The 32 bytes a sequence's blend block starts with.
const SEQ_BLEND_INIT: u32 = 0x004f_f230;

// The controller (`AnimController`).
const AC_VTABLE: u32 = 0x58;
const AC_LAYERS: u32 = 6;
const AC_LIST_SIZE: u32 = 8;
/// The method-table slot of "the anim the layer is playing" (`{ i16 delta; i16; fn }` at `+0x20`).
const AC_SLOT_CURRENT_ANIM: u32 = 4;
/// The method-table slot of the end-event handler (`+0x18`).
const AC_SLOT_END_EVENT: u32 = 3;
/// What the controller's current-anim query answers when the layer plays nothing.
const NO_ANIM: u32 = 0x207;
/// The layer slot's value when it holds nothing.
const EMPTY_LAYER: u32 = 0x1b6;

// A sequence (`AnimSequence`).
const SEQ_TRACK_SIZE: u32 = 0x1c;
const SEQ_TRACKS: u32 = 3;
// The sub-animation fields a track index past the three reads (`SubAnim` fields otherwise).
const SEQ_T_TIME: u32 = 0x8;
const SEQ_T_RATE: u32 = 0xc;
const SEQ_T_LENGTH: u32 = 0x10;
const SEQ_T_MODE: u32 = 0x1c;
/// The event bits (`events_set`), whose address the flag helper takes.
const SEQ_ACTIVE: u32 = 0xb0;

// A trigger (`{ bit, kind, time, next }`).
const TRIG_BIT: u32 = 0x0;
const TRIG_KIND: u32 = 0x4;
const TRIG_TIME: u32 = 0x8;
const TRIG_NEXT: u32 = 0xc;

// A rider's flag pair and an animation node's weights.
const RIDER_FLAGS: u32 = 0xb0;
const FLAG_BIT: u32 = 0x3f;

// A table entry (`AnimTable_GetEntry`).
const ENTRY_TYPE: u32 = 0x4;
const ENTRY_NO_TRIGGER: u32 = 0x8;
const ENTRY_LAYER: u32 = 0xc;
const ENTRY_FADE: u32 = 0x14;
const ENTRY_BLEND_IN: u32 = 0x18;
/// The entry type of a looping animation.
const TYPE_LOOPING: u32 = 2;

// A clip header (0x14 bytes) and a bank.
const CLIP_SIZE: u32 = 0x14;
const CLIP_LENGTH: u32 = 0xc;
const CLIP_FIRST_EVENT: u32 = 0x10;
const CLIP_EVENTS: u32 = 0x12;

// The channel cache (`AnimDataBase`) and its channels.
const ADB_CHANNELS: u32 = 0x0;
const ADB_DATA4: u32 = 0x4;
const ADB_DATA8: u32 = 0x8;
const ADB_DATA_C: u32 = 0xc;
const ADB_DATA10: u32 = 0x10;
/// The per-type channel counters of the types 6 to 9 (one byte each).
const ADB_COUNT6: u32 = 0x14;
const ADB_COUNT7: u32 = 0x15;
const ADB_COUNT8: u32 = 0x16;
const ADB_COUNT9: u32 = 0x17;
const CHAN_SIZE: u32 = 0x14;
const CHAN_TYPE: u32 = 0x0;
const CHAN_INDEX: u32 = 0xc;
/// A curve record (`+0` kind, `+4` constants, `+0xc` key index for the keyed kinds).
const CURVE_SIZE: u32 = 0x14;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

fn rdv(c: &mut Cpu, a: u32) -> Vec4 {
    Vec4 {
        x: VuF32(rd32(c, a)),
        y: VuF32(rd32(c, a + 4)),
        z: VuF32(rd32(c, a + 8)),
        w: VuF32(rd32(c, a + 12)),
    }
}

/// Copy `words` 32-bit words from `from` to `to` (blocks the old bodies moved with `lq`/`sq`).
fn copy_words(c: &mut Cpu, from: u32, to: u32, words: u32) {
    for i in 0..words {
        let v = rd32(c, from.wrapping_add(4 * i));
        wr32(c, to.wrapping_add(4 * i), v);
    }
}

/// Set the fifth to eighth integer argument registers (`gcall` sets `a0`..`a3`).
fn set_t(c: &mut Cpu, i: usize, v: u32) {
    c.g[[T0, T1, T2, T3][i]][0] = sx(v);
}

/// The controller's six sequencers (one block behind `RiderAnim::sequencer`).
fn sequencers(c: &mut Cpu, this: u32) -> u32 {
    read_anim(c, this, |a| a.sequencer)
}

/// The number of sequences playing on the sequencer at `list`.
fn list_count(c: &mut Cpu, list: u32) -> i32 {
    read_sequencer(c, list, |s| s.num_playing)
}

/// Store the animation of the controller's slot `layer` (`this + 4 * layer`: the six
/// `current_anim_id` words, and what a larger layer lands on).
fn set_current_anim(c: &mut Cpu, this: u32, layer: u32, v: u32) {
    let off = layer << 2;
    if off < 6 * 4 {
        with_anim(c, this, |a| {
            a.current_anim_id[(off >> 2) as usize] = v as i32
        });
    } else {
        wr32(c, this.wrapping_add(off), v);
    }
}

/// The packed clip and bank word of `layer_anim` in the layer table (the game animation map).
fn packed_anim(c: &mut Cpu, layer_anim: u32) -> u32 {
    let table = rd32(c, LAYER_TABLES);
    let off = layer_anim << 2;
    if off < NUM_GAME_ANIMS as u32 * 4 {
        read_game_anim_map(c, table, |m| m.map[(off >> 2) as usize])
    } else {
        rd32(c, table.wrapping_add(off).wrapping_add(0x1030))
    }
}

/// The bank number `idx` of the database `db` (0: none).
fn data_source(c: &mut Cpu, db: u32, idx: u32) -> u32 {
    if idx < 255 {
        read_database(c, db, |d| d.data_sources[idx as usize])
    } else {
        rd32(c, db.wrapping_add(idx << 2))
    }
}

/// The bank (`banks[packed & 0xff]`) and the clip header (`clips + (packed >> 8) * 0x14`) of a
/// packed animation word.
fn bank_and_clip(c: &mut Cpu, packed: u32) -> (u32, u32) {
    let banks = rd32(c, BANKS);
    let bank = data_source(c, banks, packed & 0xff);
    let clips = read_source(c, bank, |s| s.anims);
    let clip = clips.wrapping_add((packed >> 8).wrapping_mul(CLIP_SIZE));
    (bank, clip)
}

// --- AnimController. ---------------------------------------------------------------------------

/// `AnimController* AnimController_ctor(AnimController* this)` (0x3118d0): allocate the six
/// sequence lists (0x30 bytes) behind `+0x50`, install the method table and reset the controller.
pub fn anim_controller_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    c.object::<RiderAnim>(this);
    with_anim(c, this, |a| a.anim_model = 0);
    wr32(c, this + AC_VTABLE, CONTROLLER_VTABLE);
    let lists = ssx3_game_mem::allocate::call_operator_new_named_a(c, 0x30, CONTROLLER_TAG, 0, 0)?;
    with_anim(c, this, |a| a.sequencer = lists);
    for i in 0..AC_LAYERS {
        let lists = sequencers(c, this);
        crate::animsequencer::call_list_init(c, lists.wrapping_add(i * AC_LIST_SIZE))?;
    }
    crate::anim_layers::call_anim_reset(c, this)?;
    Ok(this)
}

/// `void AnimController_dtor(AnimController* this, uint flags)` (0x311958): clear the six lists,
/// free them and, when `flags & 1`, delete `this`.
pub fn anim_controller_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + AC_VTABLE, CONTROLLER_VTABLE);
    for i in 0..AC_LAYERS {
        let lists = sequencers(c, this);
        crate::animsequencer::call_list_clear(c, lists.wrapping_add(i * AC_LIST_SIZE))?;
    }
    let lists = sequencers(c, this);
    if lists != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, lists)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void AnimController_ClearLayer(AnimController* this, int layer)` (0x311e38): clear the
/// layer's sequence list and mark the layer's slot (`this + 4 * layer`) as empty.
pub fn anim_controller_clear_layer(c: &mut Cpu, this: u32, layer: u32) -> R<()> {
    let lists = sequencers(c, this);
    crate::animsequencer::call_list_clear(c, lists.wrapping_add(layer.wrapping_mul(AC_LIST_SIZE)))?;
    set_current_anim(c, this, layer, EMPTY_LAYER);
    Ok(())
}

/// `float AnimController_GetCurrentAnimLength(AnimController* this, unsigned id)` (0x312790):
/// the current anim's length in seconds, `(frames - 1)` times the scale at `gp - 0x3230`;
/// 0 when the layer plays nothing.
pub fn anim_controller_get_current_anim_length(c: &mut Cpu, this: u32, id: u32) -> R<FpuF32> {
    let anim = gvcall(c, this, AC_VTABLE, AC_SLOT_CURRENT_ANIM, &[id])?;
    if anim == NO_ANIM {
        return Ok(FpuF32::ZERO);
    }
    let packed = packed_anim(c, anim);
    let (_, clip) = bank_and_clip(c, packed);
    let frames = rd16(c, clip + CLIP_LENGTH).wrapping_sub(1);
    let scale = rdf(c, LENGTH_SCALE);
    Ok(FpuF32::from_i32(frames as i32) * scale)
}

/// `float AnimController_GetCurrentAnimTriggerTime(AnimController* this, void* unused, int
/// trigger)` (0x312820): the time of event key `trigger` of the current anim, -1 when it is out
/// of range, 0 when the layer plays nothing.
pub fn anim_controller_get_current_anim_trigger_time(
    c: &mut Cpu,
    this: u32,
    unused: u32,
    trigger: u32,
) -> R<FpuF32> {
    let anim = gvcall(c, this, AC_VTABLE, AC_SLOT_CURRENT_ANIM, &[unused])?;
    if anim == NO_ANIM {
        return Ok(FpuF32::ZERO);
    }
    let packed = packed_anim(c, anim);
    let (bank, clip) = bank_and_clip(c, packed);
    let count = rd16(c, clip + CLIP_EVENTS);
    if (trigger as i32 as i64) >= count as i64 {
        return Ok(FpuF32(0xbf80_0000));
    }
    let first = rd16(c, clip + CLIP_FIRST_EVENT);
    let events = read_source(c, bank, |s| s.tags);
    let key = first.wrapping_add(trigger) << 2;
    let frame = rd16(c, key.wrapping_add(events));
    let scale = rdf(c, TRIGGER_SCALE);
    Ok(FpuF32::from_i32(frame as i32) * scale)
}

/// `float AnimController_GetLayerProgress(AnimController* this, int layer)` (0x312ab0): the
/// layer's first sequence's `elapsed (+8) / length (+0x10)`.
pub fn anim_controller_get_layer_progress(c: &mut Cpu, this: u32, layer: u32) -> R<FpuF32> {
    let lists = sequencers(c, this);
    let seq =
        crate::skeleton::call_get_at(c, lists.wrapping_add(layer.wrapping_mul(AC_LIST_SIZE)), 0)?;
    let (length, elapsed) = read_sequence(c, seq, |s| {
        let t = &s.sub_anims[0];
        (FpuF32::from_f32(t.total_time), FpuF32::from_f32(t.time))
    });
    Ok(elapsed.div(length))
}

/// `void AnimController_DispatchEndEvents(AnimController* this)` (0x312490): collect, over the
/// six layers, every sequence whose flag pair (`+0xb0`) has bit 0x3f set, then call the
/// controller's end-event handler (method slot 3) for each, as `(list, sequence)`, in order.
pub fn anim_controller_dispatch_end_events(c: &mut Cpu, this: u32) -> R<()> {
    let mut ended: Vec<(u32, u32)> = Vec::with_capacity(8);
    for layer in 0..AC_LAYERS {
        let offset = layer << 3;
        let lists = sequencers(c, this);
        let mut node = crate::skeleton::call_get_at(c, lists.wrapping_add(offset), 0)?;
        while node != 0 {
            let flags = node.wrapping_add(SEQ_ACTIVE);
            let flag = c.peek_at(&[flags], |c| gcall(c, FLAGS64_TEST, [flags, FLAG_BIT]))?;
            if flag != 0 {
                let lists = sequencers(c, this);
                ended.push((lists.wrapping_add(offset), node));
            }
            node = read_sequence(c, node, |s| s.next);
        }
    }
    for (list, node) in ended {
        gvcall(c, this, AC_VTABLE, AC_SLOT_END_EVENT, &[list, node])?;
    }
    Ok(())
}

/// One sequence's new root (`AnimController_TransformRoots`): the rotation is `xf.rot *
/// src.rot`, the position is `xf.rot` applied to `src.pos - pivot` (`v + 2 w (q x v) + 2 q x (q x
/// v)`) plus `xf.pos`, through the VU0 operations of the old body in their order; both are
/// written to `dst` (the same sequence).
fn transform_root(c: &mut Cpu, xf: u32, src: u32, dst: u32) {
    let one = VuF32::ONE;
    // The quaternion product (vf4 = xf.rot, vf5 = src.rot).
    let q = rdv(c, xf + 0x10);
    let [src_pos, src_rot] = read_sequence(c, src, |s| s.orientation_offset);
    let p = Vec4::from_f32s(src_rot);
    let prod = Vec4 {
        x: q.x * p.x,
        y: q.y * p.y,
        z: q.z * p.z,
        w: q.w * p.w,
    };
    // opmula(vf4, vf5); opmsub(vf6, vf5, vf4).
    let cross = [q.y * p.z, q.z * p.x, q.x * p.y];
    let c6 = [
        VuF32::msub(cross[0], p.y, q.z),
        VuF32::msub(cross[1], p.z, q.x),
        VuF32::msub(cross[2], p.x, q.y),
    ];
    // mula / madda on xyz, then the w lane: suba / msuba / msub.
    let acc = [q.x * p.w, q.y * p.w, q.z * p.w];
    let acc = [
        VuF32::madd(acc[0], p.x, q.w),
        VuF32::madd(acc[1], p.y, q.w),
        VuF32::madd(acc[2], p.z, q.w),
    ];
    let acc_w = prod.w - prod.x;
    let acc_w = VuF32::msub(acc_w, one, prod.y);
    let rot_w = VuF32::msub(acc_w, one, prod.z);
    let rot = Vec4 {
        x: VuF32::madd(acc[0], c6[0], one),
        y: VuF32::madd(acc[1], c6[1], one),
        z: VuF32::madd(acc[2], c6[2], one),
        w: rot_w,
    };
    // The offset from the pivot, then its rotation by xf.rot.
    let pos = Vec4::from_f32s(src_pos);
    let pivot = rdv(c, ROOT_PIVOT);
    let d = [pos.x - pivot.x, pos.y - pivot.y, pos.z - pivot.z];
    let a = [q.y * d[2], q.z * d[0], q.x * d[1]];
    let cv = [
        VuF32::msub(a[0], d[1], q.z),
        VuF32::msub(a[1], d[2], q.x),
        VuF32::msub(a[2], d[0], q.y),
    ];
    let b = [q.y * cv[2], q.z * cv[0], q.x * cv[1]];
    let e = [
        VuF32::msub(b[0], cv[1], q.z),
        VuF32::msub(b[1], cv[2], q.x),
        VuF32::msub(b[2], cv[0], q.y),
    ];
    let mut s = [d[0] * one, d[1] * one, d[2] * one];
    for _ in 0..2 {
        s = [
            VuF32::madd(s[0], cv[0], q.w),
            VuF32::madd(s[1], cv[1], q.w),
            VuF32::madd(s[2], cv[2], q.w),
        ];
    }
    let s = [
        VuF32::madd(s[0], e[0], one),
        VuF32::madd(s[1], e[1], one),
        VuF32::madd(s[2], e[2], one),
    ];
    let rotated = [
        VuF32::madd(s[0], e[0], one),
        VuF32::madd(s[1], e[1], one),
        VuF32::madd(s[2], e[2], one),
    ];
    // Plus xf.pos; the w lane is 0 + xf.pos.w.
    let t = rdv(c, xf);
    // `w - w` on purpose: the VU's zero, signed as the original computes it.
    #[allow(clippy::eq_op)]
    let zero_w = rot.w - rot.w;
    let out = Vec4 {
        x: rotated[0] + t.x,
        y: rotated[1] + t.y,
        z: rotated[2] + t.z,
        w: zero_w + t.w,
    };
    with_sequence(c, dst, |s| {
        s.orientation_offset = [out.to_f32s(), rot.to_f32s()];
    });
}

/// `void AnimController_TransformRoots(AnimController* this, const Xform* xf)` (0x311bf0): apply
/// `xf` (position at `+0`, rotation quaternion at `+0x10`) to the root transform of every
/// sequence of the six layers. The list's count is read again after every sequence.
pub fn anim_controller_transform_roots(c: &mut Cpu, this: u32, xf: u32) -> R<()> {
    for layer in 0..AC_LAYERS {
        let offset = layer << 3;
        let mut i: u32 = 0;
        loop {
            let lists = sequencers(c, this);
            let count = list_count(c, lists.wrapping_add(offset));
            if (i as i32) >= count {
                break;
            }
            let lists = sequencers(c, this);
            let src = crate::skeleton::call_get_at(c, lists.wrapping_add(offset), i)?;
            let lists = sequencers(c, this);
            let dst = crate::skeleton::call_get_at(c, lists.wrapping_add(offset), i)?;
            transform_root(c, xf, src, dst);
            i = i.wrapping_add(1);
        }
    }
    Ok(())
}

/// `int RiderAnim_ClearFlagsAndPlayAnim(AnimController* this, void* unused, Rider* rider, int
/// anim)` (0x312bd0): move flag 63 of the rider's flags (`+0xb0`) to the second word, then play
/// `anim` with the table's default blend (-1.0); returns what `AnimController_PlayAnim`
/// returned.
pub fn rider_anim_clear_flags_and_play_anim(
    c: &mut Cpu,
    this: u32,
    rider: u32,
    anim: u32,
) -> R<u32> {
    gcall(
        c,
        FLAGS64_MOVE_TO_SECOND,
        [rider.wrapping_add(RIDER_FLAGS), FLAG_BIT],
    )?;
    crate::anim_play::call_anim_controller_play_anim(c, this, anim, 0, 0xbf80_0000)
}

/// `void* AnimController_SampleAnimPose(void* out, AnimController* this, int anim, int key,
/// float time)` (0x312660): play the animation on a scratch sequence list, set its track time,
/// collect the tracks' blend frame and copy its 0x50 bytes to `out`; the scratch list is cleared
/// again. A `key` equal to the word at `gp + 0x2860` is replaced by the key of the layer's anim
/// (the controller's current-anim query). Returns `out`.
pub fn anim_controller_sample_anim_pose(
    c: &mut Cpu,
    out: u32,
    this: u32,
    anim: u32,
    key: u32,
    time: FpuF32,
) -> R<u32> {
    // The collected frames (0x40 x 0x50 bytes at `buf`) and the scratch list after them: the
    // sequence list functions fill both.
    lend(c, 0x1490, |c, buf| {
        let list = buf.wrapping_add(0x1400);
        crate::animsequencer::call_list_init(c, list)?;
        let mut key = key;
        if key == rd32(c, SAMPLE_KEY) {
            let layer = gvcall(c, this, AC_VTABLE, AC_SLOT_CURRENT_ANIM, &[anim])?;
            key = packed_anim(c, layer);
        }
        c.f[12] = 0;
        set_t(c, 0, 1);
        set_t(c, 1, 0);
        gcall(c, PLAY_ANIM_IMPL, [this, list, anim, key])?;
        let seq = crate::skeleton::call_get_at(c, list, 0)?;
        crate::anim_play::call_anim_sequence_set_track_time(c, seq, 0, time.0)?;
        crate::animsequencer::call_list_collect_tracks(c, list, buf)?;
        crate::animsequencer::call_list_clear(c, list)?;
        // The scratch list dies with the frame.
        c.release_object(list);
        copy_words(c, buf, out, 20);
        Ok(out)
    })
}

/// `int AnimController_ReplaceSequence(AnimController* this, AnimSeqList* list, AnimNode* node,
/// int anim)` (0x312b18): take the node's weight, fade weight and fade target, remove `node`
/// from the list, play `anim` with the table's default blend, give the list's first sequence the
/// node's weight (as weight and fade weight) and, when the node's fade target is not 0, fade it
/// from the node's fade weight to that target. Returns `anim`.
pub fn anim_controller_replace_sequence(
    c: &mut Cpu,
    this: u32,
    list: u32,
    node: u32,
    anim: u32,
) -> R<u32> {
    let (weight, fade_weight, target) = read_sequence(c, node, |s| {
        (
            FpuF32::from_f32(s.current_weight),
            FpuF32::from_f32(s.target_weight),
            FpuF32::from_f32(s.weight_timer),
        )
    });
    crate::skeleton::call_remove(c, list, node)?;
    crate::anim_play::call_anim_controller_play_anim(c, this, anim, 0, 0xbf80_0000)?;
    let seq = crate::skeleton::call_get_at(c, list, 0)?;
    with_sequence(c, seq, |s| {
        s.current_weight = weight.to_f32();
        s.target_weight = weight.to_f32();
    });
    if !target.eq_s(FpuF32::ZERO) {
        crate::track_blend::call_set_weight_fade(c, seq, fade_weight.0, target.0)?;
    }
    Ok(anim)
}

/// `const char* AnimTable_GetLayerName(void* this, int anim)` (0x3119f8): the name of the layer
/// the animation's table entry names.
pub fn animtable_get_layer_name(c: &mut Cpu, anim: u32) -> R<u32> {
    let entry = gcall(c, TABLE_GET_ENTRY, [anim])?;
    let layer = rd32(c, entry.wrapping_add(ENTRY_LAYER));
    Ok(rd32(c, LAYER_NAMES.wrapping_add(layer << 2)))
}

// --- AnimController_PlayAnimImpl. --------------------------------------------------------------

/// Whether the older sequence `other` matches the new one `seq`: the same id, mask (64 bits) and
/// mirroring, and eight equal pose floats (`c.eq.s`: zeros and denormals equal).
fn sequence_matches(c: &mut Cpu, other: u32, seq: u32) -> bool {
    let key = |s: &AnimSequence| (s.sequence_id, s.mask, s.is_flipped);
    if read_sequence(c, other, key) != read_sequence(c, seq, key) {
        return false;
    }
    let a = read_sequence(c, other, |s| s.orientation_offset);
    let b = read_sequence(c, seq, |s| s.orientation_offset);
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .all(|(x, y)| FpuF32::from_f32(*x).eq_s(FpuF32::from_f32(*y)))
}

/// The blend part of `AnimController_PlayAnimImpl` (the list holds other sequences than the new
/// one `seq`, and `blend` is not 0): drop the older sequences' event trigger and fade them out
/// over `blend`; the last one that matches the new sequence (`matched`) is inherited from unless
/// `keep`: the new sequence takes its active tracks and weight (fading in what is missing) and
/// the match is removed; otherwise the new sequence fades in from 0.
fn play_blend_out(c: &mut Cpu, list: u32, anim: u32, seq: u32, keep: u32, blend: FpuF32) -> R<()> {
    let mut matched: u32 = 0;
    let mut i: i32 = 1;
    if i < list_count(c, list) {
        loop {
            let other = crate::skeleton::call_get_at(c, list, i as u32)?;
            crate::animsequencer::call_remove_event_trigger(c, other, FLAG_BIT)?;
            crate::track_blend::call_fade_out(c, other, blend.0)?;
            let entry = gcall(c, TABLE_GET_ENTRY, [anim])?;
            let ty = rd32(c, entry.wrapping_add(ENTRY_TYPE));
            // The same first-track id, or a type other than 0, 2 and 1.
            let same_id = read_sequence(c, other, |s| s.sub_anims[0].anim_id)
                == read_sequence(c, seq, |s| s.sub_anims[0].anim_id);
            let candidate = same_id || (ty != 0 && ty != TYPE_LOOPING && ty != 1);
            if candidate && sequence_matches(c, other, seq) {
                matched = other;
            }
            i = i.wrapping_add(1);
            if i >= list_count(c, list) {
                break;
            }
        }
    }
    if matched == 0 || keep != 0 {
        // Fade the new sequence in from 0 over the blend.
        with_sequence(c, seq, |s| {
            s.target_weight = 0.0;
            s.current_weight = 0.0;
        });
        crate::track_blend::call_set_weight_fade(c, seq, FpuF32::ONE.0, blend.0)?;
        return Ok(());
    }
    // Inherit the match's active tracks (anim, time, weight).
    for track in 0..SEQ_TRACKS {
        let t = track as usize;
        if read_sequence(c, matched, |s| s.sub_anims[t].is_active) != 0 {
            let track_anim = read_sequence(c, matched, |s| s.sub_anims[t].anim_id);
            crate::track_blend::call_set_track_anim(c, seq, track, track_anim)?;
            let time = read_sequence(c, matched, |s| s.sub_anims[t].time.to_bits());
            crate::anim_play::call_anim_sequence_set_track_time(c, seq, track, time)?;
            let weight = read_sequence(c, matched, |s| s.sub_anims[t].weight.to_bits());
            crate::animsequencer::call_set_track_weight(c, seq, track, weight)?;
        }
    }
    // Weight and target are the match's weight; fade the rest in.
    let weight = read_sequence(c, matched, |s| FpuF32::from_f32(s.current_weight));
    c.f[12] = FpuF32::ONE.0;
    with_sequence(c, seq, |s| {
        s.current_weight = weight.to_f32();
        s.target_weight = weight.to_f32();
    });
    let weight = read_sequence(c, matched, |s| FpuF32::from_f32(s.current_weight));
    if weight.lt(FpuF32::ONE) {
        crate::track_blend::call_set_weight_fade(
            c,
            seq,
            c.f[12],
            (blend * (FpuF32::ONE - weight)).0,
        )?;
    }
    crate::skeleton::call_remove(c, list, matched)?;
    Ok(())
}

/// `int AnimController_PlayAnimImpl(AnimController* this, AnimSeqList* list, int anim, int clip,
/// int keep, int user, float blend)` (0x311f00): start `anim` (clip word `clip`: `>> 8` the
/// clip, `& 0xff` the bank) on `list`. A zero blend clears the list first. The new sequence
/// (looping when the anim's table entry type is 2; otherwise with the 0x3f event trigger unless
/// the type is non-zero and the entry's `+8` word is 0) takes the controller's bank, transform,
/// key and time, weight and target 1, the entry's blend-in, `user`, and one trigger per event
/// key of the clip (frames times the scale at `gp - 0x3234`). Alone in the list it fades in over
/// the entry's fade time, if any; otherwise, with a blend, see [`play_blend_out`]. Returns
/// `anim`.
#[allow(clippy::too_many_arguments)]
pub fn anim_controller_play_anim_impl(
    c: &mut Cpu,
    this: u32,
    list: u32,
    anim: u32,
    clip: u32,
    keep: u32,
    user: u32,
    blend: FpuF32,
) -> R<u32> {
    if blend.eq_s(FpuF32::ZERO) {
        crate::animsequencer::call_list_clear(c, list)?;
    }

    // Push the new sequence.
    let entry = gcall(c, TABLE_GET_ENTRY, [anim])?;
    let ty = rd32(c, entry.wrapping_add(ENTRY_TYPE));
    c.f[12] = 0;
    let seq;
    if ty == TYPE_LOOPING {
        seq = crate::animsequencer::call_list_push_looping_anim(c, list, anim, clip, c.f[12])?;
    } else {
        seq = crate::animsequencer::call_list_push_anim(c, list, anim, clip, c.f[12])?;
        let entry = gcall(c, TABLE_GET_ENTRY, [anim])?;
        let ty = rd32(c, entry.wrapping_add(ENTRY_TYPE));
        let mut trigger = ty == 0;
        if !trigger {
            let entry = gcall(c, TABLE_GET_ENTRY, [anim])?;
            trigger = rd32(c, entry.wrapping_add(ENTRY_NO_TRIGGER)) != 0;
        }
        if trigger {
            crate::animsequencer::call_add_event_trigger(c, seq, FLAG_BIT)?;
        }
    }

    // Copy the controller's state; weight and target are 1.
    let (flipped, pose, mask, time) = read_anim(c, this, |a| {
        (
            a.is_flipped,
            a.orientation_offset,
            a.graft_mask,
            a.frame_rate_factor,
        )
    });
    with_sequence(c, seq, |s| {
        s.is_flipped = flipped;
        s.orientation_offset = pose;
        s.mask = mask;
        s.current_weight = 1.0;
        s.time_scale = time;
        s.target_weight = 1.0;
    });
    let entry = gcall(c, TABLE_GET_ENTRY, [anim])?;
    let blend_in = rd32(c, entry.wrapping_add(ENTRY_BLEND_IN));
    with_sequence(c, seq, |s| {
        s.end_fade_time = f32::from_bits(blend_in);
        s.priority = user as i32;
    });

    // One trigger per event key of the clip.
    let (_, header) = bank_and_clip(c, clip);
    let events = rd16(c, header.wrapping_add(CLIP_EVENTS));
    if events != 0 {
        let scale = rdf(c, EVENT_SCALE);
        let mut i: u32 = 0;
        loop {
            let (bank, header) = bank_and_clip(c, clip);
            let keys = read_source(c, bank, |s| s.tags);
            let first = rd16(c, header.wrapping_add(CLIP_FIRST_EVENT));
            let at = first.wrapping_add(i).wrapping_shl(2).wrapping_add(keys);
            let frame = rd16(c, at);
            crate::animsequencer::call_add_trigger(
                c,
                seq,
                i,
                (FpuF32::from_i32(frame as i32) * scale).0,
            )?;
            i = i.wrapping_add(1);
            if (i as i32) >= events as i32 {
                break;
            }
        }
    }

    // Alone in the list: fade in; otherwise blend out the older ones.
    if list_count(c, list) == 1 {
        let entry = gcall(c, TABLE_GET_ENTRY, [anim])?;
        let fade = rd32(c, entry.wrapping_add(ENTRY_FADE));
        c.f[13] = fade;
        if !FpuF32(fade).eq_s(FpuF32::ZERO) {
            c.f[12] = FpuF32::ONE.0;
            with_sequence(c, seq, |s| {
                s.current_weight = 0.0;
                s.target_weight = 0.0;
            });
            crate::track_blend::call_set_weight_fade(c, seq, c.f[12], c.f[13])?;
        }
    } else if !blend.eq_s(FpuF32::ZERO) {
        play_blend_out(c, list, anim, seq, keep, blend)?;
    }
    Ok(anim)
}

// --- AnimSequence. -----------------------------------------------------------------------------

/// Set bit `bit` (mod 64) of the active mask (`+0xb0`), and of the fired mask (`+0xb8`) when it
/// was not active.
fn fire_trigger(c: &mut Cpu, seq: u32, bit: u32) {
    let set = 1u64 << (bit & 63);
    with_sequence(c, seq, |s| {
        let (active, fired) = (s.events_set, s.events_changed);
        s.events_set = active | set;
        s.events_changed = fired | (set & !active);
    });
}

/// `void AnimSequence_FireEndTriggers(AnimSequence* this)` (0x3139a8): set the end flag (`+0xc0`)
/// and fire every trigger of the chain at `+0xac` whose kind (`+4`) is not 0.
pub fn anim_sequence_fire_end_triggers(c: &mut Cpu, seq: u32) {
    let mut trigger = with_sequence(c, seq, |s| {
        let first = s.triggers;
        s.end_event = 1;
        first
    });
    while trigger != 0 {
        if rd32(c, trigger + TRIG_KIND) != 0 {
            let bit = rd32(c, trigger + TRIG_BIT);
            fire_trigger(c, seq, bit);
        }
        trigger = rd32(c, trigger + TRIG_NEXT);
    }
}

/// `void AnimSequence_FireTriggersAtTime(AnimSequence* this, float time)` (0x313938): fire every
/// trigger of kind 0 whose time equals `time`.
pub fn anim_sequence_fire_triggers_at_time(c: &mut Cpu, seq: u32, time: FpuF32) {
    let mut trigger = read_sequence(c, seq, |s| s.triggers);
    while trigger != 0 {
        if rd32(c, trigger + TRIG_KIND) == 0 {
            let at = rdf(c, trigger + TRIG_TIME);
            if at.eq_s(time) {
                let bit = rd32(c, trigger + TRIG_BIT);
                fire_trigger(c, seq, bit);
            }
        }
        trigger = rd32(c, trigger + TRIG_NEXT);
    }
}

/// `void AnimSequence_FireTriggersInRange(AnimSequence* this, float lo, float hi)` (0x313868):
/// fire every trigger of kind 0 whose time is in `(lo, hi]` (`[hi, lo)` going backwards);
/// nothing when `lo == hi`.
pub fn anim_sequence_fire_triggers_in_range(c: &mut Cpu, seq: u32, lo: FpuF32, hi: FpuF32) {
    if lo.eq_s(hi) {
        return;
    }
    let ascending = lo.le(hi);
    let mut trigger = read_sequence(c, seq, |s| s.triggers);
    while trigger != 0 {
        if rd32(c, trigger + TRIG_KIND) == 0 {
            let t = rdf(c, trigger + TRIG_TIME);
            let inside = if ascending {
                lo.lt(t) && t.le(hi)
            } else {
                hi.le(t) && t.lt(lo)
            };
            if inside {
                let bit = rd32(c, trigger + TRIG_BIT);
                fire_trigger(c, seq, bit);
            }
        }
        trigger = rd32(c, trigger + TRIG_NEXT);
    }
}

/// `AnimSequence* AnimSequence_ctor(AnimSequence* this, int owner)` (0x313508): store `owner` at
/// `+0`, clear the three tracks' active flags, fill the blend block from the constants at
/// 0x4ff230 and reset the sequence's state (key -1, rate and weights 1, masks and flags 0).
pub fn anim_sequence_ctor(c: &mut Cpu, seq: u32, owner: u32) -> u32 {
    c.object::<AnimSequence>(seq);
    let blend: Pose = [
        rdv(c, SEQ_BLEND_INIT).to_f32s(),
        rdv(c, SEQ_BLEND_INIT + 16).to_f32s(),
    ];
    with_sequence(c, seq, |s| {
        s.sequence_id = owner as i32;
        for t in &mut s.sub_anims {
            t.is_active = 0;
        }
        s.orientation_offset = blend;
        s.mask = u64::MAX;
        s.target_weight = 1.0;
        s.is_flipped = 0;
        s.priority = 0;
        s.time_scale = 1.0;
        s.weight_timer = 0.0;
        s.current_weight = 1.0;
        s.is_fade_out_expire = 0;
        s.end_fade_time = 0.0;
        s.start_fade_time = 0.0;
        s.events_changed = 0;
        s.events_set = 0;
        s.triggers = 0;
        s.end_event = 0;
        s.check_triggers_at_current_frame = 0;
    });
    seq
}

/// `int AnimSequence_AdvanceTrack(AnimSequence* seq, int track, float dt)` (0x3135b0): move the
/// track's time by `dt * track rate * sequence rate` and fire the triggers passed over. Track 0
/// first clears the fired mask and end flag and, when the sequence is dirty, fires the triggers
/// at the old time. A track with loop mode 0 clamps to `[0, length]` (firing the end triggers on
/// an edge); a looping track wraps by whole lengths, fires the end triggers and the triggers of
/// every range crossed. Only track 0 fires triggers. Stores the new time; returns 0.
pub fn anim_sequence_advance_track(c: &mut Cpu, seq: u32, track: u32, dt: FpuF32) -> R<u32> {
    const ZERO: FpuF32 = FpuF32::ZERO;
    /// `AnimSequence_FireTriggersInRange(seq, lo, hi)`.
    fn fire_range(c: &mut Cpu, seq: u32, lo: FpuF32, hi: FpuF32) -> R<()> {
        call_anim_sequence_fire_triggers_in_range(c, seq, lo.0, hi.0)?;
        Ok(())
    }
    let first = track == 0;
    // A track past the three sub-animations reads where its address lands.
    let base = seq.wrapping_add(track.wrapping_mul(SEQ_TRACK_SIZE));
    let typed = track < SEQ_TRACKS;
    let (seq_rate, rate, old_time, length) = if typed {
        read_sequence(c, seq, |s| {
            let t = &s.sub_anims[track as usize];
            (
                FpuF32::from_f32(s.time_scale),
                FpuF32::from_f32(t.time_scale),
                FpuF32::from_f32(t.time),
                FpuF32::from_f32(t.total_time),
            )
        })
    } else {
        (
            read_sequence(c, seq, |s| FpuF32::from_f32(s.time_scale)),
            rdf(c, base + SEQ_T_RATE),
            rdf(c, base + SEQ_T_TIME),
            rdf(c, base + SEQ_T_LENGTH),
        )
    };
    let mut time = old_time + rate * seq_rate * dt;
    if first {
        let dirty = with_sequence(c, seq, |s| {
            let dirty = s.check_triggers_at_current_frame;
            s.events_changed = 0;
            s.end_event = 0;
            dirty
        });
        if dirty != 0 {
            call_anim_sequence_fire_triggers_at_time(c, seq, old_time.0)?;
            with_sequence(c, seq, |s| s.check_triggers_at_current_frame = 0);
        }
    }
    let mode = if typed {
        read_sequence(c, seq, |s| s.sub_anims[track as usize].kind) as u32
    } else {
        rd32(c, base + SEQ_T_MODE)
    };
    if mode == 0 {
        // Clamp to [0, length].
        if time.le(ZERO) {
            time = ZERO;
            if first {
                call_anim_sequence_fire_end_triggers(c, seq)?;
            }
        } else if length.le(time) {
            time = length;
            if first {
                call_anim_sequence_fire_end_triggers(c, seq)?;
            }
        }
        if first {
            fire_range(c, seq, old_time, time)?;
        }
    } else if !(time.lt(ZERO) || length.le(time)) {
        if first {
            fire_range(c, seq, old_time, time)?;
        }
    } else {
        // Wrap by whole lengths: loops = floor(time / length).
        let ratio = time.div(length);
        let whole = FpuF32::from_i32(ratio.to_i32());
        let floor = if ratio.lt(whole) {
            whole - FpuF32::ONE
        } else {
            whole
        };
        let loops = floor.to_i32();
        time = time - length * FpuF32::from_i32(loops);
        if first {
            call_anim_sequence_fire_end_triggers(c, seq)?;
            if loops >= 2 {
                fire_range(c, seq, ZERO, length)?;
            } else if loops < -1 {
                fire_range(c, seq, length, ZERO)?;
            } else if loops == 1 {
                if old_time.le(time) {
                    fire_range(c, seq, ZERO, length)?;
                } else {
                    fire_range(c, seq, old_time, length)?;
                    fire_range(c, seq, ZERO, time)?;
                }
            } else if loops == -1 {
                if time.le(old_time) {
                    fire_range(c, seq, length, ZERO)?;
                } else {
                    fire_range(c, seq, old_time, ZERO)?;
                    fire_range(c, seq, length, time)?;
                }
            }
        }
    }
    if typed {
        with_sequence(c, seq, |s| s.sub_anims[track as usize].time = time.to_f32());
    } else {
        wrf(c, base + SEQ_T_TIME, time);
    }
    Ok(0)
}

// --- AnimDataBase. -----------------------------------------------------------------------------

/// The key streams of a channel cache at one frame: the byte, half-rate byte, 16-bit and float
/// keys of the frame's first channel.
#[derive(Clone, Copy)]
struct Keys {
    byte: u32,
    half: u32,
    u16: u32,
    f32: u32,
}

/// The next frame's keys and the fractions (full rate, half rate) between the two frames.
type Next = Option<(Keys, FpuF32, FpuF32)>;

/// One curve of `AnimDataBase_EvalChanCurves` at `t`: constants from `+4`, kinds 0 zero, 1
/// constant, 2 to 4 polynomials (Horner in `t`), 5 two linear pieces split at the knee
/// (`+0x10`), 6 / 7 keyed bytes (full / half rate), 8 keyed 16-bit, 9 keyed floats; keyed values
/// are scaled (`+8`) and biased (`+4`) for the integer keys. With `next` the keys of the next
/// frame are interpolated. `None` for kinds 10 and up.
fn eval_curve(c: &mut Cpu, curve: u32, t: FpuF32, keys: Keys, next: Next) -> Option<FpuF32> {
    let kind = rd32(c, curve);
    if kind >= 10 {
        return None;
    }
    let index = rd32(c, curve + 0xc);
    Some(match kind {
        0 => FpuF32::ZERO,
        1 => rdf(c, curve + 4),
        2..=4 => {
            let mut v = rdf(c, curve + 4);
            for k in 1..kind {
                let coef = rdf(c, curve + 4 + 4 * k);
                v = t * v + coef;
            }
            v
        }
        5 => {
            let knee = rdf(c, curve + 0x10);
            let a = rdf(c, curve + 4);
            let before = t.le(knee);
            let b = rdf(c, curve + 8);
            let k = rdf(c, curve + 0xc);
            if before {
                t * a + b
            } else {
                let at_knee = a * knee + b;
                let tail = k * (t - knee);
                at_knee + tail
            }
        }
        6 | 7 => {
            let cur_base = if kind == 6 { keys.byte } else { keys.half };
            let scale = rdf(c, curve + 8);
            let bias = rdf(c, curve + 4);
            match next {
                Some((n, frac, frac_half)) => {
                    let (next_base, frac) = if kind == 6 {
                        (n.byte, frac)
                    } else {
                        (n.half, frac_half)
                    };
                    let nk = rd8(c, next_base.wrapping_add(index));
                    let cur = rd8(c, cur_base.wrapping_add(index));
                    let cur_f = FpuF32::from_i32(cur as i32);
                    let step = frac * (FpuF32::from_i32(nk as i32) - cur_f);
                    (cur_f + step) * scale + bias
                }
                None => {
                    let key = rd8(c, cur_base.wrapping_add(index));
                    FpuF32::from_i32(key as i32) * scale + bias
                }
            }
        }
        8 => {
            let at = index << 1;
            let scale = rdf(c, curve + 8);
            let bias = rdf(c, curve + 4);
            match next {
                Some((n, frac, _)) => {
                    let nk = rd16(c, at.wrapping_add(n.u16));
                    let cur = rd16(c, at.wrapping_add(keys.u16));
                    let cur_f = FpuF32::from_i32(cur as i32);
                    let step = frac * (FpuF32::from_i32(nk as i32) - cur_f);
                    (cur_f + step) * scale + bias
                }
                None => {
                    let key = rd16(c, at.wrapping_add(keys.u16));
                    FpuF32::from_i32(key as i32) * scale + bias
                }
            }
        }
        _ => {
            let at = index << 2;
            match next {
                Some((n, frac, _)) => {
                    let nk = rdf(c, at.wrapping_add(n.f32));
                    let cur = rdf(c, at.wrapping_add(keys.f32));
                    let step = frac * (nk - cur);
                    cur + step
                }
                None => rdf(c, at.wrapping_add(keys.f32)),
            }
        }
    })
}

/// `void AnimDataBase_EvalChanCurves(Chan* ch, int first, int count, float* out, float t)`
/// (0x312c20): evaluate `count` curves (at least one: a count of 0 wraps) from curve `first` of
/// a decoded channel cache at frame `t`, one float each into `out` (kinds 10 and up write
/// nothing). The channel: `+0` curve records, `+4` byte keys, `+8` half-rate byte keys, `+0xc`
/// 16-bit keys, `+0x10` float keys, `+0x14..0x17` their per-frame strides. A fraction of a frame
/// below the epsilon at `gp - 0x3228` counts as on the key; when both the frame's and the
/// half-rate frame's fractions are 0 only the frame's keys are read, otherwise the next frame's
/// keys are interpolated.
pub fn anim_data_base_eval_chan_curves(
    c: &mut Cpu,
    ch: u32,
    first: u32,
    count: u32,
    out: u32,
    t: FpuF32,
) {
    const HALF: FpuF32 = FpuF32(0x3f00_0000);
    const ZERO: FpuF32 = FpuF32::ZERO;
    let i = t.to_i32() as u32;
    let t_half = t * HALF;
    let j = t_half.to_i32() as u32;
    let stride_byte = rd8(c, ch + 0x14);
    let stride_half = rd8(c, ch + 0x15);
    let stride_u16 = rd8(c, ch + 0x16);
    let stride_f32 = rd8(c, ch + 0x17);
    let records = rd32(c, ch);
    let mut curve = records.wrapping_add(first.wrapping_mul(CURVE_SIZE));
    let end = curve.wrapping_add(count.wrapping_mul(CURVE_SIZE));
    let eps = rdf(c, KEY_EPSILON);
    let keys = Keys {
        byte: rd32(c, ch + 4).wrapping_add(i.wrapping_mul(stride_byte)),
        half: rd32(c, ch + 8).wrapping_add(j.wrapping_mul(stride_half)),
        u16: rd32(c, ch + 0xc).wrapping_add(i.wrapping_mul(stride_u16) << 1),
        f32: rd32(c, ch + 0x10).wrapping_add(i.wrapping_mul(stride_f32) << 2),
    };
    let mut frac = t - FpuF32::from_i32(i as i32);
    let mut frac_half = t_half - FpuF32::from_i32(j as i32);
    // Fractions below epsilon count as on the key.
    if frac.lt(eps) {
        frac = ZERO;
    }
    if frac_half.lt(eps) {
        frac_half = ZERO;
    }
    let next = if frac.eq_s(ZERO) && frac_half.eq_s(ZERO) {
        None
    } else {
        Some((
            Keys {
                byte: keys.byte.wrapping_add(stride_byte),
                half: keys.half.wrapping_add(stride_half),
                u16: keys.u16.wrapping_add(stride_u16 << 1),
                f32: keys.f32.wrapping_add(stride_f32 << 2),
            },
            frac,
            frac_half,
        ))
    };
    let mut out = out;
    loop {
        if let Some(v) = eval_curve(c, curve, t, keys, next) {
            wrf(c, out, v);
            out = out.wrapping_add(4);
        }
        curve = curve.wrapping_add(CURVE_SIZE);
        if curve == end {
            break;
        }
    }
}

/// Decode one type nibble for channel `chan` of the cache `this`: types 6 to 9 take the next
/// index of their type (the byte counter at `this + 0x14 + type - 6`) into `chan + 0xc`; every
/// type is stored at `chan + 0`.
fn decode_chan_type(c: &mut Cpu, this: u32, chan: u32, ty: u32) {
    if (6..=9).contains(&ty) {
        let counter = this + ADB_COUNT6 + (ty - 6);
        let n = rd8(c, counter);
        wr8(c, counter, n.wrapping_add(1));
        wr32(c, chan + CHAN_INDEX, n);
    }
    wr32(c, chan + CHAN_TYPE, ty);
}

/// The 24-bit constant at `p + k` (bytes b0 b1 b2) as the float bits `b0 << 8 | b1 << 16 | b2
/// << 24`, stored at `chan + dst`.
fn decode_word24(c: &mut Cpu, p: u32, k: u32, chan: u32, dst: u32) {
    let b0 = rd8(c, p.wrapping_add(k));
    let b1 = rd8(c, p.wrapping_add(k + 1));
    let b2 = rd8(c, p.wrapping_add(k + 2));
    wr32(
        c,
        chan.wrapping_add(dst),
        (b0 << 8) | (b1 << 16) | (b2 << 24),
    );
}

/// `void AnimDataBase_DecodeChanCache(AnimDataBase* this, u8* data, int frames)` (0x3130a8):
/// decode a channel cache header. `data[0]` is the channel count n (0: nothing to do); then one
/// type nibble per channel (high nibble first) into `chan + 0` (types 6 to 9 also count their
/// channels at `this + 0x14..0x17` and store the index at `chan + 0xc`); then per channel its
/// constants as 24-bit floats (type 1: one, 2 / 6 / 7 / 8: two, 3: three, 4: four, 5: three and
/// a 16-bit integer as a float; other types have none). Finally the four data stream pointers
/// `this + 4..0x10` after the header, sized from `frames` and the counts (16-bit and 32-bit
/// alignment padding).
pub fn anim_data_base_decode_chan_cache(c: &mut Cpu, this: u32, data: u32, frames: u32) {
    let n = rd8(c, data);
    let mut cursor = data.wrapping_add(1);
    if n == 0 {
        return;
    }
    let chans = rd32(c, this + ADB_CHANNELS);
    let end = chans.wrapping_add(n.wrapping_mul(CHAN_SIZE));
    for off in [ADB_COUNT6, ADB_COUNT7, ADB_COUNT8, ADB_COUNT9] {
        wr8(c, this + off, 0);
    }

    // The type nibbles, two per byte.
    let mut chan = chans;
    loop {
        let byte = rd8(c, cursor);
        decode_chan_type(c, this, chan, byte >> 4);
        chan = chan.wrapping_add(CHAN_SIZE);
        if chan == end {
            break;
        }
        let byte = rd8(c, cursor);
        decode_chan_type(c, this, chan, byte & 0xf);
        chan = chan.wrapping_add(CHAN_SIZE);
        if chan == end {
            break;
        }
        cursor = cursor.wrapping_add(1);
    }

    // The constants of each channel.
    cursor = cursor.wrapping_add(1);
    let mut chan = rd32(c, this + ADB_CHANNELS);
    loop {
        let ty = rd32(c, chan + CHAN_TYPE);
        let size = match ty {
            1 => {
                decode_word24(c, cursor, 0, chan, 4);
                3
            }
            2 | 6 | 7 | 8 => {
                for i in 0..2 {
                    decode_word24(c, cursor, 3 * i, chan, 4 + 4 * i);
                }
                6
            }
            3 => {
                for i in 0..3 {
                    decode_word24(c, cursor, 3 * i, chan, 4 + 4 * i);
                }
                9
            }
            4 => {
                for i in 0..4 {
                    decode_word24(c, cursor, 3 * i, chan, 4 + 4 * i);
                }
                12
            }
            5 => {
                for i in 0..3 {
                    decode_word24(c, cursor, 3 * i, chan, 4 + 4 * i);
                }
                // A 16-bit integer converted to float.
                let lo = rd8(c, cursor.wrapping_add(9));
                let hi = rd8(c, cursor.wrapping_add(0xa));
                let v = lo | (hi << 8);
                wr32(c, chan + 0x10, FpuF32::from_i32(v as i32).0);
                11
            }
            _ => 0,
        };
        cursor = cursor.wrapping_add(size);
        chan = chan.wrapping_add(CHAN_SIZE);
        if chan == end {
            break;
        }
    }

    // The data streams after the header: type-6 channels (frames bytes each), type-7 ((frames -
    // 2) / 2 + 2 each), 16-bit aligned type-8 (2 * frames each), then 32-bit aligned.
    let frames_less_2 = frames.wrapping_sub(2);
    let count6 = rd8(c, this + ADB_COUNT6);
    let count7 = rd8(c, this + ADB_COUNT7);
    let count8 = rd8(c, this + ADB_COUNT8);
    let half = (frames_less_2.wrapping_add(frames_less_2 >> 31) as i32) >> 1;
    let size6 = count6.wrapping_mul(frames);
    let size7 = (half as u32).wrapping_add(2).wrapping_mul(count7);
    let size8 = count8.wrapping_mul(frames);
    let consumed = cursor.wrapping_sub(data);
    wr32(c, this + ADB_DATA4, cursor);
    let ofs = consumed.wrapping_add(size6).wrapping_add(size7);
    let data8 = cursor.wrapping_add(size6);
    wr32(c, this + ADB_DATA8, data8);
    let pad = ofs & 1;
    let size8x2 = size8 << 1;
    let ofs2 = ofs.wrapping_add(size8x2).wrapping_add(pad) & 3;
    let data_c = data8.wrapping_add(size7).wrapping_add(pad);
    let data10 = data8
        .wrapping_add(size7)
        .wrapping_add(size8x2)
        .wrapping_add(ofs2);
    wr32(c, this + ADB_DATA_C, data_c);
    wr32(c, this + ADB_DATA10, data10);
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound) and leave the integer result.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// [`done`] for a function without a result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// [`done`] for a float result (`f0`).
fn done_f(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_anim_controller_ctor(c: &mut Cpu) {
    adapt(c, e_anim_controller_ctor)
}

fn e_anim_controller_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(anim_controller_ctor(c, a.w(0))?))
}

fn a_anim_controller_dtor(c: &mut Cpu) {
    adapt(c, e_anim_controller_dtor)
}

fn e_anim_controller_dtor(c: &mut Cpu, a: &Args) -> Done {
    anim_controller_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_anim_controller_clear_layer(c: &mut Cpu) {
    adapt(c, e_anim_controller_clear_layer)
}

fn e_anim_controller_clear_layer(c: &mut Cpu, a: &Args) -> Done {
    anim_controller_clear_layer(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_anim_controller_dispatch_end_events(c: &mut Cpu) {
    adapt(c, e_anim_controller_dispatch_end_events)
}

fn e_anim_controller_dispatch_end_events(c: &mut Cpu, a: &Args) -> Done {
    anim_controller_dispatch_end_events(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_anim_controller_get_current_anim_length(c: &mut Cpu) {
    adapt(c, e_anim_controller_get_current_anim_length)
}

fn e_anim_controller_get_current_anim_length(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(anim_controller_get_current_anim_length(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_anim_controller_get_current_anim_trigger_time(c: &mut Cpu) {
    adapt(c, e_anim_controller_get_current_anim_trigger_time)
}

fn e_anim_controller_get_current_anim_trigger_time(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(anim_controller_get_current_anim_trigger_time(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_anim_controller_get_layer_progress(c: &mut Cpu) {
    adapt(c, e_anim_controller_get_layer_progress)
}

fn e_anim_controller_get_layer_progress(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(anim_controller_get_layer_progress(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_anim_data_base_eval_chan_curves(c: &mut Cpu) {
    adapt(c, e_anim_data_base_eval_chan_curves)
}

fn e_anim_data_base_eval_chan_curves(c: &mut Cpu, a: &Args) -> Done {
    let t = a.f(0);
    anim_data_base_eval_chan_curves(c, a.w(0), a.w(1), a.w(2), a.w(3), t);
    Ok(Out::VOID)
}

fn a_anim_sequence_ctor(c: &mut Cpu) {
    adapt(c, e_anim_sequence_ctor)
}

fn e_anim_sequence_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(anim_sequence_ctor(c, a.w(0), a.w(1))))
}

fn a_anim_sequence_advance_track(c: &mut Cpu) {
    adapt(c, e_anim_sequence_advance_track)
}

fn e_anim_sequence_advance_track(c: &mut Cpu, a: &Args) -> Done {
    let dt = a.f(0);
    Ok(Out::word(anim_sequence_advance_track(
        c,
        a.w(0),
        a.w(1),
        dt,
    )?))
}

fn a_anim_sequence_fire_triggers_in_range(c: &mut Cpu) {
    let (lo, hi) = (farg(c, 0), farg(c, 1));
    anim_sequence_fire_triggers_in_range(c, arg(c, 0), lo, hi);
    ret(c);
}

fn a_anim_sequence_fire_triggers_at_time(c: &mut Cpu) {
    adapt(c, e_anim_sequence_fire_triggers_at_time)
}

fn e_anim_sequence_fire_triggers_at_time(c: &mut Cpu, a: &Args) -> Done {
    let time = a.f(0);
    anim_sequence_fire_triggers_at_time(c, a.w(0), time);
    Ok(Out::VOID)
}

fn a_anim_sequence_fire_end_triggers(c: &mut Cpu) {
    adapt(c, e_anim_sequence_fire_end_triggers)
}

fn e_anim_sequence_fire_end_triggers(c: &mut Cpu, a: &Args) -> Done {
    anim_sequence_fire_end_triggers(c, a.w(0));
    Ok(Out::VOID)
}

fn a_anim_data_base_decode_chan_cache(c: &mut Cpu) {
    adapt(c, e_anim_data_base_decode_chan_cache)
}

fn e_anim_data_base_decode_chan_cache(c: &mut Cpu, a: &Args) -> Done {
    anim_data_base_decode_chan_cache(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_anim_controller_transform_roots(c: &mut Cpu) {
    adapt(c, e_anim_controller_transform_roots)
}

fn e_anim_controller_transform_roots(c: &mut Cpu, a: &Args) -> Done {
    anim_controller_transform_roots(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_anim_clear_flags_and_play_anim(c: &mut Cpu) {
    adapt(c, e_rider_anim_clear_flags_and_play_anim)
}

fn e_rider_anim_clear_flags_and_play_anim(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_anim_clear_flags_and_play_anim(
        c,
        a.w(0),
        a.w(2),
        a.w(3),
    )?))
}

fn a_anim_controller_sample_anim_pose(c: &mut Cpu) {
    adapt(c, e_anim_controller_sample_anim_pose)
}

fn e_anim_controller_sample_anim_pose(c: &mut Cpu, a: &Args) -> Done {
    let time = a.f(0);
    Ok(Out::word(anim_controller_sample_anim_pose(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        time,
    )?))
}

fn a_anim_controller_replace_sequence(c: &mut Cpu) {
    adapt(c, e_anim_controller_replace_sequence)
}

fn e_anim_controller_replace_sequence(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(anim_controller_replace_sequence(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_anim_controller_play_anim_impl(c: &mut Cpu) {
    adapt(c, e_anim_controller_play_anim_impl)
}

fn e_anim_controller_play_anim_impl(c: &mut Cpu, a: &Args) -> Done {
    let blend = a.f(0);
    Ok(Out::word(anim_controller_play_anim_impl(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
        blend,
    )?))
}

fn a_animtable_get_layer_name(c: &mut Cpu) {
    adapt(c, e_animtable_get_layer_name)
}

fn e_animtable_get_layer_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(animtable_get_layer_name(c, a.w(1))?))
}

// --- List n6-2: name stubs, user data, direct play. --------------------------------------------

/// The (rodata) address `AnimTable_GetAnimNameStub` answers.
const ANIM_NAME_TABLE: u32 = 0x0049_0000 - 0x5b40;
/// The user word each layer's sequences get from `PlayAnimDirect` (one word per layer).
const LAYER_USER_TABLE: u32 = 0x0049_0000 - 0x27f8;
/// The blend time (seconds) of an anim table entry (`PlayAnimDirect`'s negative-`t` default).
const ENTRY_BLEND_TIME: u32 = 0x10;

/// `const char* AnimTable_GetAnimNameStub(void)` (0x311860): the address of the name table.
pub fn anim_table_get_anim_name_stub() -> u32 {
    ANIM_NAME_TABLE
}

/// `const char* AnimTable_GetAnimName(void* this, int anim)` (0x311a30): forwards the animation
/// index to the name stub (`a0 = anim`; the stub ignores it).
pub fn animtable_get_anim_name(c: &mut Cpu, _anim: u32) -> R<u32> {
    call_anim_table_get_anim_name_stub(c)
}

/// `void AnimController_SetSequencesUserData(AnimController* this, void* data)` (0x311d88): sets
/// `IsFlipped` (+0x80) of every playing sequence of each of the six sequence lists to `data`.
/// The count of a list is read again after every sequence (the old loop did).
pub fn animcontroller_set_sequences_user_data(c: &mut Cpu, this: u32, data: u32) -> R<()> {
    for layer in 0..AC_LAYERS {
        let off = layer * AC_LIST_SIZE;
        let lists = sequencers(c, this);
        let mut count = list_count(c, lists.wrapping_add(off));
        let mut i: i32 = 0;
        while i < count {
            let lists = sequencers(c, this);
            let seq = crate::skeleton::call_get_at(c, lists.wrapping_add(off), i as u32)?;
            i += 1;
            with_sequence(c, seq, |s| s.is_flipped = data as i32);
            let lists = sequencers(c, this);
            count = list_count(c, lists.wrapping_add(off));
        }
    }
    Ok(())
}

/// `int AnimController_PlayAnimDirect(AnimController* this, int anim, int clip, float t)`
/// (0x3129e0): plays `anim` on the layer its table entry names, through `PlayAnimImpl` (keep 1,
/// the layer's user word from the table at `0x48d808`, blend `t`; the entry's blend time when
/// `t` is negative), and stores the result at `this + 4 * layer`.
pub fn anim_controller_play_anim_direct_2(
    c: &mut Cpu,
    this: u32,
    anim: u32,
    clip: u32,
    t: FpuF32,
) -> R<u32> {
    let entry = gcall(c, TABLE_GET_ENTRY, [anim])?;
    let layer = rd32(c, entry.wrapping_add(ENTRY_LAYER));
    let mut blend = t;
    if t.lt(FpuF32::ZERO) {
        let entry = gcall(c, TABLE_GET_ENTRY, [anim])?;
        blend = rdf(c, entry.wrapping_add(ENTRY_BLEND_TIME));
    }
    let lists = sequencers(c, this);
    let user = rd32(c, LAYER_USER_TABLE.wrapping_add(layer << 2));
    c.f[12] = blend.0;
    set_t(c, 0, 1);
    set_t(c, 1, user);
    let r = gcall(
        c,
        PLAY_ANIM_IMPL,
        [this, lists.wrapping_add(layer << 3), anim, clip],
    )?;
    set_current_anim(c, this, layer, r);
    Ok(r)
}

fn a_animtable_get_anim_name(c: &mut Cpu) {
    adapt(c, e_animtable_get_anim_name)
}

fn e_animtable_get_anim_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(animtable_get_anim_name(c, a.w(1))?))
}

fn a_animcontroller_set_sequences_user_data(c: &mut Cpu) {
    adapt(c, e_animcontroller_set_sequences_user_data)
}

fn e_animcontroller_set_sequences_user_data(c: &mut Cpu, a: &Args) -> Done {
    animcontroller_set_sequences_user_data(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_anim_table_get_anim_name_stub(c: &mut Cpu) {
    adapt(c, e_anim_table_get_anim_name_stub)
}

fn e_anim_table_get_anim_name_stub(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, anim_table_get_anim_name_stub());
    Ok(Out::VOID)
}

fn a_anim_controller_play_anim_direct_2(c: &mut Cpu) {
    adapt(c, e_anim_controller_play_anim_direct_2)
}

fn e_anim_controller_play_anim_direct_2(c: &mut Cpu, a: &Args) -> Done {
    let t = a.f(0);
    Ok(Out::word(anim_controller_play_anim_direct_2(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        t,
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// AnimController_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003118d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_ctor)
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
        let r = anim_controller_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311958;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_dtor)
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
        let r = anim_controller_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_TransformRoots called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_transform_roots(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311bf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_transform_roots)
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
        let r = anim_controller_transform_roots(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_GetCurrentAnimLength called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_get_current_anim_length(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00312790;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_get_current_anim_length)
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
        let r = anim_controller_get_current_anim_length(c, x0, x1);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_GetLayerProgress called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_get_layer_progress(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00312ab0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_get_layer_progress)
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
        let r = anim_controller_get_layer_progress(c, x0, x1);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_FireEndTriggers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_sequence_fire_end_triggers(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003139a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_sequence_fire_end_triggers)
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
        anim_sequence_fire_end_triggers(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_DispatchEndEvents called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_dispatch_end_events(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00312490;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_dispatch_end_events)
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
        let r = anim_controller_dispatch_end_events(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_GetCurrentAnimTriggerTime called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_get_current_anim_trigger_time(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00312820;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_get_current_anim_trigger_time)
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
        let r = anim_controller_get_current_anim_trigger_time(c, x0, x1, x2);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_ReplaceSequence called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_replace_sequence(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00312b18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_replace_sequence)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = anim_controller_replace_sequence(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimTable_GetAnimNameStub called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_table_get_anim_name_stub(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311860;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_table_get_anim_name_stub)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_ret(c, anim_table_get_anim_name_stub());
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_PlayAnimImpl called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_play_anim_impl(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311f00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_play_anim_impl)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, 0, 0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let blend = ssx3_game_base::ps2f::FpuF32(f0);
        let r = anim_controller_play_anim_impl(c, x0, x1, x2, x3, x4, x5, blend);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_SampleAnimPose called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_sample_anim_pose(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00312660;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_sample_anim_pose)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let time = ssx3_game_base::ps2f::FpuF32(f0);
        let r = anim_controller_sample_anim_pose(c, x0, x1, x2, x3, time);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimController_PlayAnimDirect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_controller_play_anim_direct_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003129e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_controller_play_anim_direct_2)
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
        let t = ssx3_game_base::ps2f::FpuF32(f0);
        let r = anim_controller_play_anim_direct_2(c, x0, x1, x2, t);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderAnim_ClearFlagsAndPlayAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_anim_clear_flags_and_play_anim(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00312bd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_anim_clear_flags_and_play_anim)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, 0, x2, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, x2 as u64, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_anim_clear_flags_and_play_anim(c, x0, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_sequence_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313508;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_sequence_ctor)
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
        let r = anim_sequence_ctor(c, x0, x1);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_AdvanceTrack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_sequence_advance_track(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003135b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_sequence_advance_track)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let dt = ssx3_game_base::ps2f::FpuF32(f0);
        let r = anim_sequence_advance_track(c, x0, x1, dt);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_FireTriggersInRange called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_sequence_fire_triggers_in_range(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313868;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_sequence_fire_triggers_in_range)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, 0, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (lo, hi) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        anim_sequence_fire_triggers_in_range(c, x0, lo, hi);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSequence_FireTriggersAtTime called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_anim_sequence_fire_triggers_at_time(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00313938;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_anim_sequence_fire_triggers_at_time)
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
        let time = ssx3_game_base::ps2f::FpuF32(f0);
        anim_sequence_fire_triggers_at_time(c, x0, time);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_18d0, a_anim_controller_ctor, "AnimController_ctor"),
    (0x0031_1958, a_anim_controller_dtor, "AnimController_dtor"),
    (
        0x0031_1e38,
        a_anim_controller_clear_layer,
        "AnimController_ClearLayer",
    ),
    (
        0x0031_2490,
        a_anim_controller_dispatch_end_events,
        "AnimController_DispatchEndEvents",
    ),
    (
        0x0031_2790,
        a_anim_controller_get_current_anim_length,
        "AnimController_GetCurrentAnimLength",
    ),
    (
        0x0031_2820,
        a_anim_controller_get_current_anim_trigger_time,
        "AnimController_GetCurrentAnimTriggerTime",
    ),
    (
        0x0031_2ab0,
        a_anim_controller_get_layer_progress,
        "AnimController_GetLayerProgress",
    ),
    (
        0x0031_2c20,
        a_anim_data_base_eval_chan_curves,
        "AnimDataBase_EvalChanCurves",
    ),
    (0x0031_3508, a_anim_sequence_ctor, "AnimSequence_ctor"),
    (
        0x0031_35b0,
        a_anim_sequence_advance_track,
        "AnimSequence_AdvanceTrack",
    ),
    (
        0x0031_3868,
        a_anim_sequence_fire_triggers_in_range,
        "AnimSequence_FireTriggersInRange",
    ),
    (
        0x0031_3938,
        a_anim_sequence_fire_triggers_at_time,
        "AnimSequence_FireTriggersAtTime",
    ),
    (
        0x0031_39a8,
        a_anim_sequence_fire_end_triggers,
        "AnimSequence_FireEndTriggers",
    ),
    (
        0x0031_30a8,
        a_anim_data_base_decode_chan_cache,
        "AnimDataBase_DecodeChanCache",
    ),
    (
        0x0031_1bf0,
        a_anim_controller_transform_roots,
        "AnimController_TransformRoots",
    ),
    (
        0x0031_2bd0,
        a_rider_anim_clear_flags_and_play_anim,
        "RiderAnim_ClearFlagsAndPlayAnim",
    ),
    (
        0x0031_2660,
        a_anim_controller_sample_anim_pose,
        "AnimController_SampleAnimPose",
    ),
    (
        0x0031_2b18,
        a_anim_controller_replace_sequence,
        "AnimController_ReplaceSequence",
    ),
    (
        0x0031_1f00,
        a_anim_controller_play_anim_impl,
        "AnimController_PlayAnimImpl",
    ),
    (
        0x0031_19f8,
        a_animtable_get_layer_name,
        "AnimTable_GetLayerName",
    ),
    (
        0x0031_1a30,
        a_animtable_get_anim_name,
        "AnimTable_GetAnimName",
    ),
    (
        0x0031_1d88,
        a_animcontroller_set_sequences_user_data,
        "AnimController_SetSequencesUserData",
    ),
    (
        0x0031_1860,
        a_anim_table_get_anim_name_stub,
        "AnimTable_GetAnimNameStub",
    ),
    (
        0x0031_29e0,
        a_anim_controller_play_anim_direct_2,
        "AnimController_PlayAnimDirect",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};

    const SEEDS: u32 = 200;
    // The controller and sequence offsets the fixtures write (raw bytes of the typed structs).
    const AC_LISTS: u32 = 0x50;
    const AC_BANK: u32 = 0x18;
    const AC_TIME: u32 = 0x1c;
    const AC_KEY: u32 = 0x20;
    const AC_XFORM: u32 = 0x30;
    const SEQ_XFORM: u32 = 0x60;
    const SEQ_BANK: u32 = 0x80;
    const SEQ_KEY: u32 = 0x88;
    const SEQ_RATE: u32 = 0x90;
    const SEQ_WEIGHT: u32 = 0x94;
    const SEQ_TRIGGERS: u32 = 0xac;
    const SEQ_FIRED: u32 = 0xb8;
    const SEQ_DIRTY: u32 = 0xc4;
    const SEQ_NEXT: u32 = 0xc8;
    const NODE_WEIGHT: u32 = 0x94;
    const NODE_FADE_WEIGHT: u32 = 0x98;
    const NODE_FADE_TARGET: u32 = 0x9c;
    /// The gate word of the fakes, and where the wrappers store `v0` and `f0`.
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0x3118_0001;
    const RES: u32 = DATA + 0x5100;
    /// What the controller's method-table calls answer (`v0`), by [`vmap`].
    const VANS: u32 = DATA + 0x5104;
    const QUERY_ID: u32 = DATA + 0x5108;
    /// The table `AnimSeqList_GetAt` answers from (by `a1 & 7`), and the words the faked
    /// `AnimController_PlayAnim` and `_PlayAnimImpl` answer.
    const GETAT: u32 = DATA + 0x5200;
    const ANS_PLAY: u32 = DATA + 0x5300;
    const ANS_IMPL: u32 = DATA + 0x5304;
    /// The memory the faked allocator hands out, and the sequence the faked `PushAnim` answers.
    const NEWMEM: u32 = DATA + 0x8000;
    const NEWSEQ: u32 = DATA + 0x4400;

    /// The controller, its method table, its six lists and a single list.
    const SELF: u32 = DATA + 0x100;
    const VT: u32 = DATA + 0x300;
    const LISTS: u32 = DATA + 0x400;
    const LIST: u32 = DATA + 0x440;
    /// An animation node, the layer table, the banks, the clips, the event keys, the table entries.
    const NODE: u32 = DATA + 0x600;
    const TABLE: u32 = DATA + 0x1000;
    const BANK_TABLE: u32 = DATA + 0x1300;
    const BANK_HDR: u32 = DATA + 0x1400;
    const CLIPS: u32 = DATA + 0x1600;
    const EVENTS: u32 = DATA + 0x1700;
    const ENTRIES: u32 = DATA + 0x1800;
    /// The sequences of the list fixtures (0x100 bytes each), one trigger fixture's sequence, the
    /// older sequences of the play fixture, an output buffer.
    const NODES: u32 = DATA + 0x2000;
    const SEQ: u32 = DATA + 0x4000;
    const SEQS: u32 = DATA + 0x4800;
    const OUT: u32 = DATA + 0x4c00;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn fb(x: f32) -> u32 {
        x.to_bits()
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RES + 4, v);
            }
        };
    }

    /// The controller's method-table calls (target `FAKE`) answer the word at `VANS`; the rest
    /// maps as the kernel boundary does.
    fn vmap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] == fakes::FAKE as u64 {
            return Map::AsWith(*r, c.bus.read32(VANS) as i32 as i64 as u64);
        }
        fakes::kernel_map(c, r)
    }

    /// Boundary run: a scrambled machine at `entry` (the dispatchers need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3118_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            vmap,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    answer($c, v);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::s10::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_new OVERRIDE_00317E30 f_00317e30__generated |c| NEWMEM;
        fake_delete OVERRIDE_00317E50 f_00317e50__generated |c| 0;
        fake_free OVERRIDE_00317E98 f_00317e98__generated |c| 0;
        fake_init OVERRIDE_003142E8 f_003142e8__generated |c| 0;
        fake_clear OVERRIDE_00314668 f_00314668__generated |c| 0;
        fake_get_at OVERRIDE_00314760 f_00314760__generated |c| {
            let n = c.g[A1][0] as u32 & 7;
            c.bus.read32(GETAT + 4 * n)
        };
        fake_remove OVERRIDE_003145F8 f_003145f8__generated |c| 0;
        fake_collect OVERRIDE_00314418 f_00314418__generated |c| {
            let buf = c.g[A1][0] as u32;
            for i in 0..20 {
                c.bus.write32(buf + 4 * i, 0xc011_0000 + i);
            }
            0
        };
        fake_push_looping OVERRIDE_00314588 f_00314588__generated |c| NEWSEQ;
        fake_push OVERRIDE_00314518 f_00314518__generated |c| NEWSEQ;
        fake_entry OVERRIDE_003115C8 f_003115c8__generated |c| {
            ENTRIES + 0x40 * (c.g[A0][0] as u32 & 7)
        };
        fake_reset OVERRIDE_00311A50 f_00311a50__generated |c| 0;
        fake_play_anim OVERRIDE_003128E8 f_003128e8__generated |c| c.bus.read32(ANS_PLAY);
        fake_play_impl OVERRIDE_00311F00 f_00311f00__generated |c| c.bus.read32(ANS_IMPL);
        fake_track_time OVERRIDE_00313CF0 f_00313cf0__generated |c| 0;
        fake_track_anim OVERRIDE_00313C50 f_00313c50__generated |c| 0;
        fake_track_weight OVERRIDE_00313D28 f_00313d28__generated |c| 0;
        fake_add_event OVERRIDE_00313AD8 f_00313ad8__generated |c| 0;
        fake_add_trigger OVERRIDE_00313A70 f_00313a70__generated |c| 0;
        fake_weight_fade OVERRIDE_00313A10 f_00313a10__generated |c| 0;
        fake_remove_event OVERRIDE_00313BA8 f_00313ba8__generated |c| 0;
        fake_fade_out OVERRIDE_00313A20 f_00313a20__generated |c| 0;
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// The controller's method table: slots 3 and 4 call `FAKE`.
    fn method_table(c: &mut Cpu, r: &mut Rng) {
        put32(c, SELF + AC_VTABLE, VT);
        c.bus.write16(VT + 0x18, (r.next_u32() % 8 * 4) as u16);
        put32(c, VT + 0x1c, fakes::FAKE);
        c.bus.write16(VT + 0x20, (r.next_u32() % 8 * 4) as u16);
        put32(c, VT + 0x24, fakes::FAKE);
    }

    /// The layer table, banks, clips and event keys of the animation `idx` (the word the
    /// controller's query answers): packed clip and bank random, the clips' lengths, first event
    /// keys (0..3) and event counts (0..5) random, the two scale constants and the 16-bit keys.
    fn anim_tables(c: &mut Cpu, r: &mut Rng, idx: u32) {
        let (bank, clip) = (r.next_u32() % 2, r.next_u32() % 3);
        put32(c, GAME_GP + 0xd8c, TABLE);
        put32(c, TABLE + idx * 4 + 0x1030, (clip << 8) | bank);
        put32(c, GAME_GP + 0xd08, BANK_TABLE);
        for b in 0..2 {
            let hdr = BANK_HDR + 0x100 * b;
            put32(c, BANK_TABLE + 4 * b, hdr);
            put32(c, hdr + 8, CLIPS);
            put32(c, hdr + 0x10, EVENTS);
        }
        for k in 0..3 {
            let h = CLIPS + CLIP_SIZE * k;
            c.bus.write16(h + 0xc, (1 + r.next_u32() % 40) as u16);
            c.bus.write16(h + 0x10, (r.next_u32() % 4) as u16);
            c.bus.write16(h + 0x12, (r.next_u32() % 6) as u16);
        }
        fill(c, r, EVENTS, 0x10);
        put32(c, GAME_GP - 0x3230, r.edge_f32());
        put32(c, GAME_GP - 0x322c, r.edge_f32());
    }

    // --- AnimController. --------------------------------------------------------------------------

    /// The allocator, six list inits and the reset.
    #[test]
    fn anim_controller_ctor_boundary() {
        store_v0!(t, a_anim_controller_ctor);
        run(t, 0x0031_18d0, 20, &|c, r, _| {
            arm(c);
            fill(c, r, SELF, 0x20);
            args(c, &[SELF]);
        });
    }

    /// Lists present or null (no free), `flags & 1` set or clear (no delete).
    #[test]
    fn anim_controller_dtor_boundary() {
        run(a_anim_controller_dtor, 0x0031_1958, 40, &|c, r, seed| {
            arm(c);
            fill(c, r, SELF, 0x20);
            put32(c, SELF + AC_LISTS, if seed % 3 == 0 { 0 } else { NEWMEM });
            args(c, &[SELF, seed % 4]);
        });
    }

    /// Every layer; the slot store lands in the first words of the controller.
    #[test]
    fn anim_controller_clear_layer_boundary() {
        run(
            a_anim_controller_clear_layer,
            0x0031_1e38,
            60,
            &|c, r, seed| {
                arm(c);
                fill(c, r, SELF, 0x20);
                put32(c, SELF + AC_LISTS, NEWMEM);
                args(c, &[SELF, seed % 6]);
            },
        );
    }

    /// No anim (0x207) and an anim of a random bank and clip; random scales.
    #[test]
    fn anim_controller_get_current_anim_length_boundary() {
        store_f0!(t, a_anim_controller_get_current_anim_length);
        fakes::boundary_mapped(
            t,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3118_0000 ^ 0x0031_2790, 0);
                c.pc = 0x0031_2790;
                method_table(c, &mut r);
                let idx = if seed % 4 == 0 { NO_ANIM } else { 1 + seed % 5 };
                put32(c, VANS, idx);
                put32(c, QUERY_ID, 0);
                anim_tables(c, &mut r, idx);
                let id = [0, 1, 0x131, r.next_u32()][(seed % 4) as usize];
                args(c, &[SELF, id]);
            },
            |c, call| {
                if call[0] == fakes::FAKE as u64 {
                    put32(c, QUERY_ID, call[2] as u32);
                }
                vmap(c, call)
            },
            &[],
        );
    }

    /// No anim, a trigger in range, out of range (also negative).
    #[test]
    fn anim_controller_get_current_anim_trigger_time_boundary() {
        store_f0!(t, a_anim_controller_get_current_anim_trigger_time);
        run(t, 0x0031_2820, SEEDS, &|c, r, seed| {
            method_table(c, r);
            let idx = if seed % 4 == 0 { NO_ANIM } else { 1 + seed % 5 };
            put32(c, VANS, idx);
            anim_tables(c, r, idx);
            let trigger = if seed % 11 == 0 {
                0xffff_fffe
            } else {
                seed % 8
            };
            args(c, &[SELF, r.next_u32(), trigger]);
        });
    }

    /// The layer's first sequence's ratio (zero and edge lengths included), real `GetAt`.
    #[test]
    fn anim_controller_get_layer_progress_boundary() {
        store_f0!(t, a_anim_controller_get_layer_progress);
        run(t, 0x0031_2ab0, SEEDS, &|c, r, seed| {
            put32(c, SELF + AC_LISTS, LISTS);
            let layer = seed % 6;
            put32(c, LISTS + 8 * layer, 1);
            put32(c, LISTS + 8 * layer + 4, NODES);
            put32(c, NODES + 8, r.edge_f32());
            put32(c, NODES + 0x10, r.edge_f32());
            args(c, &[SELF, layer]);
        });
    }

    /// Six layers of 0..2 sequences with the end flag (bit 63 of the pair at `+0xb0`) set on
    /// some; real `GetAt` and `Flags64_Test`, the handler calls recorded.
    #[test]
    fn anim_controller_dispatch_end_events_boundary() {
        run(
            a_anim_controller_dispatch_end_events,
            0x0031_2490,
            SEEDS,
            &|c, r, seed| {
                method_table(c, r);
                put32(c, SELF + AC_LISTS, LISTS);
                for i in 0..6u32 {
                    let len = (seed / (i + 1)) % 3;
                    let mut head = 0u32;
                    for k in 0..len {
                        let n = NODES + 0x100 * (i * 3 + k);
                        put32(c, n + SEQ_NEXT, head);
                        put32(c, n + SEQ_ACTIVE, r.next_u32());
                        let hi = if (seed + k + i) % 3 == 0 {
                            0x8000_0000
                        } else {
                            0
                        };
                        put32(c, n + SEQ_ACTIVE + 4, hi);
                        head = n;
                    }
                    put32(c, LISTS + 8 * i, len);
                    put32(c, LISTS + 8 * i + 4, head);
                }
                args(c, &[SELF]);
            },
        );
    }

    /// Six layers of 0..3 sequences with random roots (edge values on some seeds), a random
    /// transform and pivot; real `GetAt`.
    #[test]
    fn anim_controller_transform_roots_boundary() {
        run(
            a_anim_controller_transform_roots,
            0x0031_1bf0,
            SEEDS,
            &|c, r, seed| {
                let xf = DATA + 0x800;
                put32(c, SELF + AC_LISTS, LISTS);
                for layer in 0..6u32 {
                    let n = if seed % 5 == 0 { 0 } else { r.next_u32() % 4 };
                    let mut head = 0;
                    for i in 0..n {
                        let s = NODES + 0x100 * (layer * 4 + i);
                        for k in 0..8 {
                            put32(c, s + SEQ_XFORM + 4 * k, r.f32(4.0));
                        }
                        put32(c, s + SEQ_NEXT, head);
                        head = s;
                    }
                    put32(c, LISTS + 8 * layer, n);
                    put32(c, LISTS + 8 * layer + 4, head);
                }
                for k in 0..8 {
                    let v = if seed % 7 == 3 {
                        r.edge_f32()
                    } else {
                        r.f32(2.0)
                    };
                    put32(c, xf + 4 * k, v);
                }
                for k in 0..4 {
                    put32(c, ROOT_PIVOT + 4 * k, r.f32(1.0));
                }
                args(c, &[SELF, xf]);
            },
        );
    }

    /// `Flags64_MoveToSecond` runs for real on the rider's flags, `PlayAnim` is a fake.
    #[test]
    fn rider_anim_clear_flags_and_play_anim_boundary() {
        store_v0!(t, a_rider_anim_clear_flags_and_play_anim);
        run(t, 0x0031_2bd0, 60, &|c, r, _| {
            arm(c);
            let rider = DATA + 0x500;
            fill(c, r, rider, 0x60);
            put32(c, ANS_PLAY, r.next_u32());
            args(c, &[SELF, r.next_u32(), rider, r.next_u32() % 64]);
        });
    }

    /// The key replaced by the layer's (a key equal to the sentinel word) or passed on, random
    /// time (edge values on some seeds); the copy of the collected blend frame lands in `out`.
    #[test]
    fn anim_controller_sample_anim_pose_boundary() {
        store_v0!(t, a_anim_controller_sample_anim_pose);
        run(t, 0x0031_2660, 80, &|c, r, seed| {
            arm(c);
            method_table(c, r);
            let idx = 1 + seed % 5;
            put32(c, VANS, idx);
            put32(c, TABLE + idx * 4 + 0x1030, r.next_u32());
            put32(c, GAME_GP + 0xd8c, TABLE);
            let sentinel = r.next_u32() | 1;
            put32(c, GAME_GP + 0x2860, sentinel);
            let key = if seed % 2 == 0 {
                sentinel
            } else {
                sentinel ^ 2
            };
            put32(c, GETAT, DATA + 0x4d00);
            put32(c, ANS_IMPL, r.next_u32());
            fill(c, r, OUT, 0x14);
            c.f[12] = if seed % 3 == 0 {
                r.edge_f32()
            } else {
                r.f32(10.0)
            };
            args(c, &[OUT, SELF, r.next_u32() % 100, key]);
        });
    }

    /// A node with zero and non-zero fade target (edge weights); the first sequence's weights.
    #[test]
    fn anim_controller_replace_sequence_boundary() {
        store_v0!(t, a_anim_controller_replace_sequence);
        run(t, 0x0031_2b18, SEEDS, &|c, r, seed| {
            arm(c);
            fill(c, r, NODE + 0x90, 4);
            put32(c, NODE + NODE_WEIGHT, r.edge_f32());
            put32(c, NODE + NODE_FADE_WEIGHT, r.edge_f32());
            let target = match seed % 3 {
                0 => 0,
                1 => 0x8000_0000,
                _ => r.edge_f32(),
            };
            put32(c, NODE + NODE_FADE_TARGET, target);
            put32(c, GETAT, NEWSEQ);
            fill(c, r, NEWSEQ + 0x90, 4);
            put32(c, ANS_PLAY, r.next_u32());
            args(c, &[SELF, LIST, NODE, r.next_u32()]);
        });
    }

    /// Entries naming layers 0..7; the layer name table random.
    #[test]
    fn animtable_get_layer_name_boundary() {
        store_v0!(t, a_animtable_get_layer_name);
        run(t, 0x0031_19f8, 60, &|c, r, seed| {
            arm(c);
            let anim = seed % 6;
            put32(c, ENTRIES + 0x40 * anim + ENTRY_LAYER, seed % 8);
            fill(c, r, LAYER_NAMES, 8);
            args(c, &[r.next_u32(), anim]);
        });
    }

    // --- AnimController_PlayAnimImpl. -----------------------------------------------------------

    /// Anims 0..5 with entry types 0..3 (the `+8` word zero or not, fade time zero or not), a
    /// zero or non-zero blend, `keep` 0 or 1, a list of 1..4 sequences whose older ones match the
    /// new one fully or differ in one field (anim, id, key, bank or a transform float), clips
    /// with 0..3 event keys, tracks active or not.
    fn play_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        let ctrl = SELF;
        fill(c, r, ctrl, 0x20);
        for a in 0..8u32 {
            let e = ENTRIES + 0x40 * a;
            fill(c, r, e, 8);
            put32(c, e + ENTRY_TYPE, r.next_u32() % 4);
            put32(c, e + ENTRY_NO_TRIGGER, r.next_u32() % 2);
            let fade = pickf(r, &[0.0, 0.5]);
            put32(c, e + ENTRY_FADE, fade);
        }
        let anim = r.next_u32() % 6;
        put32(c, ctrl + AC_BANK, r.next_u32() % 2);
        let time = pickf(r, &[0.0, 0.25]);
        put32(c, ctrl + AC_TIME, time);
        for i in 0..8 {
            let v = pickf(r, &[0.0, 1.0, -2.0]);
            put32(c, ctrl + AC_XFORM + 4 * i, v);
        }
        // The clip word: (clip << 8) | bank; the banks, clips (0..3 event keys) and keys.
        let clip = r.next_u32() % 3;
        let clip_word = (clip << 8) | (r.next_u32() % 2);
        put32(c, GAME_GP + 0xd08, BANK_TABLE);
        for b in 0..2 {
            let hdr = BANK_HDR + 0x100 * b;
            put32(c, BANK_TABLE + 4 * b, hdr);
            put32(c, hdr + 8, CLIPS);
            put32(c, hdr + 0x10, EVENTS);
        }
        for k in 0..3 {
            let h = CLIPS + CLIP_SIZE * k;
            c.bus.write16(h + 0x10, (r.next_u32() % 4) as u16);
            c.bus.write16(h + 0x12, (r.next_u32() % 4) as u16);
        }
        fill(c, r, EVENTS, 0x10);
        put32(c, GAME_GP - 0x3234, fb(1.0 / 30.0));
        // The new sequence and the list.
        fill(c, r, NEWSEQ, 0x30);
        put32(c, NEWSEQ, r.next_u32() % 2);
        put32(c, NEWSEQ + 4, r.next_u32() % 2);
        put32(c, LIST, 1 + r.next_u32() % 4);
        put32(c, GETAT, NEWSEQ);
        for i in 0..4u32 {
            let o = SEQS + 0x100 * i;
            put32(c, GETAT + 4 * i, o);
            fill(c, r, o, 0x30);
            // A full match, then maybe one field off.
            let (w0, w1) = (c.bus.read32(NEWSEQ), c.bus.read32(NEWSEQ + 4));
            put32(c, o, w0);
            put32(c, o + 4, w1);
            let key = c.bus.read64(ctrl + AC_KEY);
            c.bus.write64(o + SEQ_KEY, key);
            let bank_word = c.bus.read32(ctrl + AC_BANK);
            put32(c, o + SEQ_BANK, bank_word);
            for w in 0..8 {
                let v = c.bus.read32(ctrl + AC_XFORM + 4 * w);
                put32(c, o + SEQ_XFORM + 4 * w, v);
            }
            match r.next_u32() % 16 {
                0 => put32(c, o, 7),
                1 => put32(c, o + 4, 7),
                2 => put32(c, o + SEQ_KEY + 4 * (r.next_u32() % 2), 7),
                3 => put32(c, o + SEQ_BANK, 7),
                4..=11 => {
                    let w = r.next_u32() % 8;
                    put32(c, o + SEQ_XFORM + 4 * w, 0x4040_0000);
                }
                _ => {}
            }
            for k in 0..3 {
                put32(c, o + 0x18 + 0x1c * k, r.next_u32() % 2);
            }
            let weight = pickf(r, &[0.5, 1.0, 2.0]);
            put32(c, o + SEQ_WEIGHT, weight);
        }
        put32(c, ANS_IMPL, 0);
        let keep = (r.next_u32() % 3 == 0) as u32;
        let user = r.next_u32();
        c.f[12] = pickf(r, &[0.0, 0.0, 0.5, 0.25]);
        args(c, &[ctrl, LIST, anim, clip_word, keep, user]);
    }

    #[test]
    fn anim_controller_play_anim_impl_boundary() {
        store_v0!(t, a_anim_controller_play_anim_impl);
        run(t, 0x0031_1f00, 400, &|c, r, _| play_fixture(c, r));
    }

    // --- AnimSequence. ----------------------------------------------------------------------------

    /// Time values the trigger fixtures draw from (zeros of both signs, a denormal, halves).
    const TIMES: [u32; 9] = [
        0,
        0x8000_0000,
        1,
        0x3f00_0000,
        0x3f80_0000,
        0x3fc0_0000,
        0x4000_0000,
        0x40a0_0000,
        0x4120_0000,
    ];

    /// A chain of 0..4 triggers at `SEQ + 0x200` (bits 0..69, kinds 0 and non-zero, times from
    /// `TIMES`) and random active and fired masks.
    fn trigger_chain(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SEQ, 0x40);
        c.bus.write64(
            SEQ + SEQ_ACTIVE,
            (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        );
        c.bus.write64(
            SEQ + SEQ_FIRED,
            (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        );
        let n = r.next_u32() % 5;
        let mut node = SEQ + 0x200;
        put32(c, SEQ + SEQ_TRIGGERS, if n == 0 { 0 } else { node });
        for i in 0..n {
            put32(c, node + TRIG_BIT, r.next_u32() % 70);
            let kind = if r.next_u32() % 3 == 0 {
                1 + r.next_u32() % 3
            } else {
                0
            };
            put32(c, node + TRIG_KIND, kind);
            let time = pick(r, &TIMES);
            put32(c, node + TRIG_TIME, time);
            put32(c, node + TRIG_NEXT, if i + 1 < n { node + 0x20 } else { 0 });
            node += 0x20;
        }
    }

    /// Empty and longer chains, kind zero and non-zero triggers, bits above 63.
    #[test]
    fn anim_sequence_fire_end_triggers_boundary() {
        run(
            a_anim_sequence_fire_end_triggers,
            0x0031_39a8,
            SEEDS,
            &|c, r, _| {
                trigger_chain(c, r);
                args(c, &[SEQ]);
            },
        );
    }

    /// The target time is a trigger's (even seeds) or random.
    #[test]
    fn anim_sequence_fire_triggers_at_time_boundary() {
        run(
            a_anim_sequence_fire_triggers_at_time,
            0x0031_3938,
            SEEDS,
            &|c, r, seed| {
                trigger_chain(c, r);
                let first = c.bus.read32(SEQ + SEQ_TRIGGERS);
                c.f[12] = if seed % 2 == 0 && first != 0 {
                    c.bus.read32(first + TRIG_TIME)
                } else {
                    pick(r, &TIMES)
                };
                args(c, &[SEQ]);
            },
        );
    }

    /// Equal, ascending, descending and random ranges over the trigger times.
    #[test]
    fn anim_sequence_fire_triggers_in_range_boundary() {
        run(
            a_anim_sequence_fire_triggers_in_range,
            0x0031_3868,
            SEEDS,
            &|c, r, seed| {
                trigger_chain(c, r);
                let (lo, hi) = match seed % 4 {
                    0 => (0x3f80_0000, 0x3f80_0000),
                    1 => (0, 0x4120_0000),
                    2 => (0x4120_0000, 0),
                    _ => (pick(r, &TIMES), pick(r, &TIMES)),
                };
                c.f[12] = lo;
                c.f[13] = hi;
                args(c, &[SEQ]);
            },
        );
    }

    #[test]
    fn anim_sequence_ctor_boundary() {
        store_v0!(t, a_anim_sequence_ctor);
        run(t, 0x0031_3508, 40, &|c, r, _| {
            fill(c, r, SEQ, 0x40);
            fill(c, r, SEQ_BLEND_INIT, 8);
            args(c, &[SEQ, r.next_u32()]);
        });
    }

    /// Tracks 0..2, clamping and looping, old times and steps that cross zero and the length by
    /// 0 to a few loops either way, a dirty sequence or not, edge values on some seeds; the real
    /// trigger functions run on a chain.
    #[test]
    fn anim_sequence_advance_track_boundary() {
        store_v0!(t, a_anim_sequence_advance_track);
        run(t, 0x0031_35b0, 400, &|c, r, seed| {
            trigger_chain(c, r);
            let index = [0u32, 0, 1, 2][seed as usize % 4];
            let base = SEQ + index * SEQ_TRACK_SIZE;
            let length = pickf(r, &[2.0, 1.0, 0.5]);
            let l = f32::from_bits(length);
            put32(c, base + SEQ_T_LENGTH, length);
            let mode = if seed % 2 == 0 { 0 } else { r.next_u32() | 1 };
            put32(c, base + SEQ_T_MODE, mode);
            let old = pickf(r, &[0.5, 0.0, 0.4, 5.0, -3.0, -0.5, 1.9]);
            put32(c, base + SEQ_T_TIME, fb(f32::from_bits(old) * l));
            let dt = pickf(
                r,
                &[0.1, -0.7, 2.6, 7.0, -5.0, 0.0, 1.5, -2.0, 3.0, -0.25, -3.5],
            );
            if seed % 7 == 3 {
                put32(c, base + SEQ_T_RATE, r.edge_f32());
                put32(c, SEQ + SEQ_RATE, r.edge_f32());
                c.f[12] = r.edge_f32();
            } else {
                put32(c, base + SEQ_T_RATE, fb(1.0));
                let seq_rate = pickf(r, &[1.0, 0.5, 2.0]);
                put32(c, SEQ + SEQ_RATE, seq_rate);
                c.f[12] = fb(f32::from_bits(dt) * l);
            }
            put32(c, SEQ + SEQ_DIRTY, (seed % 3 == 0) as u32);
            args(c, &[SEQ, index]);
        });
    }

    // --- AnimDataBase. --------------------------------------------------------------------------

    /// 12 curves of random kinds (0..11: every kind and the skipped ones) over random keys of
    /// the four widths and strides 0..3; a frame on a key and a half-rate key, on a key only,
    /// within the epsilon of one, between keys, and large or negative frames; 1..8 curves from
    /// curve 0..3.
    #[test]
    fn anim_data_base_eval_chan_curves_boundary() {
        run(
            a_anim_data_base_eval_chan_curves,
            0x0031_2c20,
            400,
            &|c, r, seed| {
                const CH: u32 = DATA + 0x100;
                const RECS: u32 = DATA + 0x200;
                const KEYB: u32 = DATA + 0x1000;
                const KEYH: u32 = DATA + 0x1100;
                const KEYW: u32 = DATA + 0x1200;
                const KEYF: u32 = DATA + 0x1400;
                const EVAL_OUT: u32 = DATA + 0x3000;
                // The curve-kind jump tables the old body dispatches through (`.rodata`).
                put_words(
                    c,
                    0x0048_a530,
                    &[
                        0x0031_2d4c,
                        0x0031_2d54,
                        0x0031_2d60,
                        0x0031_2d78,
                        0x0031_2d9c,
                        0x0031_2dcc,
                        0x0031_2e08,
                        0x0031_2e4c,
                        0x0031_2e90,
                        0x0031_2ed8,
                    ],
                );
                put_words(
                    c,
                    0x0048_a560,
                    &[
                        0x0031_2f3c,
                        0x0031_2f44,
                        0x0031_2f4c,
                        0x0031_2f60,
                        0x0031_2f80,
                        0x0031_2fac,
                        0x0031_2fec,
                        0x0031_3014,
                        0x0031_303c,
                        0x0031_3068,
                    ],
                );
                put32(c, GAME_GP - 0x3228, fb(0.01));
                put32(c, CH, RECS);
                put32(c, CH + 4, KEYB);
                put32(c, CH + 8, KEYH);
                put32(c, CH + 0xc, KEYW);
                put32(c, CH + 0x10, KEYF);
                for k in 0..4 {
                    c.bus.write8(CH + 0x14 + k, (r.next_u32() % 4) as u8);
                }
                fill(c, r, KEYB, 0x40);
                fill(c, r, KEYH, 0x40);
                fill(c, r, KEYW, 0x80);
                for k in 0..0x100 {
                    let v = if k % 5 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(10.0)
                    };
                    put32(c, KEYF + 4 * k, v);
                }
                for k in 0..12u32 {
                    let base = RECS + k * CURVE_SIZE;
                    let kind = r.next_u32() % 12;
                    put32(c, base, kind);
                    for w in [4, 8, 0x10] {
                        let v = if r.next_u32() % 6 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(4.0)
                        };
                        put32(c, base + w, v);
                    }
                    let w = if kind == 5 {
                        r.f32(4.0)
                    } else {
                        r.next_u32() % 3
                    };
                    put32(c, base + 0xc, w);
                }
                let frame = (r.next_u32() % 16) as f32;
                let t = match seed % 8 {
                    0 => frame - frame % 2.0,
                    1 => frame - frame % 2.0 + 1.0,
                    2 => frame + 0.004,
                    3 => frame + 0.5,
                    4 => f32::from_bits(r.f32(40.0)),
                    _ => frame + (r.next_u32() % 1000) as f32 / 1000.0,
                };
                c.f[12] = fb(t);
                let first = r.next_u32() % 4;
                args(c, &[CH, first, 1 + r.next_u32() % 8, EVAL_OUT]);
            },
        );
    }

    /// An anim database at `DATA` with its channel array at `DATA + 0x1000`; a header of 0..12
    /// channels (0: the early return) with random type nibbles (0..15: every table case, the
    /// counted types 6 to 9 and the skipped ones), random constant bytes and frame counts (also
    /// small and negative).
    #[test]
    fn anim_data_base_decode_chan_cache_boundary() {
        run(
            a_anim_data_base_decode_chan_cache,
            0x0031_30a8,
            300,
            &|c, r, seed| {
                // The jump table the old body dispatches through (the image is not loaded).
                put_words(
                    c,
                    0x0048_a590,
                    &[
                        0x0031_3240,
                        0x0031_3434,
                        0x0031_3270,
                        0x0031_32f0,
                        0x0031_3398,
                        0x0031_3434,
                        0x0031_3434,
                        0x0031_3434,
                    ],
                );
                let this = DATA + 0x100;
                let chans = DATA + 0x1000;
                let data = DATA + 0x2000 + (r.next_u32() & 3);
                fill(c, r, this, 8);
                put32(c, this + ADB_CHANNELS, chans);
                fill(c, r, chans, 0x50);
                let n = if seed % 10 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 12
                };
                c.bus.write8(data, n as u8);
                for i in 0..0x100 {
                    c.bus.write8(data + 1 + i, r.next_u32() as u8);
                }
                let frames = match seed % 4 {
                    0 => r.next_u32() % 4,
                    1 => (r.next_u32() % 8).wrapping_sub(4),
                    _ => r.next_u32() % 400,
                };
                args(c, &[this, data, frames]);
            },
        );
    }

    // --- List n6-2. -------------------------------------------------------------------------------

    /// Straight-line leaf: the stub's answer.
    #[test]
    fn anim_table_get_anim_name_stub_boundary() {
        store_v0!(t, a_anim_table_get_anim_name_stub);
        run(t, 0x0031_1860, 10, &|c, _, _| {
            arm(c);
            args(c, &[]);
        });
    }

    /// The forward to the stub, with random indices (the stub ignores them; both sides call it
    /// with `a0 = anim`).
    #[test]
    fn animtable_get_anim_name_boundary() {
        store_v0!(t, a_animtable_get_anim_name);
        run(t, 0x0031_1a30, 30, &|c, r, _| {
            arm(c);
            let (a, b) = (r.next_u32(), r.next_u32());
            args(c, &[a, b]);
        });
    }

    /// Counts per list from {negative, 0, 1, 2, 3} (no call, skipped, one to three sequences, the
    /// sequences from the faked `GetAt` by index), random data word.
    #[test]
    fn animcontroller_set_sequences_user_data_boundary() {
        run(
            a_animcontroller_set_sequences_user_data,
            0x0031_1d88,
            120,
            &|c, r, _| {
                arm(c);
                fill(c, r, SELF, 0x20);
                put32(c, SELF + AC_LISTS, LISTS);
                for n in 0..8 {
                    put32(c, GETAT + 4 * n, NODES + 0x100 * n);
                }
                fill(c, r, NODES, 0x200);
                for l in 0..6 {
                    let n = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 3]);
                    put32(c, LISTS + 8 * l, n);
                    let head = r.next_u32();
                    put32(c, LISTS + 8 * l + 4, head);
                }
                let data = r.next_u32();
                args(c, &[SELF, data]);
            },
        );
    }

    /// Non-negative and negative `t` (the entry's blend time then, the second lookup), zero and
    /// denormal edges, layers 0..7 (user word from the table), random result of `PlayAnimImpl`.
    #[test]
    fn anim_controller_play_anim_direct_boundary() {
        store_v0!(t, a_anim_controller_play_anim_direct_2);
        run(t, 0x0031_29e0, 200, &|c, r, seed| {
            arm(c);
            fill(c, r, SELF, 0x20);
            put32(c, SELF + AC_LISTS, LISTS);
            let anim = seed % 6;
            let layer = r.next_u32() % 8;
            put32(c, ENTRIES + 0x40 * anim + ENTRY_LAYER, layer);
            let blend = pickf(r, &[0.5, 2.0, -1.0, 0.0]);
            put32(c, ENTRIES + 0x40 * anim + ENTRY_BLEND_TIME, blend);
            for l in 0..8 {
                let w = r.next_u32();
                put32(c, LAYER_USER_TABLE + 4 * l, w);
            }
            let imp = r.next_u32();
            put32(c, ANS_IMPL, imp);
            let t = pickf(r, &[1.5, -2.5, 0.0, -0.0, 1e-40, -1e-40, 1.0e9]);
            c.f[12] = t;
            let clip = r.next_u32();
            args(c, &[SELF, anim, clip]);
        });
    }
}
